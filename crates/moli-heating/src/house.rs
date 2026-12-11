//! The house's programmes: weeks every room keeps one of, the one they all
//! play, and the house left alone ([`House`]).
//!
//! With `[heating_house]`, Moli adds a device `chauffage:maison`:
//!
//! - `programme` (writable): the week every room plays.
//! - `today_as` (writable): `none`, or the day (`monday`…) every room plays
//!   today; back to `none` at local midnight.
//! - `system_mode` (writable): `auto` or `off`, written on every room.
//! - `away` (with `away`, a read-only point): nobody home for `away_delay`,
//!   so every room plays `away_mode` over what is chosen: the frost guard
//!   (every room, whatever its own mode) or a programme. Nothing chosen is
//!   written over; the return plays the choice again.
//! - `away_lifted`: a person set the house's `programme` or `system_mode`,
//!   which lifts the absence until the next return. A person's order to a
//!   room takes that room out of it (its own `away_lifted`). Both, and the
//!   absence itself, are kept across a restart.
//!
//! The calendar ([`crate::modes`]), also on `chauffage:maison`:
//!
//! - `modes` (writable): the named temperatures (`Confort` 19 °C, `Eco`
//!   17 °C, `Off` 0 °C…). A mode's temperature is changed at any time,
//!   the mode keeping its name; 0 °C is *off*: the rooms go to their
//!   lowest, never below a valve's own bounds.
//! - `day_types` (writable): each day's shape, its slots a time and a mode.
//! - `week` (writable): each of the seven days, to one day type, kept by
//!   its name. The three together are expanded into the **calendar's own
//!   programme's** weeks ([`CALENDAR_PROGRAMME`], added to the house's when
//!   none of them is already it): one day of steps per room, each mode's
//!   temperature clamped to the room's bounds; a write is checked against
//!   the other two, so a rename or a deletion that would orphan a slot —
//!   or drop a day type the week still plays — is refused.
//! - `mode` (writable): `programme` (the calendar plays), or a mode's name
//!   applied now: every room's setpoint held at the mode's temperature
//!   (`mode_minutes`: its length, 0 until the next local midnight;
//!   `mode_until`, read-only, its end). At its end, or at midnight, the
//!   calendar plays again, and the rooms an Off mode cut alone go back to
//!   `auto`. Kept across a restart, ends included — a mode whose end came
//!   while Moli was down is ended at the start, its rooms lifted.
//!   Applying a mode heats the rooms: during an absence only a person's
//!   order does.
//!
//! Each room keeps one week per programme, `weekly_schedule_<key>_<day>`
//! ([`key`]); a day never set (empty) plays the first programme's. Its
//! `weekly_schedule_<day>` points are the chosen programme's.
//!
//! ```toml
//! [heating_house]
//! programmes = ["Normal", "Télétravail", "Vacances"]  # the first one by default
//! away = "personnes:maison/everyone_away"             # optional
//! away_delay = 30                                     # minutes
//! away_mode = "off"                                   # or a programme's name
//! ```

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use anyhow::ensure;
use jiff::ToSpan;
use moli_core::{
    Access, Device, DeviceId, Kind, Origin, PointId, PointSpec, Semantic, Value, now_ms,
};
use moli_runtime::{CommandRequest, DriverCtx};
use serde::Deserialize;

use crate::modes::{self, Calendar, ModeDef};
use crate::schedule::DAYS;
use crate::temporary::{self, Timed};
use crate::{
    Heating, INSTANCE, Mode, Overlay, Play, Room, RoomRun, by_person, flag, is_point, local,
    regulation, show_weeks, text, valve_devices,
};

/// The house's device: `chauffage:maison`.
pub const DEVICE: &str = "maison";
/// The programme the calendar writes into, added to the house's own
/// programmes when none of them is already it: the weeks set by hand on
/// the house's programmes are never overwritten by the calendar.
pub const CALENDAR_PROGRAMME: &str = "Calendrier";
const MAX_PROGRAMMES: usize = 8;
const MAX_NAME: usize = 40;
const MAX_DELAY: u32 = 24 * 60;
const HOUSE_MODES: [&str; 2] = ["auto", "off"];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct House {
    /// The programmes' names, the first one by default. A name is its
    /// weeks' key ([`key`]): renamed, its weeks start again from the first's.
    pub programmes: Vec<String>,
    /// A boolean point, true while nobody is home.
    #[serde(default)]
    pub away: Option<String>,
    /// Minutes of absence before `away_mode` is applied.
    #[serde(default = "default_delay")]
    pub away_delay: u32,
    /// `off` (every room to frost guard) or a programme's name.
    #[serde(default = "default_away_mode")]
    pub away_mode: String,
}

fn default_delay() -> u32 {
    30
}
fn default_away_mode() -> String {
    "off".into()
}

impl House {
    /// The programme's position, by its name.
    #[must_use]
    pub fn position(&self, name: &str) -> Option<usize> {
        self.programmes.iter().position(|p| p == name)
    }

    /// A place for the calendar's own programme: added when none of the
    /// house's is already it, and only while the house has room — the
    /// calendar counts in the limit ([`MAX_PROGRAMMES`]).
    pub fn room_for_the_calendar(&mut self) {
        if self.programmes.len() < MAX_PROGRAMMES
            && !self
                .programmes
                .iter()
                .any(|p| key(p) == key(CALENDAR_PROGRAMME))
        {
            self.programmes.push(CALENDAR_PROGRAMME.to_owned());
        }
    }

