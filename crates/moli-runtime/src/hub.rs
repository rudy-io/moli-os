//! The hub: single source of truth for the live model of the home.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

use moli_core::{
    Action, ApprovalRequest, Decision, Device, DeviceId, DriverStatus, Event, InstanceId,
    JournalEntry, Kind, Label, MatterAdminOperation, Origin, Outcome, PointId, PointSpec, Sample,
    Semantic, Value, ValueError, now_ms, validate,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::addresses::{self, KnownAddress};
use crate::device_cache::{self, CachedDevice};
use crate::driver::CommandRequest;
use crate::guard::{GuardPolicy, GuardStatus, Verdict};
use crate::journal_log::JournalLog;
use crate::matter_admin::RemovedFabric;
use crate::secrets::{self, MasterKey, SecretStore};
use crate::state_cache::{self, States};
use crate::{Stats, labels};

const COMMAND_QUEUE: usize = 64;
/// Secret namespace of the hub itself; reserved as a driver id.
pub const CORE_NAMESPACE: &str = "core";

#[derive(Clone, Debug)]
pub struct HubOptions {
    /// Where user labels are persisted. `None` keeps them in memory only.
    pub labels_path: Option<PathBuf>,
    /// Where last known values are cached across restarts. `None` disables it.
    pub state_path: Option<PathBuf>,
    /// Append-only journal file (JSON Lines). `None` keeps it in memory only.
    pub journal_path: Option<PathBuf>,
    /// Where drivers last reached their devices. `None` keeps it in memory only.
    pub addresses_path: Option<PathBuf>,
    /// Entries kept in memory (and reloaded at startup).
    pub journal_capacity: usize,
    /// Encrypted store for credentials drivers obtain at runtime, with its
    /// 64-hex-digit master key. `None` disables it (pairing impossible).
    pub secrets: Option<(PathBuf, MasterKey)>,
    /// Protected rooms and quiet hours (from the configuration file only).
    pub guard: GuardPolicy,
    pub event_capacity: usize,
    pub command_timeout: Duration,
    /// A mirror of a house that runs elsewhere: every order is journaled
    /// and refused ([`CommandError::Mirror`]), none reaches a driver.
    pub mirror: bool,
    /// Devices (ids) a mirror still commands, on purpose: one speaker to try
    /// announcements on while the rest of the house stays the real one's.
    pub mirror_except: Vec<String>,
    /// Where the history of configuration changes and its restore points
    /// live. `None` keeps the history in memory, without restore points.
    pub changes: Option<crate::changes::ChangesOptions>,
}

impl Default for HubOptions {
    fn default() -> Self {
        Self {
            labels_path: None,
            state_path: None,
            journal_path: None,
            addresses_path: None,
            journal_capacity: 500,
            secrets: None,
            guard: GuardPolicy::default(),
            event_capacity: 1024,
            command_timeout: Duration::from_secs(5),
            mirror: false,
            mirror_except: Vec::new(),
            changes: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CommandError {
    #[error("unknown point")]
    UnknownPoint,
    #[error("point is read-only")]
    ReadOnly,
    #[error("invalid value: {0}")]
    Invalid(#[from] ValueError),
    #[error("driver unavailable")]
    DriverUnavailable,
    #[error("driver busy")]
    Busy,
    #[error("driver did not answer in time")]
    Timeout,
    #[error("command outcome unknown; the device may have carried it out")]
    OutcomeUnknown,
    #[error("driver error: {0}")]
    Driver(String),
    #[error("driver refused the command: {0}")]
    DriverRefused(String),
    /// Held by the guard: a human must approve request `id`.
    #[error("awaiting human approval #{id}: {reason}")]
    NeedsApproval { id: u64, reason: String },
    /// A mirror house sends no order: the house it mirrors acts.
    #[error("mirror house: the order was not sent (the real house acts)")]
    Mirror,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ApprovalError {
    #[error("only a human, from the dashboard, can decide")]
    HumanOnly,
    #[error("unknown or already decided request")]
    Unknown,
    #[error("request expired")]
    Expired,
    #[error("this request is about another point than the one shown")]
    Mismatch,
    /// Approving it wants the code typed now (`[guard] code_each_time`).
    #[error("the house's code is needed for this order, each time")]
    CodeNeeded,
    /// An admin agent may not open the way into the house (a lock, a
    /// garage door, a gate) unless the house allows it (`[mcp.admin]
    /// openings`): a person approves.
    #[error("opening a lock, a garage door or a gate: a person approves it")]
    OpeningNeedsPerson,
    #[error("approved, but the order failed: {0}")]
    Command(CommandError),
}

/// The point that connects a cloud account (Alexa, Engie…): the address of
/// the provider's last sign-in page.
const SIGN_IN: &str = "sign_in";

/// How long a held order waits for a human.
const APPROVAL_TTL_MS: u64 = 10 * 60 * 1000;
/// A value read again unchanged is told (`Event::Seen`) at most this often
/// per point (#230): enough for an age shown to the minute.
pub const SEEN_EVERY_MS: u64 = 5 * 60 * 1000;

/// What a reading tells the surfaces.
#[derive(Debug, PartialEq, Eq)]
enum Tell {
    /// A new value (or a press, a copy, a first sample): `Event::State`.
    Change,
    /// The same value, read again, and nothing told about this point for
    /// `SEEN_EVERY_MS`: `Event::Seen`.
    Seen,
    Nothing,
}

/// `changed`: the value is new (as `record_state` decides); `before`: the
/// time of the reading it replaces; `ts`: its own; `told`: when this point
/// was last told (a change or a `Seen`), else `before`.
fn tell(changed: bool, before: Option<u64>, ts: u64, told: Option<u64>) -> Tell {
    if changed {
        return Tell::Change;
    }
    match before {
        Some(before)
            if ts > before && ts.saturating_sub(told.unwrap_or(before)) >= SEEN_EVERY_MS =>
        {
            Tell::Seen
        }
        _ => Tell::Nothing,
    }
}
/// Orders waiting for a human, at most: a flood of requests must not bury
/// the dashboard. Past it, whoever holds the most, the new request counted,
/// gives way (their oldest): a flood never pushes out the request of someone
/// holding fewer.
pub const MAX_PENDING: usize = 50;
/// Orders one known caller leaves waiting, at most (a look for 32 lights
/// fits): past it, the caller's own oldest gives way.
pub const MAX_PENDING_PER_CALLER: usize = 32;
/// A point id is `<instance>:<native id>/<key>`: anything longer is noise.
const MAX_POINT: usize = 256;
/// Who acts, as declared by an agent: a name, not a message.
const MAX_ACTOR: usize = 64;
/// How long a switch has to say it obeyed before the order goes again: a
/// bridge that restarts (Zigbee2MQTT when its coordinator drops) swallows
/// what it was sent, and the driver had answered « sent » all the same.
pub const CONFIRM_WINDOW: Duration = Duration::from_secs(30);
/// How often a followed order looks at the switch's state.
const CONFIRM_POLL: Duration = Duration::from_millis(500);
/// Sends of one order to a switch, at most, the first one counted.
pub const MAX_SENDS: u32 = 5;

/// An agent's declared name, as journaled: bounded, no control characters.
fn clean_actor(actor: Option<String>) -> Option<String> {
    actor
        .map(|a| {
            a.chars()
                .filter(|c| !c.is_control())
                .take(MAX_ACTOR)
                .collect::<String>()
        })
        .filter(|a| !a.trim().is_empty())
}

/// An order to a switch being followed, and what the house heard since it left.
struct Watch {
    point: PointId,
    wanted: Value,
    order: u64,
    /// When the order left: a value restored from the cache is older.
    since: u64,
    events: broadcast::Receiver<Event>,
}

impl Watch {
    /// Whether a report heard since the order left says it was obeyed.
    fn heard(&mut self) -> bool {
        loop {
            match self.events.try_recv() {
                Ok(Event::State {
                    point, value, ts, ..
                }) if point == self.point && ts >= self.since && switched(&value, &self.wanted) => {
                    return true;
                }
                Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                Err(_) => return false,
            }
        }
    }
}

/// A failure that may not happen again: the order is worth sending later.
fn transient(e: &CommandError) -> bool {
    matches!(
        e,
        CommandError::DriverUnavailable
            | CommandError::Busy
            | CommandError::Driver(_)
            | CommandError::Timeout
    )
}

/// Whether a switch's state is the one ordered (`ON` is true).
fn switched(current: &Value, wanted: &Value) -> bool {
    let truth = |v: &Value| match v {
        Value::Bool(b) => Some(*b),
        Value::Text(t) if t.eq_ignore_ascii_case("on") => Some(true),
        Value::Text(t) if t.eq_ignore_ascii_case("off") => Some(false),
        _ => None,
    };
    truth(current).is_some_and(|c| truth(wanted) == Some(c))
}

/// An order resolved and validated, ready for its driver.
struct Prepared {
    point: PointId,
    device: Arc<Device>,
    key: Arc<str>,
    value: Value,
    commands: mpsc::Sender<CommandRequest>,
    /// Its driver changes nothing outside Moli: a mirror lets it through.
    inside: bool,
    /// An on/off switch that reports its state: its order is followed until
    /// the state says it was obeyed (see [`CONFIRM_WINDOW`]). Sending it again
    /// changes nothing when it was; a momentary point (a gate's pulse) is
    /// never resent.
    confirm: bool,
    /// An image the order carries to its driver (a camera's, for a
    /// message): beside the value, never in it, so never journaled.
    attachment: Option<Arc<crate::media::Image>>,
}

/// An order held for a human, and who asked for it.
#[derive(Debug)]
struct Held {
    request: Arc<ApprovalRequest>,
    /// Who asked, as the house established it ([`Hub::command_from`]): kept
    /// beside the request, never in it (every screen receives the request).
    caller: Option<String>,
}

#[derive(Debug, Default)]
struct Approvals {
    next_id: u64,
    /// Oldest first: ids grow with time.
    pending: BTreeMap<u64, Held>,
}

impl Approvals {
    fn take(&mut self, id: u64) -> Option<Arc<ApprovalRequest>> {
        self.pending.remove(&id).map(|held| held.request)
    }

    /// Makes room for a request of `caller` on `point` from `origin`: what
    /// it replaces (that caller's own older request for the same point and
    /// origin: the card shown is always the latest, and never in place of
    /// someone else's), then what gives way to the limits. Requests whose
    /// caller is unknown count as one caller, with no limit of their own.
    fn make_room(
        &mut self,
        point: &PointId,
        origin: Origin,
        caller: Option<&str>,
    ) -> (Vec<Arc<ApprovalRequest>>, Vec<Arc<ApprovalRequest>>) {
        let mine = |held: &Held| held.caller.as_deref() == caller;
        let older: Vec<u64> = self
            .pending
            .values()
            .filter(|h| mine(h) && &h.request.point == point && h.request.origin == origin)
            .map(|h| h.request.id)
            .collect();
        let replaced = older.into_iter().filter_map(|id| self.take(id)).collect();
        let mut gave_way = Vec::new();
        if caller.is_some() {
            let own: Vec<u64> = self
                .pending
                .values()
                .filter(|h| mine(h))
                .map(|h| h.request.id)
                .collect();
            let over = (own.len() + 1).saturating_sub(MAX_PENDING_PER_CALLER);
            gave_way.extend(own.into_iter().take(over).filter_map(|id| self.take(id)));
        }
        while self.pending.len() >= MAX_PENDING {
            let Some(oldest) = self.oldest_of_the_biggest_holder(caller) else {
                break;
            };
            gave_way.extend(self.take(oldest));
        }
        (replaced, gave_way)
    }

    /// The oldest request of the caller holding the most, counting the
    /// request `caller` is adding; on a tie, of the one waiting the longest.
    fn oldest_of_the_biggest_holder(&self, caller: Option<&str>) -> Option<u64> {
        let mut holders: HashMap<Option<&str>, (usize, u64)> = HashMap::new();
        for held in self.pending.values() {
            holders
                .entry(held.caller.as_deref())
                .or_insert((0, held.request.id))
                .0 += 1;
        }
        // A caller holding nothing yet ties at best, and has nothing to give.
        if let Some(mine) = holders.get_mut(&caller) {
            mine.0 += 1;
        }
        holders
            .into_values()
            .max_by_key(|&(count, oldest)| (count, std::cmp::Reverse(oldest)))
            .map(|(_, oldest)| oldest)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LabelError {
    #[error("unknown device")]
    UnknownDevice,
    #[error("unknown point")]
    UnknownPoint,
    #[error("could not persist labels: {0}")]
    Persist(#[from] std::io::Error),
    #[error("{0}")]
    Guarded(String),
}

/// A partial label update: `None` keeps a field, `Some("")` clears it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct LabelPatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub room: Option<String>,
}

/// Longest name or room a label may hold: a label is read by people, by
/// agents and by Moli's prompts (never a place to hide instructions).
pub const MAX_LABEL: usize = 60;

/// A label as stored: no control characters, single spaces, bounded.
fn clean_label(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_LABEL)
        .collect()
}

impl LabelPatch {
    fn apply(self, current: Label) -> Label {
        let merge = |patch: Option<String>, current: Option<String>| match patch {
            None => current,
            Some(s) => Some(clean_label(&s)).filter(|s| !s.is_empty()),
        };
        Label {
            name: merge(self.name, current.name),
            room: merge(self.room, current.room),
            points: current.points,
        }
    }
}

/// Everything known about one device, as served to the surfaces.
// One flag per capability a surface asks about (images, printing, live, past).
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Serialize)]
pub struct DeviceView {
    #[serde(flatten)]
    pub device: Arc<Device>,
    pub label: Label,
    pub online: Option<bool>,
    pub state: BTreeMap<Arc<str>, Sample>,
    /// Images on demand (`/api/devices/{id}/snapshot`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub camera: bool,
    /// Prints documents (`/api/devices/{id}/print`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub printer: bool,
    /// Live video the browser plays (`/api/devices/{id}/live`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live: bool,
    /// A past to review (`/api/devices/{id}/review/…`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub review: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct DriverView {
    pub instance: InstanceId,
    pub kind: &'static str,
    /// The catalogue package it runs (see [`crate::Driver::integration`]).
    pub integration: Arc<str>,
    pub status: DriverStatus,
    /// A non-blocking warning for the current driver run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub devices: Vec<DeviceView>,
    pub drivers: Vec<DriverView>,
    pub approvals: Vec<Arc<ApprovalRequest>>,
    pub guard: GuardStatus,
}

/// Cheap, clonable handle to the hub.
#[derive(Clone, Debug)]
pub struct Hub(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    model: RwLock<Model>,
    journal: Mutex<Journal>,
    approvals: Mutex<Approvals>,
    events: broadcast::Sender<Event>,
    /// Serializes label writes so the file always matches the model.
    label_write: tokio::sync::Mutex<()>,
    /// Where each instance last reached its device.
    addresses: Mutex<addresses::Book>,
    /// Serializes address writes so the file always matches the book.
    address_write: tokio::sync::Mutex<()>,
    journal_log: Option<JournalLog>,
    secrets: Option<Arc<SecretStore>>,
    /// Why there is no secret store, in words a human can act on.
    secrets_problem: Option<String>,
    /// Values changed since the state cache was last written.
    state_dirty: AtomicBool,
    /// Definitions changed independently of their frequently updated samples.
    definitions_dirty: AtomicBool,
    /// Serializes cache replacements and retains the committed inventory generation.
    state_write: Arc<tokio::sync::Mutex<device_cache::Generation>>,
    /// The last image of each camera, shared by every viewer for a second.
    images: Mutex<HashMap<DeviceId, LastImage>>,
    /// Short-lived media a device fetches back (an announcement's sound).
    published: Mutex<HashMap<String, (Instant, crate::media::Image)>>,
    /// The assistant voice satellites talk to (set after the drivers start).
    voice: std::sync::OnceLock<Arc<dyn crate::voice::VoiceBrain>>,
    /// The latest order sent to each point, numbered: a followed order gives
    /// way to a newer one on the same point (see [`CONFIRM_WINDOW`]).
    orders: Mutex<HashMap<PointId, u64>>,
    /// The history of configuration changes (labels, automations).
    changes: crate::changes::Changes,
    opts: HubOptions,
    started: Instant,
}

/// A failed or panicking writer must not consume the only retry signal.
struct CacheWriteRetry {
    hub: Hub,
    definitions_changed: bool,
    completed: bool,
}

impl Drop for CacheWriteRetry {
    fn drop(&mut self) {
        if !self.completed {
            self.hub.0.state_dirty.store(true, Ordering::Release);
            if self.definitions_changed {
                self.hub.0.definitions_dirty.store(true, Ordering::Release);
            }
        }
    }
}

/// Two screens showing the same camera live cost one fetch, not two.
const IMAGE_FRESH: Duration = Duration::from_secs(1);

/// How long a published media stays reachable, and how many at most.
const PUBLISHED_TTL: Duration = Duration::from_secs(5 * 60);
/// (A spoken announcement weighs ~2 MB, 8 MiB at most: 32 MiB at worst.)
const MAX_PUBLISHED: usize = 4;

/// A camera's last image and when it was taken; its viewers wait on this lock.
type LastImage = Arc<tokio::sync::Mutex<Option<(Instant, crate::media::Image)>>>;

#[derive(Debug, Default)]
struct Model {
    devices: BTreeMap<DeviceId, Arc<Device>>,
    states: States,
    /// Cached values not yet claimed by a device (its driver has not
    /// published it yet in this run).
    restored: States,
    /// Original definitions and coherent samples, including dormant instances.
    cached_devices: device_cache::Devices,
    /// Restored/retired definitions cannot be revived by availability alone.
    /// The bool records an explicit offline report since restoration.
    unconfirmed: HashMap<DeviceId, bool>,
    /// Retained values are displayable, but not usable as current observations
    /// until each point receives its first sample from this driver run.
    awaiting_samples: HashMap<DeviceId, BTreeSet<Arc<str>>>,
    /// Per point, when its reading was last told (a change or a `Seen`):
    /// a value read again unchanged is told again after `SEEN_EVERY_MS`.
    told: HashMap<DeviceId, HashMap<Arc<str>, u64>>,
    availability: HashMap<DeviceId, bool>,
    /// Devices taken offline because their driver failed, with what they
    /// were before: given back when the driver runs again, unless it said
    /// something itself in between (a group that nothing ever re-announces
    /// must not stay offline forever).
    held_offline: HashMap<DeviceId, Option<bool>>,
    drivers: BTreeMap<InstanceId, DriverSlot>,
    labels: BTreeMap<DeviceId, Label>,
    snapshots: HashMap<DeviceId, Arc<dyn crate::media::SnapshotSource>>,
    printers: HashMap<DeviceId, Arc<dyn crate::media::PrintSink>>,
    lives: HashMap<DeviceId, Arc<dyn crate::media::LiveSource>>,
    reviews: HashMap<DeviceId, Arc<dyn crate::media::ReviewSource>>,
    /// Drivers that pair new devices on request, held weakly: a stopped
    /// driver drops its own and disappears from here.
    pairings: Vec<(InstanceId, std::sync::Weak<dyn crate::pairing::Pairing>)>,
    /// Drivers that administer their devices on request, held weakly like
    /// [`Self::pairings`].
    matter_admins: Vec<(
        InstanceId,
        std::sync::Weak<dyn crate::matter_admin::MatterAdmin>,
    )>,
}

#[derive(Debug)]
struct DriverSlot {
    kind: &'static str,
    integration: Arc<str>,
    status: DriverStatus,
    warning: Option<String>,
    commands: mpsc::Sender<CommandRequest>,
    /// Its orders change nothing outside Moli ([`Driver::stays_inside`]).
    inside: bool,
}

#[derive(Debug)]
struct Journal {
    entries: VecDeque<Arc<JournalEntry>>,
    next_id: u64,
}

/// What the journal keeps of an order's value. A sign-in (`sign_in`: the
/// address a login page ends on, with its one-time code and the account's
/// identity) is never written down: the order itself is.
fn journaled(point: &PointId, value: Value) -> Value {
    match point.split() {
        Some((_, SIGN_IN)) => Value::Null,
        _ => value,
    }
}

impl Hub {
    /// Creates a hub, loading persisted labels and cached values if configured.
    /// A corrupt state cache is discarded (it is only a cache); corrupt
    /// labels are an error (they are user data).
    pub fn new(opts: HubOptions) -> std::io::Result<Self> {
        if opts.mirror {
            tracing::warn!("mirror house: devices are read, no order is sent");
        }
        let labels = match &opts.labels_path {
            Some(path) => labels::load(path)?,
            None => BTreeMap::new(),
        };
        let mut restored = match &opts.state_path {
            Some(path) => state_cache::load(path).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "state cache unreadable, starting empty");
                States::new()
            }),
            None => States::new(),
        };
        let inventory = opts.state_path.as_deref().map(device_cache::load)
            .transpose().unwrap_or_else(|error| {
                tracing::warn!(%error, "device inventory cache unreadable; waiting for fresh definitions");
                None
            }).flatten();
        let generation = inventory.as_ref().map_or([0; 16], |cache| cache.generation);
        let migrate_inventory = inventory.is_some() && generation == [0; 16];
        // A sidecar definition and its samples are one generation. Never pair
        // it with state.json from an interrupted older/newer replacement.
        let cached_devices = inventory.map_or_else(device_cache::Devices::new, |inventory| {
            restored = inventory.unclaimed;
            inventory.devices
        });
        let (journal_log, past) = match &opts.journal_path {
            Some(path) => {
                let (log, past) = JournalLog::open(path, opts.journal_capacity)?;
                (Some(log), past)
            }
            None => (None, Vec::new()),
        };
        let next_id = past.last().map_or(1, |e| e.id + 1);
        let book = opts
            .addresses_path
            .as_deref()
            .map(addresses::load)
            .unwrap_or_default();
        // An unreadable store (wrong or rotated master key, corrupt file)
        // must not take the whole home down: only drivers needing secrets
        // wait, and they say why.
        let (secrets, secrets_problem) = match &opts.secrets {
            Some((path, master)) => match secrets::master_key_bytes(master)
                .and_then(|key| SecretStore::open(path.clone(), &key))
            {
                Ok(store) => (Some(Arc::new(store)), None),
                Err(e) => {
                    tracing::error!(error = %e, "secret store unavailable");
                    (
                        None,
                        Some(moli_i18n::tr!("serveur.coffre.illisible", error = e)),
                    )
                }
            },
            None => (None, Some(moli_i18n::tr!("serveur.coffre.cle_absente"))),
        };
        let (events, _) = broadcast::channel(opts.event_capacity.max(16));
        Ok(Self(Arc::new(Inner {
            model: RwLock::new(Model {
                restored,
                cached_devices,
                labels,
                ..Model::default()
            }),
            journal: Mutex::new(Journal {
                entries: past.into(),
                next_id,
            }),
            approvals: Mutex::new(Approvals::default()),
            journal_log,
            secrets,
            secrets_problem,
            events,
            label_write: tokio::sync::Mutex::new(()),
            addresses: Mutex::new(book),
            address_write: tokio::sync::Mutex::new(()),
            state_dirty: AtomicBool::new(false),
            definitions_dirty: AtomicBool::new(migrate_inventory),
            state_write: Arc::new(tokio::sync::Mutex::new(generation)),
            images: Mutex::new(HashMap::new()),
            published: Mutex::new(HashMap::new()),
            voice: std::sync::OnceLock::new(),
            orders: Mutex::new(HashMap::new()),
            changes: crate::changes::Changes::open(opts.changes.clone()),
            opts,
            started: Instant::now(),
        })))
    }

    /// The assistant voice satellites talk to, once it exists (set once).
    pub fn set_voice_brain(&self, brain: Arc<dyn crate::voice::VoiceBrain>) {
        if self.0.voice.set(brain).is_err() {
            tracing::warn!("a voice brain was already set");
        }
    }

    /// The assistant, if the binary has handed it over yet.
    #[must_use]
    pub fn voice_brain(&self) -> Option<Arc<dyn crate::voice::VoiceBrain>> {
        self.0.voice.get().cloned()
    }

    // ---- reading -----------------------------------------------------------

    /// Subscribe to every subsequent event. Subscribe *before* taking a
    /// snapshot so nothing falls between the two.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.events.subscribe()
    }

    /// An output clip's transient visual signal; no state, journal or history row.
    pub fn voice_visual(&self, device: DeviceId) -> Option<crate::voice_visual::VoiceVisual> {
        crate::voice_visual::VoiceVisual::new(self.0.events.clone(), device)
    }

    pub fn mascot_appearance_changed(&self, appearance: moli_core::MascotAppearance) {
        self.emit(Event::MascotAppearance { appearance });
    }

    pub fn mascot_action(&self, id: String, action: moli_core::MascotAction) {
        self.emit(Event::MascotAction {
            id,
            action,
            ts: moli_core::now_ms(),
        });
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        // Both take the model lock: never while holding it (a waiting
        // writer would deadlock a nested read).
        let guard = self.guard_status();
        let approvals = self.approvals();
        let model = self.read();
        Snapshot {
            devices: model.devices.values().map(|d| model.view(d)).collect(),
            drivers: model
                .drivers
                .iter()
                .map(|(instance, slot)| DriverView {
                    instance: instance.clone(),
                    kind: slot.kind,
                    integration: slot.integration.clone(),
                    status: slot.status.clone(),
                    warning: slot.warning.clone(),
                })
                .collect(),
            approvals,
            guard,
        }
    }

    #[must_use]
    pub fn device(&self, id: &DeviceId) -> Option<DeviceView> {
        let model = self.read();
        model.devices.get(id).map(|d| model.view(d))
    }

    /// Every device as its driver last described it (kept across restarts,
    /// so known before the drivers start again), with its label. Dormant
    /// instances included: the caller keeps the ones it runs.
    #[must_use]
    pub fn known_devices(&self) -> Vec<(Arc<Device>, Label)> {
        let model = self.read();
        model
            .cached_devices
            .values()
            .map(|cached| {
                let id = &cached.device.id;
                (
                    Arc::clone(&cached.device),
                    model.labels.get(id).cloned().unwrap_or_default(),
                )
            })
            .collect()
    }

    /// A device's description and label, without copying its state: for
    /// callers after names and points only (the automation checker reads
    /// hundreds at each listing).
    #[must_use]
    pub fn describe(&self, id: &DeviceId) -> Option<(Arc<Device>, Label)> {
        let model = self.read();
        let device = model.devices.get(id)?;
        Some((
            Arc::clone(device),
            model.labels.get(id).cloned().unwrap_or_default(),
        ))
    }

    /// Whether a point is there to be read: its device is in the house,
    /// has this point, and is not known to be offline.
    #[must_use]
    pub fn answers(&self, point: &PointId) -> bool {
        let Some((device, key)) = point.split() else {
            return false;
        };
        let model = self.read();
        model
            .devices
            .get(&device)
            .is_some_and(|d| d.points.iter().any(|p| &*p.key == key))
            && model.availability.get(&device) != Some(&false)
    }

    #[must_use]
    pub fn state(&self, point: &PointId) -> Option<Sample> {
        let (device, key) = point.split()?;
        self.read().states.get(&device)?.get(key).cloned()
    }

    /// A usable current observation, for consumers that may act on it.
    #[must_use]
    pub fn current_state(&self, point: &PointId) -> Option<Sample> {
        let (device, key) = point.split()?;
        let model = self.read();
        if model.availability.get(&device) == Some(&false)
            || model.unconfirmed.contains_key(&device)
            || model
                .awaiting_samples
                .get(&device)
                .is_some_and(|keys| keys.contains(key))
        {
            return None;
        }
        model.states.get(&device)?.get(key).cloned()
    }

    /// Whether one of `device`'s points still awaits its first sample of this
    /// run: restored values are not usable until the owning driver confirms
    /// one (a live reading, or a value read from the gateway's snapshot).
    #[must_use]
    pub(crate) fn is_awaiting(&self, device: &DeviceId, key: &str) -> bool {
        let model = self.read();
        model
            .awaiting_samples
            .get(device)
            .is_some_and(|keys| keys.contains(key))
    }

    /// Most recent journal entries first.
    #[must_use]
    pub fn journal(&self, limit: usize) -> Vec<Arc<JournalEntry>> {
        let journal = self
            .0
            .journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        journal.entries.iter().rev().take(limit).cloned().collect()
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        let model = self.read();
        Stats {
            uptime_ms: u64::try_from(self.0.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            devices: model.devices.len(),
            points: model.devices.values().map(|d| d.points.len()).sum(),
            drivers: model.drivers.len(),
            drivers_running: model
                .drivers
                .values()
                .filter(|s| s.status == DriverStatus::Running)
                .count(),
            rss_bytes: crate::stats::rss_bytes(),
        }
    }

    // ---- writing (surfaces) --------------------------------------------------

    /// Validates a write, routes it to the owning driver, waits for its answer
    /// and journals the attempt — successful or not. Who asks is unknown
    /// here: [`Hub::command_from`] when the house knows.
    pub async fn command(
        &self,
        point: &PointId,
        value: Value,
        origin: Origin,
        actor: Option<String>,
    ) -> Result<(), CommandError> {
        self.command_from(point, value, origin, actor, None).await
    }

    /// [`Hub::command`], for a caller the house knows: `caller` is who asks,
    /// as the house established it (a person, an address), never what a
    /// client declares (`actor`). An order held for a human is then replaced
    /// by that caller's newer one only, and the caller keeps
    /// [`MAX_PENDING_PER_CALLER`] waiting at most.
    pub async fn command_from(
        &self,
        point: &PointId,
        value: Value,
        origin: Origin,
        actor: Option<String>,
        caller: Option<&str>,
    ) -> Result<(), CommandError> {
        self.command_judged(point, value, origin, actor, caller, false, None)
            .await
    }

    /// [`Hub::command`] with an image beside the value, for the driver that
    /// sends it on (a message with a camera's image). The order is judged,
    /// journaled and followed as any other; the image is never journaled,
    /// and an order held for a human does not keep it (it leaves without,
    /// once approved). A driver that takes no image ignores it.
    pub async fn command_with_image(
        &self,
        point: &PointId,
        value: Value,
        origin: Origin,
        actor: Option<String>,
        image: Arc<crate::media::Image>,
    ) -> Result<(), CommandError> {
        self.command_judged(point, value, origin, actor, None, false, Some(image))
            .await
    }

    /// [`Hub::command_from`] for an order heard by a physical voice
    /// satellite (the assistant knows it from the turn's server-side origin,
    /// never from what a client declares). With `[guard] voice_lights`, a
    /// light switched on or off is judged as the household's at its
    /// dashboard (see [`Hub::voice_light`]); any other order, or without the
    /// setting, is the assistant's as usual. Journaled as the assistant's.
    pub async fn voice_command(
        &self,
        point: &PointId,
        value: Value,
        actor: Option<String>,
        caller: Option<&str>,
    ) -> Result<(), CommandError> {
        self.command_judged(point, value, Origin::Assistant, actor, caller, true, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn command_judged(
        &self,
        point: &PointId,
        value: Value,
        origin: Origin,
        actor: Option<String>,
        caller: Option<&str>,
        voice: bool,
        attachment: Option<Arc<crate::media::Image>>,
    ) -> Result<(), CommandError> {
        let started = Instant::now();
        // Absurd inputs are refused before anything, and journaled without
        // their bulk (the journal is not a place to store what an agent sent).
        let oversized = point.as_str().len() > MAX_POINT
            || matches!(&value, Value::Text(t) if t.chars().count() > moli_core::MAX_TEXT);
        if oversized {
            let short: String = point.as_str().chars().take(MAX_POINT).collect();
            let error = CommandError::Invalid(ValueError::TooLong);
            self.record(
                origin,
                actor,
                Action::Command {
                    point: PointId::from(short),
                    value: Value::Null,
                },
                Outcome::Err(error.to_string()),
                started,
            );
            return Err(error);
        }
        // The guard judges the value as the device will take it (validated:
        // `0` and `0.0` are one number), not as it was spelt.
        let result = match self.prepare(point, &value) {
            Err(e) => Err(e),
            Ok(mut prepared) => match self.verdict_for(
                point,
                &prepared.value,
                if voice && self.voice_light(point, &prepared.value) {
                    Origin::Household
                } else {
                    origin
                },
            ) {
                Verdict::Allow => {
                    prepared.attachment = attachment;
                    self.send_followed(prepared, origin, actor.as_ref()).await
                }
                Verdict::Approval(reason) => {
                    let id = self.hold(
                        point,
                        &prepared.value,
                        origin,
                        actor.clone(),
                        caller,
                        &reason,
                    );
                    Err(CommandError::NeedsApproval { id, reason })
                }
            },
        };
        let outcome =
            match &result {
                Ok(()) => Outcome::Ok,
                Err(CommandError::NeedsApproval { id, reason }) => Outcome::Pending(
                    moli_i18n::tr!("serveur.garde.en_attente", id = id, reason = reason),
                ),
                Err(e) => Outcome::Err(e.to_string()),
            };
        self.record(
            origin,
            actor,
            Action::Command {
                point: point.clone(),
                value: journaled(point, value),
            },
            outcome,
            started,
        );
        result
    }

    /// [`Hub::command`] for credentials a person hands over once (an OAuth
    /// sign-in code). The value reaches the driver but is journaled as
    /// `Value::Null`: it must never appear in the journal, `get_journal`, or
    /// the approvals list. The calling surface verified the caller (owner,
    /// fresh PIN), so the guard and the approval queue do not see this order.
    pub async fn command_redacted(
        &self,
        point: &PointId,
        value: Value,
        origin: Origin,
        actor: Option<String>,
    ) -> Result<(), CommandError> {
        let started = Instant::now();
        let oversized = point.as_str().len() > MAX_POINT
            || matches!(&value, Value::Text(t) if t.chars().count() > moli_core::MAX_TEXT);
        if oversized {
            let short: String = point.as_str().chars().take(MAX_POINT).collect();
            let error = CommandError::Invalid(ValueError::TooLong);
            self.record(
                origin,
                actor,
                Action::Command {
                    point: PointId::from(short),
                    value: Value::Null,
                },
                Outcome::Err(error.to_string()),
                started,
            );
            return Err(error);
        }
        let prepared = match self.prepare_redacted(point, &value) {
            Ok(prepared) => prepared,
            Err(e) => {
                self.record(
                    origin,
                    actor,
                    Action::Command {
                        point: point.clone(),
                        value: Value::Null,
                    },
                    Outcome::Err(e.to_string()),
                    started,
                );
                return Err(e);
            }
        };
        let result = self.send(prepared, origin).await;
        let outcome = match &result {
            Ok(()) => Outcome::Ok,
            Err(e) => Outcome::Err(e.to_string()),
        };
        self.record(
            origin,
            actor,
            Action::Command {
                point: point.clone(),
                value: Value::Null,
            },
            outcome,
            started,
        );
        result
    }

    /// [`prepare`] without the read-only refusal (the surface verified the
    /// caller) and never followed: a one-shot credential must not be resent.
    /// Redacted commands only target internal credential points — text kind,
    /// config semantic, and neither readable nor writable through the normal
    /// surfaces. Anything else is refused, so a redacted order can never
    /// write a live point of a driver the caller is not talking to.
    fn prepare_redacted(&self, point: &PointId, value: &Value) -> Result<Prepared, CommandError> {
        let (device_id, key) = point.split().ok_or(CommandError::UnknownPoint)?;
        let (device, key, kind, commands, inside) = {
            let model = self.read();
            let device = model
                .devices
                .get(&device_id)
                .ok_or(CommandError::UnknownPoint)?;
            let spec = device.point(key).ok_or(CommandError::UnknownPoint)?;
            if !matches!(spec.kind, Kind::Text)
                || !matches!(spec.semantic, Semantic::Config)
                || spec.access.read
                || spec.access.write
            {
                return Err(CommandError::ReadOnly);
            }
            let slot = model
                .drivers
                .get(&device.instance)
                .ok_or(CommandError::DriverUnavailable)?;
            (
                Arc::clone(device),
                spec.key.clone(),
                spec.kind.clone(),
                slot.commands.clone(),
                slot.inside,
            )
        };
        let value = validate(&kind, value)?;
        Ok(Prepared {
            point: point.clone(),
            device,
            key,
            value,
            commands,
            inside,
            confirm: false,
            attachment: None,
        })
    }

    /// What the guard would say, now, about an order on this point from this
    /// origin: the reason it would be held, or `None` if it would go
    /// through. Nothing is sent.
    #[must_use]
    pub fn would_hold(
        &self,
        point: &PointId,
        value: Option<&Value>,
        origin: Origin,
    ) -> Option<String> {
        let verdict = match value {
            Some(value) => {
                let value = self.validated(point, value);
                self.verdict_for(point, &value, origin)
            }
            // No value (a toggle): what wants the code each time, whichever
            // way it goes, is held.
            None if origin != Origin::Automation && self.code_each_time_reached(point, None) => {
                Verdict::Approval(moli_i18n::tr!("serveur.garde.code_chaque_fois"))
            }
            // No value (a toggle): what may open is held, whichever way it goes.
            None if is_agent(origin) && self.opener_of(point) != Opener::None => {
                Verdict::Approval(moli_i18n::tr!("serveur.garde.ouverture"))
            }
            None => self.verdict(point, origin),
        };
        match verdict {
            Verdict::Allow => None,
            Verdict::Approval(reason) => Some(reason),
        }
    }

    /// Whether an order on this point wants the house's code typed for it,
    /// each time (`[guard] code_each_time`): `value` as it will be sent, or
    /// `None` for a toggle (any rule on the point counts). An automation
    /// carrying such an order is approved with the code.
    #[must_use]
    pub fn wants_code(&self, point: &PointId, value: Option<&Value>) -> bool {
        match value {
            Some(value) => self.code_each_time_reached(point, Some(&self.validated(point, value))),
            None => self.code_each_time_reached(point, None),
        }
    }

    /// `value` as the point would take it, or as it is when the point does
    /// not take it (unknown, read-only, the wrong kind): the guard then
    /// judges what was asked.
    fn validated(&self, point: &PointId, value: &Value) -> Value {
        self.prepare(point, value)
            .map_or_else(|_| value.clone(), |prepared| prepared.value)
    }

    /// What the guard says about an order on this point from this origin.
    fn verdict(&self, point: &PointId, origin: Origin) -> Verdict {
        // Stopping a machine at work (a print, a computer) is a person's
        // call, whatever the room: an agent asks, and so does the dashboard
        // without a code.
        let agent = !matches!(origin, Origin::Ui | Origin::System | Origin::Automation);
        if agent && self.is_control(point) {
            return Verdict::Approval(moli_i18n::tr!("serveur.garde.machine"));
        }
        // A protected device is the same call, on every point of it: a
        // countdown cuts a plug as surely as its switch.
        if agent
            && let Some((device, _)) = point.split()
            && let Some(name) = self.protected_device(&device)
        {
            return Verdict::Approval(moli_i18n::tr!(
                "serveur.garde.appareil_protege",
                name = name
            ));
        }
        // A value the house marked as a person's only (`protected_points`):
        // the same, for the outlet behind a computer or a freezer.
        if agent && self.0.opts.guard.protects_point(point.as_str()) {
            return Verdict::Approval(moli_i18n::tr!("serveur.garde.point_protege"));
        }
        self.room_verdict(point, origin)
    }

    /// What the guard says about an order on this point from the rooms it
    /// reaches. A group with a member in no room is held as a device in no
    /// room would be (`protect_unassigned`): the rooms of its other members
    /// must not let an order reach that one.
    fn room_verdict(&self, point: &PointId, origin: Origin) -> Verdict {
        let device = point.split().map(|(device, _)| device);
        let rooms = device
            .as_ref()
            .map(|device| self.rooms_of(device))
            .unwrap_or_default();
        let rooms: Vec<&str> = rooms.iter().map(String::as_str).collect();
        let guard = &self.0.opts.guard;
        let verdict = guard.check(&rooms, origin, jiff::Timestamp::now());
        if verdict == Verdict::Allow
            && is_agent(origin)
            && guard.protect_unassigned
            && device.is_some_and(|device| self.unassigned_member(&device))
        {
            return Verdict::Approval(moli_i18n::tr!("serveur.garde.sans_piece_connue"));
        }
        verdict
    }

    /// Whether a voice order is a light switched on or off, that
    /// `[guard] voice_lights` lets through as the household's. A light is
    /// known by what it can do (a level, a colour, a white), never by its
    /// name; only its on/off point, with `true` or `false`. A group counts
    /// only if no member, however deep, is a lock or a machine at work.
    /// Protection is not decided here: the household's verdict still holds
    /// it in a protected room, on a protected device, with `pin`.
    fn voice_light(&self, point: &PointId, value: &Value) -> bool {
        if !self.0.opts.guard.voice_lights || !matches!(value, Value::Bool(_)) {
            return false;
        }
        let Some((id, key)) = point.split() else {
            return false;
        };
        let model = self.read();
        let Some(device) = model.devices.get(&id) else {
            return false;
        };
        let light = device.points.iter().any(|p| {
            matches!(
                p.semantic,
                Semantic::Brightness | Semantic::Color | Semantic::ColorTemp
            )
        });
        if !light
            || !device
                .point(key)
                .is_some_and(|p| p.semantic == Semantic::OnOff)
        {
            return false;
        }
        let mut pending = vec![&id];
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(member) = model.devices.get(id) else {
                return false;
            };
            if member
                .points
                .iter()
                .any(|p| matches!(p.semantic, Semantic::Lock | Semantic::Control))
            {
                return false;
            }
            pending.extend(&member.members);
        }
        true
    }

    /// The verdict on this very order: opening a lock, a garage door or a gate is a
    /// person's call, whatever the room (closing is not); then the point's verdict.
    fn verdict_for(&self, point: &PointId, value: &Value, origin: Origin) -> Verdict {
        // Some orders want the code each time, an open session or not
        // (disarming the alarm). Only an automation goes without: a person
        // approved it with the code (`Automations::approve_with_code`). The
        // house's own orders (a scene, a fixture, a driven load) are sent on
        // somebody's behalf, from a gesture that typed no code: held too.
        if origin != Origin::Automation && self.code_each_time_reached(point, Some(value)) {
            return Verdict::Approval(moli_i18n::tr!("serveur.garde.code_chaque_fois"));
        }
        if is_agent(origin) && self.opens(point, value) {
            return Verdict::Approval(moli_i18n::tr!("serveur.garde.ouverture"));
        }
        // A person allowed agents this very order (arming the alarm by
        // voice): no person is needed for the control or the device, but
        // protected rooms and quiet hours still hold.
        if is_agent(origin) && self.0.opts.guard.agents_may(point.as_str(), value) {
            return self.room_verdict(point, origin);
        }
        self.verdict(point, origin)
    }

    /// What the device of `point` is to the guard (see [`opener`]).
    fn opener_of(&self, point: &PointId) -> Opener {
        let Some((device, _)) = point.split() else {
            return Opener::None;
        };
        let model = self.read();
        let Some(d) = model.devices.get(&device) else {
            return Opener::None;
        };
        // The name it came with and the name it was given: a new name never hides what it is.
        let label = model.labels.get(&device).and_then(|l| l.name.clone());
        let names: Vec<&str> = std::iter::once(&*d.native_name)
            .chain(label.as_deref())
            .collect();
        opener(&names, &d.points)
    }

    /// Whether an order opens the way into the house (see [`opening`]).
    fn opens(&self, point: &PointId, value: &Value) -> bool {
        let Some((device, key)) = point.split() else {
            return false;
        };
        let semantic = self
            .read()
            .devices
            .get(&device)
            .and_then(|d| d.point(key).map(|p| p.semantic));
        opening(self.opener_of(point), semantic, value)
    }

    /// Whether the point is an order to a machine at work.
    fn is_control(&self, point: &PointId) -> bool {
        let Some((device, key)) = point.split() else {
            return false;
        };
        self.read()
            .devices
            .get(&device)
            .and_then(|d| d.point(key))
            .is_some_and(|p| p.semantic == moli_core::Semantic::Control)
    }

    /// The quiet hours (`[guard.quiet_hours]`) over this device now, as
    /// the house reads them (`22:00 → 07:00`): for a driver that keeps quiet
    /// then (an announcement), whoever asked.
    #[must_use]
    pub fn quiet_hours_now(&self, device: &DeviceId) -> Option<String> {
        let quiet = self.0.opts.guard.quiet_hours.as_ref()?;
        let rooms = self.rooms_of(device);
        let rooms: Vec<&str> = rooms.iter().map(String::as_str).collect();
        quiet.now_for(&rooms, jiff::Timestamp::now())
    }

    /// Every room an order on this device reaches: its own (user label and
    /// source system's room) and, for a group, those of each member. All
    /// count for protection.
    #[must_use]
    pub fn rooms_of(&self, device: &DeviceId) -> Vec<String> {
        let model = self.read();
        let own = |id: &DeviceId| {
            let label = model.labels.get(id).and_then(|l| l.room.clone());
            let native = model
                .devices
                .get(id)
                .and_then(|d| d.native_room.as_deref().map(str::to_owned));
            label.into_iter().chain(native)
        };
        let members = model
            .devices
            .get(device)
            .map(|d| d.members.clone())
            .unwrap_or_default();
        let mut rooms: Vec<String> = own(device).chain(members.iter().flat_map(own)).collect();
        rooms.sort();
        rooms.dedup();
        rooms
    }

    /// Whether this group has a member in no room (nor any of its own
    /// members in one): an order to the group reaches a device the house
    /// put nowhere. `false` for a device without members.
    #[must_use]
    pub fn unassigned_member(&self, device: &DeviceId) -> bool {
        let members = self
            .read()
            .devices
            .get(device)
            .map(|d| d.members.clone())
            .unwrap_or_default();
        members.iter().any(|m| self.rooms_of(m).is_empty())
    }

    /// The point and, for a group, the same key on each member (however
    /// deep): what an order on it reaches.
    fn points_reached(&self, point: &PointId) -> Vec<String> {
        let mut out = vec![point.as_str().to_owned()];
        let Some((device, key)) = point.split() else {
            return out;
        };
        let model = self.read();
        let mut pending = model
            .devices
            .get(&device)
            .map(|d| d.members.clone())
            .unwrap_or_default();
        let mut seen = std::collections::HashSet::from([device]);
        while let Some(member) = pending.pop() {
            if !seen.insert(member.clone()) {
                continue;
            }
            out.push(PointId::new(&member, key).as_str().to_owned());
            if let Some(d) = model.devices.get(&member) {
                pending.extend(d.members.iter().cloned());
            }
        }
        out
    }

    /// Whether an order on this point, or on the same point of a member it
    /// reaches (a group), wants the code each time (`[guard]
    /// code_each_time`): with `value`, that value; without, any rule.
    fn code_each_time_reached(&self, point: &PointId, value: Option<&Value>) -> bool {
        let guard = &self.0.opts.guard;
        self.points_reached(point).iter().any(|p| match value {
            Some(value) => guard.code_each_time(p, value),
            None => guard.code_each_time_on(p),
        })
    }

    /// Protected rooms that match no device's room: renamed in the source
    /// system? Then protection silently stopped applying — say so.
    #[must_use]
    pub fn unmatched_protected_rooms(&self) -> Vec<String> {
        let known: Vec<String> = {
            let model = self.read();
            model
                .labels
                .values()
                .filter_map(|l| l.room.clone())
                .chain(
                    model
                        .devices
                        .values()
                        .filter_map(|d| d.native_room.as_deref().map(str::to_owned)),
                )
                .collect()
        };
        let known: Vec<&str> = known.iter().map(String::as_str).collect();
        self.0
            .opts
            .guard
            .protected_rooms
            .iter()
            .filter(|p| !known.iter().any(|k| crate::guard::same_room(p, k)))
            .cloned()
            .collect()
    }

    /// The name of the protected device this order reaches (itself, or a
    /// member if it is a group), if any.
    #[must_use]
    pub fn protected_device(&self, device: &DeviceId) -> Option<String> {
        let protected = &self.0.opts.guard.protected_devices;
        if protected.is_empty() {
            return None;
        }
        let model = self.read();
        // Groups may nest (a group of fixtures): walk them all, once each.
        let mut seen = std::collections::HashSet::new();
        let mut todo = vec![device];
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            if protected.iter().any(|p| p == id.as_str()) {
                return Some(
                    model
                        .labels
                        .get(id)
                        .and_then(|l| l.name.clone())
                        .unwrap_or_else(|| id.as_str().to_owned()),
                );
            }
            if let Some(d) = model.devices.get(id) {
                todo.extend(&d.members);
            }
        }
        None
    }

    /// What protects this camera's images: the protected room it is in (or
    /// none, with `protect_unassigned`), or itself (`protected_devices`).
    /// They are then for a human session only.
    #[must_use]
    pub fn image_protection(&self, camera: &DeviceId) -> Option<String> {
        self.protected_room(camera)
            .or_else(|| self.protected_device(camera))
    }

    /// Why an automation may not attach this camera's image to a message:
    /// the protected room (or device) it is in, unless a person listed it in
    /// `[guard] notify_images`. Read again when the message leaves.
    #[must_use]
    pub fn notify_image_refused(&self, camera: &DeviceId) -> Option<String> {
        let protection = self.image_protection(camera)?;
        let listed = self
            .0
            .opts
            .guard
            .notify_images
            .iter()
            .any(|c| c == camera.as_str());
        (!listed).then_some(protection)
    }

    /// `[guard] notify_images` entries that are no camera the hub knows: a
    /// typo, a device gone, or something that gives no image.
    #[must_use]
    pub fn notify_images_not_cameras(&self) -> Vec<String> {
        let model = self.read();
        self.0
            .opts
            .guard
            .notify_images
            .iter()
            .filter(|c| !model.snapshots.contains_key(&DeviceId::from(c.as_str())))
            .cloned()
            .collect()
    }

    /// Protected devices the hub does not know: a typo, or a device gone.
    /// Then protection silently stopped applying — say so.
    #[must_use]
    pub fn unmatched_protected_devices(&self) -> Vec<String> {
        let model = self.read();
        self.0
            .opts
            .guard
            .protected_devices
            .iter()
            .filter(|p| !model.devices.keys().any(|id| id.as_str() == p.as_str()))
            .cloned()
            .collect()
    }

    /// Holds an order for a human; returns the request id.
    fn hold(
        &self,
        point: &PointId,
        value: &Value,
        origin: Origin,
        actor: Option<String>,
        caller: Option<&str>,
        reason: &str,
    ) -> u64 {
        // A request past its time is gone before it counts against anyone.
        self.expire_approvals();
        let now = now_ms();
        let (device_name, native_name, rooms) = point
            .split()
            .map(|(device, _)| {
                let (label, native) = {
                    let model = self.read();
                    let native = model
                        .devices
                        .get(&device)
                        .map_or_else(|| device.to_string(), |d| d.native_name.to_string());
                    let label = model.labels.get(&device).and_then(|l| l.name.clone());
                    (label, native)
                };
                (
                    label.unwrap_or_else(|| native.clone()),
                    native,
                    self.rooms_of(&device),
                )
            })
            .unwrap_or_default();
        let (request, replaced, gave_way) = {
            let mut approvals = self
                .0
                .approvals
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // Ids never repeat across restarts: a card left on a screen can
            // never approve a different, newer request.
            approvals.next_id = approvals.next_id.max(now).saturating_add(1);
            let (replaced, gave_way) = approvals.make_room(point, origin, caller);
            let request = Arc::new(ApprovalRequest {
                id: approvals.next_id,
                ts: now,
                expires: now + APPROVAL_TTL_MS,
                point: point.clone(),
                value: value.clone(),
                origin,
                actor,
                reason: reason.to_owned(),
                device_name,
                native_name,
                rooms,
                code: self.code_each_time_reached(point, Some(value)),
            });
            let held = Held {
                request: Arc::clone(&request),
                caller: caller.map(str::to_owned),
            };
            approvals.pending.insert(request.id, held);
            (request, replaced, gave_way)
        };
        let id = request.id;
        let close = |old: &ApprovalRequest, why: String| {
            let outcome = Outcome::Err(why);
            self.resolved(
                old,
                Decision::Expired,
                Origin::System,
                None,
                outcome,
                Instant::now(),
            );
        };
        for old in &replaced {
            close(old, moli_i18n::tr!("serveur.garde.remplacee"));
        }
        for old in &gave_way {
            close(old, moli_i18n::tr!("serveur.garde.cedee"));
        }
        self.emit(Event::ApprovalRequested { request });
        id
    }

    /// Orders waiting for a human, oldest first.
    #[must_use]
    pub fn approvals(&self) -> Vec<Arc<ApprovalRequest>> {
        self.0
            .approvals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending
            .values()
            .map(|held| Arc::clone(&held.request))
            .collect()
    }

    /// [`Hub::resolve_approval_with_code`], the code not typed for it.
    ///
    /// # Errors
    /// See [`ApprovalError`].
    pub async fn resolve_approval(
        &self,
        id: u64,
        expected_point: &PointId,
        approve: bool,
        origin: Origin,
        actor: Option<String>,
    ) -> Result<(), ApprovalError> {
        self.resolve_approval_with_code(id, expected_point, approve, origin, actor, false)
            .await
    }

    /// A human approves (the order runs now) or denies a held order.
    /// Only the dashboard (`Origin::Ui`) may decide, and it must name the
    /// point it saw: a decision never lands on a request it did not show.
    pub async fn resolve_approval_with_code(
        &self,
        id: u64,
        expected_point: &PointId,
        approve: bool,
        origin: Origin,
        actor: Option<String>,
        code_typed: bool,
    ) -> Result<(), ApprovalError> {
        if origin != Origin::Ui {
            return Err(ApprovalError::HumanOnly);
        }
        self.decide_held(id, Some(expected_point), approve, origin, actor, code_typed)
            .await
    }

    /// The owner's administration agent (an admin key on MCP) approves or
    /// denies a held order, by its id: journaled as `Origin::Mcp` with its
    /// name. It never typed the house's code, so an order that wants it
    /// each time (`[guard] code_each_time`) stays a person's to approve
    /// ([`ApprovalError::CodeNeeded`]); denying it is always allowed.
    ///
    /// # Errors
    /// See [`ApprovalError`].
    ///
    /// Nor, unless `openings` (`[mcp.admin] openings = true`), an order
    /// that opens the way into the house ([`ApprovalError::OpeningNeedsPerson`]).
    pub async fn resolve_approval_as_admin(
        &self,
        id: u64,
        approve: bool,
        actor: String,
        openings: bool,
    ) -> Result<(), ApprovalError> {
        if approve && !openings {
            let opens = self
                .0
                .approvals
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending
                .get(&id)
                .map(|held| Arc::clone(&held.request));
            if let Some(request) = opens
                && self.opens(&request.point, &request.value)
            {
                return Err(ApprovalError::OpeningNeedsPerson);
            }
        }
        self.decide_held(id, None, approve, Origin::Mcp, Some(actor), false)
            .await
    }

    async fn decide_held(
        &self,
        id: u64,
        expected_point: Option<&PointId>,
        approve: bool,
        origin: Origin,
        actor: Option<String>,
        code_typed: bool,
    ) -> Result<(), ApprovalError> {
        let started = Instant::now();
        let request = {
            let mut approvals = self
                .0
                .approvals
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match approvals.pending.get(&id) {
                None => return Err(ApprovalError::Unknown),
                Some(held) if expected_point.is_some_and(|p| &held.request.point != p) => {
                    return Err(ApprovalError::Mismatch);
                }
                // Left waiting: the code can still be typed.
                Some(held) if approve && held.request.code && !code_typed => {
                    return Err(ApprovalError::CodeNeeded);
                }
                Some(_) => approvals.take(id).ok_or(ApprovalError::Unknown)?,
            }
        };
        if request.expires <= now_ms() {
            self.resolved(
                &request,
                Decision::Expired,
                Origin::System,
                None,
                Outcome::Err(moli_i18n::tr!("serveur.garde.expiree")),
                started,
            );
            return Err(ApprovalError::Expired);
        }
        let (decision, outcome, result) = if approve {
            let sent = match self.prepare(&request.point, &request.value) {
                Ok(prepared) => self.send_followed(prepared, origin, actor.as_ref()).await,
                Err(e) => Err(e),
            };
            match sent {
                Ok(()) => (Decision::Approved, Outcome::Ok, Ok(())),
                Err(e) => (
                    Decision::Approved,
                    Outcome::Err(e.to_string()),
                    Err(ApprovalError::Command(e)),
                ),
            }
        } else {
            (Decision::Denied, Outcome::Ok, Ok(()))
        };
        self.resolved(&request, decision, origin, actor, outcome, started);
        result
    }

    /// Drops held orders nobody decided on in time.
    pub fn expire_approvals(&self) {
        let now = now_ms();
        let expired: Vec<_> = {
            let mut approvals = self
                .0
                .approvals
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let ids: Vec<u64> = approvals
                .pending
                .values()
                .filter(|held| held.request.expires <= now)
                .map(|held| held.request.id)
                .collect();
            ids.into_iter()
                .filter_map(|id| approvals.take(id))
                .collect()
        };
        for request in expired {
            let outcome = Outcome::Err(moli_i18n::tr!("serveur.garde.expiree_sans_decision"));
            self.resolved(
                &request,
                Decision::Expired,
                Origin::System,
                None,
                outcome,
                Instant::now(),
            );
        }
    }

    fn resolved(
        &self,
        request: &ApprovalRequest,
        decision: Decision,
        origin: Origin,
        actor: Option<String>,
        outcome: Outcome,
        started: Instant,
    ) {
        self.emit(Event::ApprovalResolved {
            id: request.id,
            decision,
        });
        let action = Action::Approval {
            request: request.id,
            point: request.point.clone(),
            value: request.value.clone(),
            decision,
        };
        self.record(origin, actor, action, outcome, started);
    }

    /// Journals a change to an automation (they live in their own crate;
    /// the audit trail is one).
    pub fn record_automation(
        &self,
        origin: Origin,
        actor: Option<String>,
        id: &str,
        name: &str,
        change: moli_core::AutomationChange,
        fingerprint: Option<String>,
    ) {
        self.record(
            origin,
            actor,
            Action::Automation {
                id: id.to_owned(),
                name: name.to_owned(),
                change,
                fingerprint,
            },
            Outcome::Ok,
            Instant::now(),
        );
    }

    /// Journals a human's persisted driver installation without its address.
    pub fn record_driver_added(
        &self,
        instance: InstanceId,
        driver_kind: &str,
        read_only: bool,
        actor: Option<String>,
        outcome: Outcome,
    ) {
        self.record(
            Origin::Ui,
            actor,
            Action::DriverAdded {
                instance,
                driver_kind: driver_kind.to_owned(),
                read_only,
            },
            outcome,
            Instant::now(),
        );
    }

    /// Journals a human's persisted driver edit without its address or secrets.
    pub fn record_driver_configured(
        &self,
        instance: InstanceId,
        driver_kind: &str,
        enabled: bool,
        read_only: bool,
        actor: Option<String>,
        outcome: Outcome,
    ) {
        self.record(
            Origin::Ui,
            actor,
            Action::DriverConfigured {
                instance,
                driver_kind: driver_kind.to_owned(),
                enabled,
                read_only,
            },
            outcome,
            Instant::now(),
        );
    }

    /// Journals a Matter administration gesture without retaining any code,
    /// pairing data, or fabric key.
    pub fn record_matter_admin(
        &self,
        node_id: u64,
        operation: MatterAdminOperation,
        fabric_index: Option<u8>,
        fabric: Option<RemovedFabric>,
        actor: Option<String>,
        outcome: Outcome,
    ) {
        self.record(
            Origin::Ui,
            actor,
            Action::MatterAdmin {
                node_id: node_id.to_string(),
                operation,
                fabric_index,
                fabric_id: fabric.map(|fabric| format!("0x{:016X}", fabric.fabric_id)),
                vendor_id: fabric.map(|fabric| fabric.vendor_id),
            },
            outcome,
            Instant::now(),
        );
    }

    /// Records a persisted visibility edit and tells dashboards to reload the
    /// layout only when it succeeded. No device capability or state changes.
    pub fn record_visibility(
        &self,
        device: DeviceId,
        hidden: bool,
        origin: Origin,
        actor: Option<String>,
        outcome: Outcome,
    ) {
        let saved = outcome == Outcome::Ok;
        self.record(
            origin,
            actor,
            Action::Visibility { device, hidden },
            outcome,
            Instant::now(),
        );
        if saved {
            self.emit(Event::LayoutChanged {});
        }
    }

    /// Tells the dashboards to read the layout again (a house-wide display
    /// choice was saved, such as a brick switched off).
    pub fn layout_changed(&self) {
        self.emit(Event::LayoutChanged {});
    }

    /// Where `instance` last reached its device.
    #[must_use]
    pub fn known_address(&self, instance: &InstanceId) -> Option<KnownAddress> {
        self.0
            .addresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(instance)
            .cloned()
    }

    /// Remembers where `instance` reached its device: written only when it
    /// changed (a driver says it at each start).
    pub async fn remember_address(
        &self,
        instance: &InstanceId,
        address: KnownAddress,
    ) -> std::io::Result<()> {
        let _write = self.0.address_write.lock().await;
        let book = {
            let mut book = self
                .0
                .addresses
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let address = address.bounded();
            if book.get(instance) == Some(&address) {
                return Ok(());
            }
            book.insert(instance.clone(), address);
            book.clone()
        };
        match &self.0.opts.addresses_path {
            Some(path) => addresses::save(path, &book).await,
            None => Ok(()),
        }
    }

    /// Journals that `instance` found its device at another address.
    pub fn record_address(
        &self,
        instance: &InstanceId,
        device: Option<DeviceId>,
        from: &str,
        to: &str,
    ) {
        self.record(
            Origin::System,
            None,
            Action::Address {
                instance: instance.clone(),
                device,
                from: from.to_owned(),
                to: to.to_owned(),
            },
            Outcome::Ok,
            Instant::now(),
        );
    }

    /// Journals a setting of the house changed by a person.
    pub fn record_setting(
        &self,
        origin: Origin,
        actor: Option<String>,
        name: &str,
        from: Option<Value>,
        to: Value,
    ) {
        self.record(
            origin,
            actor,
            Action::Setting {
                name: name.to_owned(),
                from,
                to,
            },
            Outcome::Ok,
            Instant::now(),
        );
    }

    /// Journals a remote connector's event (connector.rs): who, which grant,
    /// which assistant, never a token.
    pub fn record_connector(
        &self,
        origin: Origin,
        actor: Option<String>,
        event: moli_core::ConnectorEvent,
        grant: Option<String>,
        client: Option<String>,
        scope: Option<String>,
    ) {
        self.record(
            origin,
            actor,
            Action::Connector {
                event,
                grant,
                client,
                scope,
            },
            Outcome::Ok,
            Instant::now(),
        );
    }

    /// Every writable point with this key (`announce`…), without copying
    /// the model: cheap enough for a check run on every automation.
    #[must_use]
    pub fn writable_points(&self, key: &str) -> Vec<PointId> {
        self.read()
            .devices
            .values()
            .filter(|d| d.point(key).is_some_and(|p| p.access.write))
            .map(|d| PointId::new(&d.id, key))
            .collect()
    }

    /// Publishes a short media for a device to fetch back (Sonos plays an
    /// announcement from a URL): reachable under an unguessable name for a
    /// few minutes, then gone. Returns the name (`<128 random bits>.<ext>`).
    pub fn publish_media(&self, extension: &str, image: crate::media::Image) -> Option<String> {
        use ring::rand::SecureRandom as _;
        let mut raw = [0u8; 16];
        // The name is the only key to it: never a guessable one.
        ring::rand::SystemRandom::new().fill(&mut raw).ok()?;
        let mut name = raw.iter().fold(String::with_capacity(40), |mut name, b| {
            use std::fmt::Write as _;
            let _ = write!(name, "{b:02x}");
            name
        });
        name.push('.');
        name.push_str(extension);
        let mut published = self
            .0
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        published.retain(|_, (at, _)| at.elapsed() < PUBLISHED_TTL);
        while published.len() >= MAX_PUBLISHED {
            let Some(oldest) = published
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            published.remove(&oldest);
        }
        published.insert(name.clone(), (Instant::now(), image));
        Some(name)
    }

    /// Lets go of what is only kept for a moment: published media past their
    /// few minutes, camera images past their freshness. Without it, the last
    /// announcements and one image per camera stayed in memory for good.
    pub fn forget_stale_media(&self) {
        self.0
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, (at, _)| at.elapsed() < PUBLISHED_TTL);
        self.0
            .images
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, slot| match slot.try_lock() {
                Ok(last) => last
                    .as_ref()
                    .is_some_and(|(at, _)| at.elapsed() < IMAGE_FRESH),
                // Someone is fetching an image right now: theirs to keep.
                Err(_) => true,
            });
    }

    /// A media published a few minutes ago, by its name.
    #[must_use]
    pub fn published_media(&self, name: &str) -> Option<crate::media::Image> {
        self.0
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .filter(|(at, _)| at.elapsed() < PUBLISHED_TTL)
            .map(|(_, image)| image.clone())
    }

    /// Journal entries that could not be written to disk since the start.
    #[must_use]
    pub fn journal_failures(&self) -> u64 {
        self.0.journal_log.as_ref().map_or(0, JournalLog::failures)
    }

    /// How the dashboard is recognized as the household.
    #[must_use]
    pub fn dashboard(&self) -> crate::guard::Dashboard {
        self.0.opts.guard.dashboard
    }

    #[must_use]
    pub fn guard_status(&self) -> GuardStatus {
        let mut status = self.0.opts.guard.status(jiff::Timestamp::now());
        status.unmatched_protected_rooms = self.unmatched_protected_rooms();
        status.unmatched_protected_devices = self.unmatched_protected_devices();
        status
    }

    /// Updates the user label of a device. Each field of the patch is
    /// independent: `None` keeps the current value, an empty string clears
    /// it. Merging happens under the label lock, so concurrent patches of
    /// different fields never overwrite each other.
    pub async fn set_label(
        &self,
        device: &DeviceId,
        patch: LabelPatch,
        origin: Origin,
        actor: Option<String>,
    ) -> Result<Label, LabelError> {
        let started = Instant::now();
        let begun = self.0.changes.begin(origin, actor.as_deref()).await;
        let before = self.label_json(device);
        let result = match self.label_verdict(device, &patch, origin) {
            Some(reason) => Err(LabelError::Guarded(reason)),
            None => self.write_label(device, patch).await,
        };
        if result.is_ok() {
            let target = crate::changes::Target::Label {
                device: device.clone(),
            };
            self.0
                .changes
                .record(&begun, target, before, self.label_json(device));
        }
        let outcome = match &result {
            Ok(_) => Outcome::Ok,
            Err(e) => Outcome::Err(e.to_string()),
        };
        let label = result.as_ref().ok().cloned().unwrap_or_default();
        self.record(
            origin,
            actor,
            Action::Label {
                device: device.clone(),
                label,
            },
            outcome,
            started,
        );
        result
    }

    /// Names one point of a device (a power strip's outlet); `""` forgets
    /// the name. Like a device's name: an agent may name a point nobody
    /// named yet, never rename one. `named_elsewhere`: the family already
    /// named it outside Moli's labels (`home.json` `outlets`), which counts
    /// as a name.
    pub async fn set_point_label(
        &self,
        device: &DeviceId,
        key: &str,
        name: &str,
        named_elsewhere: bool,
        origin: Origin,
        actor: Option<String>,
    ) -> Result<Label, LabelError> {
        let started = Instant::now();
        let renames = matches!(origin, Origin::Ui | Origin::System | Origin::Household);
        let begun = self.0.changes.begin(origin, actor.as_deref()).await;
        let before = self.label_json(device);
        let result = self
            .write_point_label(device, key, name, renames || !named_elsewhere, renames)
            .await;
        if result.is_ok() {
            let target = crate::changes::Target::Label {
                device: device.clone(),
            };
            self.0
                .changes
                .record(&begun, target, before, self.label_json(device));
        }
        let outcome = match &result {
            Ok(_) => Outcome::Ok,
            Err(e) => Outcome::Err(e.to_string()),
        };
        let label = result.as_ref().ok().cloned().unwrap_or_default();
        self.record(
            origin,
            actor,
            Action::Label {
                device: device.clone(),
                label,
            },
            outcome,
            started,
        );
        result
    }

    /// The history of configuration changes and its restore points.
    #[must_use]
    pub fn changes(&self) -> &crate::changes::Changes {
        &self.0.changes
    }

    /// A device's label as the history keeps it (`null`: none).
    #[must_use]
    pub fn label_json(&self, device: &DeviceId) -> serde_json::Value {
        self.read()
            .labels
            .get(device)
            .and_then(|l| serde_json::to_value(l).ok())
            .unwrap_or(serde_json::Value::Null)
    }

    /// Puts a whole label back (« Défaire »: what the history says it was).
    /// The caller checked that nobody changed it since. Moving a device out
    /// of or into a protected room stays a person's, as for any label; the
    /// rule that an agent never renames does not hold here: the name put
    /// back is the one that was there.
    pub async fn restore_label(
        &self,
        device: &DeviceId,
        label: Label,
        origin: Origin,
        actor: Option<String>,
    ) -> Result<Label, LabelError> {
        let started = Instant::now();
        let begun = self.0.changes.begin(origin, actor.as_deref()).await;
        let before = self.label_json(device);
        let moves = self.read().labels.get(device).and_then(|l| l.room.clone()) != label.room;
        let guarded = (moves && !matches!(origin, Origin::Ui | Origin::System))
            .then(|| {
                let rooms = self.rooms_of(device);
                let rooms: Vec<&str> = rooms.iter().map(String::as_str).collect();
                self.0.opts.guard.room_change_needs_human(&rooms)
            })
            .flatten();
        let result = match guarded {
            Some(why) => Err(LabelError::Guarded(moli_i18n::tr!(
                "serveur.garde.changer_piece_humain",
                why = why
            ))),
            None => self.write_whole_label(device, label).await,
        };
        if result.is_ok() {
            let target = crate::changes::Target::Label {
                device: device.clone(),
            };
            self.0
                .changes
                .record(&begun, target, before, self.label_json(device));
        }
        let outcome = match &result {
            Ok(_) => Outcome::Ok,
            Err(e) => Outcome::Err(e.to_string()),
        };
        let written = result.as_ref().ok().cloned().unwrap_or_default();
        self.record(
            origin,
            actor,
            Action::Label {
                device: device.clone(),
                label: written,
            },
            outcome,
            started,
        );
        result
    }

    async fn write_whole_label(
        &self,
        device: &DeviceId,
        label: Label,
    ) -> Result<Label, LabelError> {
        let _guard = self.0.label_write.lock().await;
        let mut next = {
            let model = self.read();
            if !model.devices.contains_key(device) {
                return Err(LabelError::UnknownDevice);
            }
            model.labels.clone()
        };
        let label = Label {
            name: label
                .name
                .map(|n| clean_label(&n))
                .filter(|n| !n.is_empty()),
            room: label
                .room
                .map(|r| clean_label(&r))
                .filter(|r| !r.is_empty()),
            points: label
                .points
                .into_iter()
                .map(|(k, v)| (k, clean_label(&v)))
                .filter(|(_, v)| !v.is_empty())
                .collect(),
        };
        if label.is_empty() {
            next.remove(device);
        } else {
            next.insert(device.clone(), label.clone());
        }
        if let Some(path) = &self.0.opts.labels_path {
            labels::save(path, &next).await?;
        }
        self.write().labels = next;
        self.emit(Event::LabelChanged {
            device: device.clone(),
            label: label.clone(),
        });
        Ok(label)
    }

    /// `may_name`: the caller may name a point that has no name yet;
    /// `may_rename`: also one that has. Judged under the write lock, so a
    /// name a person gives at the same moment is never overwritten.
    async fn write_point_label(
        &self,
        device: &DeviceId,
        key: &str,
        name: &str,
        may_name: bool,
        may_rename: bool,
    ) -> Result<Label, LabelError> {
        let _guard = self.0.label_write.lock().await;
        let mut next = {
            let model = self.read();
            let known = model.devices.get(device).ok_or(LabelError::UnknownDevice)?;
            if known.point(key).is_none() {
                return Err(LabelError::UnknownPoint);
            }
            let named = model
                .labels
                .get(device)
                .is_some_and(|l| l.points.contains_key(key));
            if !may_name || (named && !may_rename) {
                return Err(LabelError::Guarded(moli_i18n::tr!(
                    "serveur.garde.renommer_humain"
                )));
            }
            model.labels.clone()
        };
        let mut label = next.get(device).cloned().unwrap_or_default();
        let name = clean_label(name);
        if name.is_empty() {
            label.points.remove(key);
        } else {
            label.points.insert(key.to_owned(), name);
        }
        if label.is_empty() {
            next.remove(device);
        } else {
            next.insert(device.clone(), label.clone());
        }
        if let Some(path) = &self.0.opts.labels_path {
            labels::save(path, &next).await?;
        }
        self.write().labels = next;
        self.emit(Event::LabelChanged {
            device: device.clone(),
            label: label.clone(),
        });
        Ok(label)
    }

    /// Only a human may move a device out of (or between) protected rooms:
    /// otherwise an agent could relabel a bedroom lamp, then command it. The
    /// dashboard without a code names freely, but moves like an agent.
    fn label_verdict(
        &self,
        device: &DeviceId,
        patch: &LabelPatch,
        origin: Origin,
    ) -> Option<String> {
        if matches!(origin, Origin::Ui | Origin::System) {
            return None;
        }
        // An agent may name a device nobody named yet (onboarding), never
        // rename one: the sentence a person approves speaks of that name.
        if origin != Origin::Household
            && patch.name.is_some()
            && self
                .read()
                .labels
                .get(device)
                .is_some_and(|l| l.name.is_some())
        {
            return Some(moli_i18n::tr!("serveur.garde.renommer_humain"));
        }
        patch.room.as_ref()?;
        let rooms = self.rooms_of(device);
        let rooms: Vec<&str> = rooms.iter().map(String::as_str).collect();
        self.0
            .opts
            .guard
            .room_change_needs_human(&rooms)
            .map(|why| moli_i18n::tr!("serveur.garde.changer_piece_humain", why = why))
    }

    async fn write_label(&self, device: &DeviceId, patch: LabelPatch) -> Result<Label, LabelError> {
        let _guard = self.0.label_write.lock().await;
        let mut next = {
            let model = self.read();
            if !model.devices.contains_key(device) {
                return Err(LabelError::UnknownDevice);
            }
            model.labels.clone()
        };
        let label = patch.apply(next.get(device).cloned().unwrap_or_default());
        if label.is_empty() {
            next.remove(device);
        } else {
            next.insert(device.clone(), label.clone());
        }
        if let Some(path) = &self.0.opts.labels_path {
            labels::save(path, &next).await?;
        }
        self.write().labels = next;
        self.emit(Event::LabelChanged {
            device: device.clone(),
            label: label.clone(),
        });
        Ok(label)
    }

    /// Resolves and validates an order without sending it.
    fn prepare(&self, point: &PointId, value: &Value) -> Result<Prepared, CommandError> {
        let (device_id, key) = point.split().ok_or(CommandError::UnknownPoint)?;
        let (device, key, kind, commands, inside, confirm) = {
            let model = self.read();
            let device = model
                .devices
                .get(&device_id)
                .ok_or(CommandError::UnknownPoint)?;
            let spec = device.point(key).ok_or(CommandError::UnknownPoint)?;
            if !spec.access.write {
                return Err(CommandError::ReadOnly);
            }
            let slot = model
                .drivers
                .get(&device.instance)
                .ok_or(CommandError::DriverUnavailable)?;
            let confirm =
                spec.semantic == Semantic::OnOff && spec.kind == Kind::Binary && spec.access.read;
            (
                Arc::clone(device),
                spec.key.clone(),
                spec.kind.clone(),
                slot.commands.clone(),
                slot.inside,
                confirm,
            )
        };
        let value = validate(&kind, value)?;
        // A gate, a garage door or a lock whose report was lost has still
        // moved: sent again, it would open, close and open with nobody there.
        // Its order goes once, as before.
        let confirm = confirm && matches!(self.opener_of(point), Opener::None);
        Ok(Prepared {
            point: point.clone(),
            device,
            key,
            value,
            commands,
            inside,
            confirm,
            attachment: None,
        })
    }

    /// [`Hub::send`], then, for a switch, the order is followed: sent again
    /// while its state does not say it was obeyed, [`MAX_SENDS`] times at most.
    async fn send_followed(
        &self,
        prepared: Prepared,
        origin: Origin,
        actor: Option<&String>,
    ) -> Result<(), CommandError> {
        let order = self.next_order(&prepared.point);
        // Listening starts before the order leaves: a relay that falls back
        // at once (a gate's pulse nobody declared as such) is on for less
        // than a look at its state, but its report is heard.
        let follow = prepared.confirm.then(|| Watch {
            point: prepared.point.clone(),
            wanted: prepared.value.clone(),
            order,
            since: now_ms(),
            events: self.subscribe(),
        });
        let point = prepared.point.clone();
        let sent = self.send(prepared, origin).await;
        if let Some(watch) = follow
            && sent.as_ref().err().is_none_or(transient)
        {
            self.follow(watch, origin, actor.cloned());
        }
        // An impulse its driver confirmed is an event of its own (#430):
        // never one held, refused, late or failed (those return before or
        // answer an error).
        if sent.is_ok() && self.is_impulse(&point) {
            self.emit(Event::Pulsed {
                point,
                ts: now_ms(),
                origin,
                actor: actor.cloned(),
            });
        }
        sent
    }

    /// Whether `point` is an impulse, by its spec on the server (never by
    /// the value an order carries).
    fn is_impulse(&self, point: &PointId) -> bool {
        let Some((device, key)) = point.split() else {
            return false;
        };
        self.read()
            .devices
            .get(&device)
            .and_then(|d| d.point(key))
            .is_some_and(moli_core::PointSpec::is_impulse)
    }

    /// Numbers a new order on `point`: the orders before it stop being followed.
    fn next_order(&self, point: &PointId) -> u64 {
        let mut orders = self.0.orders.lock().unwrap_or_else(PoisonError::into_inner);
        let n = orders.entry(point.clone()).or_insert(0);
        *n += 1;
        *n
    }

    fn is_latest(&self, point: &PointId, order: u64) -> bool {
        self.0
            .orders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(point)
            == Some(&order)
    }

    /// Sends `wanted` again each time [`CONFIRM_WINDOW`] passes without the
    /// switch saying it obeyed, each send journaled as such; after the last
    /// one, journals that it never did. A newer order on the point, or a
    /// guard that would now hold it, ends the follow-up.
    fn follow(&self, mut watch: Watch, origin: Origin, actor: Option<String>) {
        let hub = self.clone();
        tokio::spawn(async move {
            let (point, wanted) = (watch.point.clone(), watch.wanted.clone());
            let action = Action::Command {
                point: point.clone(),
                value: journaled(&point, wanted.clone()),
            };
            for send in 2..=MAX_SENDS {
                if hub.settled(&mut watch).await
                    || !matches!(hub.verdict_for(&point, &wanted, origin), Verdict::Allow)
                {
                    return;
                }
                let started = Instant::now();
                let sent = match hub.prepare(&point, &wanted) {
                    Ok(prepared) => hub.send(prepared, origin).await,
                    Err(e) => Err(e),
                };
                let note = moli_i18n::tr!("serveur.ordre.renvoi", envoi = send, envois = MAX_SENDS);
                let by = match &actor {
                    Some(actor) => format!("{note} · {actor}"),
                    None => note,
                };
                let outcome = match &sent {
                    Ok(()) => Outcome::Ok,
                    Err(e) => Outcome::Err(e.to_string()),
                };
                hub.record(origin, Some(by), action.clone(), outcome, started);
                if sent.as_ref().err().is_some_and(|e| !transient(e)) {
                    return;
                }
            }
            if !hub.settled(&mut watch).await {
                hub.record(
                    origin,
                    actor,
                    action,
                    Outcome::Err(moli_i18n::tr!(
                        "serveur.ordre.non_confirme",
                        envois = MAX_SENDS
                    )),
                    Instant::now(),
                );
            }
        });
    }

    /// Whether, within [`CONFIRM_WINDOW`], the switch says it obeyed (now,
    /// or in any report since the order left) or a newer order took over:
    /// either way, nothing is left to follow.
    async fn settled(&self, watch: &mut Watch) -> bool {
        let polls = CONFIRM_WINDOW.as_millis() / CONFIRM_POLL.as_millis();
        for poll in 0..=polls {
            if !self.is_latest(&watch.point, watch.order)
                || watch.heard()
                || self
                    .current_state(&watch.point)
                    .is_some_and(|s| switched(&s.value, &watch.wanted))
            {
                return true;
            }
            if poll < polls {
                tokio::time::sleep(CONFIRM_POLL).await;
            }
        }
        false
    }

    /// Hands a prepared order to its driver and waits for the answer.
    async fn send(&self, prepared: Prepared, origin: Origin) -> Result<(), CommandError> {
        // Every order ends here, approved ones too: a mirror stops them all,
        // but those that change nothing outside Moli (it runs them in the
        // shadow of the real house), and connecting an account (`sign_in`:
        // Moli signs in to a cloud, no device of the house moves).
        if self.0.opts.mirror
            && !prepared.inside
            && &*prepared.key != SIGN_IN
            && !self
                .0
                .opts
                .mirror_except
                .iter()
                .any(|d| d == prepared.device.id.as_str())
        {
            return Err(CommandError::Mirror);
        }
        let Prepared {
            point,
            device,
            key,
            value,
            commands,
            inside: _,
            confirm: _,
            attachment,
        } = prepared;
        let (reply, answer) = oneshot::channel();
        commands
            .try_send(CommandRequest {
                point,
                device,
                key,
                value,
                origin,
                attachment,
                deadline: Instant::now() + self.0.opts.command_timeout,
                reply,
            })
            .map_err(|e| match e {
                mpsc::error::TrySendError::Full(_) => CommandError::Busy,
                mpsc::error::TrySendError::Closed(_) => CommandError::DriverUnavailable,
            })?;
        match tokio::time::timeout(self.0.opts.command_timeout, answer).await {
            // The hub deadline fired: the follow-up re-sends the order later if
            // the state does not confirm it, as for every driver. Only an
            // unknown outcome stays ambiguous: a driver may report it
            // explicitly, or its reply channel closed after queueing, in which
            // case whether the device acted cannot be established.
            Err(_) => Err(CommandError::Timeout),
            Ok(Err(_)) => Err(CommandError::OutcomeUnknown),
            Ok(Ok(crate::driver::CommandReply::OutcomeUnknown)) => {
                Err(CommandError::OutcomeUnknown)
            }
            Ok(Ok(crate::driver::CommandReply::Refused(reason))) => {
                Err(CommandError::DriverRefused(reason))
            }
            Ok(Ok(crate::driver::CommandReply::Finished(result))) => {
                result.map_err(CommandError::Driver)
            }
        }
    }

    fn record(
        &self,
        origin: Origin,
        actor: Option<String>,
        action: Action,
        outcome: Outcome,
        started: Instant,
    ) {
        let actor = clean_actor(actor);
        let entry = {
            let mut journal = self
                .0
                .journal
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let entry = Arc::new(JournalEntry {
                id: journal.next_id,
                ts: now_ms(),
                origin,
                actor,
                action,
                outcome,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
            journal.next_id += 1;
            if journal.entries.len() == self.0.opts.journal_capacity {
                journal.entries.pop_front();
            }
            journal.entries.push_back(Arc::clone(&entry));
            entry
        };
        if let Some(log) = &self.0.journal_log {
            log.append(Arc::clone(&entry));
        }
        tracing::info!(id = entry.id, origin = ?entry.origin, outcome = ?entry.outcome, "journal");
        self.emit(Event::Journal { entry });
    }

    // ---- core secrets (the hub's own, e.g. human sessions) ------------------

    /// A secret of the hub itself (namespace `core`, reserved: no driver
    /// instance may be called that).
    #[must_use]
    pub fn core_secret(&self, name: &str) -> Option<String> {
        self.secret(&InstanceId::from(CORE_NAMESPACE), name)
    }

    pub async fn store_core_secret(&self, name: &str, value: &str) -> std::io::Result<()> {
        self.store_secret(&InstanceId::from(CORE_NAMESPACE), name, value)
            .await
    }

    /// The hub's own secrets whose names start with `prefix`, names without
    /// the namespace, read from the vault file now: the CLI, another
    /// process, may have added or removed one since this hub started (a
    /// revoked key must stop working at once). Blocking: call it off the
    /// async workers. Empty without a vault.
    pub fn core_secrets_now(&self, prefix: &str) -> std::io::Result<Vec<(String, String)>> {
        let Some(store) = &self.0.secrets else {
            return Ok(vec![]);
        };
        let namespace = format!("{CORE_NAMESPACE}/");
        Ok(store
            .on_disk(&format!("{namespace}{prefix}"))?
            .into_iter()
            .filter_map(|(name, value)| Some((name.strip_prefix(&namespace)?.to_owned(), value)))
            .collect())
    }

    /// Forgets a secret of the hub itself; `true` if it existed.
    pub async fn forget_core_secret(&self, name: &str) -> std::io::Result<bool> {
        self.forget_secret(&InstanceId::from(CORE_NAMESPACE), name)
            .await
    }

    // ---- secrets (drivers only, namespaced by instance) ----------------------

    /// Whether secrets can be kept (a master key was given).
    #[must_use]
    pub fn has_secret_store(&self) -> bool {
        self.0.secrets.is_some()
    }

    /// Private cached data and durable request slots, scoped to one instance.
    /// An invalid private file disables only these handles, never the vault.
    #[must_use]
    pub fn private_state(&self, instance: &InstanceId) -> Option<crate::PrivateState> {
        crate::PrivateState::new(self.0.secrets.as_deref()?.clone(), instance.to_string())
    }

    /// Owner cleanup of retained private data, even if its cache is unreadable.
    /// `false` means credentials are retired durably but cached data still needs
    /// repair; the retained cleanup marker makes the instance discoverable.
    pub async fn purge_private_state(
        &self,
        instance: &InstanceId,
        names: Vec<String>,
    ) -> std::io::Result<bool> {
        let store = self
            .0
            .secrets
            .as_deref()
            .ok_or_else(|| std::io::Error::other("no secret store"))?;
        crate::private_state_handle::purge_retained(store.clone(), instance.to_string(), names)
            .await
    }

    /// Instances retaining one of the caller's exact private names. Values never
    /// leave the scoped accessors; this also finds removed driver configurations.
    #[must_use]
    pub fn private_instances(&self, names: &[&str]) -> Vec<InstanceId> {
        let Some(store) = &self.0.secrets else {
            return vec![];
        };
        let mut instances = std::collections::BTreeSet::new();
        for key in store
            .0
            .values
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
        {
            if let Some((instance, name)) = key.split_once('/')
                && names.contains(&name)
            {
                instances.insert(InstanceId::from(instance));
            }
        }
        if let Some(private) = &store.0.private {
            for instance in private.instances() {
                let instance = InstanceId::from(instance.as_str());
                if self
                    .private_state(&instance)
                    .is_some_and(|state| names.iter().any(|name| state.get(name).is_some()))
                {
                    instances.insert(instance);
                }
            }
        }
        instances.into_iter().collect()
    }

    pub(crate) fn durable_secrets(&self, instance: &InstanceId) -> Option<secrets::DurableSecrets> {
        Some(secrets::DurableSecrets::new(
            self.0.secrets.as_ref()?.clone(),
            instance.to_string(),
        ))
    }

    pub(crate) fn secrets_problem(&self) -> Option<&str> {
        self.0.secrets_problem.as_deref()
    }

    pub(crate) async fn forget_secret(
        &self,
        instance: &InstanceId,
        name: &str,
    ) -> std::io::Result<bool> {
        match &self.0.secrets {
            Some(store) => store.remove(&format!("{instance}/{name}")).await,
            None => Ok(false),
        }
    }

    /// A secret of a driver instance, or of a surface (the assistant's API
    /// key lives under `assistant/api_key`).
    #[must_use]
    pub fn secret(&self, instance: &InstanceId, name: &str) -> Option<String> {
        self.0.secrets.as_ref()?.get(&format!("{instance}/{name}"))
    }

    /// Files a secret for a driver instance: drivers through their context,
    /// surfaces when a person gives keys for an integration (never read
    /// back by them).
    pub async fn store_secret(
        &self,
        instance: &InstanceId,
        name: &str,
        value: &str,
    ) -> std::io::Result<()> {
        let store = self.0.secrets.as_ref().ok_or_else(|| {
            std::io::Error::other("no secret store: MOLI_MASTER_KEY is not configured")
        })?;
        store.set(&format!("{instance}/{name}"), value).await
    }

    /// Atomically queues one encrypted value; false means an existing slot is busy.
    /// Serialized with other writers, including separate processes.
    pub async fn insert_secret_if_absent(
        &self,
        instance: &InstanceId,
        name: &str,
        value: &str,
    ) -> std::io::Result<bool> {
        self.0
            .secrets
            .as_ref()
            .ok_or_else(|| {
                std::io::Error::other("no secret store: MOLI_MASTER_KEY is not configured")
            })?
            .insert_if_absent(&format!("{instance}/{name}"), value)
            .await
    }

    /// Consumes an instance-scoped value only after its encrypted deletion commits.
    pub async fn take_secret(
        &self,
        instance: &InstanceId,
        name: &str,
    ) -> std::io::Result<Option<String>> {
        self.0
            .secrets
            .as_ref()
            .ok_or_else(|| {
                std::io::Error::other("no secret store: MOLI_MASTER_KEY is not configured")
            })?
            .take(&format!("{instance}/{name}"))
            .await
    }

    pub(crate) fn store_secrets_job(
        &self,
        instance: &InstanceId,
        values: Vec<(String, String)>,
    ) -> tokio::task::JoinHandle<std::io::Result<()>> {
        let store = self.0.secrets.clone();
        let instance = instance.clone();
        tokio::spawn(async move {
            let store = store.ok_or_else(|| {
                std::io::Error::other("no secret store: MOLI_MASTER_KEY is not configured")
            })?;
            for (name, value) in values {
                store.set(&format!("{instance}/{name}"), &value).await?;
            }
            Ok(())
        })
    }

    pub(crate) fn take_secret_job(
        &self,
        instance: &InstanceId,
        name: &str,
    ) -> tokio::task::JoinHandle<std::io::Result<Option<String>>> {
        let store = self.0.secrets.clone();
        let key = format!("{instance}/{name}");
        tokio::spawn(async move {
            store
                .ok_or_else(|| {
                    std::io::Error::other("no secret store: MOLI_MASTER_KEY is not configured")
                })?
                .take(&key)
                .await
        })
    }

    // ---- writing (drivers, via DriverCtx) -----------------------------------

    pub(crate) fn register_driver(
        &self,
        instance: &InstanceId,
        kind: &'static str,
        integration: Arc<str>,
        inside: bool,
    ) -> mpsc::Receiver<CommandRequest> {
        let (commands, rx) = mpsc::channel(COMMAND_QUEUE);
        let restored = {
            let mut model = self.write();
            model.drivers.insert(
                instance.clone(),
                DriverSlot {
                    kind,
                    integration: integration.clone(),
                    status: DriverStatus::Starting,
                    warning: None,
                    commands,
                    inside,
                },
            );
            let foreign: Vec<_> = model
                .cached_devices
                .values()
                .filter(|cached| {
                    &cached.device.instance == instance
                        && (&*cached.kind != kind || cached.integration != integration)
                })
                .map(|cached| cached.device.id.clone())
                .collect();
            let mut restored = Vec::new();
            for id in foreign {
                if model.devices.remove(&id).is_some() {
                    model.states.remove(&id);
                    model.availability.remove(&id);
                    model.unconfirmed.remove(&id);
                    model.awaiting_samples.remove(&id);
                    model.told.remove(&id);
                    model.held_offline.remove(&id);
                    restored.push(Event::DeviceRemoved { device: id });
                }
            }
            let cached: Vec<_> = model
                .cached_devices
                .values()
                .filter(|cached| {
                    &cached.device.instance == instance
                        && &*cached.kind == kind
                        && cached.integration == integration
                })
                .cloned()
                .collect();
            for cached in cached {
                let mut device = (*cached.device).clone();
                for point in &mut device.points {
                    point.access.write = false;
                }
                let device = Arc::new(device);
                let id = device.id.clone();
                let states = model.states.get(&id).cloned().unwrap_or(cached.states);
                model.devices.insert(id.clone(), Arc::clone(&device));
                model.states.insert(id.clone(), states.clone());
                model
                    .awaiting_samples
                    .insert(id.clone(), states.keys().cloned().collect());
                model.availability.insert(id.clone(), false);
                model.unconfirmed.insert(id.clone(), false);
                model.held_offline.remove(&id);
                let label = model.labels.get(&id).cloned().unwrap_or_default();
                restored.push(Event::DeviceRestored {
                    device,
                    states,
                    label,
                });
            }
            restored
        };
        self.emit(Event::DriverRegistered {
            instance: instance.clone(),
            kind: kind.to_owned(),
            integration,
        });
        self.emit(Event::DriverStatus {
            instance: instance.clone(),
            status: DriverStatus::Starting,
            warning: None,
        });
        for event in restored {
            self.emit(event);
        }
        rx
    }

    /// Detaches an already stopped driver. Call only after cancelling and
    /// awaiting its task: an old task must not publish over a replacement.
    /// Labels, history and original cached definitions are retained.
    pub fn unregister_driver(&self, instance: &InstanceId) {
        let devices = {
            let mut model = self.write();
            if model.drivers.remove(instance).is_none() {
                return;
            }
            let mut devices: Vec<_> = model
                .devices
                .values()
                .filter(|device| &device.instance == instance)
                .map(|device| (**device).clone())
                .collect();
            for device in &mut devices {
                let states = model.states.get(&device.id).cloned().unwrap_or_default();
                if let Some(cached) = model.cached_devices.get_mut(&device.id) {
                    cached.states = states;
                }
                for point in &mut device.points {
                    point.access.write = false;
                }
                model
                    .devices
                    .insert(device.id.clone(), Arc::new(device.clone()));
                model.availability.insert(device.id.clone(), false);
                model.unconfirmed.insert(device.id.clone(), false);
                model.held_offline.remove(&device.id);
                model.snapshots.remove(&device.id);
                model.printers.remove(&device.id);
            }
            devices
        };
        for device in devices {
            self.emit(Event::Availability {
                device: device.id.clone(),
                online: false,
            });
            self.emit(Event::DeviceUpserted {
                device: Arc::new(device),
            });
        }
        self.emit(Event::DriverUnregistered {
            instance: instance.clone(),
        });
    }

    pub(crate) fn set_driver_status(&self, instance: &InstanceId, status: DriverStatus) {
        let (changed, warning, back) = {
            let mut model = self.write();
            let (changed, warning) = match model.drivers.get_mut(instance) {
                Some(slot) => {
                    let clear = matches!(
                        status,
                        DriverStatus::Starting
                            | DriverStatus::Backoff { .. }
                            | DriverStatus::Stopped
                    );
                    let changed = slot.status != status || (clear && slot.warning.is_some());
                    slot.status = status.clone();
                    if clear {
                        slot.warning = None;
                    }
                    (changed, slot.warning.clone())
                }
                None => (false, None),
            };
            let mut back = Vec::new();
            if changed && status == DriverStatus::Running {
                let held: Vec<DeviceId> = model
                    .held_offline
                    .keys()
                    .filter(|d| {
                        !model.unconfirmed.contains_key(*d)
                            && model
                                .devices
                                .get(*d)
                                .is_some_and(|d| &d.instance == instance)
                    })
                    .cloned()
                    .collect();
                for device in held {
                    let before = model.held_offline.remove(&device).flatten();
                    match before {
                        Some(online) => model.availability.insert(device.clone(), online),
                        None => model.availability.remove(&device),
                    };
                    back.push(device);
                }
            }
            (changed, warning, back)
        };
        for device in back {
            self.emit(Event::Availability {
                device,
                online: true,
            });
        }
        if changed {
            self.emit(Event::DriverStatus {
                instance: instance.clone(),
                status,
                warning,
            });
        }
    }

    pub(crate) fn set_driver_warning(&self, instance: &InstanceId, warning: Option<String>) {
        let status = {
            let mut model = self.write();
            let Some(slot) = model.drivers.get_mut(instance) else {
                return;
            };
            if slot.warning == warning {
                return;
            }
            slot.warning.clone_from(&warning);
            slot.status.clone()
        };
        self.emit(Event::DriverStatus {
            instance: instance.clone(),
            status,
            warning,
        });
    }

    pub(crate) fn upsert_device(&self, device: Device) {
        let device = Arc::new(device);
        let (restored, revived) = {
            let mut model = self.write();
            let unconfirmed = model.unconfirmed.remove(&device.id);
            let revived = unconfirmed == Some(false);
            if revived {
                model.availability.insert(device.id.clone(), true);
                model.held_offline.remove(&device.id);
            }
            if unconfirmed.is_none()
                && model
                    .devices
                    .get(&device.id)
                    .is_some_and(|d| **d == *device)
            {
                return;
            }
            let identity = model
                .drivers
                .get(&device.instance)
                .map(|slot| (Arc::<str>::from(slot.kind), slot.integration.clone()));
            if model.cached_devices.get(&device.id).is_some_and(|cached| {
                identity.as_ref().is_some_and(|(kind, integration)| {
                    &cached.kind != kind || &cached.integration != integration
                })
            }) {
                model.states.remove(&device.id);
                model.restored.remove(&device.id);
            }
            // Claim cached values for the points this definition declares.
            // The rest stays cached: a device first published without its
            // definition (interview in progress) must not lose its history.
            let mut cached = model.restored.remove(&device.id).unwrap_or_default();
            let states = model.states.entry(device.id.clone()).or_default();
            states.retain(|key, sample| {
                device
                    .point(key)
                    .is_some_and(|point| device_cache::sample_matches(&point.kind, &sample.value))
            });
            let mut restored = Vec::new();
            let mut awaiting = Vec::new();
            for point in &device.points {
                if let Some(sample) = cached.remove(&point.key)
                    && !states.contains_key(&point.key)
                    && device_cache::sample_matches(&point.kind, &sample.value)
                {
                    awaiting.push(point.key.clone());
                    restored.push(Event::State {
                        point: PointId::new(&device.id, &point.key),
                        value: sample.value.clone(),
                        ts: sample.ts,
                        pulse: false,
                    });
                    states.insert(point.key.clone(), sample);
                }
            }
            if !cached.is_empty() {
                model.restored.insert(device.id.clone(), cached);
            }
            let pending = model.awaiting_samples.entry(device.id.clone()).or_default();
            pending.retain(|key| device.point(key).is_some());
            pending.extend(awaiting);
            if let Some((kind, integration)) = identity {
                let cached = CachedDevice {
                    kind,
                    integration,
                    device: Arc::clone(&device),
                    states: BTreeMap::new(),
                };
                if model.cache_definition(cached) {
                    self.0.definitions_dirty.store(true, Ordering::Release);
                }
            }
            model.devices.insert(device.id.clone(), Arc::clone(&device));
            self.0.state_dirty.store(true, Ordering::Release);
            (restored, revived)
        };
        let id = device.id.clone();
        self.emit(Event::DeviceUpserted { device });
        if revived {
            self.emit(Event::Availability {
                device: id,
                online: true,
            });
        }
        for event in restored {
            self.emit(event);
        }
    }

    /// Writes the state cache if anything changed since the last write.
    /// Returns whether a write happened.
    pub async fn persist_state(&self) -> std::io::Result<bool> {
        let Some(path) = &self.0.opts.state_path else {
            return Ok(false);
        };
        let mut generation = Arc::clone(&self.0.state_write).lock_owned().await;
        let (all, devices, definitions_changed) = {
            let model = self.read();
            // Consume flags while holding the same lock as mutations: changes
            // during the subsequent async writes remain dirty for the next flush.
            let states_changed = self.0.state_dirty.swap(false, Ordering::AcqRel);
            let definitions_changed = self.0.definitions_dirty.swap(false, Ordering::AcqRel);
            if !states_changed && !definitions_changed {
                return Ok(false);
            }
            let definitions_changed = definitions_changed || *generation == [0; 16];
            let mut all = model.restored.clone();
            for (id, states) in &model.states {
                all.entry(id.clone()).or_default().extend(states.clone());
            }
            // Disabled instances keep their samples without cloning definitions.
            for (id, cached) in &model.cached_devices {
                if !model.states.contains_key(id) {
                    all.entry(id.clone())
                        .or_default()
                        .extend(cached.states.clone());
                }
            }
            let devices = definitions_changed.then(|| model.cached_devices.clone());
            (all, devices, definitions_changed)
        };
        let path = path.clone();
        let mut retry = CacheWriteRetry {
            hub: self.clone(),
            definitions_changed,
            completed: false,
        };
        // Tokio filesystem operations can outlive a cancelled caller. Keep the
        // writer and its owned lock alive together so a subsequent flush cannot
        // race an unfinished .tmp write or lose a committed generation.
        tokio::spawn(async move {
            device_cache::save_snapshot(&path, devices, all, &mut generation).await?;
            retry.completed = true;
            drop(retry);
            Ok(true)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    pub(crate) fn remove_device(&self, id: &DeviceId) {
        let removed = {
            let mut model = self.write();
            let states_removed = model.states.remove(id).is_some();
            let restored_removed = model.restored.remove(id).is_some();
            let cached_removed = model.cached_devices.remove(id).is_some();
            model.unconfirmed.remove(id);
            model.awaiting_samples.remove(id);
            model.told.remove(id);
            model.held_offline.remove(id);
            model.availability.remove(id);
            model.snapshots.remove(id);
            model.printers.remove(id);
            model.lives.remove(id);
            model.reviews.remove(id);
            let removed = model.devices.remove(id).is_some();
            if states_removed || restored_removed || cached_removed || removed {
                self.0.state_dirty.store(true, Ordering::Release);
            }
            if cached_removed || removed {
                self.0.definitions_dirty.store(true, Ordering::Release);
            }
            removed
        };
        self.0
            .images
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        if removed {
            self.emit(Event::DeviceRemoved { device: id.clone() });
        }
    }

    pub(crate) fn provide_snapshots(
        &self,
        device: &DeviceId,
        source: Arc<dyn crate::media::SnapshotSource>,
    ) {
        self.write().snapshots.insert(device.clone(), source);
    }

    pub(crate) fn provide_review(
        &self,
        device: &DeviceId,
        source: Arc<dyn crate::media::ReviewSource>,
    ) {
        self.write().reviews.insert(device.clone(), source);
    }

    /// The device's past, from its NVR (called without the model lock).
    #[must_use]
    pub fn review_source(&self, device: &DeviceId) -> Option<Arc<dyn crate::media::ReviewSource>> {
        self.read().reviews.get(device).cloned()
    }

    pub(crate) fn provide_pairing(
        &self,
        instance: &InstanceId,
        pairing: &Arc<dyn crate::pairing::Pairing>,
    ) {
        let mut model = self.write();
        model
            .pairings
            .retain(|(id, held)| id != instance && held.strong_count() > 0);
        model
            .pairings
            .push((instance.clone(), Arc::downgrade(pairing)));
    }

    /// A running driver of `kind` that pairs new devices: the one of
    /// `instance` when given, otherwise the first one running.
    #[must_use]
    pub fn pairing(
        &self,
        kind: &str,
        instance: Option<&InstanceId>,
    ) -> Option<(InstanceId, Arc<dyn crate::pairing::Pairing>)> {
        let model = self.read();
        model.pairings.iter().find_map(|(id, held)| {
            let running = model.drivers.get(id)?;
            if running.kind != kind || instance.is_some_and(|wanted| wanted != id) {
                return None;
            }
            Some((id.clone(), held.upgrade()?))
        })
    }

    pub(crate) fn provide_matter_admin(
        &self,
        instance: &InstanceId,
        admin: &Arc<dyn crate::matter_admin::MatterAdmin>,
    ) {
        let mut model = self.write();
        model
            .matter_admins
            .retain(|(id, held)| id != instance && held.strong_count() > 0);
        model
            .matter_admins
            .push((instance.clone(), Arc::downgrade(admin)));
    }

    /// A running driver of `kind` that administers its devices: the one of
    /// `instance` when given, otherwise the first one running.
    #[must_use]
    pub fn matter_admin(
        &self,
        kind: &str,
        instance: Option<&InstanceId>,
    ) -> Option<(InstanceId, Arc<dyn crate::matter_admin::MatterAdmin>)> {
        let model = self.read();
        model.matter_admins.iter().find_map(|(id, held)| {
            let running = model.drivers.get(id)?;
            if running.kind != kind || instance.is_some_and(|wanted| wanted != id) {
                return None;
            }
            Some((id.clone(), held.upgrade()?))
        })
    }

    pub(crate) fn provide_live(
        &self,
        device: &DeviceId,
        source: Arc<dyn crate::media::LiveSource>,
    ) {
        self.write().lives.insert(device.clone(), source);
    }

    /// The device's answer to a browser's offer for its live video. The
    /// source is called without the model lock.
    pub async fn live_answer(
        &self,
        device: &DeviceId,
        offer: String,
        viewer: Option<std::net::IpAddr>,
    ) -> Result<String, crate::media::LiveError> {
        use crate::media::LiveError;
        let source = {
            let model = self.read();
            if !model.devices.contains_key(device) {
                return Err(LiveError::UnknownDevice);
            }
            model.lives.get(device).cloned().ok_or(LiveError::NoLive)?
        };
        match tokio::time::timeout(
            std::time::Duration::from_secs(10),
            source.answer(offer, viewer),
        )
        .await
        {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(e)) => Err(LiveError::Failed(format!("{e:#}"))),
            Err(_) => Err(LiveError::Timeout),
        }
    }

    pub(crate) fn provide_printing(
        &self,
        device: &DeviceId,
        sink: Arc<dyn crate::media::PrintSink>,
    ) {
        self.write().printers.insert(device.clone(), sink);
    }

    /// Hands a document to a printer (queued there: this returns once it is
    /// taken, not printed). The sink is called without the model lock.
    pub async fn print(
        &self,
        device: &DeviceId,
        document: crate::media::Document,
    ) -> Result<(), crate::media::PrintError> {
        use crate::media::PrintError;
        let sink = {
            let model = self.read();
            if !model.devices.contains_key(device) {
                return Err(PrintError::UnknownDevice);
            }
            model
                .printers
                .get(device)
                .cloned()
                .ok_or(PrintError::NotAPrinter)?
        };
        match tokio::time::timeout(std::time::Duration::from_secs(10), sink.print(document)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(PrintError::Refused(format!("{e:#}"))),
            Err(_) => Err(PrintError::Refused(moli_i18n::tr!(
                "serveur.impression.refusee"
            ))),
        }
    }

    /// A fresh image of a camera (at most a second old: viewers of the same
    /// camera share one fetch). The source is called without holding the
    /// model lock; viewers of one camera wait for the same fetch.
    pub async fn camera_image(
        &self,
        device: &DeviceId,
    ) -> Result<crate::media::Image, crate::media::SnapshotError> {
        use crate::media::SnapshotError;
        let source = {
            let model = self.read();
            if !model.devices.contains_key(device) {
                return Err(SnapshotError::UnknownDevice);
            }
            model
                .snapshots
                .get(device)
                .cloned()
                .ok_or(SnapshotError::NotACamera)?
        };
        let slot = Arc::clone(
            self.0
                .images
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(device.clone())
                .or_default(),
        );
        let mut last = slot.lock().await;
        if let Some((at, image)) = last.as_ref()
            && at.elapsed() < IMAGE_FRESH
        {
            return Ok(image.clone());
        }
        // Battery cameras wake up for an image: be patient.
        match tokio::time::timeout(std::time::Duration::from_secs(20), source.snapshot()).await {
            Ok(Ok(image)) => {
                *last = Some((Instant::now(), image.clone()));
                Ok(image)
            }
            Ok(Err(e)) => Err(SnapshotError::Failed(format!("{e:#}"))),
            Err(_) => Err(SnapshotError::Timeout),
        }
    }

    /// The protected room this device (or a member) is in, if any: images
    /// of it are for humans only. With `protect_unassigned`, a device in no
    /// room is protected too (as the guard does for commands).
    #[must_use]
    pub fn protected_room(&self, device: &DeviceId) -> Option<String> {
        let rooms = self.rooms_of(device);
        let rooms: Vec<&str> = rooms.iter().map(String::as_str).collect();
        let guard = &self.0.opts.guard;
        if let Some(room) = guard.protected(&rooms) {
            return Some(room.to_owned());
        }
        (guard.protect_unassigned && (rooms.is_empty() || self.unassigned_member(device)))
            .then(|| moli_i18n::tr!("serveur.garde.appareil_sans_piece"))
    }

    /// Whether the device answers, as its driver last said (`None`: it never said).
    #[must_use]
    pub fn online(&self, device: &DeviceId) -> Option<bool> {
        self.read().availability.get(device).copied()
    }

    pub(crate) fn device_ids_of(&self, instance: &InstanceId) -> Vec<DeviceId> {
        self.read()
            .devices
            .values()
            .filter(|d| &d.instance == instance)
            .map(|d| d.id.clone())
            .collect()
    }

    /// Ids of the devices `instance` published, in this run or an earlier
    /// one (named, or with values kept from before the restart).
    pub(crate) fn known_device_ids_of(&self, instance: &InstanceId) -> Vec<DeviceId> {
        let model = self.read();
        let ids: std::collections::BTreeSet<&DeviceId> = model
            .devices
            .keys()
            .chain(model.labels.keys())
            .chain(model.restored.keys())
            .chain(model.cached_devices.keys())
            .chain(model.states.keys())
            .filter(|id| {
                &id.instance() == instance
                    && model.cached_devices.get(*id).is_none_or(|cached| {
                        model.drivers.get(instance).is_some_and(|slot| {
                            slot.kind == &*cached.kind && slot.integration == cached.integration
                        })
                    })
            })
            .collect();
        ids.into_iter().cloned().collect()
    }

    /// Records a value. Unknown devices/points are ignored (the model only
    /// holds what drivers declared). Only actual changes are broadcast.
    pub(crate) fn set_state(&self, device: &DeviceId, key: &str, value: Value) {
        self.record_state(device, key, value, false, None);
    }

    /// Like `set_state`, but the value keeps the time it was read at, not
    /// the time it is recorded: a value copied from another device (the
    /// « Dehors » weather) is as old as its source's reading.
    pub(crate) fn set_state_at(&self, device: &DeviceId, key: &str, value: Value, ts: u64) {
        self.record_state(device, key, value, false, Some(ts));
    }

    /// Like `set_state`, but always broadcast: for points that are
    /// occurrences (button presses), where the same value twice is two events.
    pub(crate) fn pulse_state(&self, device: &DeviceId, key: &str, value: Value) {
        self.record_state(device, key, value, true, None);
    }

    fn record_state(
        &self,
        device: &DeviceId,
        key: &str,
        value: Value,
        always: bool,
        at: Option<u64>,
    ) {
        let ts = at.unwrap_or_else(now_ms);
        let event = {
            let mut model = self.write();
            let Some(spec) = model.devices.get(device).and_then(|d| d.point(key)) else {
                return;
            };
            let key = spec.key.clone();
            self.0.state_dirty.store(true, Ordering::Release);
            let first_live = model
                .awaiting_samples
                .get_mut(device)
                .is_some_and(|keys| keys.remove(&key));
            let states = model.states.entry(device.clone()).or_default();
            let before = states.get(&key).map(|s| s.ts);
            // A copied value whose reading got older (another source's, kept
            // as the last known) is a change: its age goes back. A newer
            // reading of the same value is only a `Seen` (#230), like any
            // value read again.
            let changed = always
                || first_live
                || states
                    .get(&key)
                    .is_none_or(|s| s.value != value || (at.is_some() && ts < s.ts));
            states.insert(
                key.clone(),
                Sample {
                    value: value.clone(),
                    ts,
                },
            );
            let told = model.told.entry(device.clone()).or_default();
            let point = PointId::new(device, &key);
            match tell(changed, before, ts, told.get(&key).copied()) {
                Tell::Change => {
                    told.insert(key, ts);
                    Some(Event::State {
                        point,
                        value,
                        ts,
                        pulse: always,
                    })
                }
                // The same value, read again (#230): only its time moved.
                Tell::Seen => {
                    told.insert(key, ts);
                    Some(Event::Seen { point, ts })
                }
                Tell::Nothing => None,
            }
        };
        if let Some(event) = event {
            self.emit(event);
        }
    }

    pub(crate) fn set_availability(&self, device: &DeviceId, online: bool) {
        let changed = {
            let mut model = self.write();
            if !model.devices.contains_key(device) {
                return;
            }
            if let Some(explicit_offline) = model.unconfirmed.get_mut(device) {
                if !online {
                    *explicit_offline = true;
                }
                return;
            }
            // The driver speaks for it again.
            model.held_offline.remove(device);
            model.availability.insert(device.clone(), online) != Some(online)
        };
        if changed {
            self.emit(Event::Availability {
                device: device.clone(),
                online,
            });
        }
    }

    /// Every device of `instance` goes offline: its driver is down, its last
    /// values are no longer the truth (an automation must not act on them).
    pub(crate) fn mark_instance_offline(&self, instance: &InstanceId) {
        let gone: Vec<DeviceId> = {
            let mut model = self.write();
            let ids: Vec<DeviceId> = model
                .devices
                .values()
                .filter(|d| &d.instance == instance)
                .map(|d| d.id.clone())
                .collect();
            ids.into_iter()
                .filter(|id| {
                    let before = model.availability.insert(id.clone(), false);
                    if before == Some(false) {
                        return false;
                    }
                    model.held_offline.entry(id.clone()).or_insert(before);
                    true
                })
                .collect()
        };
        for device in gone {
            self.emit(Event::Availability {
                device,
                online: false,
            });
        }
    }

    /// A message for the people at home, shown by the dashboards.
    pub fn notice(&self, notice: moli_core::Notice) {
        self.emit(Event::Notice { notice });
    }

    /// The pantry (« Le Cellier ») changed: the dashboards re-read it.
    pub fn pantry_changed(&self) {
        self.emit(Event::PantryChanged);
    }

    // ---- internals -----------------------------------------------------------

    fn emit(&self, event: Event) {
        // No subscriber is not an error.
        let _ = self.0.events.send(event);
    }

    fn read(&self) -> RwLockReadGuard<'_, Model> {
        self.0.model.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Model> {
        self.0.model.write().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Model {
    /// Returns whether the persistent definition set actually changed.
    fn cache_definition(&mut self, cached: CachedDevice) -> bool {
        let id = &cached.device.id;
        if !device_cache::valid_definition(id, &cached) {
            tracing::warn!("invalid definition omitted from device inventory cache");
            return self.cached_devices.remove(id).is_some();
        }
        if self.cached_devices.get(id).is_some_and(|previous| {
            previous.device == cached.device
                && previous.kind == cached.kind
                && previous.integration == cached.integration
        }) {
            return false;
        }
        if !self.cached_devices.contains_key(id)
            && self.cached_devices.len() >= device_cache::MAX_DEVICES
        {
            tracing::warn!(
                "device inventory cache full; fresh discovery will be required for additional devices"
            );
            return false;
        }
        self.cached_devices.insert(id.clone(), cached);
        true
    }

    fn view(&self, device: &Arc<Device>) -> DeviceView {
        DeviceView {
            device: Arc::clone(device),
            label: self.labels.get(&device.id).cloned().unwrap_or_default(),
            online: self.availability.get(&device.id).copied(),
            state: self.states.get(&device.id).cloned().unwrap_or_default(),
            camera: self.snapshots.contains_key(&device.id),
            printer: self.printers.contains_key(&device.id),
            live: self.lives.contains_key(&device.id),
            review: self.reviews.contains_key(&device.id),
        }
    }
}

/// Whether an order opens a lock, a garage door or a gate. A lock's state (`Semantic::Lock`) opens on
/// `false`; a lock known by its name only, on any change (its true/false is not the same everywhere); a
/// garage door or a gate on `true`, a position above zero, « open », « unlock ». A light named after the
/// Who may open from the guard's point of view: a person (a code session), Moli
/// itself and an automation a person approved; everyone else asks.
fn is_agent(origin: Origin) -> bool {
    !matches!(origin, Origin::Ui | Origin::System | Origin::Automation)
}

/// What a device is to the guard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opener {
    /// A lock: a point says so (`Semantic::Lock`), or, failing that, its name.
    Lock,
    /// A garage door or a gate, by its name (no semantic tells it from a shutter).
    Gate,
    None,
}

/// What a device is to the guard, from its points first and its names after. Names
/// are read in whole words (« Clock » is no lock), and « garage » alone is not enough
/// (« Prise garage », « Lumière garage »): it takes « porte de garage » or « garage door ».
/// A light (a brightness or a colour) opens nothing.
#[must_use]
pub fn opener(names: &[&str], points: &[PointSpec]) -> Opener {
    use moli_core::Semantic;
    const LOCKS: [&str; 6] = ["serrure", "verrou", "lock", "cadenas", "gache", "gâche"];
    const GATES: [&str; 3] = ["portail", "portillon", "gate"];
    const GARAGE_DOORS: [&str; 4] = [
        " porte de garage ",
        " porte du garage ",
        " porte garage ",
        " garage door ",
    ];
    if points.iter().any(|p| p.semantic == Semantic::Lock) {
        return Opener::Lock;
    }
    if points.iter().any(|p| {
        matches!(
            p.semantic,
            Semantic::Brightness | Semantic::Color | Semantic::ColorTemp
        )
    }) {
        return Opener::None;
    }
    let mut opener = Opener::None;
    for name in names {
        let words: Vec<String> = name
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect();
        let spaced = format!(" {} ", words.join(" "));
        if words.iter().any(|w| LOCKS.contains(&w.as_str())) {
            return Opener::Lock;
        }
        if words.iter().any(|w| GATES.contains(&w.as_str()))
            || GARAGE_DOORS.iter().any(|d| spaced.contains(d))
        {
            opener = Opener::Gate;
        }
    }
    opener
}

/// Whether writing `value` (on a point of `semantic`) opens what `opener` is.
pub(crate) fn opening(
    opener: Opener,
    semantic: Option<moli_core::Semantic>,
    value: &Value,
) -> bool {
    let opening_word = |t: &str| {
        let t = t.to_lowercase();
        [
            "open",
            "unlock",
            "ouvr",
            "ouvert",
            "deverrouill",
            "déverrouill",
            "toggle",
        ]
        .iter()
        .any(|w| t.contains(w))
    };
    match opener {
        Opener::None => false,
        // The point says it: `true` is locked.
        Opener::Lock if semantic == Some(moli_core::Semantic::Lock) => match value {
            Value::Bool(locked) => !locked,
            Value::Text(t) => opening_word(t),
            _ => false,
        },
        // A lock known by its name only (a strike on a relay): either way of a switch may open it.
        Opener::Lock => match value {
            Value::Bool(_) => true,
            Value::Text(t) => opening_word(t),
            _ => false,
        },
        Opener::Gate => match value {
            Value::Bool(on) => *on,
            Value::Text(t) => opening_word(t),
            Value::Int(n) => *n > 0,
            Value::Float(n) => *n > 0.0,
            Value::Null => false,
        },
    }
}

#[cfg(test)]
mod opening_tests {
    use super::*;
    use moli_core::{Access, Kind, Semantic};

    #[test]
    fn uncertain_commands_are_not_automatically_retried() {
        assert!(!transient(&CommandError::OutcomeUnknown));
        assert!(!transient(&CommandError::DriverRefused(
            "status failure".into()
        )));
        // The hub deadline is a plain transient: the follow-up re-sends the
        // order when the state does not confirm it, as on main.
        assert!(transient(&CommandError::Timeout));
    }

    fn point(key: &str, semantic: Semantic, kind: Kind) -> PointSpec {
        PointSpec {
            key: key.into(),
            label: key.into(),
            kind,
            access: Access {
                read: true,
                write: true,
            },
            unit: None,
            semantic,
        }
    }

    fn switch() -> Vec<PointSpec> {
        vec![point("state", Semantic::OnOff, Kind::Binary)]
    }

    #[test]
    fn a_lock_is_known_by_its_point_first_and_opens_on_false() {
        let lock = vec![point("state", Semantic::Lock, Kind::Binary)];
        // Named like nothing in particular: the point says it.
        assert_eq!(opener(&["Porte d'entrée"], &lock), Opener::Lock);
        let o = Opener::Lock;
        assert!(opening(o, Some(Semantic::Lock), &Value::Bool(false)));
        assert!(
            !opening(o, Some(Semantic::Lock), &Value::Bool(true)),
            "locking goes through"
        );
        assert!(opening(
            o,
            Some(Semantic::Lock),
            &Value::Text("UNLOCK".into())
        ));
        assert!(!opening(
            o,
            Some(Semantic::Lock),
            &Value::Text("LOCK".into())
        ));
    }

    #[test]
    fn names_are_whole_words_and_garage_alone_is_not_a_gate() {
        for (name, points, expected) in [
            ("Clock", switch(), Opener::None),
            ("Prise garage", switch(), Opener::None),
            ("Lumière garage", switch(), Opener::None),
            (
                "Radiateur garage",
                vec![point(
                    "target",
                    Semantic::Temperature,
                    Kind::Numeric {
                        min: None,
                        max: None,
                        step: None,
                    },
                )],
                Opener::None,
            ),
            (
                "Spot portail",
                vec![point("brightness", Semantic::Brightness, Kind::Binary)],
                Opener::None,
            ),
            ("Porte de garage", switch(), Opener::Gate),
            ("Garage door", switch(), Opener::Gate),
            ("Portail", switch(), Opener::Gate),
            ("Serrure entrée", switch(), Opener::Lock),
            ("Gâche du portillon", switch(), Opener::Lock),
        ] {
            assert_eq!(opener(&[name], &points), expected, "{name}");
        }
    }

    #[test]
    fn a_new_name_never_hides_what_a_device_came_as() {
        // Z2M calls it « Portail », an agent named it « Prise »: still a gate.
        assert_eq!(opener(&["Portail", "Prise"], &switch()), Opener::Gate);
        assert_eq!(
            opener(&["0x00124b0000000001", "Serrure"], &switch()),
            Opener::Lock
        );
    }

    #[test]
    fn a_gate_opens_on_true_an_open_word_or_a_position_above_zero() {
        let g = Opener::Gate;
        assert!(opening(g, Some(Semantic::OnOff), &Value::Bool(true)));
        assert!(!opening(g, Some(Semantic::OnOff), &Value::Bool(false)));
        assert!(opening(
            g,
            Some(Semantic::Other),
            &Value::Text("OPEN".into())
        ));
        assert!(!opening(
            g,
            Some(Semantic::Other),
            &Value::Text("CLOSE".into())
        ));
        assert!(opening(g, Some(Semantic::Other), &Value::Int(40)));
        assert!(!opening(g, Some(Semantic::Other), &Value::Int(0)));
        // A lock known by its name only: either way of its switch may open it.
        assert!(opening(
            Opener::Lock,
            Some(Semantic::OnOff),
            &Value::Bool(true)
        ));
        assert!(opening(
            Opener::Lock,
            Some(Semantic::OnOff),
            &Value::Bool(false)
        ));
        assert!(!opening(
            Opener::None,
            Some(Semantic::OnOff),
            &Value::Bool(true)
        ));
    }
}

#[cfg(test)]
mod seen_tests {
    use super::{SEEN_EVERY_MS, Tell, tell};

    const T: u64 = 1_800_000_000_000;

    #[test]
    fn a_new_value_is_a_change_whatever_the_clock() {
        assert_eq!(tell(true, Some(T), T, Some(T)), Tell::Change);
        assert_eq!(tell(true, None, T, None), Tell::Change);
    }

    #[test]
    fn the_same_value_read_again_is_told_once_per_window() {
        // Told at T (a change); read again a minute later: nothing.
        assert_eq!(tell(false, Some(T), T + 60_000, Some(T)), Tell::Nothing);
        // Five minutes after it was last told: `Seen`.
        assert_eq!(
            tell(false, Some(T + 240_000), T + SEEN_EVERY_MS, Some(T)),
            Tell::Seen
        );
        // Right after a `Seen` (told again at T + 5 min): nothing until the
        // next window.
        let seen = T + SEEN_EVERY_MS;
        assert_eq!(
            tell(false, Some(seen), seen + 60_000, Some(seen)),
            Tell::Nothing
        );
        assert_eq!(
            tell(false, Some(seen + 60_000), seen + SEEN_EVERY_MS, Some(seen)),
            Tell::Seen
        );
    }

    #[test]
    fn a_reading_that_is_not_newer_tells_nothing() {
        // The same time again, or an older one (a late report).
        assert_eq!(tell(false, Some(T), T, None), Tell::Nothing);
        assert_eq!(
            tell(false, Some(T), T - 1, Some(T - SEEN_EVERY_MS)),
            Tell::Nothing
        );
        // Never told (a restored value): the window starts at its reading.
        assert_eq!(tell(false, Some(T), T + 60_000, None), Tell::Nothing);
        assert_eq!(tell(false, Some(T), T + SEEN_EVERY_MS, None), Tell::Seen);
        assert_eq!(tell(false, None, T, None), Tell::Nothing);
    }
}
