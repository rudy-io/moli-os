//! `/api/famille`: what the family does together on the wall's screen,
//! beside the calendar. Kept in `famille.json`, beside `people.json`.
//!
//! - chores: who does what and on which days, each worth stars; a tick on
//!   the screen gives them. Rewards cost stars.
//! - routines: a person's steps for a moment of the day (the morning, the
//!   evening), ticked each day.
//! - meals: the day's lunch and dinner, and what they need (sent to the
//!   pantry's list by the page).
//! - countdowns: a day the family waits for.
//! - events: the family's own calendar, written here (the online calendars
//!   are read only); a photo of a note or a poster proposes some. An event
//!   may last several days (`last`, a year at most, all day long) and be a
//!   quiet day for the house (`quiet`); both are left out of the file when
//!   unused, so a book written before reads and is written the same.
//!
//! - proposals: events an agent would add (`propose_calendar_event`), kept
//!   beside the events until a person adds or refuses them: they are in no
//!   calendar and make no quiet day.
//!
//! People are named as the calendar names them (`person` of a calendar):
//! the children have no account. Anyone of the household reads; anyone but
//! a guest writes.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use base64::Engine as _;
use moli_core::{Origin, Value};
use moli_runtime::Hub;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::assistant::Moli;
use crate::caller::Caller;
use crate::session::Sessions;

pub(crate) const FILE: &str = "famille.json";
/// Photos of one document, base64 in JSON (a few phone photos).
const MAX_UPLOAD: usize = 12 * 1024 * 1024;
/// The most of each kind of thing kept.
const MAX_ITEMS: usize = 300;
const MAX_NAME: usize = 80;
/// The most events agents may have waiting for a person.
pub(crate) const MAX_PROPOSALS: usize = 20;
/// The longest place, note or reason an agent may give (as [`short`] keeps).
const MAX_LINE: usize = MAX_NAME * 2;
/// The most people an agent may name on one event.
const MAX_PEOPLE: usize = 20;
/// Ticks and meals older than this go (the stars they gave stay counted).
const KEEP_DAYS: i64 = 120;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Book {
    pub chores: Vec<Chore>,
    pub rewards: Vec<Reward>,
    pub routines: Vec<Routine>,
    pub countdowns: Vec<Countdown>,
    pub events: Vec<Event>,
    /// Day (`YYYY-MM-DD`) → its meals.
    pub meals: BTreeMap<String, Meal>,
    pub done: Vec<Done>,
    pub steps: Vec<StepDone>,
    pub spent: Vec<Spent>,
    /// Stars of ticks forgotten (older than [`KEEP_DAYS`]), per person.
    pub banked: BTreeMap<String, i64>,
    /// The photos of the calendar's people who have no account (a child),
    /// by their name made plain (`alex`) → when it changed (ms).
    pub photos: BTreeMap<String, u64>,
    /// When each child is away: the nursery, school, a club, week after week.
    pub schedules: Vec<Schedule>,
    /// The school holidays' zone (`A`, `B`, `C`; empty: none), whose holidays
    /// a schedule marked `school` skips.
    pub school_zone: String,
    /// Events agents propose, until a person decides.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<Proposal>,
}

/// An event an agent proposes. Never changed once kept: a person adds or
/// refuses exactly what they read.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Proposal {
    /// Its `id` is the proposal's, and the event's once added.
    pub event: Event,
    /// The agent that asks.
    pub by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When (ms).
    pub at: u64,
}

/// A time a person is somewhere, again and again: the days of the week, and
/// some days of the month (« the first Wednesday »). Public holidays never
/// have it; school holidays neither when it is `school`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Schedule {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub person: String,
    /// `HH:MM`.
    pub start: String,
    pub end: String,
    /// 1 (Monday) to 7, every week.
    pub days: Vec<u8>,
    /// Days of the month besides.
    pub monthly: Vec<Monthly>,
    /// Not during the school holidays.
    pub school: bool,
    /// First and last day (`YYYY-MM-DD`), if it has them.
    pub from: Option<String>,
    pub until: Option<String>,
    /// Days it does not happen (an outing, an illness).
    pub off: Vec<String>,
    /// Days it happens at other hours, or with someone else driving.
    pub changed: BTreeMap<String, Hours>,
    /// Minutes on the road from home (0: it is at home).
    pub travel: u16,
    /// Who brings a child there and who fetches them, by day of the week
    /// (1 to 7).
    pub rides: BTreeMap<u8, Ride>,
}

/// The grown-ups who drive a child: there, and back (a name; empty: nobody
/// chosen).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Ride {
    pub drop: String,
    pub pick: String,
}