    /// The calendar's programme's position: by its name, or by any name
    /// whose key is its own — a programme's key is its weeks' identity,
    /// so a house calling it « calendrier » already gave it its place.
    #[must_use]
    pub fn calendar_position(&self) -> Option<usize> {
        self.position(CALENDAR_PROGRAMME).or_else(|| {
            self.programmes
                .iter()
                .position(|p| key(p) == key(CALENDAR_PROGRAMME))
        })
    }
}

/// A programme's key in its points: lowercase ASCII letters and digits,
/// accents dropped, anything else one `_` (« Télétravail » → `teletravail`).
/// The dashboard computes the same (`web/src/maison/lib/schedule.js`).
#[must_use]
pub fn key(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let folded = match c {
            'a'..='z' | '0'..='9' => c.to_string(),
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a".into(),
            'ç' => "c".into(),
            'è' | 'é' | 'ê' | 'ë' => "e".into(),
            'ì' | 'í' | 'î' | 'ï' => "i".into(),
            'ñ' => "n".into(),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => "o".into(),
            'ù' | 'ú' | 'û' | 'ü' => "u".into(),
            'ý' | 'ÿ' => "y".into(),
            'œ' => "oe".into(),
            'æ' => "ae".into(),
            'ß' => "ss".into(),
            _ => "_".into(),
        };
        if folded == "_" && (out.is_empty() || out.ends_with('_')) {
            continue;
        }
        out.push_str(&folded);
    }
    out.trim_end_matches('_').to_owned()
}

/// Checks the house's table against its rooms.
///
/// # Errors
///
/// The first problem found, in words.
pub fn check(house: &House, rooms: &[Room]) -> anyhow::Result<()> {
    ensure!(
        !rooms.is_empty(),
        "[heating_house] without any [[heating]] room"
    );
    ensure!(
        !rooms.iter().any(|r| r.id == DEVICE),
        "[[heating]] id {DEVICE:?} is the house's device ({INSTANCE}:{DEVICE}) with [heating_house]"
    );
    ensure!(
        (1..=MAX_PROGRAMMES).contains(&house.programmes.len()),
        "[heating_house] 1 to {MAX_PROGRAMMES} programmes"
    );
    let mut seen = HashSet::new();
    for name in &house.programmes {
        ensure!(
            !name.trim().is_empty() && name.trim() == name && name.chars().count() <= MAX_NAME,
            "[heating_house] programme {name:?}: a name without spaces around, {MAX_NAME} characters at most"
        );
        let key = key(name);
        ensure!(
            !key.is_empty(),
            "[heating_house] programme {name:?}: at least one letter or digit"
        );
        ensure!(
            seen.insert(key),
            "[heating_house] programme {name:?}: another one has the same name (case and accents aside)"
        );
    }
    if let Some(away) = &house.away {
        ensure!(
            is_point(away) && !away.starts_with(&format!("{INSTANCE}:")),
            "[heating_house] away {away:?} is not a point (device/key) of another device"
        );
    }
    ensure!(
        house.away_delay <= MAX_DELAY,
        "[heating_house] away_delay: {MAX_DELAY} minutes at most"
    );
    ensure!(
        house.away_mode == "off" || house.position(&house.away_mode).is_some(),
        "[heating_house] away_mode {:?}: \"off\" or one of the programmes",
        house.away_mode
    );
    Ok(())
}

/// `chauffage:maison`, with `[heating_house]`.
pub(crate) struct HouseRun {
    pub(crate) id: DeviceId,
    /// What the house chose: its programme and `today_as`.
    chosen: Play,
    /// The local date `today_as` was set on: over the next day.
    today_on: Option<jiff::civil::Date>,
    off: bool,
    /// What the absence plays.
    away_mode: Overlay,
    away: Away,
    /// The modes and the day types and the week, as their points read
    /// (each piece checked against the ones before it).
    calendar: Calendar,
    /// A mode applied now, by its name; `None`: the calendar plays.
    mode: Option<String>,
    /// The length asked for the mode (minutes; 0: until local midnight).
    mode_minutes: u32,
    /// The mode's end (Unix ms), while one is applied.
    mode_until_ms: Option<u64>,
    /// The rooms an applied mode cut (`off`), by their id: kept in its
    /// read-only `mode_cut` point, across a restart, so the mode's end
    /// lifts those alone — a room off by hand is left as it is.
    mode_cut: Vec<String>,
    /// The cutting of a mode whose end came while Moli was down (or
    /// whose name is gone): lifted once the rooms are read.
    expired_cut: Vec<String>,
}

impl HouseRun {
    /// What the house has every room play: its choice, and `away_mode`
    /// over it while the absence holds.
    pub(crate) fn playing(&self) -> Play {
        Play {
            away: self.away.holds().then_some(self.away_mode),
            ..self.chosen
        }
    }
}

/// The detected absence. Whether it plays and whether a person lifted it
/// are points (`away`, `away_lifted`): kept across a restart.
#[derive(Default)]
struct Away {
    /// Nobody home since, as the house's point says.
    since: Option<Instant>,
    /// Nobody home for `away_delay`.
    applied: bool,
    /// A person set the house's programme or mode since: its choice is
    /// played until the next return.
    lifted: bool,
}

impl Away {
    fn holds(&self) -> bool {
        self.applied && !self.lifted
    }
}

fn today(zone: &jiff::tz::TimeZone) -> jiff::civil::Date {
    jiff::Timestamp::now().to_zoned(zone.clone()).date()
}

fn choice(key: &str, label: String, values: Vec<Arc<str>>) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind: Kind::Enum { values },
        access: Access {
            read: true,
            write: true,
        },
        unit: None,
        semantic: Semantic::Other,
    }
}

