//! Zigbee2MQTT driver.
//!
//! Subscribes to `{base}/#`, maps `bridge/devices` to Moli devices, state
//! messages to values and availability messages to online flags, and turns
//! commands into `{friendly_name}/set` publications. Colour lamps also get
//! a flame the driver plays itself ([`flame`]). Groups (`bridge/groups`)
//! become devices `z2m:group-<id>` that take one order for all their
//! members ([`groups`]).

mod adapt;
mod catalog;
mod flame;
mod groups;

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use anyhow::Context as _;
use flame::{FLAME, Flame, NO_EFFECT};
use moli_core::{DeviceId, Value};
use moli_runtime::{BoxFuture, CommandRequest, Driver, DriverCtx};
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, Publish, QoS};
use serde::Deserialize;
use tokio::time::Instant;

pub use catalog::{Catalog, Entry};

/// Driver configuration (`[driver.options]` in `moli.toml`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_base_topic")]
    pub base_topic: String,
    #[serde(default)]
    pub username: Option<String>,
    /// Name of the environment variable holding the password (never the
    /// password itself). Without it, the vault's `password` for this
    /// instance, if any: nothing secret in the environment, where a
    /// deployment tool printing the compose configuration would show it.
    #[serde(default)]
    pub password_env: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    /// Relays wired as triggers (a gate's contacts, a garage door): point ids
    /// such as `z2m:0xa4c138aa581f6da3/state_l1`. Each shows as an « Impulsion »
    /// order instead of an on/off state that falls back to off.
    #[serde(default)]
    pub impulse_points: Vec<String>,
    /// Friendly names Moli may command. Absent: every device. Empty: none
    /// (Moli only listens, e.g. next to another controller of the same bridge).
    #[serde(default)]
    pub writable: Option<Vec<String>>,
    /// Z2M models Moli ignores altogether (e.g. a double switch whose two
    /// buttons it cannot model yet).
    #[serde(default)]
    pub exclude_models: Vec<String>,
    /// Air conditioner (friendly name) → the sensor (friendly name) whose
    /// temperature and humidity it shows. The temperature probe of an IR
    /// controller sits in its holder, near the unit's heat: it reads several
    /// degrees high and its humidity far too low.
    #[serde(default)]
    pub climate_sensors: HashMap<String, String>,
}

fn default_host() -> String {
    "127.0.0.1".into()
}
fn default_port() -> u16 {
    1883
}
fn default_base_topic() -> String {
    "zigbee2mqtt".into()
}

#[derive(Debug)]
pub struct Z2m {
    config: Config,
}

impl Z2m {
    #[must_use]
    pub fn new(config: Config) -> Self {
        Self { config }
    }
}

impl Driver for Z2m {
    fn kind(&self) -> &'static str {
        "z2m"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(&self.config, ctx))
    }
}

/// The vault's name for the MQTT password (`moli-os secrets set <instance> password`).
const PASSWORD: &str = "password";

/// The MQTT password: the variable `password_env` names, else the vault's
/// (`vault` is only asked then), else none.
fn password(config: &Config, vault: impl FnOnce() -> Option<String>) -> anyhow::Result<String> {
    match &config.password_env {
        Some(var) => std::env::var(var).with_context(|| format!("env var {var} not set")),
        None => Ok(vault().unwrap_or_default()),
    }
}

async fn run(config: &Config, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    let client_id = config
        .client_id
        .clone()
        .unwrap_or_else(|| format!("moli-os-{}", ctx.instance()));
    let mut options = MqttOptions::new(client_id, &config.host, config.port);
    options.set_keep_alive(Duration::from_secs(30));
    // `bridge/devices` grows with the network; the default 10 KiB is too small.
    options.set_max_packet_size(4 * 1024 * 1024, 256 * 1024);
    if let Some(username) = &config.username {
        let password = password(config, || ctx.secret(PASSWORD))?;
        options.set_credentials(username, password);
    }

    let (client, mut events) = AsyncClient::new(options, 64);
    let base = config.base_topic.trim_end_matches('/');
    let mut catalog = Catalog::default();
    // The groups (`bridge/groups`), rebuilt whenever groups or devices change.
    let mut groups = Groups::default();
    // Devices already queued for a read during this run, and the queue
    // itself: reads are paced so they never crowd the MQTT channel or the
    // Zigbee network (and commands always find room).
    let mut read_done = HashSet::new();
    let mut reads: VecDeque<(String, String)> = VecDeque::new();
    let mut pacer = tokio::time::interval(READ_PACE);
    pacer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Until the broker accepts us, a command would only wait in the client's
    // queue, acknowledged, and be lost (or sent much later): refuse it.
    // Any poll error ends the run, so the flag never outlives a connection.
    let mut connected = false;
    // The lamps playing the flame, and when each takes its next fade.
    let mut flames: Flames = HashMap::new();
    let mut flicker = tokio::time::interval(FLAME_TICK);
    flicker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            event = events.poll() => match event.context("mqtt connection")? {
                Event::Incoming(Packet::ConnAck(_)) => {
                    connected = true;
                    client.try_subscribe(format!("{base}/#"), QoS::AtLeastOnce)?;
                    tracing::info!(instance = %ctx.instance(), "connected to mqtt");
                    ctx.ready();
                }
                Event::Incoming(Packet::Publish(publish)) => {
                    let reloaded =
                        on_publish(ctx, config, base, &mut catalog, &mut groups, &mut flames, &publish);
                    if reloaded {
                        queue_reads(base, &catalog, &mut read_done, &mut reads);
                        resume_flames(ctx, &catalog, &mut flames);
                    }
                }
                _ => {}
            },
            _ = pacer.tick(), if !reads.is_empty() => {
                if let Some((topic, payload)) = reads.pop_front()
                    && client.try_publish(&topic, QoS::AtMostOnce, false, payload.clone()).is_err()
                {
                    reads.push_front((topic, payload));
                }
            },
            _ = flicker.tick(), if connected && !flames.is_empty() => {
                play_flames(ctx, &client, base, &catalog, &mut flames, Instant::now());
            },
            command = ctx.next_command() => match command {
                Some(command) if !connected => command.reply(Err(UNREACHABLE.into())),
                Some(command) => {
                    on_command(
                        ctx,
                        &client,
                        base,
                        &catalog,
                        &groups,
                        &mut flames,
                        config.writable.as_deref(),
                        command,
                    );
                }
                None => return Ok(()),
            },
        }
    }
}