/// « The `nth` `weekday` of the month »: `nth` 1 to 4, or -1 for the last.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Monthly {
    pub weekday: u8,
    pub nth: i8,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Hours {
    pub start: String,
    pub end: String,
    /// That day's drivers, when not the usual ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Chore {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub person: String,
    /// 1 (Monday) to 7; none: every day.
    pub days: Vec<u8>,
    pub stars: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Reward {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub stars: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Routine {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub person: String,
    /// `matin`, `midi`, `soir`…: when it shows first.
    pub when: String,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Step {
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Countdown {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub day: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Event {
    pub id: String,
    pub name: String,
    pub day: String,
    /// Its last day (`YYYY-MM-DD`) when it lasts several days, a year at
    /// most; none: that one day. Several days are all day long.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// `HH:MM`; none: all day long.
    pub start: Option<String>,
    pub end: Option<String>,
    pub location: Option<String>,
    pub note: Option<String>,
    /// Whom it is for (calendar persons); none: the family.
    pub people: Vec<String>,
    /// A quiet day for the house (no wake-up, announcements later): read by
    /// the `calendar` driver like the quiet days of its own calendars.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Meal {
    pub midi: String,
    pub soir: String,
    pub ingredients: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Done {
    pub chore: String,
    pub person: String,
    pub day: String,
    pub stars: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct StepDone {
    pub routine: String,
    pub step: usize,
    pub day: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Spent {
    pub reward: String,
    pub name: String,
    pub person: String,
    pub stars: u32,
    pub at: u64,
}

impl Event {
    /// Its last day, or its only one.
    fn last_day(&self) -> &str {
        self.last.as_deref().unwrap_or(&self.day)
    }
}

impl Book {
    /// Each person's stars: earned (ticks, and those banked) less spent.
    pub fn stars(&self) -> BTreeMap<String, i64> {
        let mut out = self.banked.clone();
        for d in &self.done {
            *out.entry(d.person.clone()).or_default() += i64::from(d.stars);
        }
        for s in &self.spent {
            *out.entry(s.person.clone()).or_default() -= i64::from(s.stars);
        }
        out
    }

    /// Ticks and meals before `day` less [`KEEP_DAYS`] go; their stars are
    /// banked.
    fn forget_before(&mut self, oldest: &str) {
        let (old, kept): (Vec<Done>, Vec<Done>) = std::mem::take(&mut self.done)
            .into_iter()
            .partition(|d| d.day.as_str() < oldest);
        for d in old {
            *self.banked.entry(d.person).or_default() += i64::from(d.stars);
        }
        self.done = kept;
        self.steps.retain(|s| s.day.as_str() >= oldest);
        self.meals.retain(|day, _| day.as_str() >= oldest);
        self.spent.truncate(MAX_ITEMS * 4);
    }

    /// Proposals whose event is over go: nobody has to decide any more.
    fn forget_proposals_before(&mut self, today: &str) {
        self.proposals.retain(|p| p.event.last_day() >= today);
    }
}

#[derive(Debug)]
pub(crate) struct Family {
    path: Option<PathBuf>,
    /// The house's time zone: « today » is its day, not UTC's.
    zone: jiff::tz::TimeZone,
    /// The school holidays read last: (zone, when (ms), the holidays).
    holidays: tokio::sync::Mutex<Option<(String, u64, Vec<Holidays>)>>,
    /// `photos-famille/<who>` beside the book.
    photos: Option<PathBuf>,
    book: tokio::sync::Mutex<Book>,
    /// `famille.json` did not read and could not be set aside: nothing is
    /// written over it.
    stuck: bool,
}

/// The book in `path`; none yet: an empty one. One that does not read is
/// set aside (`famille.json.illisible-<ms>`), never written over: the next
/// change would otherwise lose it, and a person can mend it.
/// The second value: the file is there, unread and not set aside, and no
/// change may be written.
fn read_book(path: &Path) -> (Book, bool) {
    let Ok(raw) = std::fs::read(path) else {
        return (Book::default(), false);
    };
    match serde_json::from_slice(&raw) {
        Ok(book) => (book, false),
        Err(e) => {
            let aside = path.with_extension(format!("json.illisible-{}", moli_core::now_ms()));
            let kept = std::fs::rename(path, &aside);
            tracing::error!(error = %e, aside = %aside.display(), kept = kept.is_ok(), "famille.json unreadable: set aside, starting empty");
            (Book::default(), kept.is_err())
        }
    }
}

static IDS: AtomicU64 = AtomicU64::new(0);

/// A new id: the time and a counter, enough within one house.
fn new_id() -> String {
    let n = IDS.fetch_add(1, Ordering::Relaxed);
    format!("{:x}{:03x}", moli_core::now_ms(), n % 4096)
}

impl Family {
    /// `zone`: the house's (IANA name); unknown: UTC.
    pub(crate) fn open(data_dir: Option<&Path>, zone: Option<&str>) -> Self {
        let path = data_dir.map(|d| d.join(FILE));
        let photos = data_dir.map(|d| d.join("photos-famille"));
        let (book, stuck) = path.as_deref().map(read_book).unwrap_or_default();
        Self {
            path,
            zone: zone
                .and_then(|z| jiff::tz::TimeZone::get(z).ok())
                .unwrap_or(jiff::tz::TimeZone::UTC),
            holidays: tokio::sync::Mutex::new(None),
            photos,
            book: tokio::sync::Mutex::new(book),
            stuck,
        }
    }

    /// Today, for the house.
    pub(crate) fn today(&self) -> jiff::civil::Date {
        jiff::Timestamp::now().to_zoned(self.zone.clone()).date()
    }

    async fn save(&self, book: &Book) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.stuck {
            return Err(std::io::Error::other(
                "famille.json unreadable, kept as it is",
            ));
        }
        let bytes = serde_json::to_vec_pretty(book).map_err(std::io::Error::other)?;
        let part = path.with_extension("json.part");
        tokio::fs::write(&part, bytes).await?;
        tokio::fs::rename(&part, path).await
    }

    /// Changes the book and keeps it; the answer is the book as the page
    /// reads it.
    async fn change(&self, f: impl FnOnce(&mut Book) -> Result<(), Refused>) -> Response {
        match self.edit(f).await {
            Ok(((), book)) => shown(&book),
            Err(r) => r.into_response(),
        }
    }

    /// Changes the book and keeps it: what `f` found, and the book after.
    /// Refused by `f`: nothing is written.
    async fn edit<T>(
        &self,
        f: impl FnOnce(&mut Book) -> Result<T, Refused>,
    ) -> Result<(T, Book), Refused> {
        let mut book = self.book.lock().await;
        let mut next = book.clone();
        let found = f(&mut next)?;
        let today = self.today();
        if let Ok(oldest) = today.checked_sub(jiff::Span::new().days(KEEP_DAYS)) {
            next.forget_before(&oldest.to_string());
        }
        next.forget_proposals_before(&today.to_string());
        if let Err(e) = self.save(&next).await {
            tracing::warn!(error = %e, "famille.json not written");
            return Err(Refused::Store);
        }
        *book = next;
        Ok((found, book.clone()))
    }

    /// The book as it is, less the proposals whose event is over.
    pub(crate) async fn book(&self) -> Book {
        let mut book = self.book.lock().await.clone();
        book.forget_proposals_before(&self.today().to_string());
        book
    }

    /// An agent's event, kept beside the calendar until a person decides.
    /// The same event already waiting, or in the family's calendar: nothing
    /// changes (`Waiting`, `InCalendar`).
    pub(crate) async fn propose(
        &self,
        event: Event,
        by: String,
        reason: Option<String>,
    ) -> Result<Proposed, String> {
        let today = self.today();
        let event = checked_proposal(event, today).map_err(Refused::message)?;
        let mut known = None;
        let kept = self
            .edit(|b| {
                // One nobody decided on in time takes no one's place.
                b.forget_proposals_before(&today.to_string());
                if let Some(same) = b.events.iter().find(|e| same_event(e, &event)) {
                    known = Some(Proposed::InCalendar(same.id.clone()));
                    return Err(Refused::NotFound);
                }
                if let Some(same) = b.proposals.iter().find(|p| same_event(&p.event, &event)) {
                    known = Some(Proposed::Waiting(same.event.id.clone()));
                    return Err(Refused::NotFound);
                }
                if b.proposals.len() >= MAX_PROPOSALS {
                    return Err(Refused::Invalid(format!(
                        "{MAX_PROPOSALS} events are waiting for a person already: ask the household to decide on them first"
                    )));
                }
                b.proposals.push(Proposal {
                    event: event.clone(),
                    by,
                    reason,
                    at: moli_core::now_ms(),
                });
                Ok(())
            })
            .await;
        match (known, kept) {
            (Some(known), _) => Ok(known),
            (None, Ok(_)) => Ok(Proposed::Kept(event)),
            (None, Err(r)) => Err(r.message()),
        }
    }

    /// The school holidays of the family's zone (`""`: none chosen), read
    /// again once a day.
    pub(crate) async fn school_holidays(&self) -> (String, Vec<Holidays>) {
        let zone = self.book.lock().await.school_zone.clone();
        let Some(url) = holidays_url(&zone) else {
            return (zone, Vec::new());
        };
        let mut kept = self.holidays.lock().await;
        let now = moli_core::now_ms();
        let fresh = kept
            .as_ref()
            .is_some_and(|(z, at, _)| *z == zone && now.saturating_sub(*at) < HOLIDAYS_EVERY_MS);
        if !fresh {
            let copy = self
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .map(|d| d.join(format!("vacances-scolaires-{zone}.ics")));
            let text = match moli_calendar::online::fetch(&url).await {
                Ok(bytes) => {
                    if let Some(copy) = &copy {
                        let _ = tokio::fs::write(copy, &bytes).await;
                    }
                    Some(String::from_utf8_lossy(&bytes).into_owned())
                }
                Err(e) => {
                    tracing::warn!(error = %e, "school holidays not read");
                    match &copy {
                        Some(copy) => tokio::fs::read_to_string(copy).await.ok(),
                        None => None,
                    }
                }
            };
            match text {
                Some(text) => *kept = Some((zone.clone(), now, holidays_of(&text, self.today()))),
                // Tried again in an hour rather than at each page.
                None if kept.as_ref().is_none_or(|(z, _, _)| *z != zone) => {
                    *kept = Some((
                        zone.clone(),
                        now - HOLIDAYS_EVERY_MS + 3_600_000,
                        Vec::new(),
                    ));
                }
                None => {}
            }
        }
        let list = kept.as_ref().map(|(_, _, l)| l.clone()).unwrap_or_default();
        (zone, list)
    }
}

/// What became of a proposal.
pub(crate) enum Proposed {
    /// Kept, as cleaned.
    Kept(Event),
    /// The same event waits already (its id).
    Waiting(String),
    /// The same event is in the family's calendar already (its id).
    InCalendar(String),
}

/// The same event, whoever proposes it and however its name is spaced.
fn same_event(a: &Event, b: &Event) -> bool {
    a.name.to_lowercase() == b.name.to_lowercase()
        && (&a.day, &a.last, &a.start, &a.end) == (&b.day, &b.last, &b.start, &b.end)
}

/// An agent's event as kept, or why not. Unlike what a person types, nothing
/// is cut nor dropped in silence: the agent is told, and writes it again.
fn checked_proposal(e: Event, today: jiff::civil::Date) -> Result<Event, Refused> {
    let refuse = |why: &str| Err(Refused::Invalid(why.to_owned()));
    let filled = |t: &Option<String>| t.as_deref().is_some_and(|t| !t.trim().is_empty());
    for (what, text) in [("location", &e.location), ("note", &e.note)] {
        if text
            .as_deref()
            .is_some_and(|t| t.trim().chars().count() > MAX_LINE)
        {
            return refuse(&format!("{what}: {MAX_LINE} characters at most"));
        }
    }
    if e.people.len() > MAX_PEOPLE || e.people.iter().any(|p| p.trim().chars().count() > MAX_NAME) {
        return refuse(&format!(
            "people: {MAX_PEOPLE} names at most, of {MAX_NAME} characters at most"
        ));
    }
    let (start, end) = (filled(&e.start), filled(&e.end));
    let clean = clean_event(Event {
        id: String::new(),
        ..e
    })?;
    if clean.last.is_some() && (start || end) {
        return refuse("an event of several days is all day long: no start nor end");
    }
    if end && !start {
        return refuse("end needs a start");
    }
    if clean.start.is_some() && clean.end.is_some() && clean.end <= clean.start {
        return refuse("end must be after start, the same day");
    }
    let far = today
        .checked_add(jiff::Span::new().years(2))
        .unwrap_or(today)
        .to_string();
    if clean.last_day() < today.to_string().as_str() || clean.day > far {
        return refuse("an event to come, within two years");
    }
    Ok(clean)
}

fn shown(book: &Book) -> Response {
    let mut v = serde_json::to_value(book).unwrap_or_default();
    v["stars"] = json!(book.stars());
    if let Some(o) = v.as_object_mut() {
        o.remove("banked");
    }
    Json(v).into_response()
}

enum Refused {
    Invalid(String),
    NotFound,
    Guest,
    Store,
}

impl Refused {
    /// Why, for an agent.
    fn message(self) -> String {
        match self {
            Self::Invalid(why) => why,
            Self::NotFound => moli_i18n::tr!("serveur.famille.inconnu"),
            Self::Guest => moli_i18n::tr!("serveur.famille.invite"),
            Self::Store => moli_i18n::tr!("serveur.personnes.pas_ecrit"),
        }
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Invalid(why) => (StatusCode::UNPROCESSABLE_ENTITY, why),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                moli_i18n::tr!("serveur.famille.inconnu"),
            ),
            Self::Guest => (
                StatusCode::FORBIDDEN,
                moli_i18n::tr!("serveur.famille.invite"),
            ),
            Self::Store => (
                StatusCode::INTERNAL_SERVER_ERROR,
                moli_i18n::tr!("serveur.personnes.pas_ecrit"),
            ),
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

fn may_read(caller: &Caller) -> Result<(), Refused> {
    if caller.is_household() {
        Ok(())
    } else {
        Err(Refused::Guest)
    }
}

fn may_write(caller: &Caller) -> Result<(), Refused> {
    may_read(caller)?;
    if caller
        .person
        .as_ref()
        .is_some_and(crate::people::PersonRef::is_guest)
    {
        return Err(Refused::Guest);
    }
    Ok(())
}

fn invalid(key: &str) -> Refused {
    Refused::Invalid(moli_i18n::tr(key))
}

/// A name as kept: trimmed, one line, not empty, not too long.
fn name(text: &str) -> Result<String, Refused> {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.is_empty() || one.chars().count() > MAX_NAME {
        return Err(invalid("serveur.famille.nom"));
    }
    Ok(one)
}

/// A short free text (an icon, a person, a place): trimmed, cut.
fn short(text: &str) -> String {
    text.trim().chars().take(MAX_NAME * 2).collect()
}

fn day(text: &str) -> Result<String, Refused> {
    text.trim()
        .parse::<jiff::civil::Date>()
        .map(|d| d.to_string())
        .map_err(|_| invalid("serveur.famille.jour"))
}

/// A day at most `back` days before today and `ahead` days after: the book
/// keeps no tick of a far year, nor a meal planned for one.
fn day_near(
    text: &str,
    today: jiff::civil::Date,
    back: i64,
    ahead: i64,
) -> Result<String, Refused> {
    let on = day(text)?;
    let first = today
        .checked_sub(jiff::Span::new().days(back))
        .unwrap_or(today);
    let last = today
        .checked_add(jiff::Span::new().days(ahead))
        .unwrap_or(today);
    if on.as_str() < first.to_string().as_str() || on.as_str() > last.to_string().as_str() {
        return Err(invalid("serveur.famille.jour"));
    }
    Ok(on)
}

fn hour(text: Option<&str>) -> Result<Option<String>, Refused> {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let (h, m) = text
        .split_once(':')
        .ok_or_else(|| invalid("serveur.famille.heure"))?;
    match (h.parse::<u8>(), m.parse::<u8>()) {
        (Ok(h), Ok(m)) if h < 24 && m < 60 => Ok(Some(format!("{h:02}:{m:02}"))),
        _ => Err(invalid("serveur.famille.heure")),
    }
}

fn id_or_new(id: &str) -> String {
    let id = id.trim();
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        new_id()
    } else {
        id.to_owned()
    }
}

fn too_many<T>(list: &[T]) -> Result<(), Refused> {
    if list.len() > MAX_ITEMS {
        Err(invalid("serveur.famille.trop"))
    } else {
        Ok(())
    }
}

fn clean_chore(c: Chore) -> Result<Chore, Refused> {
    let mut days: Vec<u8> = c.days.into_iter().filter(|d| (1..=7).contains(d)).collect();
    days.sort_unstable();
    days.dedup();
    if days.len() == 7 {
        days.clear();
    }
    Ok(Chore {
        id: id_or_new(&c.id),
        name: name(&c.name)?,
        icon: short(&c.icon),
        person: short(&c.person),
        days,
        stars: c.stars.clamp(1, 20),
    })
}

#[allow(clippy::needless_pass_by_value)] // as the other cleaners, by value
fn clean_reward(r: Reward) -> Result<Reward, Refused> {
    Ok(Reward {
        id: id_or_new(&r.id),
        name: name(&r.name)?,
        icon: short(&r.icon),
        stars: r.stars.clamp(1, 1000),
    })
}

fn clean_routine(r: Routine) -> Result<Routine, Refused> {
    if r.steps.len() > 20 {
        return Err(invalid("serveur.famille.trop"));
    }
    Ok(Routine {
        id: id_or_new(&r.id),
        name: name(&r.name)?,
        icon: short(&r.icon),
        person: short(&r.person),
        when: short(&r.when),
        steps: r
            .steps
            .into_iter()
            .map(|s| {
                Ok(Step {
                    name: name(&s.name)?,
                    icon: short(&s.icon),
                })
            })
            .collect::<Result<_, Refused>>()?,
    })
}

#[allow(clippy::needless_pass_by_value)] // as the other cleaners, by value
fn clean_countdown(c: Countdown) -> Result<Countdown, Refused> {
    Ok(Countdown {
        id: id_or_new(&c.id),
        name: name(&c.name)?,
        icon: short(&c.icon),
        day: day(&c.day)?,
    })
}

/// The longest an event may last: a year.
const MAX_EVENT_DAYS: i64 = 366;

/// An event's last day: none, or that same day, when it lasts one day;
/// refused before its first day or more than a year after it.
fn last_day(first: &str, last: Option<&str>) -> Result<Option<String>, Refused> {
    let Some(last) = last.map(str::trim).filter(|l| !l.is_empty()) else {
        return Ok(None);
    };
    let last = day(last)?;
    if last.as_str() == first {
        return Ok(None);
    }
    let (Ok(from), Ok(to)) = (
        first.parse::<jiff::civil::Date>(),
        last.parse::<jiff::civil::Date>(),
    ) else {
        return Err(invalid("serveur.famille.fin_evenement"));
    };
    let days = from.until(to).map_or(-1, |span| i64::from(span.get_days()));
    if !(1..MAX_EVENT_DAYS).contains(&days) {
        return Err(invalid("serveur.famille.fin_evenement"));
    }
    Ok(Some(last))
}

fn clean_event(e: Event) -> Result<Event, Refused> {
    let first = day(&e.day)?;
    let last = last_day(&first, e.last.as_deref())?;
    // Several days are all day long.
    let start = if last.is_none() {
        hour(e.start.as_deref())?
    } else {
        None
    };
    let end = if start.is_some() {
        hour(e.end.as_deref())?
    } else {
        None
    };
    let mut people: Vec<String> = e
        .people
        .iter()
        .map(|p| short(p))
        .filter(|p| !p.is_empty())
        .collect();
    people.dedup();
    Ok(Event {
        id: id_or_new(&e.id),
        name: name(&e.name)?,
        day: first,
        last,
        start,
        end,
        location: e.location.map(|l| short(&l)).filter(|l| !l.is_empty()),
        note: e.note.map(|l| short(&l)).filter(|l| !l.is_empty()),
        people,
        quiet: e.quiet,
    })
}

fn clean_schedule(s: Schedule) -> Result<Schedule, Refused> {
    let mut days: Vec<u8> = s.days.into_iter().filter(|d| (1..=7).contains(d)).collect();
    days.sort_unstable();
    days.dedup();
    let mut monthly: Vec<Monthly> = s
        .monthly
        .into_iter()
        .filter(|m| (1..=7).contains(&m.weekday) && (m.nth == -1 || (1..=4).contains(&m.nth)))
        .take(12)
        .collect();
    monthly.dedup();
    let start = hour(Some(&s.start))?.ok_or_else(|| invalid("serveur.famille.heure"))?;
    let end = hour(Some(&s.end))?.ok_or_else(|| invalid("serveur.famille.heure"))?;
    let mut off: Vec<String> = s.off.iter().map(|d| day(d)).collect::<Result<_, _>>()?;
    off.sort();
    off.dedup();
    if off.len() > 400 || s.changed.len() > 400 {
        return Err(invalid("serveur.famille.trop"));
    }
    let changed = s
        .changed
        .into_iter()
        .map(|(d, h)| {
            let start = hour(Some(&h.start))?.ok_or_else(|| invalid("serveur.famille.heure"))?;
            let end = hour(Some(&h.end))?.ok_or_else(|| invalid("serveur.famille.heure"))?;
            let who = |w: Option<String>| w.map(|w| short(&w));
            Ok((
                day(&d)?,
                Hours {
                    start,
                    end,
                    drop: who(h.drop),
                    pick: who(h.pick),
                },
            ))
        })
        .collect::<Result<_, Refused>>()?;
    let rides = s
        .rides
        .into_iter()
        .filter(|(d, _)| (1..=7).contains(d))
        .map(|(d, r)| {
            (
                d,
                Ride {
                    drop: short(&r.drop),
                    pick: short(&r.pick),
                },
            )
        })
        .filter(|(_, r)| !r.drop.is_empty() || !r.pick.is_empty())
        .collect();
    let bound = |d: Option<String>| {
        d.filter(|d| !d.trim().is_empty())
            .map(|d| day(&d))
            .transpose()
    };
    Ok(Schedule {
        id: id_or_new(&s.id),
        name: name(&s.name)?,
        icon: short(&s.icon),
        person: short(&s.person),
        start,
        end,
        days,
        monthly,
        school: s.school,
        from: bound(s.from)?,
        until: bound(s.until)?,
        off,
        changed,
        travel: s.travel.min(180),
        rides,
    })
}

type Fam = Extension<Arc<Family>>;

async fn read(Extension(family): Fam, caller: Caller) -> Response {
    if let Err(r) = may_read(&caller) {
        return r.into_response();
    }
    shown(&family.book().await)
}

/// Each item of a list read and cleaned.
fn each<T: for<'de> Deserialize<'de>, U>(
    list: Vec<serde_json::Value>,
    clean: fn(T) -> Result<U, Refused>,
) -> Result<Vec<U>, Refused> {
    list.into_iter()
        .map(|v| {
            serde_json::from_value::<T>(v)
                .map_err(|e| Refused::Invalid(e.to_string()))
                .and_then(clean)
        })
        .collect()
}

/// The whole list of one kind (as the page edits it).
async fn put_list(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(kind): UrlPath<String>,
    Json(list): Json<Vec<serde_json::Value>>,
) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    if let Err(r) = too_many(&list) {
        return r.into_response();
    }
    match kind.as_str() {
        "taches" => match each(list, clean_chore) {
            Ok(list) => {
                family
                    .change(|b| {
                        // A chore gone takes its ticks of the days to come, not its stars.
                        b.chores = list;
                        Ok(())
                    })
                    .await
            }
            Err(r) => r.into_response(),
        },
        "horaires" => match each(list, clean_schedule) {
            Ok(list) => {
                family
                    .change(|b| {
                        b.schedules = list;
                        Ok(())
                    })
                    .await
            }
            Err(r) => r.into_response(),
        },
        "recompenses" => match each(list, clean_reward) {
            Ok(list) => {
                family
                    .change(|b| {
                        b.rewards = list;
                        Ok(())
                    })
                    .await
            }
            Err(r) => r.into_response(),
        },
        "routines" => match each(list, clean_routine) {
            Ok(list) => {
                family
                    .change(|b| {
                        let steps: HashMap<&str, usize> = list
                            .iter()
                            .map(|r| (r.id.as_str(), r.steps.len()))
                            .collect();
                        b.steps
                            .retain(|s| steps.get(s.routine.as_str()).is_some_and(|n| s.step < *n));
                        b.routines = list;
                        Ok(())
                    })
                    .await
            }
            Err(r) => r.into_response(),
        },
        "comptes" => match each(list, clean_countdown) {
            Ok(list) => {
                family
                    .change(|b| {
                        b.countdowns = list;
                        Ok(())
                    })
                    .await
            }
            Err(r) => r.into_response(),
        },
        _ => Refused::NotFound.into_response(),
    }
}

#[derive(Deserialize)]
struct OnDay {
    day: String,
}

/// A chore ticked (or unticked) on a day: its stars to its person.
async fn tick_chore(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<OnDay>,
) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    // A tick is for a day gone by or today, within what the book keeps.
    let on = match day_near(&body.day, family.today(), KEEP_DAYS, 0) {
        Ok(d) => d,
        Err(r) => return r.into_response(),
    };
    family
        .change(|b| {
            let chore = b
                .chores
                .iter()
                .find(|c| c.id == id)
                .ok_or(Refused::NotFound)?
                .clone();
            if let Some(i) = b.done.iter().position(|d| d.chore == id && d.day == on) {
                b.done.remove(i);
            } else {
                b.done.push(Done {
                    chore: chore.id,
                    person: chore.person,
                    day: on,
                    stars: chore.stars,
                });
            }
            Ok(())
        })
        .await
}

async fn tick_step(
    Extension(family): Fam,
    caller: Caller,
    UrlPath((id, step)): UrlPath<(String, usize)>,
    Json(body): Json<OnDay>,
) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    // A tick is for a day gone by or today, within what the book keeps.
    let on = match day_near(&body.day, family.today(), KEEP_DAYS, 0) {
        Ok(d) => d,
        Err(r) => return r.into_response(),
    };
    family
        .change(|b| {
            let routine = b
                .routines
                .iter()
                .find(|r| r.id == id)
                .ok_or(Refused::NotFound)?;
            if step >= routine.steps.len() {
                return Err(Refused::NotFound);
            }
            if let Some(i) = b
                .steps
                .iter()
                .position(|s| s.routine == id && s.step == step && s.day == on)
            {
                b.steps.remove(i);
            } else {
                b.steps.push(StepDone {
                    routine: id.clone(),
                    step,
                    day: on,
                });
            }
            Ok(())
        })
        .await
}

#[derive(Deserialize)]
struct Taker {
    person: String,
}

/// A reward taken: its stars leave the person's.
async fn take_reward(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<Taker>,
) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    family
        .change(|b| {
            let reward = b
                .rewards
                .iter()
                .find(|r| r.id == id)
                .ok_or(Refused::NotFound)?
                .clone();
            let person = short(&body.person);
            let has = b.stars().get(&person).copied().unwrap_or(0);
            if has < i64::from(reward.stars) {
                return Err(invalid("serveur.famille.pas_assez"));
            }
            b.spent.insert(
                0,
                Spent {
                    reward: reward.id,
                    name: reward.name,
                    person,
                    stars: reward.stars,
                    at: moli_core::now_ms(),
                },
            );
            Ok(())
        })
        .await
}

/// The day's meals (all empty: none).
async fn put_meal(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(on): UrlPath<String>,
    Json(meal): Json<Meal>,
) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    // Meals are planned ahead, a year at most.
    let on = match day_near(&on, family.today(), KEEP_DAYS, 366) {
        Ok(d) => d,
        Err(r) => return r.into_response(),
    };
    let meal = Meal {
        midi: short(&meal.midi),
        soir: short(&meal.soir),
        ingredients: meal
            .ingredients
            .iter()
            .map(|i| short(i))
            .filter(|i| !i.is_empty())
            .take(40)
            .collect(),
    };
    family
        .change(|b| {
            if meal == Meal::default() {
                b.meals.remove(&on);
            } else {
                b.meals.insert(on, meal);
            }
            Ok(())
        })
        .await
}

async fn add_event(Extension(family): Fam, caller: Caller, Json(event): Json<Event>) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    let event = match clean_event(Event {
        id: String::new(),
        ..event
    }) {
        Ok(e) => e,
        Err(r) => return r.into_response(),
    };
    family
        .change(|b| {
            too_many(&b.events)?;
            b.events.push(event);
            Ok(())
        })
        .await
}

async fn set_event(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(id): UrlPath<String>,
    Json(event): Json<Event>,
) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    let event = match clean_event(Event {
        id: id.clone(),
        ..event
    }) {
        Ok(e) => e,
        Err(r) => return r.into_response(),
    };
    family
        .change(|b| {
            let slot = b
                .events
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or(Refused::NotFound)?;
            *slot = event;
            Ok(())
        })
        .await
}

