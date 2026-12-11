//! « Ce que les assistants ont fait »: the history of configuration changes
//! (`moli_runtime::changes`) and the three gestures that take it back: undo
//! one change, undo an agent's whole session, go back to a restore point.
//!
//! Each gesture writes through the same guarded paths as the change it takes
//! back (a device's room, an automation's approval stay a person's), only
//! when nobody changed the thing since, and is itself a change of the
//! history (`undoes` names what it took back). An agent never takes back
//! what a person did, and going back to a restore point is a person's.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use moli_automation::{Actor, Author, Automations};
use moli_core::{Label, Origin};
use moli_runtime::Hub;
use moli_runtime::changes::{self, Change, Context, Target, is_person};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::automations::Autos;
use crate::caller::Caller;
use crate::session::Sessions;

/// Who takes back.
#[derive(Clone, Debug)]
pub(crate) struct Taker {
    pub(crate) origin: Origin,
    pub(crate) actor: Option<String>,
    /// The agent's client (its MCP session), as for any of its writes.
    pub(crate) client: Option<String>,
    pub(crate) reason: Option<String>,
}

impl Taker {
    fn automation_actor(&self) -> Actor {
        let human = matches!(self.origin, Origin::Ui);
        Actor {
            human,
            admin: false,
            author: match self.origin {
                Origin::Ui | Origin::Household | Origin::Cli => Author::Human,
                Origin::Assistant => Author::Assistant,
                _ => Author::Agent,
            },
        }
    }

    fn context(&self, undoes: Vec<u64>, point: Option<String>) -> Context {
        Context {
            reason: self.reason.clone(),
            client: self.client.clone(),
            actor: self.actor.clone(),
            undoes,
            point,
            origin: Some(self.origin),
        }
    }
}

#[derive(Debug)]
pub(crate) enum UndoError {
    Unknown,
    AlreadyUndone,
    ChangedSince,
    PersonsOnly,
    PointIsPersons,
    Failed(String),
}

impl std::fmt::Display for UndoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::Unknown => moli_i18n::tr!("serveur.historique.inconnu"),
            Self::AlreadyUndone => moli_i18n::tr!("serveur.historique.deja_defait"),
            Self::ChangedSince => moli_i18n::tr!("serveur.historique.change_depuis"),
            Self::PersonsOnly => moli_i18n::tr!("serveur.historique.personne_seulement"),
            Self::PointIsPersons => moli_i18n::tr!("serveur.historique.point_personne"),
            Self::Failed(why) => why.clone(),
        };
        f.write_str(&text)
    }
}

impl UndoError {
    fn status(&self) -> StatusCode {
        match self {
            Self::Unknown => StatusCode::NOT_FOUND,
            Self::AlreadyUndone | Self::ChangedSince => StatusCode::CONFLICT,
            Self::PersonsOnly | Self::PointIsPersons => StatusCode::FORBIDDEN,
            Self::Failed(_) => StatusCode::UNPROCESSABLE_ENTITY,
        }
    }
}

/// What a session or a restore point took back, and what it left (why).
#[derive(Debug, Default, serde::Serialize)]
pub(crate) struct Report {
    pub(crate) undone: Vec<u64>,
    pub(crate) skipped: Vec<Json>,
}

/// Takes back what the history and the house share: the labels, and the
/// automations when they run.
#[derive(Clone)]
pub(crate) struct Undo<'a> {
    pub(crate) hub: &'a Hub,
    pub(crate) autos: Option<&'a Automations>,
}