/// Handles one message. Returns `true` when the catalog was reloaded.
fn on_publish(
    ctx: &DriverCtx,
    config: &Config,
    base: &str,
    catalog: &mut Catalog,
    groups: &mut Groups,
    flames: &mut Flames,
    publish: &Publish,
) -> bool {
    let Some(rest) = publish
        .topic
        .strip_prefix(base)
        .and_then(|t| t.strip_prefix('/'))
    else {
        return false;
    };
    if rest == "bridge/devices" {
        return match Catalog::with_impulses(
            ctx.instance(),
            &publish.payload,
            &config.impulse_points,
            &config.exclude_models,
        ) {
            Ok(fresh) => {
                apply_catalog(ctx, catalog, groups, fresh);
                refresh_groups(ctx, catalog, groups);
                for (clim, sensor) in &config.climate_sensors {
                    lend(ctx, catalog, clim, sensor);
                }
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "invalid bridge/devices payload");
                false
            }
        };
    }
    if rest == "bridge/groups" {
        groups.raw = Some(publish.payload.to_vec());
        refresh_groups(ctx, catalog, groups);
        return false;
    }
    if rest.starts_with("bridge/") || is_request(rest) {
        return false;
    }
    if let Some(name) = rest.strip_suffix("/availability") {
        if let Some(entry) = catalog.by_name(name) {
            let online = parse_online(&publish.payload);
            ctx.set_availability(&entry.device.id, online);
            // Cut at the wall: nothing left to animate.
            if !online && flames.remove(&entry.device.id).is_some() {
                ctx.set_state(&entry.device.id, "effect", Value::from(NO_EFFECT));
            }
        }
        return false;
    }
    let Some(entry) = catalog.by_name(rest) else {
        // A group's own state (Zigbee2MQTT computes it from its orders).
        if let Some(group) = groups.list.iter().find(|g| g.name == rest)
            && let Ok(serde_json::Value::Object(payload)) = serde_json::from_slice(&publish.payload)
        {
            for (key, value) in group.decode(&payload) {
                ctx.set_state(&group.device.id, &key, value);
            }
        }
        return false;
    };
    if let Ok(serde_json::Value::Object(payload)) = serde_json::from_slice(&publish.payload) {
        let id = &entry.device.id;
        let playing = flames
            .get_mut(id)
            .map(|p| p.heard = Instant::now())
            .is_some();
        // The mode a button says it is in: this message's, else the last one
        // known. Unknown: nothing is held back (#214).
        let event_mode = match payload
            .get("operation_mode")
            .and_then(serde_json::Value::as_str)
        {
            Some(mode) => mode == "event",
            None => ctx.current(id, "operation_mode") == Some(Value::from("event")),
        };
        let borrows = config.climate_sensors.contains_key(&entry.friendly_name);
        for (key, value) in entry.decode(&payload) {
            if borrows && BORROWED.contains(&&*key) {
                continue; // the controller's own probe is not trusted
            }
            // The lamp knows nothing of the flame: what plays is ours to say.
            if entry.flame && &*key == "effect" {
                continue;
            }
            // The fades of the flame are not what the person chose: the level
            // and the colour on record stay theirs.
            if playing && is_look(&key) {
                continue;
            }
            // Switched off some other way (its own button): the flame is over.
            if playing && &*key == "state" && value == Value::Bool(false) {
                flames.remove(id);
                ctx.set_state(id, "effect", Value::from(NO_EFFECT));
            }
            // A press is an occurrence: told every time, even the same twice.
            // Not a retained one, replayed by the broker when Moli connects:
            // an old press would set off an automation (as with Hue).
            if entry.device.point(&key).is_some_and(catalog::is_press) {
                // Some Tuya buttons in `event` mode follow a press with the
                // command they would send in `command` mode (`double` then
                // `on`, `hold` then `off`): no press, nothing to show (#214).
                if event_mode && matches!(&value, Value::Text(a) if catalog::is_command_action(a)) {
                    tracing::debug!(device = %id, action = ?value, "command-mode action from a button in event mode ignored");
                    continue;
                }
                if !publish.retain {
                    ctx.pulse_state(id, &key, value);
                }
                continue;
            }
            ctx.set_state(id, &key, value);
        }
        for (clim, sensor) in &config.climate_sensors {
            if *clim == entry.friendly_name || *sensor == entry.friendly_name {
                lend(ctx, catalog, clim, sensor);
            }
        }
    } else {
        tracing::debug!(topic = %publish.topic, "non-object state payload ignored");
    }
    false
}