async fn drop_event(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(id): UrlPath<String>,
) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    family
        .change(|b| {
            let before = b.events.len();
            b.events.retain(|e| e.id != id);
            if b.events.len() == before {
                Err(Refused::NotFound)
            } else {
                Ok(())
            }
        })
        .await
}

/// The journal's name of an agent's proposal. Neither the event's name nor
/// its day is journaled: agents read the journal, a remote one too.
pub(crate) fn proposal_setting(id: &str) -> String {
    format!("famille.propositions.{id}")
}

/// A person decides on an agent's event: added to the family's calendar as
/// they read it, or refused. Journaled.
async fn decide(hub: &Hub, family: &Family, caller: &Caller, id: &str, add: bool) -> Response {
    if let Err(r) = may_write(caller) {
        return r.into_response();
    }
    let decided = family
        .edit(|b| {
            let at = b
                .proposals
                .iter()
                .position(|p| p.event.id == id)
                .ok_or(Refused::NotFound)?;
            let proposal = b.proposals.remove(at);
            if add {
                too_many(&b.events)?;
                b.events.push(proposal.event);
            }
            Ok(())
        })
        .await;
    let ((), book) = match decided {
        Ok(done) => done,
        Err(r) => return r.into_response(),
    };
    hub.record_setting(
        Origin::Ui,
        Some(caller.describe()),
        &proposal_setting(id),
        Some(Value::Text(
            moli_i18n::tr!("serveur.famille.proposition.proposee").into(),
        )),
        Value::Text(
            moli_i18n::tr(if add {
                "serveur.famille.proposition.ajoutee"
            } else {
                "serveur.famille.proposition.refusee"
            })
            .into(),
        ),
    );
    // The other screens read the book again.
    hub.layout_changed();
    shown(&book)
}

