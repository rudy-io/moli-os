//! `GET /api/calendars`: what the house's calendars hold for the twelve
//! months ahead (their coming events and the public holidays), for the
//! dashboard's « Calendrier » card. Read on request from the same files as
//! the `calendar` driver; nothing written, nothing leaves the house. The
//! household reads it; a guest does not (`caller::guest_allowed`).

use std::sync::Arc;

use axum::Extension;
use axum::Json;
use axum::response::{IntoResponse, Response};
use moli_core::InstanceId;
use serde_json::{Value, json};

/// Each `calendar` driver of the house, by instance.
#[derive(Clone, Default)]
pub(crate) struct Calendars(pub Arc<Vec<(InstanceId, Arc<moli_calendar::Calendar>)>>);

/// The calendars of every `calendar` driver (each with its `instance`), the
/// holidays once each, and the span covered. No driver: empty lists.
pub(crate) async fn list(Extension(Calendars(drivers)): Extension<Calendars>) -> Response {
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
        for view in ahead.calendars {
            let mut value = json!(view);
            value["instance"] = json!(instance);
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
