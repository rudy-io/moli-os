//! Philips Hue lamps over Bluetooth, 100 % local: no Bridge, no account.
//!
//! One instance runs every Hue lamp paired with this machine. The Bluetooth
//! itself is `BlueZ`'s, reached on the system D-Bus: pairing is done once with
//! its own tools, never here. A lamp is known by its Bluetooth address.
//!
//! A lamp reports each of its changes, so its state is not polled: the driver
//! keeps a connection to each lamp, and takes it back when it is lost.
//!
//! Split in three: `proto` (what a lamp says and takes, no connection),
//! `bluez` (the D-Bus calls), and the loop below.

mod bluez;
mod proto;

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context as _, bail};
use futures::future::BoxFuture as Work;
use futures::{FutureExt as _, StreamExt as _};
use moli_core::{Access, Device, DeviceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_runtime::{BoxFuture, CommandRequest, Driver, DriverCtx};
use serde::Deserialize;
use tokio::time::Instant;
use tokio_stream::StreamMap;
use zbus::{Connection, MessageStream, message::Sequence};

use bluez::{Bluez, Change, Joined};
use proto::{State, Tint};

/// The wait before a lamp just lost, or whose connection just failed, is
/// tried again: the first attempt often fails. Twice as long each time…
const RETRY: Duration = Duration::from_millis(500);
/// …up to this, for a lamp cut at the wall.
const RETRY_MAX: Duration = Duration::from_secs(60);
/// Lamps paired or forgotten since are looked for this often.
const REFRESH: Duration = Duration::from_secs(60);
/// A lamp reports the levels it passes through while it fades. Only what it
/// says last is published, once it has been quiet for this long.
const SETTLE: Duration = Duration::from_millis(600);
/// What a lamp may say while an answer is awaited from it: a few reports in
/// practice. Beyond, the driver starts afresh rather than miss one.
const MAX_HELD: usize = 256;
/// Kept from the hub's wait for an answer to arrive in time.
const MARGIN: Duration = Duration::from_millis(200);

/// No option: the lamps are those paired with this machine.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {}

#[derive(Debug)]
pub struct HueBt;

impl HueBt {
    /// # Errors
    /// None: the signature every driver has.
    pub fn new(_: Config) -> anyhow::Result<Self> {
        Ok(Self)
    }
}

impl Driver for HueBt {
    fn kind(&self) -> &'static str {
        "hue-bt"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let bus = Connection::system()
                .await
                .with_context(|| moli_i18n::tr!("pilotes.hue_bt.sans_dbus"))?;
            run(Bluez(bus), ctx).await
        })
    }
}

/// Whether a lamp is connected.
#[derive(Debug, PartialEq, Eq)]
enum Link {
    Down { retry: Instant },
    Joining,
    Up { state_at: String },
}

#[derive(Debug)]
struct Lamp {
    id: DeviceId,
    name: String,
    link: Link,
    /// What is announced while an answer is awaited from it, to be put in
    /// order with that answer.
    held: Option<Vec<(Sequence, Change)>>,
    /// The wait after the next failure.
    wait: Duration,
    state: State,
    whites: Option<proto::Whites>,
    /// When its state is published: it is changing.
    settles: Option<Instant>,
}

impl Lamp {
    fn down(&mut self, ctx: &DriverCtx) {
        ctx.set_availability(&self.id, false);
        self.settles = None;
        self.link = Link::Down {
            retry: Instant::now() + self.wait,
        };
        self.wait = (self.wait * 2).min(RETRY_MAX);
    }

    fn up(&mut self, joined: Joined, ctx: &DriverCtx) {
        ctx.upsert_device(self.device(&joined, ctx));
        self.whites = joined.whites;
        self.state = joined.state;
        self.wait = RETRY;
        self.link = Link::Up {
            state_at: joined.state_at,
        };
        self.publish(self.state, ctx);
        ctx.set_availability(&self.id, true);
    }

    /// Publishes what `state` says. A point the lamp does not have is not in
    /// its device: the hub ignores its value.
    fn publish(&self, state: State, ctx: &DriverCtx) {
        let set = |key, value| ctx.set_state(&self.id, key, value);
        if let Some(on) = state.on {
            set("on", Value::Bool(on));
        }
        if let Some(percent) = state.percent() {
            set("brightness", Value::Int(i64::from(percent)));
        }
        if let Some(tint) = state.tint {
            // Null while it shows a colour, as the other lights do.
            let white = tint.kelvin().map(|k| Value::Int(i64::from(k)));
            set("color_temp", white.unwrap_or(Value::Null));
            if let Some(hex) = tint.hex() {
                set("color", Value::from(hex.as_str()));
            }
        }
    }

