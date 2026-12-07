//! Adding a Matter device from the interface, without a restart.
//!
//! A person types the device's code; it goes to the running Matter driver in
//! memory (never the vault, never a log). A device already on the network
//! (shared from another app) pairs by itself. A new Thread device speaks only
//! Bluetooth: the screen that started the pairing (the Moli app, a browser
//! with Web Bluetooth) relays its Bluetooth link on `…/pairings/{id}`: it
//! posts what the device did as it happens, and one waiting round at a time
//! gets back what to do next.
//! People at home only; one pairing at a time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine as _;
use moli_core::{InstanceId, Origin};
use moli_runtime::Hub;
use moli_runtime::pairing::{
    PairingError, PairingEvent, PairingRequest, PairingSession, PairingVia, RelayEvent,
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, mpsc};

use crate::{caller::Caller, rest::origin, session::Sessions};

/// How long a round waits for something to do before answering empty.
const ROUND: Duration = Duration::from_secs(20);
/// A pairing nobody follows any more is dropped (and so cancelled).
const ABANDONED: Duration = Duration::from_secs(60);
/// Reports in one round (a Bluetooth fragment is at most 244 bytes).
const MAX_REPORTS: usize = 32;
const MAX_FRAGMENT: usize = 512;
/// Events in one answer.
const MAX_EVENTS: usize = 32;

/// The pairing in progress, if any.
#[derive(Debug, Default)]
pub struct Pairings(std::sync::Mutex<Option<Active>>);

#[derive(Debug)]
struct Active {
    id: String,
    events: Arc<Mutex<mpsc::Receiver<PairingEvent>>>,
    relay: Option<mpsc::Sender<RelayEvent>>,
    seen: Instant,
}

impl Pairings {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Active>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// « Pair this device. »
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    code: String,
    /// `network` (already on the network) or `bluetooth` (a new Thread device).
    via: String,
    #[serde(default)]
    thread_dataset: Option<String>,
    #[serde(default)]
    instance: Option<String>,
}

impl std::fmt::Debug for Start {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Start")
            .field("code", &"…")
            .field("via", &self.via)
            .field("thread_dataset", &self.thread_dataset.as_ref().map(|_| "…"))
            .field("instance", &self.instance)
            .finish()
    }
}

#[derive(Debug, Serialize)]
struct Started {
    id: String,
    /// For a Bluetooth pairing, what the device advertises: its discriminator,
    /// and whether only the upper four bits are known (a manual code).
    #[serde(skip_serializing_if = "Option::is_none")]
    discriminator: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    short: Option<bool>,
}

/// What the screen relaying Bluetooth reports, oldest first. With `events`
/// false the round only hands the reports over and answers at once: the
/// screen sends what the device did as it happens, while one waiting round
/// at a time takes what to do next (so events keep their order).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Round {
    #[serde(default)]
    reports: Vec<Report>,
    #[serde(default = "yes")]
    events: bool,
}

const fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Report {
    /// `advert`: the Matter service data it advertised (base64), if known.
    Connected {
        #[serde(default)]
        advert: Option<String>,
    },
    Written,
    Listening,
    Indication {
        data: String,
    },
    Closed,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Told {
    Write { data: String },
    Listen,
    Stage { stage: &'static str },
    Done,
    Failed { reason: &'static str },
}

#[derive(Debug, Serialize)]
struct Answer {
    events: Vec<Told>,
}

fn refused(status: StatusCode, code: &'static str) -> Response {
    (status, Json(serde_json::json!({ "error": code }))).into_response()
}

fn person(hub: &Hub, headers: &HeaderMap, humans: &Sessions, caller: &Caller) -> bool {
    origin(hub, headers, humans, caller) == Origin::Ui
}

fn new_id() -> Option<String> {
    use std::fmt::Write as _;
    let mut bytes = [0u8; 16];
    SystemRandom::new().fill(&mut bytes).ok()?;
    Some(bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    }))
}

pub(crate) async fn start(
    State(hub): State<Hub>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(pairings): Extension<Arc<Pairings>>,
    caller: Caller,
    headers: HeaderMap,
    Json(request): Json<Start>,
) -> Response {
    if !person(&hub, &headers, &humans, &caller) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let via = match request.via.as_str() {
        "network" => PairingVia::Network,
        "bluetooth" => PairingVia::Bluetooth,
        _ => return refused(StatusCode::BAD_REQUEST, "invalid_via"),
    };
    let instance = request.instance.as_deref().map(InstanceId::from);
    let Some((_, driver)) = hub.pairing("matter", instance.as_ref()) else {
        return refused(StatusCode::SERVICE_UNAVAILABLE, "no_matter");
    };
    {
        let mut slot = pairings.slot();
        if slot.as_ref().is_some_and(|a| a.seen.elapsed() < ABANDONED) {
            return refused(StatusCode::CONFLICT, PairingError::Busy.code());
        }
        // Abandoned: dropping it cancels the driver's side.
        *slot = None;
    }
    let started = driver
        .start(PairingRequest {
            code: request.code,
            via,
            thread_dataset: request.thread_dataset,
        })
        .await;
    let PairingSession {
        discriminator,
        events,
        relay,
    } = match started {
        Ok(session) => session,
        Err(error) => {
            let status = match error {
                PairingError::Busy => StatusCode::CONFLICT,
                PairingError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            return refused(status, error.code());
        }
    };
    let Some(id) = new_id() else {
        return refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    };
    *pairings.slot() = Some(Active {
        id: id.clone(),
        events: Arc::new(Mutex::new(events)),
        relay,
        seen: Instant::now(),
    });
    Json(Started {
        id,
        discriminator: discriminator.map(|(value, _)| value),
        short: discriminator.map(|(_, short)| short),
    })
    .into_response()
}

/// One round: the screen's reports in, what to do next out (waits up to
/// [`ROUND`] when there is nothing yet).
pub(crate) async fn round(
    State(hub): State<Hub>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(pairings): Extension<Arc<Pairings>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(round): Json<Round>,
) -> Response {
    if !person(&hub, &headers, &humans, &caller) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if round.reports.len() > MAX_REPORTS {
        return refused(StatusCode::PAYLOAD_TOO_LARGE, "too_many_reports");
    }
    let take = round.events;
    let Some(reports) = decode(round.reports) else {
        return refused(StatusCode::BAD_REQUEST, "invalid_report");
    };
    let (events, relay) = {
        let mut slot = pairings.slot();
        let Some(active) = slot.as_mut().filter(|a| a.id == id) else {
            return refused(StatusCode::NOT_FOUND, "no_pairing");
        };
        active.seen = Instant::now();
        (active.events.clone(), active.relay.clone())
    };
    if !reports.is_empty() {
        let Some(relay) = relay else {
            return refused(StatusCode::BAD_REQUEST, "no_bluetooth");
        };
        for report in reports {
            // The driver gave up (its events say why): nothing more to relay.
            if relay.send(report).await.is_err() {
                break;
            }
        }
    }
    if !take {
        return Json(Answer { events: Vec::new() }).into_response();
    }
    let told = next_events(&events).await;
    if told.last().is_some_and(PairingEvent::is_final) {
        let mut slot = pairings.slot();
        if slot.as_ref().is_some_and(|a| a.id == id) {
            *slot = None;
        }
    }
    Json(Answer {
        events: told.into_iter().map(say).collect(),
    })
    .into_response()
}

/// « Stop. » Dropping the session cancels the driver's side.
pub(crate) async fn cancel(
    State(hub): State<Hub>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(pairings): Extension<Arc<Pairings>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !person(&hub, &headers, &humans, &caller) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut slot = pairings.slot();
    if slot.as_ref().is_some_and(|a| a.id == id) {
        *slot = None;
    }
    StatusCode::NO_CONTENT.into_response()
}

fn decode(reports: Vec<Report>) -> Option<Vec<RelayEvent>> {
    let bytes = |text: &str| {
        let data = base64::engine::general_purpose::STANDARD
            .decode(text)
            .ok()?;
        (data.len() <= MAX_FRAGMENT).then_some(data)
    };
    reports
        .into_iter()
        .map(|report| {
            Some(match report {
                Report::Connected { advert } => RelayEvent::Connected {
                    advert: match advert {
                        Some(advert) => bytes(&advert)?,
                        None => Vec::new(),
                    },
                },
                Report::Written => RelayEvent::Written,
                Report::Listening => RelayEvent::Listening,
                Report::Indication { data } => RelayEvent::Indication(bytes(&data)?),
                Report::Closed => RelayEvent::Closed,
            })
        })
        .collect()
}

/// What is ready now, or the first thing within [`ROUND`]; stops after a
/// final event.
async fn next_events(events: &Mutex<mpsc::Receiver<PairingEvent>>) -> Vec<PairingEvent> {
    let mut events = events.lock().await;
    let mut told = Vec::new();
    match tokio::time::timeout(ROUND, events.recv()).await {
        Ok(Some(event)) => told.push(event),
        // The driver stopped without a word.
        Ok(None) => return vec![PairingEvent::Failed("failed")],
        Err(_) => return told,
    }
    while told.len() < MAX_EVENTS && !told.last().is_some_and(PairingEvent::is_final) {
        match events.try_recv() {
            Ok(event) => told.push(event),
            Err(_) => break,
        }
    }
    told
}

fn say(event: PairingEvent) -> Told {
    match event {
        PairingEvent::Write(data) => Told::Write {
            data: base64::engine::general_purpose::STANDARD.encode(data),
        },
        PairingEvent::Listen => Told::Listen,
        PairingEvent::Stage(stage) => Told::Stage { stage },
        PairingEvent::Done => Told::Done,
        PairingEvent::Failed(reason) => Told::Failed { reason },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_are_bounded_bytes() {
        let ok = decode(vec![
            Report::Connected { advert: None },
            Report::Indication {
                data: "ZWwE9AAG".into(),
            },
        ])
        .unwrap();
        assert_eq!(ok[0], RelayEvent::Connected { advert: vec![] });
        assert_eq!(
            ok[1],
            RelayEvent::Indication(vec![0x65, 0x6c, 0x04, 0xf4, 0x00, 0x06])
        );
        assert!(
            decode(vec![Report::Indication {
                data: "not base64!".into()
            }])
            .is_none()
        );
        let long = base64::engine::general_purpose::STANDARD.encode([0u8; MAX_FRAGMENT + 1]);
        assert!(decode(vec![Report::Indication { data: long }]).is_none());
    }

    #[tokio::test]
    async fn a_round_hands_over_what_is_ready_and_stops_at_the_end() {
        let (tx, rx) = mpsc::channel(8);
        let events = Mutex::new(rx);
        tx.send(PairingEvent::Stage("connecting")).await.unwrap();
        tx.send(PairingEvent::Write(vec![1, 2])).await.unwrap();
        tx.send(PairingEvent::Done).await.unwrap();
        tx.send(PairingEvent::Listen).await.unwrap();
        let told = next_events(&events).await;
        assert_eq!(told.len(), 3);
        assert_eq!(told[2], PairingEvent::Done);
        drop(tx);
        // The listen after the end stays unread; then the driver is gone.
        assert_eq!(next_events(&events).await, vec![PairingEvent::Listen]);
        assert_eq!(
            next_events(&events).await,
            vec![PairingEvent::Failed("failed")]
        );
    }

    #[test]
    fn the_code_never_shows_in_debug() {
        let start = Start {
            code: "MT:SECRET".into(),
            via: "bluetooth".into(),
            thread_dataset: Some("0e08".into()),
            instance: None,
        };
        let shown = format!("{start:?}");
        assert!(!shown.contains("SECRET") && !shown.contains("0e08"));
    }
}