impl Undo<'_> {
    /// What `target` is now, as the history writes it.
    fn current(&self, target: &Target) -> Json {
        match target {
            Target::Label { device } => self.hub.label_json(device),
            Target::Automation { id } => self
                .autos
                .map_or(Json::Null, |autos| autos.history_view(id)),
        }
    }

    /// Writes `value` back into `target`, as `who`.
    async fn put(
        &self,
        target: &Target,
        value: &Json,
        who: &Taker,
        context: Context,
    ) -> Result<(), UndoError> {
        let work = async {
            match target {
                Target::Label { device } => {
                    let label: Label = if value.is_null() {
                        Label::default()
                    } else {
                        serde_json::from_value(value.clone())
                            .map_err(|e| UndoError::Failed(e.to_string()))?
                    };
                    self.hub
                        .restore_label(device, label, who.origin, who.actor.clone())
                        .await
                        .map(|_| ())
                        .map_err(|e| UndoError::Failed(e.to_string()))
                }
                Target::Automation { id } => {
                    let autos = self.autos.ok_or_else(|| {
                        UndoError::Failed(moli_i18n::tr!("serveur.historique.automatismes_arretes"))
                    })?;
                    autos
                        .put_back(id, value, who.automation_actor())
                        .await
                        .map_err(|e| UndoError::Failed(e.to_string()))
                }
            }
        };
        changes::within(context, work).await
    }

    /// Takes back one change, if nobody changed its target since.
    pub(crate) async fn change(&self, id: u64, who: &Taker) -> Result<Report, UndoError> {
        let history = self.hub.changes();
        let change = history.get(id).ok_or(UndoError::Unknown)?;
        if history.undone().contains(&id) {
            return Err(UndoError::AlreadyUndone);
        }
        if is_person(change.origin) && !is_person(who.origin) {
            return Err(UndoError::PersonsOnly);
        }
        if self.current(&change.target) != change.after {
            return Err(UndoError::ChangedSince);
        }
        self.put(
            &change.target,
            &change.before,
            who,
            who.context(vec![id], None),
        )
        .await?;
        Ok(Report {
            undone: vec![id],
            skipped: Vec::new(),
        })
    }

    /// Takes back everything an agent's session changed: each thing goes
    /// back to what it was before the session first touched it, unless
    /// someone outside the session changed it since (then it stays, and the
    /// report says why).
    pub(crate) async fn session(&self, session: &str, who: &Taker) -> Result<Report, UndoError> {
        let history = self.hub.changes();
        let all = history.of_session(session);
        if all.is_empty() {
            return Err(UndoError::Unknown);
        }
        if all.iter().any(|c| is_person(c.origin)) && !is_person(who.origin) {
            return Err(UndoError::PersonsOnly);
        }
        let undone = history.undone();
        let mut report = Report::default();
        for (target, group) in by_target(&all) {
            let open: Vec<u64> = group
                .iter()
                .map(|c| c.id)
                .filter(|id| !undone.contains(id))
                .collect();
            let (Some(first), Some(last)) = (group.first(), group.last()) else {
                continue;
            };
            let first_before = &first.before;
            if open.is_empty() || self.current(&target) == *first_before {
                continue;
            }
            let outside = history
                .after(first.id)
                .iter()
                .any(|c| c.target == target && c.session.as_deref() != Some(session));
            if outside || self.current(&target) != last.after {
                report
                    .skipped
                    .push(skipped(&target, &UndoError::ChangedSince));
                continue;
            }
            match self
                .put(&target, first_before, who, who.context(open.clone(), None))
                .await
            {
                Ok(()) => report.undone.extend(open),
                Err(e) => report.skipped.push(skipped(&target, &e)),
            }
        }
        Ok(report)
    }

    /// Puts every thing changed since the restore point back as it was then,
    /// whoever changed it. A person's gesture.
    pub(crate) async fn point(&self, point: &str, who: &Taker) -> Result<Report, UndoError> {
        if !is_person(who.origin) {
            return Err(UndoError::PointIsPersons);
        }
        let history = self.hub.changes();
        let restore = history.point(point).ok_or(UndoError::Unknown)?;
        let undone = history.undone();
        let later = history.after(restore.after_change);
        let mut report = Report::default();
        for (target, group) in by_target(&later) {
            let Some(first) = group.first() else {
                continue;
            };
            if self.current(&target) == first.before {
                continue;
            }
            let open: Vec<u64> = group
                .iter()
                .map(|c| c.id)
                .filter(|id| !undone.contains(id))
                .collect();
            match self
                .put(
                    &target,
                    &first.before,
                    who,
                    who.context(open.clone(), Some(restore.id.clone())),
                )
                .await
            {
                Ok(()) => report.undone.extend(open),
                Err(e) => report.skipped.push(skipped(&target, &e)),
            }
        }
        Ok(report)
    }
}

/// The changes of each target, oldest first.
fn by_target(changes: &[Arc<Change>]) -> BTreeMap<Target, Vec<Arc<Change>>> {
    let mut groups: BTreeMap<Target, Vec<Arc<Change>>> = BTreeMap::new();
    for change in changes {
        groups
            .entry(change.target.clone())
            .or_default()
            .push(Arc::clone(change));
    }
    groups
}

fn skipped(target: &Target, error: &UndoError) -> Json {
    json!({ "target": target, "error": error.to_string() })
}