async fn add_proposal(
    State(hub): State<Hub>,
    Extension(family): Fam,
    caller: Caller,
    UrlPath(id): UrlPath<String>,
) -> Response {
    decide(&hub, &family, &caller, &id, true).await
}

async fn refuse_proposal(
    State(hub): State<Hub>,
    Extension(family): Fam,
    caller: Caller,
    UrlPath(id): UrlPath<String>,
) -> Response {
    decide(&hub, &family, &caller, &id, false).await
}

#[derive(Deserialize)]
struct Photos {
    photos: Vec<String>,
    #[serde(default)]
    people: Vec<String>,
}

/// The events a photo of a document announces, proposed (nothing kept).
async fn read_document(
    Extension(Moli(moli)): Extension<Moli>,
    caller: Caller,
    Json(body): Json<Photos>,
) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    let photos: Result<Vec<Vec<u8>>, _> = body
        .photos
        .iter()
        .map(|p| base64::engine::general_purpose::STANDARD.decode(p.trim()))
        .collect();
    let Ok(photos) = photos else {
        return invalid("serveur.famille.photo").into_response();
    };
    if photos.iter().any(|p| !crate::photos::is_picture(p)) {
        return invalid("serveur.famille.photo").into_response();
    }
    let Some(moli) = moli else {
        return crate::assistant::failure(&moli_assistant::AssistantError::NotConfigured(
            "no assistant".into(),
        ));
    };
    let people: Vec<String> = body
        .people
        .iter()
        .map(|p| short(p))
        .filter(|p| !p.is_empty())
        .take(20)
        .collect();
    match moli.read_flyer(&photos, &people).await {
        Ok(read) => Json(read).into_response(),
        Err(e) => crate::assistant::failure(&e),
    }
}