    /// The end of an order: taken by the lamp then, or not.
    fn finish_order(&mut self, taken: Option<(State, Sequence)>, ctx: &DriverCtx) {
        let held = self.held.take().unwrap_or_default();
        let mut held = held.into_iter().peekable();
        while let Some((_, older)) = held.next_if(|h| taken.is_some_and(|(_, at)| h.0 < at)) {
            self.on_change(older, ctx);
        }
        if let Some((state, _)) = taken {
            self.state.update(state);
            self.publish(state, ctx);
        }
        for (_, newer) in held {
            self.on_change(newer, ctx);
        }
    }

    /// What BlueZ announces of it.
    fn on_change(&mut self, change: Change, ctx: &DriverCtx) {
        match (change, &self.link) {
            (Change::Connected(false), Link::Up { .. }) => {
                tracing::info!(instance = %ctx.instance(), lamp = %self.id, "hue lamp lost");
                self.down(ctx);
            }
            // By another program, or late: no need to wait.
            (Change::Connected(true), Link::Down { .. }) => {
                self.link = Link::Down {
                    retry: Instant::now(),
                };
            }
            (Change::Value(object, bytes), Link::Up { state_at }) if object == *state_at => {
                if let Some(state) = State::read(&bytes) {
                    self.on_report(state, ctx);
                } else {
                    tracing::debug!(lamp = %self.id, ?bytes, "hue report not understood");
                }
            }
            _ => {}
        }
    }

    /// A report of its state. On and off is said at once, the rest once it
    /// has settled.
    fn on_report(&mut self, state: State, ctx: &DriverCtx) {
        self.state.update(state);
        self.settles = Some(Instant::now() + SETTLE);
        if let Some(on) = state.on {
            ctx.set_state(&self.id, "on", Value::Bool(on));
        }
    }

    fn device(&self, joined: &Joined, ctx: &DriverCtx) -> Device {
        let mut points = vec![spec(
            "on",
            &moli_i18n::tr!("pilotes.hue_bt.allumee"),
            Kind::Binary,
            None,
            Semantic::OnOff,
        )];
        if joined.dims {
            points.push(spec(
                "brightness",
                &moli_i18n::tr!("pilotes.hue_bt.luminosite"),
                range(1, 100),
                Some(Unit::Percent),
                Semantic::Brightness,
            ));
        }
        if let Some(whites) = joined.whites {
            let (min, max) = whites.kelvins();
            points.push(spec(
                "color_temp",
                &moli_i18n::tr!("pilotes.hue_bt.temperature_couleur"),
                range(min, max),
                Unit::parse("K"),
                Semantic::ColorTemp,
            ));
        }
        if joined.colors {
            points.push(spec(
                "color",
                &moli_i18n::tr!("pilotes.hue_bt.couleur"),
                Kind::Text,
                None,
                Semantic::Color,
            ));
        }
        Device {
            id: self.id.clone(),
            instance: ctx.instance().clone(),
            native_name: self.name.as_str().into(),
            manufacturer: Some("Philips Hue".into()),
            model: joined.model.as_deref().map(Into::into),
            description: None,
            native_room: None,
            members: Vec::new(),
            points,
        }
    }
}

fn spec(key: &str, label: &str, kind: Kind, unit: Option<Unit>, semantic: Semantic) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind,
        access: Access {
            read: true,
            write: true,
        },
        unit,
        semantic,
    }
}

fn range(min: u16, max: u16) -> Kind {
    Kind::Numeric {
        min: Some(f64::from(min)),
        max: Some(f64::from(max)),
        step: Some(1.0),
    }
}

