//! The house's calendars, read on request from the same files as the
//! `calendar` driver. The household reads them; a guest does not
//! (`caller::guest_allowed`).
//!
//! - `GET /api/calendars`: the twelve months ahead (coming events and
//!   public holidays), for Système's « Calendrier » card;
//! - `GET /api/agenda?from=AAAA-MM-JJ&days=N`: every time of every event
//!   in those days, at their hours, for the calendar page (the wall's);
//! - `PUT /api/calendars/online`: a person (with the code) gives an online
//!   calendar's secret address; it is kept in the encrypted store, under
//!   the driver's name, and never sent back (`GET /api/agenda` only says
//!   whether one is given);
//! - a person (house code) adds or removes an event of the house's own
//!   calendar (`managed`, #375), or replaces a declared calendar's file by
//!   an `.ics` (at home only). Each change is journaled.

use std::sync::Arc;

use axum::Extension;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use moli_core::{InstanceId, Origin};
use moli_runtime::Hub;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::caller::Caller;

/// Each `calendar` driver of the house, by instance.
#[derive(Clone, Default)]
pub(crate) struct Calendars(pub Arc<Vec<(InstanceId, Arc<moli_calendar::Calendar>)>>);

/// The calendars of every `calendar` driver (each with its `instance`), the
/// holidays once each, and the span covered. No driver: empty lists.
pub(crate) async fn list(
    State(hub): State<Hub>,
    Extension(Calendars(drivers)): Extension<Calendars>,
) -> Response {
    let mut today = Value::Null;
    let mut until = Value::Null;
    let mut calendars: Vec<Value> = Vec::new();
    let mut holidays: Vec<moli_calendar::upcoming::HolidayView> = Vec::new();
    for (instance, calendar) in drivers.iter() {
        let ahead = calendar.upcoming().await;
        if today.is_null() {
            today = json!(ahead.today);
            until = json!(ahead.until);
        }
        for (view, declared) in ahead.calendars.into_iter().zip(calendar.calendars()) {
            let mut value = json!(view);
            value["instance"] = json!(instance);
            if declared.online {
                value["address"] = json!(hub.secret(instance, &declared.url_secret()).is_some());
            }
            calendars.push(value);
        }
        for holiday in ahead.holidays {
            if !holidays.iter().any(|h| h.day == holiday.day) {
                holidays.push(holiday);
            }
        }
    }
    holidays.sort_by(|a, b| a.day.cmp(&b.day));
    Json(json!({
        "today": today,
        "until": until,
        "calendars": calendars,
        "holidays": holidays,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub(crate) struct Look {
    /// `AAAA-MM-JJ`; today when not given.
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    days: Option<i64>,
}

/// Every time of every calendar in the days asked for (each calendar with
/// its `instance`, and whether an online one has its address), the
/// holidays once each.
pub(crate) async fn agenda(
    State(hub): State<Hub>,
    Extension(Calendars(drivers)): Extension<Calendars>,
    Query(look): Query<Look>,
) -> Response {
    let from = match look.from.as_deref().map(str::parse::<jiff::civil::Date>) {
        None => None,
        // Within reason: a year of the far past or future is no agenda,
        // and the holidays' arithmetic is only meant for real years.
        Some(Ok(day)) if (1900..=2200).contains(&day.year()) => Some(day),
        Some(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "from: AAAA-MM-JJ" })),
            )
                .into_response();
        }
    };
    let days = look.days.unwrap_or(7);
    let mut out = json!({ "today": null, "from": null, "to": null });
    let mut calendars: Vec<Value> = Vec::new();
    let mut events: Vec<Value> = Vec::new();
    let mut holidays: Vec<moli_calendar::upcoming::HolidayView> = Vec::new();
    for (instance, calendar) in drivers.iter() {
        let today = jiff::Timestamp::now().to_zoned(calendar.timezone()).date();
        let view = calendar.agenda(from.unwrap_or(today), days).await;
        if out["today"].is_null() {
            out["today"] = json!(view.today);
            out["from"] = json!(view.from);
            out["to"] = json!(view.to);
        }
        for (view, declared) in view.calendars.into_iter().zip(calendar.calendars()) {
            let mut value = json!(view);
            value["instance"] = json!(instance);
            if declared.online {
                value["address"] = json!(hub.secret(instance, &declared.url_secret()).is_some());
            }
            calendars.push(value);
        }
        for event in view.events {
            let mut value = json!(event);
            value["instance"] = json!(instance);
            events.push(value);
        }
        for holiday in view.holidays {
            if !holidays.iter().any(|h| h.day == holiday.day) {
                holidays.push(holiday);
            }
        }
    }
    holidays.sort_by(|a, b| a.day.cmp(&b.day));
    out["calendars"] = json!(calendars);
    out["events"] = json!(events);
    out["holidays"] = json!(holidays);
    Json(out).into_response()
}