/// School holidays, as local days: `from` (first day) to `until` (the day
/// after the last).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Holidays {
    pub name: String,
    pub from: String,
    pub until: String,
}

/// The national education's calendar of a zone's school holidays.
fn holidays_url(zone: &str) -> Option<String> {
    matches!(zone, "A" | "B" | "C").then(|| {
        format!(
            "https://fr.ftp.opendatasoft.com/openscol/fr-en-calendrier-scolaire/Zone-{zone}.ics"
        )
    })
}

/// The holidays a calendar file gives for the pupils, from a year ago on
/// (teachers' own days left out).
fn holidays_of(text: &str, today: jiff::civil::Date) -> Vec<Holidays> {
    let tz = jiff::tz::TimeZone::get("Europe/Paris").unwrap_or(jiff::tz::TimeZone::UTC);
    let since = today
        .checked_sub(jiff::Span::new().days(400))
        .unwrap_or(today);
    let mut out: Vec<Holidays> = moli_calendar::ics::parse(text, &tz)
        .events
        .into_iter()
        .filter(|e| e.until >= since && !e.name.to_lowercase().contains("enseignant"))
        .map(|e| Holidays {
            name: e.name.trim().to_owned(),
            from: e.from.to_string(),
            // A day given as both start and end is that one day.
            until: if e.until > e.from {
                e.until
            } else {
                e.from.tomorrow().unwrap_or(e.from)
            }
            .to_string(),
        })
        .collect();
    out.sort_by(|a, b| a.from.cmp(&b.from));
    out.dedup();
    out
}