/// A free text the house's own people and agents write (`mode`: a mode's
/// name or `programme`).
fn free_text(key: &str, label: String) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind: Kind::Text,
        access: Access {
            read: true,
            write: true,
        },
        unit: None,
        semantic: Semantic::Other,
    }
}

/// `chauffage:maison`. Its members are the rooms and their valves: an
/// order to the house is judged on all of their rooms.
pub(crate) fn house_device(ctx: &DriverCtx, house: &House, rooms: &[Room]) -> Device {
    let mut points = vec![
        choice(
            "programme",
            moli_i18n::tr!("pilotes.chauffage.maison.programme"),
            house.programmes.iter().map(|p| p.as_str().into()).collect(),
        ),
        choice(
            "today_as",
            moli_i18n::tr!("pilotes.chauffage.maison.jour"),
            std::iter::once("none")
                .chain(DAYS)
                .map(Into::into)
                .collect(),
        ),
        choice(
            "system_mode",
            moli_i18n::tr!("pilotes.chauffage.mode"),
            HOUSE_MODES.iter().map(|m| (*m).into()).collect(),
        ),
        crate::schedule_point(
            "modes".into(),
            moli_i18n::tr!("pilotes.chauffage.maison.modes"),
        ),
        crate::schedule_point(
            "day_types".into(),
            moli_i18n::tr!("pilotes.chauffage.maison.journees"),
        ),
        crate::schedule_point(
            "week".into(),
            moli_i18n::tr!("pilotes.chauffage.maison.semaine"),
        ),
        free_text(
            "mode",
            moli_i18n::tr!("pilotes.chauffage.maison.mode_actif"),
        ),
        crate::minutes(
            "mode_minutes",
            moli_i18n::tr!("pilotes.chauffage.maison.mode_duree"),
        ),
        crate::until(
            "mode_until",
            moli_i18n::tr!("pilotes.chauffage.maison.mode_fin"),
        ),
        // The rooms an Off mode cut, kept until its end (read-only: the
        // mode's own memory, its end lifting them alone).
        PointSpec {
            key: "mode_cut".into(),
            label: moli_i18n::tr!("pilotes.chauffage.maison.mode_coupe").into(),
            kind: Kind::Text,
            access: Access {
                read: true,
                write: false,
            },
            unit: None,
            semantic: Semantic::Other,
        },
    ];
    if house.away.is_some() {
        points.push(flag(
            "away",
            moli_i18n::tr!("pilotes.chauffage.maison.absence"),
        ));
        points.push(flag(
            "away_lifted",
            moli_i18n::tr!("pilotes.chauffage.maison.absence_levee"),
        ));
    }
    let mut members: Vec<DeviceId> = rooms.iter().map(|r| ctx.device_id(&r.id)).collect();
    for device in rooms.iter().flat_map(valve_devices) {
        if !members.contains(&device) {
            members.push(device);
        }
    }
    Device {
        id: ctx.device_id(DEVICE),
        instance: ctx.instance().clone(),
        native_name: moli_i18n::tr!("pilotes.chauffage.nom").into(),
        manufacturer: Some("Moli".into()),
        model: Some(moli_i18n::tr!("pilotes.chauffage.maison.modele").into()),
        description: None,
        native_room: None,
        members,
        points,
    }
}

impl Heating {
    /// What the house had before a restart, or the first programme in
    /// `auto`. `today_as` holds only on the day it was set; the absence and
    /// its lifting as they were, until the house's point says otherwise.
    pub(crate) fn restore_house(&self, ctx: &DriverCtx, house: &House) -> HouseRun {
        let id = ctx.device_id(DEVICE);
        let programme = match ctx.current(&id, "programme") {
            Some(Value::Text(t)) => house.position(&t).unwrap_or(0),
            _ => 0,
        };
        let set_on = |ts: u64| {
            let ts = jiff::Timestamp::from_millisecond(i64::try_from(ts).ok()?).ok()?;
            Some(ts.to_zoned(self.zone.clone()).date())
        };
        let (day, today_on) = self
            .hub
            .state(&PointId::new(&id, "today_as"))
            .and_then(|s| {
                let day = DAYS.iter().position(|d| text(&s.value) == Some(*d))?;
                let on = set_on(s.ts).filter(|on| *on == today(&self.zone))?;
                Some((Some(day), Some(on)))
            })
            .unwrap_or_default();
        let off = ctx.current(&id, "system_mode") == Some(Value::from("off"));
        let watched = house.away.is_some();
        let was = |key: &str| watched && ctx.current(&id, key) == Some(Value::Bool(true));
        let applied = was("away");
        let lifted = applied && was("away_lifted");
        let calendar = restore_calendar(ctx, &id);
        let mode_minutes = ctx
            .current(&id, "mode_minutes")
            .as_ref()
            .and_then(temporary::minutes)
            .unwrap_or(0);
        let mode_until_ms = temporary::read(ctx.current(&id, "mode_until").as_ref());
        // The rooms an applied mode cut, as its own state kept them.
        let cut: Vec<String> = ctx
            .current(&id, "mode_cut")
            .and_then(|v| text(&v).map(str::to_owned))
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let asked = ctx
            .current(&id, "mode")
            .and_then(|v| text(&v).map(str::to_owned))
            .filter(|name| name != "programme");
        // The mode in force, until its end came (in the dark, or across a
        // restart): gone, the calendar plays again, and the rooms it cut
        // go back to `auto` once the rooms are read.
        let mode = asked
            .as_deref()
            .filter(|name| calendar.modes.iter().any(|m| m.name == *name))
            .filter(|_| mode_until_ms.is_some_and(|until| now_ms() < until))
            .map(str::to_owned);
        let expired_cut = if asked.is_some() && mode.is_none() {
            cut.clone()
        } else {
            Vec::new()
        };
        let run = HouseRun {
            id,
            chosen: Play {
                programme,
                day,
                away: None,
            },
            today_on,
            off,
            away_mode: house
                .position(&house.away_mode)
                .map_or(Overlay::Off, Overlay::Programme),
            away: Away {
                since: applied.then(Instant::now),
                applied,
                lifted,
            },
            calendar,
            mode: mode.clone(),
            mode_minutes,
            mode_until_ms: mode.is_some().then_some(mode_until_ms).flatten(),
            mode_cut: if mode.is_some() { cut } else { Vec::new() },
            expired_cut,
        };
        ctx.set_state(
            &run.id,
            "programme",
            Value::from(house.programmes[programme].as_str()),
        );
        ctx.set_state(
            &run.id,
            "today_as",
            Value::from(day.map_or("none", |d| DAYS[d])),
        );
        ctx.set_state(&run.id, "system_mode", Value::from(house_mode(off)));
        ctx.set_state(
            &run.id,
            "mode",
            Value::from(run.mode.as_deref().unwrap_or("programme")),
        );
        ctx.set_state(&run.id, "mode_minutes", Value::Int(i64::from(mode_minutes)));
        ctx.set_state(&run.id, "mode_until", temporary::show(run.mode_until_ms));
        if watched {
            ctx.set_state(&run.id, "away", Value::Bool(run.away.applied));
            ctx.set_state(&run.id, "away_lifted", Value::Bool(run.away.lifted));
        }
        ctx.set_availability(&run.id, true);
        run
    }