#[derive(Deserialize)]
pub(crate) struct Address {
    instance: String,
    id: String,
    url: String,
}

/// A person gives an online calendar's address (`human_only`): checked,
/// kept, never sent back. The driver fetches it within the minute.
pub(crate) async fn set_online(
    State(hub): State<Hub>,
    Extension(Calendars(drivers)): Extension<Calendars>,
    Json(address): Json<Address>,
) -> Response {
    let refuse = |status: StatusCode, message: String| {
        (status, Json(json!({ "error": message }))).into_response()
    };
    let instance = InstanceId::from(address.instance.as_str());
    let Some(declared) = drivers
        .iter()
        .filter(|(i, _)| *i == instance)
        .flat_map(|(_, c)| c.calendars())
        .find(|c| c.id == address.id && c.online)
    else {
        return refuse(
            StatusCode::NOT_FOUND,
            moli_i18n::tr!("serveur.calendrier.inconnu"),
        );
    };
    let url = moli_calendar::online::normalized(&address.url);
    if url.len() > 2048 || moli_calendar::online::check_public(&url).is_err() {
        return refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            moli_i18n::tr!("serveur.calendrier.adresse_invalide"),
        );
    }
    if let Err(e) = hub
        .store_secret(&instance, &declared.url_secret(), &url)
        .await
    {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    tracing::info!(%instance, calendar = declared.id, "online calendar address filed from the dashboard");
    Json(json!({ "stored": true })).into_response()
}

/// The calendar driver `instance`, if the house has it.
fn driver<'a>(
    drivers: &'a [(InstanceId, Arc<moli_calendar::Calendar>)],
    instance: &str,
) -> Option<&'a Arc<moli_calendar::Calendar>> {
    drivers
        .iter()
        .find(|(id, _)| id.as_str() == instance)
        .map(|(_, calendar)| calendar)
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn not_found() -> Response {
    error(
        StatusCode::NOT_FOUND,
        &moli_i18n::tr!("serveur.calendriers.pilote_absent"),
    )
}

/// Journals a change of a calendar, as a setting of the house a person
/// made: which calendar, and what changed.
fn journal(hub: &Hub, caller: &Caller, instance: &str, id: &str, what: String) {
    hub.record_setting(
        Origin::Ui,
        Some(caller.describe()),
        &format!("calendar.{instance}.{id}"),
        None,
        moli_core::Value::Text(what.into()),
    );
}

#[derive(Deserialize)]
pub(crate) struct NewEvent {
    name: String,
    /// `AAAA-MM-JJ`, both included.
    first: String,
    last: String,
    /// Its days are quiet days, whatever the calendar.
    #[serde(default)]
    quiet: bool,
}