/// What a command asks of the lamp. Setting a level, a white or a colour
/// lights it too.
fn order(key: &str, value: &Value, whites: Option<proto::Whites>) -> Result<State, String> {
    let refuse = || moli_i18n::tr!("pilotes.hue_bt.ne_se_regle_pas", point = key);
    let number = || value.as_f64().filter(|n| n.is_finite()).ok_or_else(refuse);
    let lit = State {
        on: Some(true),
        ..State::default()
    };
    let tinted = |tint: Tint| State {
        tint: Some(tint),
        ..lit
    };
    match key {
        "on" => match *value {
            Value::Bool(on) => Ok(State {
                on: Some(on),
                ..State::default()
            }),
            _ => Err(refuse()),
        },
        "brightness" => Ok(State {
            level: Some(proto::level(number()?)),
            ..lit
        }),
        "color_temp" => Ok(tinted(whites.ok_or_else(refuse)?.nearest(number()?))),
        "color" => match value {
            Value::Text(hex) => proto::color(hex).map(tinted),
            _ => None,
        }
        .ok_or_else(|| moli_i18n::tr!("pilotes.hue_bt.couleur_invalide")),
        _ => Err(refuse()),
    }
}

/// The lamps of this instance, by their object in BlueZ.
struct Lamps {
    bluez: Bluez,
    by_path: BTreeMap<String, Lamp>,
    changes: StreamMap<String, MessageStream>,
}

impl Lamps {
    /// Takes in the lamps paired since, and lets go of those no longer.
    async fn refresh(&mut self, ctx: &DriverCtx) -> anyhow::Result<()> {
        let paired = self
            .bluez
            .paired()
            .await
            .with_context(|| moli_i18n::tr!("pilotes.hue_bt.sans_bluetooth"))?;
        self.by_path.retain(|path, lamp| {
            let kept = paired.iter().any(|p| p.path == *path);
            if !kept {
                ctx.set_availability(&lamp.id, false);
                self.changes.remove(path);
            }
            kept
        });
        for lamp in paired {
            if self.by_path.contains_key(&lamp.path) {
                continue;
            }
            let changes = self.bluez.changes(&lamp.path).await?;
            self.changes.insert(lamp.path.clone(), changes);
            let native = lamp.address.replace(':', "").to_ascii_lowercase();
            self.by_path.insert(
                lamp.path,
                Lamp {
                    id: ctx.device_id(&native),
                    name: lamp.name,
                    link: Link::Down {
                        retry: Instant::now(),
                    },
                    held: None,
                    wait: RETRY,
                    state: State::default(),
                    whites: None,
                    settles: None,
                },
            );
        }
        if self.by_path.is_empty() {
            ctx.wait_for(moli_i18n::tr!("pilotes.hue_bt.aucune"));
        } else {
            ctx.ready();
        }
        Ok(())
    }

    /// The lamp to connect to next, and when.
    fn next_to_join(&mut self) -> Option<(Instant, &String, &mut Lamp)> {
        let down = self.by_path.iter_mut();
        let down = down.filter_map(|(path, lamp)| match lamp.link {
            Link::Down { retry } => Some((retry, path, lamp)),
            _ => None,
        });
        down.min_by_key(|(retry, ..)| *retry)
    }

    fn change(
        &mut self,
        path: &str,
        message: &zbus::Message,
        ctx: &DriverCtx,
    ) -> anyhow::Result<()> {
        if let Some(lamp) = self.by_path.get_mut(path)
            && let Some(change) = bluez::change(message)
        {
            match &mut lamp.held {
                Some(held) if held.len() >= MAX_HELD => {
                    bail!(moli_i18n::tr!("pilotes.hue_bt.trop_de_messages"))
                }
                Some(held) => held.push((message.recv_position(), change)),
                None => lamp.on_change(change, ctx),
            }
        }
        Ok(())
    }

    /// Takes in all that was announced before an answer just received: it is
    /// queued by then, but may not have been handled.
    fn catch_up(&mut self, ctx: &DriverCtx) -> anyhow::Result<()> {
        while let Some(Some((path, message))) = self.changes.next().now_or_never() {
            self.change(&path, &message?, ctx)?;
        }
        Ok(())
    }

    /// The order to send, if the lamp can take it now.
    fn send(&mut self, command: CommandRequest) -> Option<Work<'static, Sent>> {
        let lamp = self
            .by_path
            .iter_mut()
            .find(|(_, l)| l.id == command.device.id)
            .and_then(|(path, l)| match &l.link {
                Link::Up { state_at } => Some((path.clone(), state_at.clone(), l)),
                _ => None,
            });
        let Some((path, state_at, lamp)) = lamp else {
            command.reply(Err(moli_i18n::tr!("pilotes.hue_bt.injoignable")));
            return None;
        };
        let state = match order(&command.key, &command.value, lamp.whites) {
            Ok(state) => state,
            Err(why) => {
                command.reply_refused(why);
                return None;
            }
        };
        let deadline = Instant::from_std(command.deadline);
        let until = deadline.checked_sub(MARGIN).unwrap_or(deadline);
        let write = self.bluez.clone().write(state_at, state.bytes(), until);
        lamp.held = Some(Vec::new());
        Some(Box::pin(async move {
            let taken = write.await.map(|at| (state, at));
            (path, command, taken)
        }))
    }
}