const HOLIDAYS_EVERY_MS: u64 = 24 * 3600 * 1000;

/// `GET /api/famille/vacances`: the zone's school holidays, read again once
/// a day (the last ones read kept when the address does not answer, and a
/// copy beside the book for a start without network).
async fn school_holidays(Extension(family): Fam, caller: Caller) -> Response {
    if let Err(r) = may_read(&caller) {
        return r.into_response();
    }
    let (zone, list) = family.school_holidays().await;
    Json(json!({ "zone": zone, "holidays": list })).into_response()
}

#[derive(Deserialize)]
struct ZoneBody {
    zone: String,
}

async fn put_zone(Extension(family): Fam, caller: Caller, Json(body): Json<ZoneBody>) -> Response {
    if let Err(r) = may_write(&caller) {
        return r.into_response();
    }
    let zone = body.zone.trim().to_uppercase();
    if !zone.is_empty() && holidays_url(&zone).is_none() {
        return invalid("serveur.famille.zone").into_response();
    }
    family
        .change(|b| {
            b.school_zone = zone;
            Ok(())
        })
        .await
}

/// A photo's name: a person's name made plain by the page (`alex`,
/// `jean-pierre`), never a path.
fn who(text: &str) -> Result<String, Refused> {
    let ok = !text.is_empty()
        && text.len() <= 40
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(text.to_owned())
    } else {
        Err(Refused::NotFound)
    }
}

async fn get_photo(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(name): UrlPath<String>,
) -> Response {
    if let Err(r) = may_read(&caller) {
        return r.into_response();
    }
    let (Ok(name), Some(dir)) = (who(&name), &family.photos) else {
        return Refused::NotFound.into_response();
    };
    match tokio::fs::read(dir.join(name)).await {
        Ok(bytes) => match crate::photos::kind(&bytes) {
            Some(kind) => (
                [
                    (axum::http::header::CONTENT_TYPE, kind),
                    // The address changes with the photo (`?v=`).
                    (axum::http::header::CACHE_CONTROL, "private, max-age=604800"),
                ],
                bytes,
            )
                .into_response(),
            None => Refused::NotFound.into_response(),
        },
        Err(_) => Refused::NotFound.into_response(),
    }
}