    /// A mode whose end came while Moli was down (or whose name is gone):
    /// the rooms it cut go back to `auto`, as its end would have done,
    /// and what was kept of the cutting goes.
    pub(crate) fn finish_expired(
        &self,
        ctx: &DriverCtx,
        hrun: &mut HouseRun,
        runs: &mut [RoomRun],
    ) {
        let cut = std::mem::take(&mut hrun.expired_cut);
        if cut.is_empty() {
            return;
        }
        for (room, run) in self.rooms.iter().zip(runs.iter_mut()) {
            if cut.contains(&room.id) && run.mode != Mode::Auto {
                self.journal(
                    room,
                    run,
                    "system_mode",
                    Value::from("off"),
                    Value::from("auto"),
                );
                run.mode = Mode::Auto;
                ctx.set_state(&run.id, "system_mode", Value::from("auto"));
            }
        }
        ctx.set_state(&hrun.id, "mode_cut", Value::Null);
        tracing::info!(
            "heating: the mode ended while Moli was off, the rooms it had cut back to auto"
        );
    }

    /// The first programme's key of a `[heating_house]` removed since the
    /// last start (its device still known from before): each room's one week
    /// is that programme's again, not the one played last. Its device goes.
    pub(crate) fn programmes_removed(&self, ctx: &DriverCtx) -> Option<String> {
        let id = ctx.device_id(DEVICE);
        let view = self.hub.device(&id)?;
        let first = view.device.points.iter().find_map(|p| match &p.kind {
            Kind::Enum { values } if p.key.as_ref() == "programme" => values.first().cloned(),
            _ => None,
        });
        ctx.remove_device(&id);
        let first = first?;
        tracing::warn!(programme = %first, "heating: [heating_house] removed, every room keeps the first programme's week");
        Some(key(&first))
    }

    /// Every room plays the house's programme and day again: its step in
    /// force is applied anew, over a setpoint held too (`all`: in every
    /// room; else in those the absence reaches, a room a person took out of
    /// it keeping what it was given).
    fn replay(&self, ctx: &DriverCtx, play: Play, runs: &mut [RoomRun], all: bool) {
        for (room, run) in self.rooms.iter().zip(runs.iter_mut()) {
            show_weeks(ctx, run, self.house.as_ref(), play.programme);
            if !all && run.outside {
                continue;
            }
            self.drop_setpoint_hold(room, run, "house");
            run.step = None;
            self.follow(ctx, run, play);
        }
    }

    /// The absence starts (`starting`) or ends playing: in each room it
    /// reaches, the valves get what the room now plays soon, whatever was
    /// turned on them by hand or held; its start ends the boosts too.
    fn turn(&self, ctx: &DriverCtx, hrun: &HouseRun, runs: &mut [RoomRun], starting: bool) {
        for (room, run) in self.rooms.iter().zip(runs.iter_mut()) {
            if run.outside {
                continue;
            }
            if starting {
                self.end_boost(room, run, "away");
            }
            run.changed();
        }
        self.replay(ctx, hrun.playing(), runs, false);
    }

    /// A person set the house's programme or mode: the absence, if it
    /// holds, no longer plays until the next return.
    fn lift(&self, ctx: &DriverCtx, hrun: &mut HouseRun, runs: &mut [RoomRun]) {
        if hrun.away.holds() {
            hrun.away.lifted = true;
            ctx.set_state(&hrun.id, "away_lifted", Value::Bool(true));
            tracing::info!(
                "heating: the house set by someone, the away mode lifted until the next return"
            );
            self.turn(ctx, hrun, runs, false);
        }
    }