/// `POST /api/calendars/{instance}/events`: a person adds a whole-day event
/// to the house's own calendar (a person only, journaled).
pub(crate) async fn add(
    State(hub): State<Hub>,
    Extension(Calendars(drivers)): Extension<Calendars>,
    caller: Caller,
    Path(instance): Path<String>,
    Json(body): Json<NewEvent>,
) -> Response {
    let Some(calendar) = driver(&drivers, &instance) else {
        return not_found();
    };
    let (Some(first), Some(last)) = (
        moli_calendar::edit::day_of(&body.first),
        moli_calendar::edit::day_of(&body.last),
    ) else {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            &moli_i18n::tr!("pilotes.calendar.jours_invalides"),
        );
    };
    let id = calendar.managed().map(|c| c.id.clone()).unwrap_or_default();
    match calendar.add(&body.name, first, last, body.quiet).await {
        Ok(uid) => {
            journal(
                &hub,
                &caller,
                &instance,
                &id,
                format!(
                    "+ {} ({first} → {last}){}",
                    body.name.trim(),
                    if body.quiet { " · quiet" } else { "" }
                ),
            );
            Json(json!({ "uid": uid })).into_response()
        }
        Err(why) => error(StatusCode::UNPROCESSABLE_ENTITY, &why.0),
    }
}

/// `PUT /api/calendars/{instance}/events/{uid}`: a person changes an event
/// of the house's own calendar: name, days, quiet or not (a person only,
/// journaled).
pub(crate) async fn update(
    State(hub): State<Hub>,
    Extension(Calendars(drivers)): Extension<Calendars>,
    caller: Caller,
    Path((instance, uid)): Path<(String, String)>,
    Json(body): Json<NewEvent>,
) -> Response {
    let Some(calendar) = driver(&drivers, &instance) else {
        return not_found();
    };
    let (Some(first), Some(last)) = (
        moli_calendar::edit::day_of(&body.first),
        moli_calendar::edit::day_of(&body.last),
    ) else {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            &moli_i18n::tr!("pilotes.calendar.jours_invalides"),
        );
    };
    let id = calendar.managed().map(|c| c.id.clone()).unwrap_or_default();
    match calendar
        .update(&uid, &body.name, first, last, body.quiet)
        .await
    {
        Ok(()) => {
            journal(
                &hub,
                &caller,
                &instance,
                &id,
                format!(
                    "~ {} ({first} → {last}){}",
                    body.name.trim(),
                    if body.quiet { " · quiet" } else { "" }
                ),
            );
            StatusCode::NO_CONTENT.into_response()
        }
        Err(why) => error(StatusCode::UNPROCESSABLE_ENTITY, &why.0),
    }
}

/// `DELETE /api/calendars/{instance}/events/{uid}`: a person removes an
/// event of the house's own calendar (a person only, journaled).
pub(crate) async fn remove(
    State(hub): State<Hub>,
    Extension(Calendars(drivers)): Extension<Calendars>,
    caller: Caller,
    Path((instance, uid)): Path<(String, String)>,
) -> Response {
    let Some(calendar) = driver(&drivers, &instance) else {
        return not_found();
    };
    let id = calendar.managed().map(|c| c.id.clone()).unwrap_or_default();
    match calendar.remove(&uid).await {
        Ok(name) => {
            journal(&hub, &caller, &instance, &id, format!("− {name}"));
            StatusCode::NO_CONTENT.into_response()
        }
        Err(why) => error(StatusCode::NOT_FOUND, &why.0),
    }
}

/// `PUT /api/calendars/{instance}/{id}`: a person replaces a declared
/// calendar's file by an `.ics` (the body), once it reads (a person only,
/// at home only, journaled).
pub(crate) async fn import(
    State(hub): State<Hub>,
    Extension(Calendars(drivers)): Extension<Calendars>,
    caller: Caller,
    Path((instance, id)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let Some(calendar) = driver(&drivers, &instance) else {
        return not_found();
    };
    match calendar.import(&id, &body).await {
        Ok(read) => {
            journal(
                &hub,
                &caller,
                &instance,
                &id,
                moli_i18n::tr!("serveur.calendriers.importe", evenements = read.events),
            );
            Json(json!({
                "events": read.events,
                "skipped": read.skipped,
                "unrepeated": read.unrepeated,
            }))
            .into_response()
        }
        Err(why) => error(StatusCode::UNPROCESSABLE_ENTITY, &why.0),
    }
}