/// A photo given (`bytes`) or taken away (`None`): anyone of the household
/// but a guest, like the account's photos.
async fn change_photo(
    family: &Family,
    caller: &Caller,
    name: &str,
    bytes: Option<&[u8]>,
) -> Response {
    if let Err(r) = may_write(caller) {
        return r.into_response();
    }
    let (Ok(name), Some(dir)) = (who(name), family.photos.clone()) else {
        return Refused::NotFound.into_response();
    };
    if let Some(bytes) = bytes
        && (bytes.len() > crate::photos::MAX || !crate::photos::is_picture(bytes))
    {
        return invalid("serveur.personnes.photo_invalide").into_response();
    }
    let path = dir.join(&name);
    let written = match bytes {
        Some(bytes) => {
            async {
                tokio::fs::create_dir_all(&dir).await?;
                let part = path.with_extension("part");
                tokio::fs::write(&part, bytes).await?;
                tokio::fs::rename(&part, &path).await
            }
            .await
        }
        None => match tokio::fs::remove_file(&path).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    if let Err(e) = written {
        tracing::warn!(error = %e, "family photo not written");
        return Refused::Store.into_response();
    }
    let at = bytes.map(|_| moli_core::now_ms());
    family
        .change(|b| {
            match at {
                Some(at) => b.photos.insert(name, at),
                None => b.photos.remove(&name),
            };
            Ok(())
        })
        .await
}

async fn put_photo(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(name): UrlPath<String>,
    bytes: axum::body::Bytes,
) -> Response {
    change_photo(&family, &caller, &name, Some(&bytes)).await
}

async fn drop_photo(
    Extension(family): Fam,
    caller: Caller,
    UrlPath(name): UrlPath<String>,
) -> Response {
    change_photo(&family, &caller, &name, None).await
}

pub(crate) fn routes(family: Arc<Family>, humans: &Arc<Sessions>) -> Router<Hub> {
    Router::new()
        .route("/api/famille", get(read))
        .route("/api/famille/listes/{kind}", put(put_list))
        .route("/api/famille/taches/{id}/fait", post(tick_chore))
        .route("/api/famille/routines/{id}/etapes/{step}", post(tick_step))
        .route("/api/famille/recompenses/{id}/prendre", post(take_reward))
        .route("/api/famille/repas/{day}", put(put_meal))
        .route("/api/famille/vacances", get(school_holidays))
        .route("/api/famille/zone", put(put_zone))
        .route("/api/famille/evenements", post(add_event))
        .route(
            "/api/famille/evenements/{id}",
            put(set_event).merge(delete(drop_event)),
        )
        // An agent's event (`propose_calendar_event`): a person decides.
        .route(
            "/api/famille/propositions/{id}/ajouter",
            crate::human_only(post(add_proposal), humans),
        )
        .route(
            "/api/famille/propositions/{id}",
            crate::human_only(delete(refuse_proposal), humans),
        )
        .route(
            "/api/famille/photos/{who}",
            get(get_photo)
                .merge(put(put_photo))
                .merge(delete(drop_photo)),
        )
        .route(
            "/api/famille/lire",
            crate::upload(post(read_document), MAX_UPLOAD, humans),
        )
        .layer(Extension(family))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> jiff::civil::Date {
        Family::open(None, None).today()
    }

    /// An unreadable book is set aside, never written over (it would be
    /// lost at the next change).
    #[test]
    fn an_unreadable_book_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("moli-famille-{}", moli_core::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        std::fs::write(&file, "pas du json").unwrap();
        let family = Family::open(Some(&dir), None);
        assert!(!family.stuck);
        assert!(!file.exists());
        let aside: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains("illisible"))
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(
            std::fs::read_to_string(aside[0].path()).unwrap(),
            "pas du json"
        );
        let (book, stuck) = read_book(&dir.join("absent.json"));
        assert!(!stuck);
        assert!(book.chores.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn school_holidays_are_read_from_the_calendar() {
        let year = today().year() + 1;
        let text = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:{year}0410\r\nDTEND;VALUE=DATE:{year}0426\r\nSUMMARY:Vacances de Printemps\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:{year}0831\r\nDTEND;VALUE=DATE:{year}0903\r\nSUMMARY:Vacances d'Été(prérentrée Enseignants)\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20170101\r\nDTEND;VALUE=DATE:20170102\r\nSUMMARY:Ancien\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        let got = holidays_of(&text, today());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].from, format!("{year}-04-10"));
        assert_eq!(got[0].until, format!("{year}-04-26"));
        assert!(holidays_url("C").is_some());
        assert!(holidays_url("../x").is_none());
    }

    #[test]
    fn a_schedule_is_kept_clean() {
        let s = clean_schedule(Schedule {
            name: "Crèche".into(),
            person: "Sam".into(),
            start: "8:30".into(),
            end: "17:00".into(),
            days: vec![5, 1, 9, 1],
            monthly: vec![
                Monthly { weekday: 3, nth: 1 },
                Monthly { weekday: 3, nth: 7 },
            ],
            off: vec!["2027-01-08".into()],
            travel: 900,
            rides: BTreeMap::from([
                (
                    1,
                    Ride {
                        drop: " Alex ".into(),
                        pick: String::new(),
                    },
                ),
                (9, Ride::default()),
                (2, Ride::default()),
            ]),
            ..Schedule::default()
        })
        .ok()
        .unwrap();
        assert_eq!(s.start, "08:30");
        assert_eq!(s.days, vec![1, 5]);
        assert_eq!(s.monthly, vec![Monthly { weekday: 3, nth: 1 }]);
        assert_eq!(s.travel, 180);
        assert_eq!(
            s.rides,
            BTreeMap::from([(
                1,
                Ride {
                    drop: "Alex".into(),
                    pick: String::new()
                }
            )])
        );
        assert!(!s.id.is_empty());
        assert!(
            clean_schedule(Schedule {
                name: "x".into(),
                start: "25:00".into(),
                end: "10:00".into(),
                ..Schedule::default()
            })
            .is_err()
        );
    }

    #[test]
    fn a_photo_name_is_never_a_path() {
        assert!(who("alex").is_ok());
        assert!(who("jean-pierre2").is_ok());
        for bad in ["", "../people.json", "Alex", "a/b", "é", &"x".repeat(41)] {
            assert!(who(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn stars_are_earned_spent_and_kept_when_ticks_are_forgotten() {
        let mut b = Book::default();
        b.done.push(Done {
            chore: "a".into(),
            person: "Alex".into(),
            day: "2026-01-01".into(),
            stars: 3,
        });
        b.done.push(Done {
            chore: "a".into(),
            person: "Alex".into(),
            day: "2026-12-01".into(),
            stars: 2,
        });
        b.spent.push(Spent {
            reward: "r".into(),
            name: "Glace".into(),
            person: "Alex".into(),
            stars: 4,
            at: 0,
        });
        assert_eq!(b.stars().get("Alex"), Some(&1));
        b.forget_before("2026-06-01");
        assert_eq!(b.done.len(), 1);
        assert_eq!(b.stars().get("Alex"), Some(&1));
    }

    #[test]
    fn things_are_cleaned_before_kept() {
        let c = clean_chore(Chore {
            name: "  Mettre   la table ".into(),
            days: vec![9, 1, 1, 3],
            stars: 0,
            ..Chore::default()
        })
        .ok()
        .unwrap();
        assert_eq!(
            (c.name.as_str(), c.days.clone(), c.stars),
            ("Mettre la table", vec![1, 3], 1)
        );
        assert!(!c.id.is_empty());
        assert!(
            clean_chore(Chore {
                name: " ".into(),
                ..Chore::default()
            })
            .is_err()
        );
        let e = clean_event(Event {
            name: "Spectacle".into(),
            day: "2026-12-18".into(),
            start: Some("9:5".into()),
            end: Some("10:00".into()),
            ..Event::default()
        })
        .ok()
        .unwrap();
        assert_eq!(e.start.as_deref(), Some("09:05"));
        let e = clean_event(Event {
            name: "Sortie".into(),
            day: "2026-12-18".into(),
            end: Some("10:00".into()),
            ..Event::default()
        })
        .ok()
        .unwrap();
        assert_eq!(e.end, None);
        assert!(
            clean_event(Event {
                name: "x".into(),
                day: "18/12".into(),
                ..Event::default()
            })
            .is_err()
        );
        assert!(
            clean_event(Event {
                name: "x".into(),
                day: "2026-12-18".into(),
                start: Some("25:00".into()),
                ..Event::default()
            })
            .is_err()
        );
    }

    #[test]
    fn an_event_may_last_several_days_and_be_a_quiet_day() {
        let e = clean_event(Event {
            name: "Vacances au ski".into(),
            day: "2027-02-13".into(),
            last: Some(" 2027-02-20 ".into()),
            start: Some("08:00".into()),
            end: Some("09:00".into()),
            quiet: true,
            ..Event::default()
        })
        .ok()
        .unwrap();
        assert_eq!(e.last.as_deref(), Some("2027-02-20"));
        assert!(e.quiet);
        assert_eq!((e.start, e.end), (None, None), "several days: all day long");
        // Its last day the same as the first: one day.
        let one = clean_event(Event {
            name: "Pont".into(),
            day: "2027-05-07".into(),
            last: Some("2027-05-07".into()),
            ..Event::default()
        })
        .ok()
        .unwrap();
        assert_eq!(one.last, None);
        for last in ["2027-02-12", "2028-02-14", "13/02"] {
            assert!(
                clean_event(Event {
                    name: "x".into(),
                    day: "2027-02-13".into(),
                    last: Some(last.into()),
                    ..Event::default()
                })
                .is_err(),
                "{last}"
            );
        }
    }

    #[test]
    fn a_book_written_before_reads_the_same_and_is_written_the_same() {
        let before = r#"{"events":[{"id":"a","name":"Spectacle","day":"2026-12-18","start":"09:00","end":"10:00","location":null,"note":null,"people":[]}]}"#;
        let book: Book = serde_json::from_str(before).unwrap();
        assert_eq!(book.events[0].last, None);
        assert!(!book.events[0].quiet);
        let again = serde_json::to_value(&book.events[0]).unwrap();
        assert!(again.get("last").is_none() && again.get("quiet").is_none());
    }

    fn soon(days: i64) -> String {
        today()
            .checked_add(jiff::Span::new().days(days))
            .unwrap()
            .to_string()
    }

    #[test]
    fn an_agents_event_is_refused_rather_than_cut() {
        type Change<'a> = &'a dyn Fn(&mut Event);
        let event = |f: &dyn Fn(&mut Event)| {
            let mut e = Event {
                name: "Congés".into(),
                day: soon(10),
                ..Event::default()
            };
            f(&mut e);
            checked_proposal(e, today()).map_err(Refused::message)
        };
        assert!(event(&|_| ()).is_ok());
        assert!(event(&|e| e.last = Some(soon(14))).is_ok());
        // Begun, not over yet.
        assert!(
            event(&|e| {
                e.day = soon(-2);
                e.last = Some(soon(2));
            })
            .is_ok()
        );
        let long = "x".repeat(MAX_LINE + 1);
        let wrong: [(&str, Change); 9] = [
            ("name", &|e| e.name = "x".repeat(MAX_NAME + 1)),
            ("location", &|e| e.location = Some(long.clone())),
            ("note", &|e| e.note = Some(long.clone())),
            ("people", &|e| {
                e.people = vec!["Alex".into(); MAX_PEOPLE + 1];
            }),
            ("past", &|e| e.day = soon(-1)),
            ("far", &|e| e.day = soon(1000)),
            ("end alone", &|e| e.end = Some("10:00".into())),
            ("end first", &|e| {
                e.start = Some("10:00".into());
                e.end = Some("09:00".into());
            }),
            ("hours over days", &|e| {
                e.last = Some(soon(12));
                e.start = Some("10:00".into());
            }),
        ];
        for (what, change) in wrong {
            assert!(event(change).is_err(), "{what}");
        }
    }

    #[tokio::test]
    async fn proposals_wait_apart_once_each_and_no_more_than_the_house_can_read() {
        let family = Family::open(None, None);
        let event = |name: &str| Event {
            name: name.into(),
            day: soon(5),
            quiet: true,
            ..Event::default()
        };
        let Ok(Proposed::Kept(kept)) = family.propose(event("Congés"), "agent".into(), None).await
        else {
            panic!("kept");
        };
        let Ok(Proposed::Waiting(id)) = family
            .propose(event("  congés "), "autre".into(), None)
            .await
        else {
            panic!("waiting already");
        };
        assert_eq!(id, kept.id);
        for i in 1..MAX_PROPOSALS {
            assert!(
                family
                    .propose(event(&format!("e{i}")), "agent".into(), None)
                    .await
                    .is_ok()
            );
        }
        assert!(
            family
                .propose(event("de trop"), "agent".into(), None)
                .await
                .is_err()
        );
        let book = family.book().await;
        assert_eq!(book.proposals.len(), MAX_PROPOSALS);
        assert!(book.events.is_empty(), "in no calendar");
        // The calendar driver reads the book: no quiet day from a proposal.
        let text = serde_json::to_string(&book).unwrap();
        assert!(
            moli_calendar::famille::parse(&text)
                .unwrap()
                .quiet
                .is_empty()
        );
    }

    #[tokio::test]
    async fn an_event_in_the_calendar_is_not_proposed_again() {
        let family = Family::open(None, None);
        let event = |name: &str, start: Option<&str>| Event {
            name: name.into(),
            day: soon(5),
            start: start.map(str::to_owned),
            ..Event::default()
        };
        let Ok(Proposed::Kept(kept)) = family
            .propose(event("Dentiste", Some("10:00")), "agent".into(), None)
            .await
        else {
            panic!("kept");
        };
        // A person adds it.
        let added = family
            .edit(|b| {
                let proposal = b.proposals.remove(0);
                b.events.push(proposal.event);
                Ok(())
            })
            .await;
        assert!(added.is_ok());
        let Ok(Proposed::InCalendar(id)) = family
            .propose(event(" dentiste", Some("10:00")), "agent".into(), None)
            .await
        else {
            panic!("in the calendar already");
        };
        assert_eq!(id, kept.id);
        assert!(family.book().await.proposals.is_empty());
        // At another hour, it is another event.
        assert!(matches!(
            family
                .propose(event("Dentiste", Some("15:00")), "agent".into(), None)
                .await,
            Ok(Proposed::Kept(_))
        ));
    }

    #[tokio::test]
    async fn a_proposal_whose_event_is_over_goes_and_leaves_its_place() {
        let family = Family::open(None, None);
        let proposal = |day: String, last: Option<String>| Proposal {
            event: Event {
                id: new_id(),
                name: "Marché".into(),
                day,
                last,
                ..Event::default()
            },
            ..Proposal::default()
        };
        {
            let mut book = family.book.lock().await;
            book.proposals = vec![proposal(soon(-1), None); MAX_PROPOSALS - 1];
            // Begun, not over yet.
            book.proposals.push(proposal(soon(-1), Some(soon(1))));
        }
        assert_eq!(family.book().await.proposals.len(), 1);
        let event = Event {
            name: "Dentiste".into(),
            day: soon(5),
            ..Event::default()
        };
        assert!(family.propose(event, "agent".into(), None).await.is_ok());
        assert_eq!(family.book.lock().await.proposals.len(), 2);
    }

    /// These two zones never share a day: the evening's event of a house
    /// west of Greenwich is not over because UTC has turned the page.
    #[tokio::test]
    async fn today_is_the_houses_day() {
        let west = Family::open(None, Some("Etc/GMT+12"));
        let east = Family::open(None, Some("Etc/GMT-14"));
        let day = west.today();
        assert!(day < east.today());
        let tonight = || Event {
            name: "Ce soir".into(),
            day: day.to_string(),
            ..Event::default()
        };
        assert!(west.propose(tonight(), "agent".into(), None).await.is_ok());
        assert!(east.propose(tonight(), "agent".into(), None).await.is_err());
    }
}