    /// The whole house to frost guard, or back to its schedule: written on
    /// every room, as a scene would.
    fn set_house_mode(
        &self,
        ctx: &DriverCtx,
        hrun: &mut HouseRun,
        runs: &mut [RoomRun],
        off: bool,
    ) {
        hrun.off = off;
        ctx.set_state(&hrun.id, "system_mode", Value::from(house_mode(off)));
        let mode = if off { Mode::Off } else { Mode::Auto };
        for (room, run) in self.rooms.iter().zip(runs.iter_mut()) {
            self.set_mode(ctx, (room, run), mode, hrun.playing());
        }
        tracing::info!(
            mode = house_mode(off),
            "heating: every room set to this mode"
        );
    }

    /// An order to `chauffage:maison`. Only a person's lifts the absence:
    /// an automation or an agent that sets the house changes the choice
    /// played on return.
    pub(crate) fn command_house(
        &self,
        ctx: &DriverCtx,
        house: &House,
        (hrun, runs): (&mut HouseRun, &mut [RoomRun]),
        command: CommandRequest,
    ) {
        if command.abandoned() {
            return;
        }
        let value = text(&command.value);
        let person = by_person(command.origin);
        let result = match command.key.as_ref() {
            "programme" => match value.and_then(|v| house.position(v)) {
                Some(programme) => {
                    hrun.chosen.programme = programme;
                    let name = house.programmes[programme].as_str();
                    ctx.set_state(&hrun.id, "programme", Value::from(name));
                    tracing::info!(programme = name, "heating: the house's programme");
                    if person {
                        self.lift(ctx, hrun, runs);
                    }
                    // A mode in force ends with the choice it was held
                    // over: the new programme plays, not the mode.
                    self.end_held_mode(ctx, hrun, runs);
                    self.replay(ctx, hrun.playing(), runs, true);
                    Ok(())
                }
                None => Err(moli_i18n::tr!("pilotes.chauffage.maison.programme_refuse")),
            },
            "today_as" => match value {
                Some("none") => {
                    self.end_held_mode(ctx, hrun, runs);
                    self.play_today_as(ctx, (hrun, runs), None);
                    Ok(())
                }
                Some(day) if DAYS.contains(&day) => {
                    self.end_held_mode(ctx, hrun, runs);
                    self.play_today_as(ctx, (hrun, runs), DAYS.iter().position(|d| *d == day));
                    Ok(())
                }
                _ => Err(moli_i18n::tr!("pilotes.chauffage.maison.jour_refuse")),
            },
            "system_mode" => match value {
                Some(mode @ ("auto" | "off")) => {
                    if person {
                        self.lift(ctx, hrun, runs);
                    }
                    self.end_held_mode(ctx, hrun, runs);
                    self.set_house_mode(ctx, hrun, runs, mode == "off");
                    Ok(())
                }
                _ => Err(moli_i18n::tr!("pilotes.chauffage.maison.mode_refuse")),
            },
            "mode" => match value {
                Some("programme") => {
                    if person {
                        self.lift(ctx, hrun, runs);
                    }
                    self.end_mode(ctx, hrun, runs, "asked");
                    Ok(())
                }
                Some(name) if hrun.calendar.modes.iter().any(|m| m.name == name) => {
                    // Applying a mode heats the rooms: during an absence
                    // only a person's order does, as lifting it is.
                    if hrun.away.holds() && !person {
                        Err(moli_i18n::tr!(
                            "pilotes.chauffage.maison.mode_actif_absence"
                        ))
                    } else {
                        if person {
                            self.lift(ctx, hrun, runs);
                        }
                        self.apply_mode(ctx, hrun, runs, name);
                        Ok(())
                    }
                }
                _ => Err(moli_i18n::tr!("pilotes.chauffage.maison.mode_actif_refuse")),
            },
            "mode_minutes" => match temporary::minutes(&command.value) {
                Some(minutes) => {
                    hrun.mode_minutes = minutes;
                    ctx.set_state(&hrun.id, "mode_minutes", Value::Int(i64::from(minutes)));
                    if hrun.mode.is_some() {
                        let end = self.mode_end(minutes);
                        hrun.mode_until_ms = Some(end);
                        ctx.set_state(&hrun.id, "mode_until", temporary::show(Some(end)));
                        for run in runs.iter_mut() {
                            if let Some(hold) = &mut run.setpoint_hold {
                                hold.minutes = minutes;
                                hold.until_ms = end;
                            }
                        }
                    }
                    Ok(())
                }
                None => Err(moli_i18n::tr!("pilotes.chauffage.duree_refusee")),
            },
            "modes" | "day_types" | "week" => {
                self.calendar_command(ctx, hrun, runs, &command, value)
            }
            _ => Err(moli_i18n::tr!("pilotes.chauffage.point_inconnu")),
        };
        command.reply(result);
    }

    /// A choice of the house written over a mode in force: the mode ends
    /// there, its cuttings lifted, before the choice plays.
    fn end_held_mode(&self, ctx: &DriverCtx, hrun: &mut HouseRun, runs: &mut [RoomRun]) {
        if hrun.mode.is_some() {
            self.end_mode(ctx, hrun, runs, "changed");
        }
    }

    fn play_today_as(
        &self,
        ctx: &DriverCtx,
        (hrun, runs): (&mut HouseRun, &mut [RoomRun]),
        day: Option<usize>,
    ) {
        hrun.chosen.day = day;
        hrun.today_on = day.map(|_| today(&self.zone));
        ctx.set_state(
            &hrun.id,
            "today_as",
            Value::from(day.map_or("none", |d| DAYS[d])),
        );
        self.replay(ctx, hrun.playing(), runs, true);
    }

