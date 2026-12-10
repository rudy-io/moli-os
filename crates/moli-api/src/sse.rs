//! Live stream: one `snapshot` on connect, then one `event` per change.
//! A subscriber too slow to keep up gets a fresh `snapshot` instead of
//! blocking anyone. A guest follows its rooms only: their devices and the
//! orders held for them, never the journal, the house's notices nor its
//! pantry.
//!
//! Live streams (this one and the automations') are counted: each holds a
//! connection and a seat on the bus, so a caller holds a few at most, and
//! the house a bounded number ([`Streams`]).

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures::stream::{self, StreamExt};
use moli_core::{DeviceId, Event};
use moli_runtime::Hub;
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

use crate::assistant::Moli;
use crate::caller::Caller;
use crate::people::PersonRef;

/// Live streams one caller may hold at once (a few tabs, a wall tablet).
const PER_CALLER: usize = 8;
/// Live streams in all.
const IN_ALL: usize = 64;

/// The live streams open, by caller.
#[derive(Clone, Debug, Default)]
pub(crate) struct Streams(Arc<Mutex<HashMap<String, usize>>>);

/// One open stream's seat, given back when the stream ends.
#[derive(Debug)]
pub(crate) struct Seat {
    streams: Streams,
    key: String,
}

impl Streams {
    /// A seat for one more stream from `key`, if one is left.
    pub(crate) fn take(&self, key: &str) -> Option<Seat> {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if open.values().sum::<usize>() >= IN_ALL || open.get(key).is_some_and(|n| *n >= PER_CALLER)
        {
            return None;
        }
        *open.entry(key.to_owned()).or_default() += 1;
        Some(Seat {
            streams: self.clone(),
            key: key.to_owned(),
        })
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut open = self
            .streams
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = open.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.key);
            }
        }
    }
}

/// No seat left: 503.
pub(crate) fn full(key: &str) -> Response {
    tracing::warn!(client = key, "too many live streams");
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({ "error": moli_i18n::tr!("serveur.limite.trop_de_flux") })),
    )
        .into_response()
}

pub(crate) async fn events(
    State(hub): State<Hub>,
    Extension(shutdown): Extension<CancellationToken>,
    Extension(streams): Extension<Streams>,
    Extension(Moli(moli)): Extension<Moli>,
    caller: Caller,
) -> Response {
    let Some(seat) = streams.take(&caller.key) else {
        return full(&caller.key);
    };
    let mut view = View {
        asker: caller.asker(),
        guest: caller.person.filter(PersonRef::is_guest),
        sight: HashSet::new(),
    };
    // Subscribe before the snapshot: nothing can fall between the two.
    let rx = hub.subscribe();
    let first = view.snapshot(&hub, moli.as_ref());
    // The seat goes with the stream, and comes back when it ends.
    let state = (hub, rx, view, seat, moli);
    let rest = stream::unfold(state, |(hub, mut rx, mut view, seat, moli)| async move {
        let events = loop {
            match rx.recv().await {
                Ok(event) => match view.pass(&hub, &event) {
                    Pass::Event => {
                        // Read the latest appearance so a save queued while taking
                        // the first snapshot cannot overwrite a newer appearance.
                        let event = if matches!(event, Event::MascotAppearance { .. }) {
                            let Some(appearance) = moli.as_ref().and_then(appearance_event) else {
                                continue;
                            };
                            appearance
                        } else {
                            SseEvent::default().event("event").json_data(&event).ok()?
                        };
                        break [Some(event), None];
                    }
                    Pass::Snapshot => break view.snapshot(&hub, moli.as_ref()),
                    Pass::Drop => {}
                },
                Err(RecvError::Lagged(missed)) => {
                    tracing::debug!(missed, "sse subscriber lagged, resending snapshot");
                    break view.snapshot(&hub, moli.as_ref());
                }
                Err(RecvError::Closed) => return None,
            }
        };
        Some((events, (hub, rx, view, seat, moli)))
    });
    // A ping right after the snapshot: a busy house never leaves the stream
    // idle long enough for the keep-alive, and the page only judges silence
    // once it knows this hub pings.
    let stream = stream::iter([first, [Some(ping()), None]])
        .chain(rest)
        .flat_map(|events| stream::iter(events.into_iter().flatten().map(Ok::<_, Infallible>)))
        .take_until(shutdown.cancelled_owned());
    Sse::new(stream).keep_alive(keep_alive()).into_response()
}