/// What an air conditioner takes from its room sensor (`climate_sensors`).
const BORROWED: [&str; 3] = ["temperature", "local_temperature", "humidity"];

/// Copies the sensor's last temperature and humidity onto the air conditioner.
fn lend(ctx: &DriverCtx, catalog: &Catalog, clim: &str, sensor: &str) {
    let (Some(clim), Some(sensor)) = (catalog.by_name(clim), catalog.by_name(sensor)) else {
        return;
    };
    for (own, from) in [
        ("temperature", "temperature"),
        ("local_temperature", "temperature"),
        ("humidity", "humidity"),
    ] {
        if let Some(value) = ctx.current(&sensor.device.id, from) {
            ctx.set_state(&clim.device.id, own, value);
        }
    }
}

/// Z2M does not replay known states to new subscribers. Listening
/// (mains-powered) devices are asked once per run; sleepy ones are covered
/// by the hub's state cache until they report.
fn queue_reads(
    base: &str,
    catalog: &Catalog,
    done: &mut HashSet<String>,
    reads: &mut VecDeque<(String, String)>,
) {
    for entry in catalog.entries() {
        if let Some(request) = entry.read_request()
            && done.insert(entry.ieee.clone())
        {
            let topic = format!("{base}/{}/get", entry.friendly_name);
            reads.push_back((topic, request.to_string()));
        }
    }
}

/// One device read every half second.
const READ_PACE: Duration = Duration::from_millis(500);

/// Answer to a command received while the broker is not connected.
const UNREACHABLE: &str = "broker injoignable";

/// Answer to a command on a device outside the `writable` list.
const READ_ONLY: &str = "appareil en lecture seule (options.writable)";

fn is_writable(writable: Option<&[String]>, friendly_name: &str) -> bool {
    writable.is_none_or(|names| names.iter().any(|n| n == friendly_name))
}

/// Our own (and others') requests to Z2M echo back through `#`.
fn is_request(rest: &str) -> bool {
    rest.ends_with("/set")
        || rest.ends_with("/get")
        || rest.contains("/set/")
        || rest.contains("/get/")
}

/// Availability is `{"state":"online"}` (Z2M ≥ 1.29) or plain `online`.
fn parse_online(payload: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Availability {
        state: String,
    }
    serde_json::from_slice::<Availability>(payload).map_or_else(
        |_| String::from_utf8_lossy(payload).trim().to_owned(),
        |a| a.state,
    ) == "online"
}

fn apply_catalog(ctx: &DriverCtx, current: &mut Catalog, groups: &Groups, fresh: Catalog) {
    // The groups are kept here; `refresh_groups` follows with the new catalog.
    let keep: Vec<DeviceId> = fresh
        .entries()
        .map(|e| e.device.id.clone())
        .chain(groups.list.iter().map(|g| g.device.id.clone()))
        .collect();
    for id in ctx.devices() {
        if !keep.contains(&id) {
            ctx.remove_device(&id);
        }
    }
    for entry in fresh.entries() {
        ctx.upsert_device(entry.device.clone());
    }
    tracing::info!(devices = fresh.len(), "zigbee catalog loaded");
    *current = fresh;
}

/// The groups of the bridge: the last `bridge/groups` payload, and the groups
/// it gives with the devices known.
#[derive(Default)]
struct Groups {
    raw: Option<Vec<u8>>,
    list: Vec<groups::Group>,
}

/// Rebuilds the groups (devices `z2m:group-<id>`) from the last
/// `bridge/groups`, against the devices known now.
fn refresh_groups(ctx: &DriverCtx, catalog: &Catalog, groups: &mut Groups) {
    let Some(raw) = &groups.raw else {
        return;
    };
    if catalog.is_empty() {
        return;
    }
    let fresh = match groups::from_bridge_groups(ctx.instance(), raw, catalog) {
        Ok(fresh) => fresh,
        Err(e) => {
            tracing::warn!(error = %e, "invalid bridge/groups payload");
            return;
        }
    };
    for old in &groups.list {
        if !fresh.iter().any(|g| g.device.id == old.device.id) {
            ctx.remove_device(&old.device.id);
        }
    }
    for group in &fresh {
        ctx.upsert_device(group.device.clone());
        ctx.set_availability(&group.device.id, true);
    }
    if !fresh.is_empty() {
        tracing::info!(groups = fresh.len(), "zigbee groups loaded");
    }
    groups.list = fresh;
}

/// The lamps playing the flame.
type Flames = HashMap<DeviceId, Playing>;

/// One lamp playing the flame.
struct Playing {
    flame: Flame,
    /// When its next fade is due.
    due: Instant,
    /// When the lamp last said anything. Z2M publishes its state after each
    /// order it took: one that stays silent is unplugged or cut at the wall.
    heard: Instant,
}