    /// The mode's end: `minutes` from now, or the start of the next local
    /// day when 0 — whatever the clocks do that night.
    fn mode_end(&self, minutes: u32) -> u64 {
        if minutes > 0 {
            return Timed::start(minutes, now_ms(), self.minute).until_ms;
        }
        let zoned = jiff::Timestamp::now().to_zoned(self.zone.clone());
        let end = zoned
            .date()
            .checked_add(1.day())
            .ok()
            .and_then(|tomorrow| tomorrow.at(0, 0, 0, 0).to_zoned(self.zone.clone()).ok())
            .and_then(|midnight| u64::try_from(midnight.timestamp().as_millisecond()).ok());
        if let Some(end) = end {
            return end;
        }
        let (_, minute) = local(&self.zone);
        now_ms() + u64::from(1440 - minute) * 60_000
    }

    /// A write to one of the calendar's three points: the answer, in words
    /// when the piece does not read against the others.
    fn calendar_command(
        &self,
        ctx: &DriverCtx,
        hrun: &mut HouseRun,
        runs: &mut [RoomRun],
        command: &CommandRequest,
        value: Option<&str>,
    ) -> Result<(), String> {
        let key: &str = &command.key;
        let Some(text) = value else {
            return Err(moli_i18n::tr!("pilotes.chauffage.point_inconnu"));
        };
        // The calendar counts in the house's programme limit: a house at
        // the limit has no place for the calendar's own weeks.
        if self
            .house
            .as_ref()
            .is_some_and(|house| house.calendar_position().is_none())
        {
            return Err(moli_i18n::tr!(
                "pilotes.chauffage.maison.calendrier_sans_place"
            ));
        }
        self.calendar_write(ctx, hrun, runs, key, text)
            .map_err(|error| {
                tracing::info!(%error, "heating: the calendar's write refused");
                match key {
                    "modes" => moli_i18n::tr!("pilotes.chauffage.maison.modes_refuse"),
                    "day_types" => moli_i18n::tr!("pilotes.chauffage.maison.journees_refuse"),
                    _ => moli_i18n::tr!("pilotes.chauffage.maison.semaine_refuse"),
                }
            })
    }

    /// A write to one of the calendar's three points: the piece checked
    /// against the ones before it (a mode a day type leans on, a day type
    /// the week still plays — by its name, so a deletion or a rename is
    /// refused), kept as its normalized JSON, and — the three complete —
    /// expanded into the calendar programme's weeks. A mode in force keeps
    /// its place: renamed away it is over, its temperature changed the
    /// rooms take it.
    fn calendar_write(
        &self,
        ctx: &DriverCtx,
        hrun: &mut HouseRun,
        runs: &mut [RoomRun],
        key: &str,
        value: &str,
    ) -> Result<(), String> {
        let mut calendar = hrun.calendar.clone();
        match key {
            "modes" => {
                let modes = modes::parse_modes(value)?;
                if !calendar.day_types.is_empty() {
                    // Every slot's mode must survive the write.
                    let held = serde_json::to_string(&calendar.day_types).unwrap_or_default();
                    modes::parse_day_types(&held, &modes)?;
                }
                calendar.modes = modes;
            }
            "day_types" => {
                if calendar.modes.is_empty() {
                    return Err("day types need the modes first".into());
                }
                let day_types = modes::parse_day_types(value, &calendar.modes)?;
                // The week names its day types: a write dropping a name
                // the week still plays — a deletion, or a rename with no
                // way to follow it — is refused.
                if let Some(played) = calendar
                    .week
                    .iter()
                    .find(|name| !day_types.iter().any(|day_type| &day_type.name == *name))
                {
                    return Err(format!(
                        "the week still plays day type {played:?}, which this write drops"
                    ));
                }
                calendar.day_types = day_types;
            }
            _ => {
                if calendar.day_types.is_empty() {
                    return Err("the week needs the day types first".into());
                }
                calendar.week = modes::parse_week(value, &calendar.day_types)?;
            }
        }
        hrun.calendar = calendar;
        // The piece as it reads back, normalized (not the raw text).
        let (modes, day_types, week) = hrun.calendar.normalized();
        let shown = match key {
            "modes" => modes,
            "day_types" => day_types,
            _ => week,
        };
        ctx.set_state(&hrun.id, key, Value::from(shown.as_str()));
        if let Some(name) = hrun.mode.clone() {
            if !hrun.calendar.modes.iter().any(|m| m.name == name) {
                self.end_mode(ctx, hrun, runs, "gone");
            } else if key == "modes" {
                self.refresh_mode(ctx, hrun, runs);
            }
        }
        if hrun.calendar.complete() {
            self.rebuild(ctx, hrun, runs);
        }
        Ok(())
    }

    /// The calendar complete: the calendar programme's weeks rewritten from
    /// it — the house's own programmes, set by hand, left as they are —
    /// every room's days shown and its step in force applied again.
    fn rebuild(&self, ctx: &DriverCtx, hrun: &HouseRun, runs: &mut [RoomRun]) {
        let calendar = self
            .house
            .as_ref()
            .and_then(House::calendar_position)
            .unwrap_or(0);
        for (room, run) in self.rooms.iter().zip(runs.iter_mut()) {
            run.weeks[calendar] = DAYS
                .iter()
                .enumerate()
                .map(|(day, _)| Some(hrun.calendar.day_steps(day, room.min, room.max)))
                .collect();
            show_weeks(ctx, run, self.house.as_ref(), hrun.chosen.programme);
            run.step = None;
            self.follow(ctx, run, hrun.playing());
        }
        tracing::info!("heating: the calendar written, its programme's weeks again");
    }

