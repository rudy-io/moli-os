use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{Device, DeviceId, InstanceId, Label, PointId, Sample, Value};

/// Everything that happens in the system, as broadcast on the bus and
/// streamed to the surfaces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    DeviceUpserted {
        device: Arc<Device>,
    },
    /// A retained offline inventory snapshot, never a fresh measurement.
    DeviceRestored {
        device: Arc<Device>,
        states: BTreeMap<Arc<str>, Sample>,
        label: Label,
    },
    DeviceRemoved {
        device: DeviceId,
    },
    State {
        point: PointId,
        value: Value,
        ts: u64,
        /// An occurrence (a button press): a new event even when its value
        /// repeats the last one.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pulse: bool,
    },
    /// The same value, read again: only the reading's time moved (#230). At
    /// most every five minutes per point; nothing changed, so nothing to
    /// record nor to react to. A surface updates the point's age.
    Seen {
        point: PointId,
        ts: u64,
    },
    /// An impulse that left (#430): a relay with no state of its own (a
    /// gate, a garage door) was pulsed, its driver said so. Every one is an
    /// event, as a button press is: automations wait for it (`when_state …
    /// to: "cycle"`), the history keeps it. Never for an order held, refused,
    /// late or failed. `origin`: who gave the order.
    Pulsed {
        point: PointId,
        ts: u64,
        origin: Origin,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        actor: Option<String>,
    },
    Availability {
        device: DeviceId,
        online: bool,
    },
    DriverStatus {
        instance: InstanceId,
        status: DriverStatus,
        /// Non-blocking information about this run, independent of its status.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warning: Option<String>,
    },
    /// A newly registered integration, including its classification for live UIs.
    DriverRegistered {
        instance: InstanceId,
        kind: String,
        integration: Arc<str>,
    },
    /// A configured driver was stopped and detached; its known devices remain.
    DriverUnregistered {
        instance: InstanceId,
    },
    LabelChanged {
        device: DeviceId,
        label: Label,
    },
    /// The dashboard layout changed on disk; surfaces reload `/api/home`.
    LayoutChanged {},
    Journal {
        entry: Arc<JournalEntry>,
    },
    /// An order held by the guard, waiting for a human.
    ApprovalRequested {
        request: Arc<ApprovalRequest>,
    },
    ApprovalResolved {
        id: u64,
        decision: Decision,
    },
    /// A message for the people at home (an automation's notification).
    Notice {
        notice: Notice,
    },
    /// Something changed in the pantry (« Le Cellier »): the list, a product,
    /// a price, a basket… The dashboards re-read it; who did what stays in
    /// the pantry's own rows.
    PantryChanged,
    /// Shared appearance of the assistant's mascot.
    MascotAppearance {
        #[serde(flatten)]
        appearance: MascotAppearance,
    },
    /// A live gesture on a screen. The id only identifies this event.
    MascotAction {
        id: String,
        action: MascotAction,
        ts: u64,
    },
    /// Ephemeral, quantised output-audio energy. Never persisted or replayed.
    /// `clip` is unrelated to media URLs and confers no access to a recording.
    VoiceVisual {
        device: DeviceId,
        clip: String,
        phase: VoicePhase,
        ts: u64,
        offset_ms: u32,
        step_ms: u32,
        levels: Vec<u8>,
        complete: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MascotOutfit {
    #[default]
    Classic,
    Christmas,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MascotAccent {
    #[default]
    Amber,
    Blue,
    Mint,
    Rose,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MascotAppearance {
    pub outfit: MascotOutfit,
    pub accent: MascotAccent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MascotAction {
    Flip,
    Wave,
    Dance,
}

impl MascotAction {
    pub const ALL: [Self; 3] = [Self::Flip, Self::Wave, Self::Dance];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoicePhase {
    Audio,
    Playing,
    Stopped,
}

/// A message shown in the dashboard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub message: String,
    /// Who says it (an automation's name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub ts: u64,
    /// For whoever asked only (`person:<id>`, or the caller that asked),
    /// not the whole house: the answer to one person's request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// An order an agent (or script) gave that only a human may release.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: u64,
    pub ts: u64,
    pub expires: u64,
    pub point: PointId,
    pub value: Value,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// Why the guard held it (« pièce protégée (Petite chambre) »…).
    pub reason: String,
    /// Device name and rooms *when the order was held*: what the human
    /// approves cannot be disguised by renaming the device afterwards.
    pub device_name: String,
    /// The name the source system gives it (Hue, Zigbee…), which agents
    /// cannot change: shown beside the label on approval cards.
    pub native_name: String,
    pub rooms: Vec<String>,
    /// Approving it wants the house's code typed for it, not only an open
    /// session (`[guard] code_each_time`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub code: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approved,
    Denied,
    Expired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DriverStatus {
    Starting,
    Running,
    Backoff {
        error: String,
        retry_in_ms: u64,
    },
    /// Blocked on something only a human can do (press a pairing button…).
    Waiting {
        reason: String,
    },
    Stopped,
}

/// Which surface an action came through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Ui,
    /// The household's dashboard without a code (`[guard] dashboard =
    /// "trusted"`): obeyed like a person, except where the guard wants a
    /// person's proof (a protected room, a machine at work, taking a device
    /// out of a protected room). Anyone on the home network can claim to be
    /// the dashboard; only the code proves it.
    Household,
    Api,
    Mcp,
    Cli,
    System,
    /// Moli's own assistant (the dashboard's conversation): an agent like
    /// any other, under the same guard.
    Assistant,
    /// An automation a human approved (that exact version): their intent,
    /// carried out by the house.
    Automation,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// A person's persisted integration installation; no address or credential.
    DriverAdded {
        instance: InstanceId,
        driver_kind: String,
        read_only: bool,
    },
    /// A person's persisted integration change; no address or credential.
    DriverConfigured {
        instance: InstanceId,
        driver_kind: String,
        enabled: bool,
        read_only: bool,
    },
    /// A person forgot a Matter node locally or removed one of this
    /// controller's fabrics from the device. Never stores a PIN or key.
    MatterAdmin {
        node_id: String,
        operation: MatterAdminOperation,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fabric_index: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fabric_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vendor_id: Option<u16>,
    },
    Command {
        point: PointId,
        value: Value,
    },
    Label {
        device: DeviceId,
        label: Label,
    },
    /// Visibility in Moli, without removing the device or changing its driver.
    Visibility {
        device: DeviceId,
        hidden: bool,
    },
    /// A human's decision on a held order (and, when approved, its execution).
    Approval {
        request: u64,
        point: PointId,
        value: Value,
        decision: Decision,
    },
    /// A change to an automation: who did what, to which version.
    Automation {
        id: String,
        name: String,
        change: AutomationChange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fingerprint: Option<String>,
    },
    /// A device found again at another address (the box gave it a new one):
    /// its driver talks to it there from then on.
    Address {
        instance: InstanceId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
        from: String,
        to: String,
    },
    /// A setting of the house changed by a person (`energy.price`, the price
    /// of a kWh): what it was, what it is now.
    Setting {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Value>,
        to: Value,
    },
    /// A remote connector (an assistant reaching the house from the
    /// Internet): a grant given, used the first time, removed; the remote
    /// access switched off or back on. Never a token.
    Connector {
        event: ConnectorEvent,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grant: Option<String>,
        /// The assistant, as it registered (`Claude`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client: Option<String>,
        /// `lire`, `piloter` or `configurer`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatterAdminOperation {
    ForgotLocally,
    RemovedFabric,
}

/// What happened to a remote connector's grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorEvent {
    /// A person gave it, with the house's code.
    Granted,
    /// The assistant used it for the first time.
    FirstUse,
    /// A person removed it (or all of them).
    Revoked,
    /// A refresh token came back once used: the grant is removed.
    Replayed,
    /// Its person left the house: removed with them.
    PersonGone,
    /// The remote access was switched off: every grant suspended.
    Suspended,
    /// Switched back on by a person.
    Resumed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationChange {
    Created,
    Updated,
    /// Approved by a person, and so switched on.
    Approved,
    SwitchedOff,
    /// Back to the version a person approved.
    Restored,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", content = "error", rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Err(String),
    /// Held by the guard; the text says why and which request to approve.
    Pending(String),
}

/// One auditable write: who, through what, did what, with which result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub id: u64,
    pub ts: u64,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    pub action: Action,
    pub outcome: Outcome,
    pub duration_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_read_again_is_its_own_event_for_the_surfaces() {
        // A point and a time, nothing else (#230): clients that do not know
        // it ignore it, those that read `state` never mistake it for one.
        let seen = Event::Seen {
            point: PointId::from("z2m:sonde/temperature"),
            ts: 1_800_000_000_000,
        };
        let json = serde_json::to_value(&seen).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "type": "seen", "point": "z2m:sonde/temperature", "ts": 1_800_000_000_000_u64 })
        );
        assert_eq!(serde_json::from_value::<Event>(json).unwrap(), seen);
    }
}