fn ping() -> SseEvent {
    SseEvent::default().event("ping")
}

/// After 15 s without anything, a `ping` event rather than a comment: a
/// page never sees a comment, and without it cannot tell a quiet house from
/// a dead link (a wall tablet back from sleep holds one open that receives
/// nothing).
fn keep_alive() -> KeepAlive {
    KeepAlive::new()
        .interval(std::time::Duration::from_secs(15))
        .event(ping())
}

fn appearance_event(moli: &moli_assistant::Assistant) -> Option<SseEvent> {
    SseEvent::default()
        .event("event")
        .json_data(Event::MascotAppearance {
            appearance: moli.mascot_appearance(),
        })
        .ok()
}

/// What one subscriber may see: the whole house, or a guest's rooms.
struct View {
    /// Who this subscriber is (`Caller::asker`): an answer meant for
    /// someone else is not shown here.
    asker: String,
    guest: Option<PersonRef>,
    /// The devices the guest saw in its last snapshot.
    sight: HashSet<DeviceId>,
}

enum Pass {
    Event,
    /// What the guest sees changed: a fresh snapshot instead.
    Snapshot,
    Drop,
}

impl View {
    fn snapshot(
        &mut self,
        hub: &Hub,
        moli: Option<&moli_assistant::Assistant>,
    ) -> [Option<SseEvent>; 2] {
        let snapshot = match &self.guest {
            Some(guest) => {
                let (snapshot, sight) = guest.guest_view(hub);
                self.sight = sight;
                snapshot
            }
            None => hub.snapshot(),
        };
        let snapshot = SseEvent::default()
            .event("snapshot")
            .json_data(snapshot)
            .unwrap_or_else(|_| SseEvent::default().event("error"));
        let appearance = moli
            .filter(|_| self.guest.is_none())
            .and_then(appearance_event);
        [Some(snapshot), appearance]
    }