    /// A room cut by hand during a mode in force leaves the mode's
    /// memory: its end won't lift a room someone switched off by hand.
    pub(crate) fn forget_cut(ctx: &DriverCtx, hrun: &mut HouseRun, room: &Room) {
        let Some(at) = hrun.mode_cut.iter().position(|id| id == &room.id) else {
            return;
        };
        hrun.mode_cut.remove(at);
        ctx.set_state(&hrun.id, "mode_cut", show_cut(&hrun.mode_cut));
        tracing::info!(
            room = %room.id,
            "heating: the room off by hand, out of the mode's cutting"
        );
    }

    /// A mode applied now: every room to its temperature, held for
    /// `mode_minutes` (0: until the next local midnight); 0 °C, *off*:
    /// every room cut to its valves' lowest. The frost guard gives way.
    /// The rooms the mode cuts are kept (`mode_cut`): its end lifts those
    /// alone; a room off by hand is left as it is. A warm mode lifts the
    /// rooms `mode_cut` names — cut by the house or by a mode — back to
    /// its temperature, and a mode replacing another keeps the list.
    fn apply_mode(&self, ctx: &DriverCtx, hrun: &mut HouseRun, runs: &mut [RoomRun], name: &str) {
        let Some(mode) = hrun.calendar.modes.iter().find(|m| m.name == name).cloned() else {
            return;
        };
        let until_ms = self.mode_end(hrun.mode_minutes);
        // A mode replacing another keeps what was cut: the list carries
        // on, its end still lifts those rooms alone.
        let replacing = hrun.mode.is_some();
        hrun.mode = Some(mode.name.clone());
        hrun.mode_until_ms = Some(until_ms);
        ctx.set_state(&hrun.id, "mode", Value::from(mode.name.as_str()));
        ctx.set_state(
            &hrun.id,
            "mode_minutes",
            Value::Int(i64::from(hrun.mode_minutes)),
        );
        ctx.set_state(&hrun.id, "mode_until", temporary::show(Some(until_ms)));
        // The cutting: rooms off under the house's switch are this
        // mode's to lift at its end; a mode replacing another keeps the
        // list it finds; a mode applied cold starts clean.
        if hrun.off {
            hrun.off = false;
            ctx.set_state(&hrun.id, "system_mode", Value::from("auto"));
            hrun.mode_cut = self.rooms.iter().map(|room| room.id.clone()).collect();
        } else if !replacing {
            hrun.mode_cut = Vec::new();
        }
        self.give_mode(ctx, hrun, runs, &mode, until_ms);
        tracing::info!(
            mode = %mode.name,
            temp = mode.temp,
            minutes = hrun.mode_minutes,
            "heating: the house's mode"
        );
    }

    /// The mode in force, its temperature maybe changed under it: the
    /// rooms take it, the end kept as it was.
    fn refresh_mode(&self, ctx: &DriverCtx, hrun: &mut HouseRun, runs: &mut [RoomRun]) {
        let Some(name) = hrun.mode.clone() else {
            return;
        };
        let Some(mode) = hrun.calendar.modes.iter().find(|m| m.name == name).cloned() else {
            return;
        };
        let until_ms = hrun
            .mode_until_ms
            .unwrap_or_else(|| self.mode_end(hrun.mode_minutes));
        self.give_mode(ctx, hrun, runs, &mode, until_ms);
    }

    /// Every room to a mode's temperature: held until its end, or off at
    /// 0 °C (the valves' lowest, never below their bounds). The rooms an
    /// Off mode cuts are kept (`mode_cut`); a warm mode lifts those it
    /// names back to its temperature, and leaves a room off by hand as
    /// it is.
    fn give_mode(
        &self,
        ctx: &DriverCtx,
        hrun: &mut HouseRun,
        runs: &mut [RoomRun],
        mode: &ModeDef,
        until_ms: u64,
    ) {
        let minutes = hrun.mode_minutes;
        for (room, run) in self.rooms.iter().zip(runs.iter_mut()) {
            if mode.temp <= 0.0 {
                if run.mode != Mode::Off {
                    self.set_mode(ctx, (room, run), Mode::Off, hrun.playing());
                    if !hrun.mode_cut.contains(&room.id) {
                        hrun.mode_cut.push(room.id.clone());
                    }
                }
                continue;
            }
            if run.mode == Mode::Off && !hrun.mode_cut.contains(&room.id) {
                // Off by hand, out of the mode's memory: left as it is.
                // Cut by the house or by a mode: the warm mode lifts it.
                continue;
            }
            self.end_boost(room, run, "mode");
            if run.mode != Mode::Auto {
                run.mode = Mode::Auto;
                ctx.set_state(&run.id, "system_mode", Value::from("auto"));
            }
            let temp = regulation::half_degree(mode.temp).clamp(room.min, room.max);
            run.setpoint = temp;
            run.setpoint_hold = Some(Timed { minutes, until_ms });
            run.step = None;
            run.changed();
            ctx.set_state(&run.id, "occupied_heating_setpoint", Value::Float(temp));
        }
        ctx.set_state(&hrun.id, "mode_cut", show_cut(&hrun.mode_cut));
    }