/// A change as listed: itself, whether it was taken back, by which one.
fn view(change: &Change, undone_by: &BTreeMap<u64, u64>) -> Json {
    let mut value = serde_json::to_value(change).unwrap_or(Json::Null);
    if let Some(fields) = value.as_object_mut() {
        fields.insert("undone_by".into(), json!(undone_by.get(&change.id)));
    }
    value
}

/// The history as listed: the last `limit` changes (of `session` only, if
/// given), the agents' sessions they belong to, the restore points.
pub(crate) fn listing(hub: &Hub, limit: usize, session: Option<&str>) -> Json {
    let history = hub.changes();
    let list = history.list(limit.clamp(1, changes::KEEP), session);
    let mut undone_by: BTreeMap<u64, u64> = BTreeMap::new();
    for change in history.list(changes::KEEP, None).iter().rev() {
        for id in &change.undoes {
            undone_by.insert(*id, change.id);
        }
    }
    let mut sessions: BTreeMap<String, Json> = BTreeMap::new();
    let wanted: BTreeSet<&str> = list.iter().filter_map(|c| c.session.as_deref()).collect();
    let points = history.points();
    for id in wanted {
        let all = history.of_session(id);
        let (Some(opening), Some(closing)) = (all.first(), all.last()) else {
            continue;
        };
        let open = all
            .iter()
            .filter(|c| !undone_by.contains_key(&c.id))
            .count();
        sessions.insert(
            id.to_owned(),
            json!({
                "id": id,
                "origin": opening.origin,
                "actor": opening.actor,
                "from": opening.ts,
                "to": closing.ts,
                "changes": all.len(),
                "open": open,
                "point": points.iter().find(|p| p.session.as_deref() == Some(id)).map(|p| &p.id),
            }),
        );
    }
    json!({
        "changes": list.iter().map(|c| view(c, &undone_by)).collect::<Vec<_>>(),
        "sessions": sessions.into_values().rev().collect::<Vec<_>>(),
        "points": points,
    })
}

// ---- REST ------------------------------------------------------------------

#[derive(Deserialize)]
pub(crate) struct ListQuery {
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    session: Option<String>,
}

/// `GET /api/changes`: the history, its sessions, its restore points.
pub(crate) async fn list(State(hub): State<Hub>, Query(q): Query<ListQuery>) -> Response {
    axum::Json(listing(&hub, q.limit.unwrap_or(200), q.session.as_deref())).into_response()
}

fn taker(hub: &Hub, headers: &HeaderMap, humans: &Sessions, caller: &Caller) -> Taker {
    let origin = crate::rest::origin(hub, headers, humans, caller);
    let declared = headers
        .get("x-moli-actor")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    Taker {
        origin,
        actor: match origin {
            Origin::Ui | Origin::Household => Some(caller.describe()),
            _ => declared,
        },
        client: Some(caller.key.clone()),
        reason: None,
    }
}

fn answer(result: Result<Report, UndoError>) -> Response {
    match result {
        Ok(report) => {
            axum::Json(json!({ "ok": true, "undone": report.undone, "skipped": report.skipped }))
                .into_response()
        }
        Err(e) => (e.status(), axum::Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

/// `POST /api/changes/{id}/undo`.
pub(crate) async fn undo_change(
    State(hub): State<Hub>,
    Extension(Autos(autos)): Extension<Autos>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> Response {
    let who = taker(&hub, &headers, &humans, &caller);
    let undo = Undo {
        hub: &hub,
        autos: autos.as_ref(),
    };
    answer(undo.change(id, &who).await)
}

/// `POST /api/changes/sessions/{session}/undo`.
pub(crate) async fn undo_session(
    State(hub): State<Hub>,
    Extension(Autos(autos)): Extension<Autos>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    Path(session): Path<String>,
) -> Response {
    let who = taker(&hub, &headers, &humans, &caller);
    let undo = Undo {
        hub: &hub,
        autos: autos.as_ref(),
    };
    answer(undo.session(&session, &who).await)
}

/// `POST /api/changes/points/{id}/restore`: a person only.
pub(crate) async fn restore_point(
    State(hub): State<Hub>,
    Extension(Autos(autos)): Extension<Autos>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    Path(point): Path<String>,
) -> Response {
    let who = taker(&hub, &headers, &humans, &caller);
    if who.origin != Origin::Ui {
        return answer(Err(UndoError::PointIsPersons));
    }
    let undo = Undo {
        hub: &hub,
        autos: autos.as_ref(),
    };
    answer(undo.point(&point, &who).await)
}