/// An order sent: its lamp, and what the lamp took and when.
type Sent = (String, CommandRequest, anyhow::Result<(State, Sequence)>);

async fn run(bluez: Bluez, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    // Restored readings are stale until a lamp answers in this run.
    for id in ctx.known_devices() {
        ctx.set_availability(&id, false);
    }
    let mut restarts = bluez.restarts().await?;
    let mut lamps = Lamps {
        bluez,
        by_path: BTreeMap::new(),
        changes: StreamMap::new(),
    };
    lamps.refresh(ctx).await?;
    let mut refresh = Instant::now() + REFRESH;
    // One order at a time, and one connection: BlueZ makes the others fail.
    let mut sending: Option<Work<'static, Sent>> = None;
    let mut joining: Option<Work<'static, (String, anyhow::Result<Joined>)>> = None;
    loop {
        let now = Instant::now();
        let mut next = refresh;
        if joining.is_none()
            && let Some((retry, path, lamp)) = lamps.next_to_join()
        {
            if retry <= now {
                lamp.link = Link::Joining;
                lamp.held = Some(Vec::new());
                let path = path.clone();
                let join = lamps.bluez.clone().join(path.clone());
                joining = Some(Box::pin(async move { (path, join.await) }));
            } else {
                next = next.min(retry);
            }
        }
        // Not while its reports are held: it may have changed since.
        let settled = lamps.by_path.values_mut().filter(|l| l.held.is_none());
        for lamp in settled {
            match lamp.settles {
                Some(at) if at <= now => {
                    lamp.settles = None;
                    lamp.publish(lamp.state, ctx);
                }
                Some(at) => next = next.min(at),
                None => {}
            }
        }
        tokio::select! {
            Some((path, message)) = lamps.changes.next() => {
                lamps.change(&path, &message?, ctx)?;
            }
            Some(_) = restarts.next() => bail!(moli_i18n::tr!("pilotes.hue_bt.bluetooth_relance")),
            (path, command, taken) = finished(&mut sending) => {
                sending = None;
                lamps.catch_up(ctx)?;
                if let Some(lamp) = lamps.by_path.get_mut(&path) {
                    lamp.finish_order(taken.as_ref().ok().copied(), ctx);
                }
                match taken {
                    Ok(_) => command.reply(Ok(())),
                    Err(error) => {
                        tracing::warn!(point = %command.point, "hue order: {error:#}");
                        command.reply(Err(moli_i18n::tr!("pilotes.hue_bt.pas_de_reponse")));
                    }
                }
            }
            command = ctx.next_command(), if sending.is_none() => {
                let Some(command) = command else { return Ok(()) };
                sending = lamps.send(command);
            }
            (path, result) = finished(&mut joining) => {
                joining = None;
                lamps.catch_up(ctx)?;
                if let Some(lamp) = lamps.by_path.get_mut(&path) {
                    let held = lamp.held.take().unwrap_or_default();
                    match result {
                        Ok(joined) => {
                            tracing::info!(instance = %ctx.instance(), lamp = %lamp.id, "hue lamp connected");
                            let since = joined.at;
                            lamp.up(joined, ctx);
                            for (_, change) in held.into_iter().filter(|h| h.0 > since) {
                                lamp.on_change(change, ctx);
                            }
                        }
                        Err(error) => {
                            tracing::debug!(lamp = %lamp.id, "hue lamp not connected: {error:#}");
                            lamp.down(ctx);
                        }
                    }
                }
            }
            () = tokio::time::sleep_until(next) => {
                if Instant::now() >= refresh {
                    lamps.refresh(ctx).await?;
                    refresh = Instant::now() + REFRESH;
                }
            }
        }
    }
}

/// The end of the work under way; never, if there is none.
async fn finished<T>(work: &mut Option<Work<'static, T>>) -> T {
    match work {
        Some(work) => work.await,
        None => std::future::pending().await,
    }
}

#[cfg(all(test, unix))]
mod tests;