    /// The mode over (asked for, ended, or gone): the calendar plays again,
    /// every room's setpoint held dropped and its step in force applied.
    /// The rooms an Off mode cut go back to `auto` — those it cut alone,
    /// journaled — unless the house's own frost guard holds them.
    fn end_mode(&self, ctx: &DriverCtx, hrun: &mut HouseRun, runs: &mut [RoomRun], why: &str) {
        let Some(was) = hrun.mode.clone() else {
            return;
        };
        let cut = std::mem::take(&mut hrun.mode_cut);
        hrun.mode = None;
        hrun.mode_until_ms = None;
        ctx.set_state(&hrun.id, "mode", Value::from("programme"));
        ctx.set_state(&hrun.id, "mode_until", Value::Null);
        ctx.set_state(&hrun.id, "mode_cut", Value::Null);
        if !hrun.off {
            for (room, run) in self.rooms.iter().zip(runs.iter_mut()) {
                if cut.contains(&room.id) && run.mode != Mode::Auto {
                    self.journal(
                        room,
                        run,
                        "system_mode",
                        Value::from("off"),
                        Value::from("auto"),
                    );
                    run.mode = Mode::Auto;
                    ctx.set_state(&run.id, "system_mode", Value::from("auto"));
                }
            }
        }
        self.hub.record_setting(
            Origin::System,
            None,
            PointId::new(&hrun.id, "mode").as_str(),
            Some(Value::from(was.as_str())),
            Value::from("programme"),
        );
        tracing::info!(why, "heating: the house's mode over, the calendar again");
        self.replay(ctx, hrun.playing(), runs, true);
    }

    /// `today_as` over at midnight, and the detected absence.
    pub(crate) fn house_tick(
        &self,
        ctx: &DriverCtx,
        house: &House,
        (hrun, runs): (&mut HouseRun, &mut [RoomRun]),
    ) {
        if hrun.chosen.day.is_some() && hrun.today_on != Some(today(&self.zone)) {
            self.play_today_as(ctx, (hrun, runs), None);
        }
        if hrun.mode.is_some() && hrun.mode_until_ms.is_some_and(|until| now_ms() >= until) {
            self.end_mode(ctx, hrun, runs, "due");
        }
        let Some(point) = &house.away else {
            return;
        };
        match self.nobody_home(point) {
            Some(true) => {
                let since = *hrun.away.since.get_or_insert_with(Instant::now);
                if hrun.away.applied || since.elapsed() < self.minute * house.away_delay {
                    return;
                }
                hrun.away.applied = true;
                ctx.set_state(&hrun.id, "away", Value::Bool(true));
                tracing::info!(mode = %house.away_mode, "heating: nobody home, the house plays its away mode");
                self.turn(ctx, hrun, runs, true);
            }
            Some(false) => {
                let away = std::mem::take(&mut hrun.away);
                if away.applied {
                    ctx.set_state(&hrun.id, "away", Value::Bool(false));
                    ctx.set_state(&hrun.id, "away_lifted", Value::Bool(false));
                    tracing::info!("heating: someone home, the house plays its own choice again");
                    // Before the rooms taken out are like the others again:
                    // they keep what a person gave them (a hold, a boost).
                    if !away.lifted {
                        self.turn(ctx, hrun, runs, false);
                    }
                }
                for run in runs.iter_mut().filter(|r| r.outside) {
                    run.outside = false;
                    ctx.set_state(&run.id, "away_lifted", Value::Bool(false));
                }
            }
            // Not known (its driver starts, or it went quiet): nothing changes.
            None => {}
        }
    }

    /// The house's absence point: true when nobody is home, `None` when not
    /// known, or when anyone may write it (an agent would empty the house
    /// without the guard looking at its rooms).
    fn nobody_home(&self, point: &str) -> Option<bool> {
        let point = PointId::from(point);
        let (device, key) = point.split()?;
        let view = self.hub.device(&device)?;
        if view.online == Some(false) {
            return None;
        }
        let spec = view.device.points.iter().find(|p| p.key.as_ref() == key)?;
        if spec.access.write {
            if !self.away_refused.swap(true, Ordering::Relaxed) {
                tracing::warn!(%point, "heating: the absence point is writable, never followed");
            }
            return None;
        }
        match self.hub.state(&point)?.value {
            Value::Bool(b) => Some(b),
            _ => None,
        }
    }
}

fn house_mode(off: bool) -> &'static str {
    if off { "off" } else { "auto" }
}

/// The rooms a mode cut, as its read-only point shows them (a JSON list
/// of room ids; the mode's own memory of its cutting).
fn show_cut(cut: &[String]) -> Value {
    Value::from(
        serde_json::to_string(cut)
            .unwrap_or_else(|_| "[]".into())
            .as_str(),
    )
}

/// The calendar as its three points read before a restart: each piece
/// checked against the ones before it; a piece that does not read is left
/// as it is (said once), the pieces after it resting until it does.
fn restore_calendar(ctx: &DriverCtx, id: &DeviceId) -> Calendar {
    let stored = |key: &str| {
        ctx.current(id, key)
            .and_then(|v| text(&v).map(str::to_owned))
    };
    let mut calendar = Calendar::default();
    if let Some(text) = stored("modes") {
        match modes::parse_modes(&text) {
            Ok(modes) => calendar.modes = modes,
            Err(error) => {
                tracing::warn!(%error, "heating: the house's modes do not read, left as they are");
            }
        }
    }
    if let Some(text) = stored("day_types") {
        match modes::parse_day_types(&text, &calendar.modes) {
            Ok(day_types) => calendar.day_types = day_types,
            Err(error) => {
                tracing::warn!(%error, "heating: the house's day types do not read, left as they are");
            }
        }
    }
    if let Some(text) = stored("week").filter(|_| !calendar.day_types.is_empty()) {
        match modes::parse_week(&text, &calendar.day_types) {
            Ok(week) => calendar.week = week,
            Err(error) => {
                tracing::warn!(%error, "heating: the house's week does not read, left as it is");
            }
        }
    }
    calendar
}