    /// Whether `event` goes to this subscriber.
    fn pass(&self, hub: &Hub, event: &Event) -> Pass {
        if let Event::Notice { notice } = event
            && notice.to.as_ref().is_some_and(|to| *to != self.asker)
        {
            return Pass::Drop;
        }
        let Some(guest) = &self.guest else {
            if let Event::MascotAction { ts, .. } = event
                && moli_core::now_ms().saturating_sub(*ts) > 5_000
            {
                return Pass::Drop;
            }
            return Pass::Event;
        };
        let (device, moved) = match event {
            Event::State { point, .. }
            | Event::Seen { point, .. }
            | Event::Pulsed { point, .. } => (point.split().map(|(id, _)| id), false),
            Event::Availability { device, .. } => (Some(device.clone()), false),
            Event::ApprovalRequested { request } => {
                (request.point.split().map(|(id, _)| id), false)
            }
            Event::DeviceUpserted { device } | Event::DeviceRestored { device, .. } => {
                (Some(device.id.clone()), true)
            }
            Event::DeviceRemoved { device } | Event::LabelChanged { device, .. } => {
                (Some(device.clone()), true)
            }
            // A driver's state, a decision on a request: no room in them.
            Event::DriverStatus { .. }
            | Event::DriverRegistered { .. }
            | Event::DriverUnregistered { .. }
            | Event::ApprovalResolved { .. }
            | Event::LayoutChanged {} => return Pass::Event,
            // The house's journal, its notices and its pantry are the household's.
            Event::Journal { .. }
            | Event::Notice { .. }
            | Event::PantryChanged
            | Event::MascotAppearance { .. }
            | Event::MascotAction { .. }
            | Event::VoiceVisual { .. } => {
                return Pass::Drop;
            }
        };
        // Described anew, moved, gone: what the guest sees may have changed.
        if moved && guest.guest_devices(hub, &hub.snapshot()) != self.sight {
            return Pass::Snapshot;
        }
        match device {
            Some(id) if self.sight.contains(&id) => Pass::Event,
            _ => Pass::Drop,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::people::Role;

    #[test]
    fn the_pantry_is_the_households_not_a_guests() {
        let hub = Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let household = View {
            asker: "person:alex".into(),
            guest: None,
            sight: HashSet::new(),
        };
        let guest = View {
            asker: "person:sam".into(),
            guest: Some(PersonRef {
                id: "sam".into(),
                name: "Sam".into(),
                role: Role::Guest,
                rooms: vec!["chambre".into()],
            }),
            sight: HashSet::new(),
        };
        assert!(matches!(
            household.pass(&hub, &Event::PantryChanged),
            Pass::Event
        ));
        assert!(matches!(
            guest.pass(&hub, &Event::PantryChanged),
            Pass::Drop
        ));
    }

    #[test]
    fn a_stale_mascot_action_is_dropped_from_a_lagging_stream() {
        let hub = Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let view = View {
            asker: "household".into(),
            guest: None,
            sight: HashSet::new(),
        };
        let action = |ts| Event::MascotAction {
            id: "opaque".into(),
            action: moli_core::MascotAction::Wave,
            ts,
        };
        let now = moli_core::now_ms();
        assert!(matches!(view.pass(&hub, &action(now)), Pass::Event));
        assert!(matches!(view.pass(&hub, &action(now - 6_000)), Pass::Drop));
    }

    #[test]
    fn no_voice_visual_phase_reaches_a_guest_even_for_a_visible_device() {
        let hub = Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let device = DeviceId::from("voice:test");
        let household = View {
            asker: "household".into(),
            guest: None,
            sight: HashSet::new(),
        };
        let guest = View {
            asker: "guest".into(),
            guest: Some(PersonRef {
                id: "guest".into(),
                name: "Guest".into(),
                role: Role::Guest,
                rooms: vec![],
            }),
            sight: HashSet::from([device.clone()]),
        };
        for phase in [
            moli_core::VoicePhase::Audio,
            moli_core::VoicePhase::Playing,
            moli_core::VoicePhase::Stopped,
        ] {
            let event = Event::VoiceVisual {
                device: device.clone(),
                clip: "opaque".into(),
                phase,
                ts: 1,
                offset_ms: 0,
                step_ms: 40,
                levels: vec![0, 12],
                complete: true,
            };
            assert!(matches!(household.pass(&hub, &event), Pass::Event));
            assert!(matches!(guest.pass(&hub, &event), Pass::Drop));
        }
    }

    #[test]
    fn an_answer_for_one_person_is_shown_to_them_only() {
        let hub = Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let view = |asker: &str| View {
            asker: asker.into(),
            guest: None,
            sight: HashSet::new(),
        };
        let notice = |to: Option<&str>| Event::Notice {
            notice: moli_core::Notice {
                title: None,
                message: "Le vol part à 7 h.".into(),
                from: None,
                ts: 0,
                to: to.map(str::to_owned),
            },
        };
        let claire = Some("person:claire");
        assert!(matches!(
            view("person:claire").pass(&hub, &notice(claire)),
            Pass::Event
        ));
        assert!(matches!(
            view("person:thomas").pass(&hub, &notice(claire)),
            Pass::Drop
        ));
        // For the whole house, as before.
        assert!(matches!(
            view("person:thomas").pass(&hub, &notice(None)),
            Pass::Event
        ));
    }

    #[test]
    fn streams_are_counted_per_caller_and_in_all() {
        let streams = Streams::default();
        let mine: Vec<Seat> = (0..PER_CALLER)
            .map(|_| streams.take("192.168.0.20").unwrap())
            .collect();
        assert!(streams.take("192.168.0.20").is_none(), "one too many");
        let other = streams.take("192.168.0.21");
        assert!(other.is_some(), "another caller still has seats");
        drop(mine);
        assert!(
            streams.take("192.168.0.20").is_some(),
            "a stream that ends gives its seat back"
        );
        let many: Vec<Seat> = (0..IN_ALL)
            .filter_map(|i| streams.take(&format!("fd00::{i:x}")))
            .collect();
        assert_eq!(many.len(), IN_ALL - 1, "the house holds {IN_ALL} at most");
        drop((other, many));
        assert!(streams.0.lock().unwrap().is_empty());
    }
}