impl Playing {
    fn new(flame: Flame, due: Instant) -> Self {
        Self {
            flame,
            due,
            heard: Instant::now(),
        }
    }
}

/// A lamp silent for this long no longer gets fades. Z2M keeps every order to
/// a lamp that does not answer and tries them one by one, ten seconds each:
/// a flame left to itself fills that queue for days, and the lamp plays it
/// all when it comes back. Z2M only says a lamp is gone when its
/// `availability` is on, which it is not by default.
const FLAME_SILENCE: Duration = Duration::from_secs(60);

/// How often due flames are looked for (a fade lasts one to two seconds).
const FLAME_TICK: Duration = Duration::from_millis(250);

/// The lamp's own colour loop (Zigbee), and the order that ends it.
const COLORLOOP: &str = "colorloop";
const STOP_COLORLOOP: &str = "stop_colorloop";

/// The level a flame moves around when the lamp never said its own.
const FLAME_BASE: f64 = 30.0;

/// What a flame changes on a lamp: its level and its colour.
fn is_look(key: &str) -> bool {
    key == "brightness" || key == "color_temp" || key == "color" || key.starts_with("color.")
}

/// A seed that differs from one lamp and one start to the next.
fn flame_seed(id: &DeviceId) -> u64 {
    use std::hash::{BuildHasher as _, RandomState};
    RandomState::new().hash_one(id)
}

/// Sends its next fade to every lamp whose time has come; the flame of a lamp
/// that no longer answers is over.
fn play_flames(
    ctx: &DriverCtx,
    client: &AsyncClient,
    base: &str,
    catalog: &Catalog,
    flames: &mut Flames,
    now: Instant,
) {
    flames.retain(|id, playing| {
        let Some(entry) = catalog.by_id(id).filter(|e| e.flame) else {
            return false;
        };
        if now.saturating_duration_since(playing.heard) > FLAME_SILENCE {
            tracing::info!(device = %id, "the lamp no longer answers: its flame stops");
            ctx.set_state(id, "effect", Value::from(NO_EFFECT));
            return false;
        }
        if playing.due <= now {
            let fade = playing.flame.frame();
            let topic = format!("{base}/{}/set", entry.friendly_name);
            let payload = entry.flame_frame(&fade, false).to_string();
            // A full channel: this fade is skipped, never queued behind orders.
            let _ = client.try_publish(topic, QoS::AtMostOnce, false, payload);
            playing.due = now + fade.period();
        }
        true
    });
}

/// After a restart (or a new catalog), the lamps on record as playing the
/// flame play it again; one that is off by now is on record as stopped.
fn resume_flames(ctx: &DriverCtx, catalog: &Catalog, flames: &mut Flames) {
    for entry in catalog.entries().filter(|e| e.flame) {
        let id = &entry.device.id;
        if flames.contains_key(id) || ctx.current(id, "effect") != Some(Value::from(FLAME)) {
            continue;
        }
        if ctx.current(id, "state") == Some(Value::Bool(true)) {
            let level = ctx.current(id, "brightness").and_then(|v| v.as_f64());
            let flame = Flame::new(level.unwrap_or(FLAME_BASE), flame_seed(id));
            flames.insert(id.clone(), Playing::new(flame, Instant::now()));
        } else {
            ctx.set_state(id, "effect", Value::from(NO_EFFECT));
        }
    }
}

/// An order to a lamp that can play the flame. Returns the payload to send
/// to the lamp, or `None` when the order is fully handled here.
fn flame_order(
    ctx: &DriverCtx,
    entry: &Entry,
    flames: &mut Flames,
    key: &str,
    value: &Value,
) -> Option<serde_json::Value> {
    let id = &entry.device.id;
    let text = match value {
        Value::Text(t) => Some(&**t),
        _ => None,
    };
    match (key, text) {
        ("effect", Some(FLAME)) => {
            if flames.contains_key(id) {
                return None;
            }
            let level = ctx.current(id, "brightness").and_then(|v| v.as_f64());
            let mut flame = Flame::new(level.unwrap_or(FLAME_BASE), flame_seed(id));
            let first = flame.frame();
            let due = Instant::now() + first.period();
            flames.insert(id.clone(), Playing::new(flame, due));
            ctx.set_state(id, "effect", Value::from(FLAME));
            Some(entry.flame_frame(&first, true))
        }
        ("effect", Some(NO_EFFECT)) => {
            let looping = ctx.current(id, "effect") == Some(Value::from(COLORLOOP));
            ctx.set_state(id, "effect", Value::from(NO_EFFECT));
            if looping {
                return Some(entry.encode("effect", &Value::from(STOP_COLORLOOP)));
            }
            flames
                .remove(id)
                .map(|playing| entry.flame_rest(playing.flame.base()))
        }
        // The slider sets the level the flame moves around.
        ("brightness", _) if flames.contains_key(id) => {
            if let Some((playing, level)) = flames.get_mut(id).zip(value.as_f64()) {
                playing.flame.set_base(level);
                playing.due = Instant::now();
            }
            ctx.set_state(id, "brightness", value.clone());
            None
        }
        _ => {
            // Another look, another animation or switched off: the flame is over.
            let off = key == "state" && *value == Value::Bool(false);
            if (off || is_look(key) || key == "effect") && flames.remove(id).is_some() {
                ctx.set_state(id, "effect", Value::from(NO_EFFECT));
            }
            // The lamp's own colour loop goes on until told to stop, and the
            // lamp never says it plays it: the driver keeps that on record,
            // so that whoever sets a look next knows to stop it first.
            match (key, text) {
                ("effect", Some(COLORLOOP)) => {
                    ctx.set_state(id, "effect", Value::from(COLORLOOP));
                }
                ("effect", Some(STOP_COLORLOOP)) => {
                    ctx.set_state(id, "effect", Value::from(NO_EFFECT));
                }
                _ => {}
            }
            // A level is on record at once: a flame started right after it
            // (a scene sets the level, then the flame) moves around it, not
            // around the level before.
            if key == "brightness" {
                ctx.set_state(id, "brightness", value.clone());
            }
            Some(entry.encode(key, value))
        }
    }
}

fn on_command(
    ctx: &DriverCtx,
    client: &AsyncClient,
    base: &str,
    catalog: &Catalog,
    groups: &Groups,
    flames: &mut Flames,
    writable: Option<&[String]>,
    command: CommandRequest,
) {
    let Some(entry) = catalog.by_id(&command.device.id) else {
        // A group: one order, carried to all its members by the network.
        if let Some(group) = groups
            .list
            .iter()
            .find(|g| g.device.id == command.device.id)
        {
            if !is_writable(writable, &group.name) {
                return command.reply(Err(READ_ONLY.into()));
            }
            // A member playing the flame: the order goes member by member,
            // as each would take it (the flame stopped, or its level moved),
            // or the next fade would undo it.
            let members: Vec<&Entry> = group
                .device
                .members
                .iter()
                .filter_map(|m| catalog.by_id(m))
                .collect();
            if members.iter().any(|m| flames.contains_key(&m.device.id)) {
                let mut result = Ok(());
                for member in members {
                    let sent = to_bulb(
                        ctx,
                        client,
                        base,
                        member,
                        flames,
                        &command.key,
                        &command.value,
                    );
                    if result.is_ok() {
                        result = sent;
                    }
                }
                return command.reply(result);
            }
            let payload = group.encode(&command.key, &command.value).to_string();
            let topic = format!("{base}/{}/set", group.name);
            tracing::debug!(%topic, %payload, "publish group command");
            let result = client
                .try_publish(topic, QoS::AtLeastOnce, false, payload)
                .map_err(|e| format!("mqtt publish failed: {e}"));
            return command.reply(result);
        }
        command.reply(Err("device no longer known to zigbee2mqtt".into()));
        return;
    };
    if !is_writable(writable, &entry.friendly_name) {
        command.reply(Err(READ_ONLY.into()));
        return;
    }
    let result = to_bulb(
        ctx,
        client,
        base,
        entry,
        flames,
        &command.key,
        &command.value,
    );
    command.reply(result);
}

/// Publishes an order to one device, the flame (when it can play one)
/// taking its part.
fn to_bulb(
    ctx: &DriverCtx,
    client: &AsyncClient,
    base: &str,
    entry: &Entry,
    flames: &mut Flames,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    let mode = match ctx.current(&entry.device.id, "mode") {
        Some(Value::Text(mode)) => Some(mode),
        _ => None,
    };
    let payload = if let Some(moli) = entry.encode_moli(key, value, mode.as_deref()) {
        moli?.to_string()
    } else if entry.flame {
        match flame_order(ctx, entry, flames, key, value) {
            Some(payload) => payload.to_string(),
            None => return Ok(()),
        }
    } else {
        entry.encode(key, value).to_string()
    };
    let topic = format!("{base}/{}/set", entry.friendly_name);
    tracing::debug!(%topic, %payload, "publish command");
    client
        .try_publish(topic, QoS::AtLeastOnce, false, payload)
        .map_err(|e| format!("mqtt publish failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_comes_from_the_variable_else_the_vault() {
        let config = |env: Option<&str>| -> Config {
            serde_json::from_value(serde_json::json!({ "password_env": env })).unwrap()
        };
        // No variable named: the vault's, or none.
        assert_eq!(
            password(&config(None), || Some("coffre".into())).unwrap(),
            "coffre"
        );
        assert_eq!(password(&config(None), || None).unwrap(), "");
        // A variable named but missing is an error, never the vault behind it.
        let missing = config(Some("MOLI_Z2M_TEST_ABSENT"));
        assert!(password(&missing, || Some("coffre".into())).is_err());
    }

    #[test]
    fn writable_list() {
        let names = ["lamp".to_owned()];
        assert!(is_writable(None, "any"));
        assert!(is_writable(Some(&names), "lamp"));
        assert!(!is_writable(Some(&names), "other"));
        assert!(!is_writable(Some(&[]), "lamp"));
    }

    #[test]
    fn climate_sensors_are_read_from_the_config() {
        let config: Config = toml_like(r#"{"climate_sensors": {"Clim": "Capteur"}}"#);
        assert_eq!(config.climate_sensors["Clim"], "Capteur");
        assert!(toml_like("{}").climate_sensors.is_empty());
    }

    #[test]
    fn availability_formats() {
        assert!(parse_online(br#"{"state":"online"}"#));
        assert!(!parse_online(br#"{"state":"offline"}"#));
        assert!(parse_online(b"online"));
        assert!(!parse_online(b"offline"));
    }

    #[test]
    fn requests_are_not_states() {
        assert!(is_request("lamp/set"));
        assert!(is_request("lamp/set/state"));
        assert!(is_request("lamp/get"));
        assert!(!is_request("salon/lamp"));
    }

    #[test]
    fn config_defaults() {
        let config: Config = toml_like("{}");
        assert_eq!(config.host, "127.0.0.1");
        assert_eq!(config.port, 1883);
        assert_eq!(config.base_topic, "zigbee2mqtt");
    }

    fn toml_like(json: &str) -> Config {
        serde_json::from_str(json).unwrap()
    }

    /// Plays MQTT messages through `on_publish`, as the broker would.
    struct Replay(Vec<Publish>);

    impl Driver for Replay {
        fn kind(&self) -> &'static str {
            "z2m"
        }

        fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                let config = toml_like("{}");
                let (mut catalog, mut flames) = (Catalog::default(), Flames::new());
                let mut groups = Groups::default();
                ctx.ready();
                for publish in &self.0 {
                    on_publish(
                        ctx,
                        &config,
                        "zigbee2mqtt",
                        &mut catalog,
                        &mut groups,
                        &mut flames,
                        publish,
                    );
                }
                ctx.cancelled().await;
                Ok(())
            })
        }
    }

    const SWITCH: &str = "0x00124b000000000c";

    fn message(topic: &str, payload: &str, retained: bool) -> Publish {
        let mut publish = Publish::new(
            format!("zigbee2mqtt/{topic}"),
            QoS::AtMostOnce,
            payload.to_owned(),
        );
        publish.retain = retained;
        publish
    }

    /// The presses the hub hands on for the switch's `action`, after `messages`.
    async fn presses(messages: Vec<Publish>) -> Vec<String> {
        presses_of(SWITCH, messages).await
    }

    /// The presses the hub hands on for `device`'s `action`, after `messages`.
    async fn presses_of(device: &str, messages: Vec<Publish>) -> Vec<String> {
        let hub = moli_runtime::Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let mut events = hub.subscribe();
        let mut all = vec![message(
            "bridge/devices",
            include_str!("../../../integrations/z2m/fixtures/bridge_devices.json"),
            true,
        )];
        all.extend(messages);
        let cancel = tokio_util::sync::CancellationToken::new();
        moli_runtime::spawn_driver(
            &hub,
            "z2m".into(),
            std::sync::Arc::new(Replay(all)),
            cancel.clone(),
        );
        let mut out = Vec::new();
        let point = moli_core::PointId::new(&DeviceId::new(&"z2m".into(), device), "action");
        while let Ok(Ok(event)) =
            tokio::time::timeout(Duration::from_millis(300), events.recv()).await
        {
            if let moli_core::Event::State {
                point: p,
                value,
                pulse,
                ..
            } = event
                && p == point
            {
                assert!(pulse, "a press is an occurrence");
                out.push(match value {
                    Value::Text(t) => t.to_string(),
                    other => format!("{other:?}"),
                });
            }
        }
        cancel.cancel();
        out
    }

    /// `bridge/groups` before or after `bridge/devices`: the kitchen spots'
    /// group becomes a device with its members, and its own state is read.
    #[tokio::test]
    async fn a_group_becomes_a_device_whatever_the_order() {
        for groups_first in [true, false] {
            let hub = moli_runtime::Hub::new(moli_runtime::HubOptions::default()).unwrap();
            let devices = message(
                "bridge/devices",
                include_str!("../../../integrations/z2m/fixtures/bridge_devices_lights.json"),
                true,
            );
            let groups = message(
                "bridge/groups",
                include_str!("../../../integrations/z2m/fixtures/bridge_groups.json"),
                true,
            );
            let mut all = if groups_first {
                vec![groups, devices]
            } else {
                vec![devices, groups]
            };
            all.push(message(
                "Spots cuisine",
                r#"{"state":"ON","brightness":127}"#,
                false,
            ));
            let cancel = tokio_util::sync::CancellationToken::new();
            moli_runtime::spawn_driver(
                &hub,
                "z2m".into(),
                std::sync::Arc::new(Replay(all)),
                cancel.clone(),
            );
            let id = DeviceId::from("z2m:group-1");
            let mut view = None;
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_millis(20)).await;
                view = hub.device(&id).filter(|v| v.state.contains_key("state"));
                if view.is_some() {
                    break;
                }
            }
            let view = view.expect("the group's device, with its state");
            assert_eq!(view.device.members.len(), 3, "groups first: {groups_first}");
            assert_eq!(view.state["state"].value, Value::Bool(true));
            assert!(
                hub.device(&DeviceId::from("z2m:group-4")).is_none(),
                "a path is no group"
            );
            cancel.cancel();
        }
    }

    /// Takes the hub's orders as the driver does, and keeps what it would
    /// publish (topic, payload), the broker never reached.
    struct Rig(std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>);

    impl Driver for Rig {
        fn kind(&self) -> &'static str {
            "z2m"
        }

        fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                let config = toml_like("{}");
                let (client, mut events) =
                    AsyncClient::new(MqttOptions::new("rig", "localhost", 1883), 64);
                let (mut catalog, mut flames) = (Catalog::default(), Flames::new());
                let mut groups = Groups::default();
                for publish in [
                    message(
                        "bridge/devices",
                        include_str!(
                            "../../../integrations/z2m/fixtures/bridge_devices_lights.json"
                        ),
                        true,
                    ),
                    message(
                        "bridge/groups",
                        include_str!("../../../integrations/z2m/fixtures/bridge_groups.json"),
                        true,
                    ),
                ] {
                    on_publish(
                        ctx,
                        &config,
                        "zigbee2mqtt",
                        &mut catalog,
                        &mut groups,
                        &mut flames,
                        &publish,
                    );
                }
                ctx.ready();
                while let Some(command) = ctx.next_command().await {
                    on_command(
                        ctx,
                        &client,
                        "zigbee2mqtt",
                        &catalog,
                        &groups,
                        &mut flames,
                        command,
                    );
                    events.clean();
                    let mut sent = self.0.lock().unwrap();
                    for request in events.pending.drain(..) {
                        if let rumqttc::Request::Publish(p) = request {
                            sent.push((p.topic, String::from_utf8_lossy(&p.payload).into_owned()));
                        }
                    }
                }
                Ok(())
            })
        }
    }

    /// While a spot plays the flame, an order to its group goes spot by spot
    /// (the flame stopped by it), or the next fade would undo it (#413).
    #[tokio::test]
    async fn a_group_order_goes_member_by_member_while_a_flame_plays() {
        use moli_core::{Origin, PointId};
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let hub = moli_runtime::Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        moli_runtime::spawn_driver(
            &hub,
            "z2m".into(),
            std::sync::Arc::new(Rig(sent.clone())),
            cancel.clone(),
        );
        for _ in 0..100 {
            if hub.device(&DeviceId::from("z2m:group-1")).is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // The driver answers the order before it hands over what it
        // published (`Rig` keeps it after `on_command`): wait for `n`
        // messages, two seconds at most, rather than for a fixed time.
        let topics = |n: usize| {
            let sent = sent.clone();
            async move {
                for _ in 0..200 {
                    if sent.lock().unwrap().len() >= n {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                sent.lock()
                    .unwrap()
                    .drain(..)
                    .map(|(t, _)| t)
                    .collect::<Vec<String>>()
            }
        };
        let order = |point: &str, value: Value| {
            let hub = hub.clone();
            let point = PointId::from(point.to_owned());
            async move {
                hub.command(&point, value, Origin::System, None)
                    .await
                    .unwrap();
            }
        };
        // No flame: one message, to the group.
        order("z2m:group-1/state", Value::Bool(true)).await;
        assert_eq!(topics(1).await, ["zigbee2mqtt/Spots cuisine/set"]);
        // A spot plays the flame: switching the group off reaches each spot,
        // and stops the flame.
        order("z2m:0x00124b00000001a1/effect", Value::from(FLAME)).await;
        // What one order publishes is kept at once: its first message is
        // all of them.
        topics(1).await;
        order("z2m:group-1/state", Value::Bool(false)).await;
        assert_eq!(
            topics(3).await,
            [
                "zigbee2mqtt/Spot 1/set",
                "zigbee2mqtt/Spot 2/set",
                "zigbee2mqtt/Spot 3/set"
            ]
        );
        assert_eq!(
            hub.state(&PointId::from("z2m:0x00124b00000001a1/effect".to_owned()))
                .map(|s| s.value),
            Some(Value::from(NO_EFFECT))
        );
        // The flame over, the group again.
        order("z2m:group-1/state", Value::Bool(true)).await;
        assert_eq!(topics(1).await, ["zigbee2mqtt/Spots cuisine/set"]);
        cancel.cancel();
    }

    /// A spot playing the flame, a minute then a little more after its last
    /// word: whether it still plays, how many fades left, what is on record.
    struct Silence(tokio::sync::mpsc::UnboundedSender<(bool, usize, Option<Value>)>);

    impl Driver for Silence {
        fn kind(&self) -> &'static str {
            "z2m"
        }

        fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                let config = toml_like("{}");
                let (client, mut events) =
                    AsyncClient::new(MqttOptions::new("silence", "localhost", 1883), 64);
                let (mut catalog, mut flames) = (Catalog::default(), Flames::new());
                let mut groups = Groups::default();
                let devices =
                    include_str!("../../../integrations/z2m/fixtures/bridge_devices_lights.json");
                let mut hear = |ctx: &DriverCtx, catalog: &mut Catalog, flames: &mut Flames, p| {
                    on_publish(
                        ctx,
                        &config,
                        "zigbee2mqtt",
                        catalog,
                        &mut groups,
                        flames,
                        &p,
                    );
                };
                let news = message("bridge/devices", devices, true);
                hear(ctx, &mut catalog, &mut flames, news);
                ctx.ready();
                let entry = catalog.by_name("Spot 1").expect("the spot of the fixture");
                let id = entry.device.id.clone();
                flame_order(ctx, entry, &mut flames, "effect", &Value::from(FLAME));
                let start = flames[&id].heard;
                // Silent for a minute, then it answers: the minute starts again.
                flames.get_mut(&id).unwrap().heard = start.checked_sub(FLAME_SILENCE).unwrap();
                let answer = message("Spot 1", r#"{"state":"ON","brightness":80}"#, false);
                hear(ctx, &mut catalog, &mut flames, answer);
                let heard = flames[&id].heard;
                for later in [FLAME_SILENCE, FLAME_SILENCE + Duration::from_secs(1)] {
                    let now = heard + later;
                    play_flames(ctx, &client, "zigbee2mqtt", &catalog, &mut flames, now);
                    events.clean();
                    let sent = events.pending.drain(..).count();
                    let effect = ctx.current(&id, "effect");
                    let _ = self.0.send((flames.contains_key(&id), sent, effect));
                }
                while ctx.next_command().await.is_some() {}
                Ok(())
            })
        }
    }

    /// An unplugged lamp is not sent fades for ever: Z2M would keep them all.
    #[tokio::test]
    async fn the_flame_of_a_silent_lamp_stops() {
        let (told, mut said) = tokio::sync::mpsc::unbounded_channel();
        let hub = moli_runtime::Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        moli_runtime::spawn_driver(
            &hub,
            "z2m".into(),
            std::sync::Arc::new(Silence(told)),
            cancel.clone(),
        );
        let next = Duration::from_secs(5);
        let playing = tokio::time::timeout(next, said.recv()).await.unwrap();
        assert_eq!(playing, Some((true, 1, Some(Value::from(FLAME)))));
        let silent = tokio::time::timeout(next, said.recv()).await.unwrap();
        assert_eq!(silent, Some((false, 0, Some(Value::from(NO_EFFECT)))));
        cancel.cancel();
    }

    /// Two identical presses in a row are two presses (#198). Real frames of an
    /// Aqara WXKG06LM: Z2M sends the battery and the rest with each press.
    #[tokio::test]
    async fn the_same_press_twice_is_two_presses() {
        let press = |action: &str| {
            let frame = format!(
                r#"{{"action":"{action}","battery":100,"device_temperature":26,"linkquality":156,"power_outage_count":12,"voltage":3045}}"#
            );
            message(SWITCH, &frame, false)
        };
        let got = presses(vec![
            press("single"),
            press("single"),
            press("double"),
            press("double"),
            press("hold"),
        ])
        .await;
        assert_eq!(got, ["single", "single", "double", "double", "hold"]);
    }

    /// A retained press, replayed by the broker when Moli connects, is an old one:
    /// it sets off nothing. An empty `action` (Z2M clears it) is no press.
    #[tokio::test]
    async fn neither_a_retained_press_nor_an_empty_one_is_a_press() {
        let got = presses(vec![
            message(SWITCH, r#"{"action":"single","battery":100}"#, true),
            message(SWITCH, r#"{"action":"","battery":100}"#, false),
            message(SWITCH, r#"{"battery":99}"#, false),
        ])
        .await;
        assert!(got.is_empty(), "{got:?}");
    }

    /// A Tuya ZG-101ZL (TS004F) in the fixture: it exposes `operation_mode`.
    const BUTTON: &str = "0x00124b000000000d";

    /// Real frames of a Moes ERS-10TZBVB-AA (HOBEIAN ZG-101ZL) in `event` mode:
    /// each press is followed ~250 ms later by its `command`-mode action (#214).
    fn tuya(action: Option<&str>, mode: Option<&str>) -> Publish {
        let mut frame = serde_json::json!({ "battery": 100, "linkquality": 184, "voltage": 2800 });
        if let Some(action) = action {
            frame["action"] = action.into();
        }
        if let Some(mode) = mode {
            frame["operation_mode"] = mode.into();
        }
        message(BUTTON, &frame.to_string(), false)
    }

    #[tokio::test]
    async fn in_event_mode_the_command_actions_that_follow_a_press_are_no_press() {
        let event = Some("event");
        let got = presses_of(
            BUTTON,
            vec![
                tuya(Some("single"), event),
                tuya(None, event),
                tuya(Some("double"), event),
                tuya(Some("on"), event),
                tuya(Some("hold"), event),
                tuya(Some("off"), event),
                tuya(Some("brightness_step_up"), event),
            ],
        )
        .await;
        assert_eq!(got, ["single", "double", "hold"]);
    }

    /// The mode known from an earlier message holds for one that does not say it.
    #[tokio::test]
    async fn the_last_known_mode_holds() {
        let got = presses_of(
            BUTTON,
            vec![
                tuya(None, Some("event")),
                tuya(Some("double"), None),
                tuya(Some("on"), None),
            ],
        )
        .await;
        assert_eq!(got, ["double"]);
    }

    /// Mode unknown, or `command`: nothing is held back.
    #[tokio::test]
    async fn without_event_mode_every_action_is_a_press() {
        let unknown = presses_of(
            BUTTON,
            vec![tuya(Some("double"), None), tuya(Some("on"), None)],
        )
        .await;
        assert_eq!(unknown, ["double", "on"]);
        let command = Some("command");
        let got = presses_of(
            BUTTON,
            vec![tuya(Some("on"), command), tuya(Some("off"), command)],
        )
        .await;
        assert_eq!(got, ["on", "off"]);
    }
}
