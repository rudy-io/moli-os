//! The agenda: a calendar's events at their hours, their repetitions
//! unrolled, for a page that shows a day, a week or a month (the wall's
//! calendar). The driver's points keep reading days ([`crate::ics`]); this
//! reads the same files with what a family calendar needs on top: times,
//! places, events that come back every week.
//!
//! Read: `VEVENT`s with `SUMMARY`, `LOCATION`, `DTSTART` (a date, or a time
//! in UTC, in a `TZID` zone or floating), `DTEND` or `DURATION`,
//! `STATUS:CANCELLED` (left out), `RRULE` (`FREQ` `DAILY`, `WEEKLY`,
//! `MONTHLY` or `YEARLY`, with `INTERVAL`, `COUNT`, `UNTIL`, `BYDAY` (with
//! its rank in a month: `2MO`, `-1FR`), `BYMONTHDAY`, `BYMONTH`, `WKST`),
//! `EXDATE`, and `RECURRENCE-ID` (one time of a series moved or cancelled,
//! as calendars export it). A rule with anything else (`BYSETPOS`,
//! `BYWEEKNO`, an hourly rule…) is not followed: the event counts once.
//! A time repeats at the same hour of its own zone, across summer time.

use std::collections::HashMap;

use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Span, Timestamp};

use crate::ics::{Property, civil_date, duration, number, property, text, unfolded};

/// At most this many repetitions of one event are worked out (a daily
/// event of thirty years), however far the page looks.
const MAX_STEPS: usize = 12_000;

/// A start or an end: a day (all day long), or a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Moment {
    Day(Date),
    At(Timestamp),
}

/// One time an event happens. A day event ends the day after its last day
/// (as the format writes it); a timed one at its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub name: String,
    pub location: Option<String>,
    pub start: Moment,
    pub end: Moment,
}

/// What a file held, for the agenda.
#[derive(Debug, Default)]
pub struct Agenda {
    events: Vec<Master>,
    /// Times of a series moved or cancelled, by the series' `UID`.
    moved: HashMap<String, Vec<Moment>>,
    /// Events left out: no start, or a start that does not read.
    pub skipped: usize,
    /// Events whose repetition is not followed (counted once).
    pub unrepeated: usize,
}

#[derive(Clone, Debug)]
enum Start {
    Day(Date),
    /// A civil time in its zone: repeated at the same hour there.
    At(DateTime, TimeZone),
}

impl Start {
    fn date(&self) -> Date {
        match self {
            Self::Day(d) => *d,
            Self::At(dt, _) => dt.date(),
        }
    }

    /// The same start on another day.
    fn on(&self, day: Date) -> Option<Moment> {
        match self {
            Self::Day(_) => Some(Moment::Day(day)),
            Self::At(dt, zone) => zone
                .to_timestamp(day.to_datetime(dt.time()))
                .ok()
                .map(Moment::At),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Until {
    Day(Date),
    At(Timestamp),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<u32>,
    until: Option<Until>,
    /// `(rank, weekday)`: rank 0 = every one.
    by_day: Vec<(i8, Weekday)>,
    by_month_day: Vec<i8>,
    by_month: Vec<i8>,
    week_start: Weekday,
}

#[derive(Clone, Debug)]
struct Master {
    uid: Option<String>,
    name: String,
    location: Option<String>,
    start: Start,
    /// Days for a day event, the exact length for a timed one.
    length: Length,
    rule: Option<Rule>,
    except: Vec<Moment>,
    /// This one replaces a time of its series (`RECURRENCE-ID`).
    replaces: Option<Moment>,
}

#[derive(Clone, Copy, Debug)]
enum Length {
    Days(i64),
    Exact(SignedDuration),
}

fn weekday(code: &str) -> Option<Weekday> {
    Some(match code {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        _ => return None,
    })
}

/// A list of small numbers (`1,15,-1`), each within `range`, never 0.
fn numbers(value: &str, range: std::ops::RangeInclusive<i32>) -> Result<Vec<i8>, ()> {
    value
        .split(',')
        .map(|n| {
            let n = n.trim();
            let (negative, digits) = match n.strip_prefix('-') {
                Some(d) => (true, d),
                None => (false, n.strip_prefix('+').unwrap_or(n)),
            };
            let n = number(digits).ok_or(())?;
            let n = if negative { -n } else { n };
            if n == 0 || !range.contains(&n) {
                return Err(());
            }
            i8::try_from(n).map_err(|_| ())
        })
        .collect()
}

fn rule(value: &str, zone: &TimeZone) -> Result<Rule, ()> {
    let mut freq = None;
    let mut rule = Rule {
        freq: Freq::Daily,
        interval: 1,
        count: None,
        until: None,
        by_day: Vec::new(),
        by_month_day: Vec::new(),
        by_month: Vec::new(),
        week_start: Weekday::Monday,
    };
    for part in value.trim().split(';').filter(|p| !p.trim().is_empty()) {
        let (key, value) = part.split_once('=').ok_or(())?;
        let value = value.trim().to_ascii_uppercase();
        match key.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = Some(match value.as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return Err(()),
                });
            }
            "INTERVAL" => {
                rule.interval = value.parse().map_err(|_| ())?;
                if !(1..=1000).contains(&rule.interval) {
                    return Err(());
                }
            }
            "COUNT" => rule.count = Some(value.parse().map_err(|_| ())?),
            "UNTIL" => {
                rule.until = Some(if value.len() == 8 {
                    Until::Day(civil_date(&value).ok_or(())?)
                } else {
                    match moment(&value, None, zone).ok_or(())? {
                        Moment::At(at) => Until::At(at),
                        Moment::Day(d) => Until::Day(d),
                    }
                });
            }
            "BYDAY" => {
                for code in value.split(',') {
                    let code = code.trim();
                    if code.len() < 2 || !code.is_ascii() {
                        return Err(());
                    }
                    let (rank, day) = code.split_at(code.len() - 2);
                    let rank = if rank.is_empty() {
                        0
                    } else {
                        *numbers(rank, -53..=53)?.first().ok_or(())?
                    };
                    rule.by_day.push((rank, weekday(day).ok_or(())?));
                }
            }
            "BYMONTHDAY" => rule.by_month_day = numbers(&value, -31..=31)?,
            "BYMONTH" => rule.by_month = numbers(&value, 1..=12)?,
            "WKST" => rule.week_start = weekday(&value).ok_or(())?,
            _ => return Err(()),
        }
    }
    rule.freq = freq.ok_or(())?;
    // A rank only means something within a month or a year.
    if matches!(rule.freq, Freq::Daily | Freq::Weekly) && rule.by_day.iter().any(|(r, _)| *r != 0) {
        return Err(());
    }
    Ok(rule)
}

/// A date (`20261205`) or a time (`20261205T143000`, `…Z`), read in
/// `TZID` (`tzid`), in UTC, or else in `zone`.
fn moment(value: &str, tzid: Option<&str>, zone: &TimeZone) -> Option<Moment> {
    let Some((day, time)) = value.trim().split_once('T') else {
        return civil_date(value.trim()).map(Moment::Day);
    };
    civil(day, time).and_then(|(dt, utc)| {
        let zone = if utc {
            TimeZone::UTC
        } else {
            tzid.and_then(|id| TimeZone::get(id).ok())
                .unwrap_or_else(|| zone.clone())
        };
        zone.to_timestamp(dt).ok().map(Moment::At)
    })
}

/// `20261205` and `143000[Z]` as a civil time, and whether it is in UTC.
fn civil(day: &str, time: &str) -> Option<(DateTime, bool)> {
    let (time, utc) = match time.strip_suffix('Z') {
        Some(t) => (t, true),
        None => (time, false),
    };
    if time.len() < 6 || !time.is_ascii() {
        return None;
    }
    let day = civil_date(day)?;
    let hour = i8::try_from(number(&time[..2])?).ok()?;
    let minute = i8::try_from(number(&time[2..4])?).ok()?;
    let second = i8::try_from(number(&time[4..6])?).ok()?.min(59);
    let time = Time::new(hour, minute, second, 0).ok()?;
    Some((day.to_datetime(time), utc))
}

/// `DTSTART`: kept as a civil time in its zone, to repeat it there.
fn start(prop: &Property<'_>, zone: &TimeZone) -> Option<Start> {
    let value = prop.value.trim();
    if prop.param("VALUE") == Some("DATE") || value.len() == 8 {
        return civil_date(value).map(Start::Day);
    }
    let (day, time) = value.split_once('T')?;
    let (dt, utc) = civil(day, time)?;
    let zone = if utc {
        TimeZone::UTC
    } else {
        prop.param("TZID")
            .and_then(|id| TimeZone::get(id).ok())
            .unwrap_or_else(|| zone.clone())
    };
    // A time that does not exist there (a summer time gap) still reads.
    zone.to_timestamp(dt).ok()?;
    Some(Start::At(dt, zone))
}

/// `EXDATE` and `RECURRENCE-ID`: one value or several, each a moment.
fn moments(prop: &Property<'_>, zone: &TimeZone) -> Vec<Moment> {
    let tzid = prop.param("TZID");
    prop.value
        .split(',')
        .filter_map(|v| {
            if prop.param("VALUE") == Some("DATE") {
                civil_date(v.trim()).map(Moment::Day)
            } else {
                moment(v, tzid, zone)
            }
        })
        .collect()
}

/// Whether two moments name the same time of a series (a day and a time
/// on that day are the same).
fn same(a: Moment, b: Moment, zone: &TimeZone) -> bool {
    match (a, b) {
        (Moment::Day(x), Moment::Day(y)) => x == y,
        (Moment::At(x), Moment::At(y)) => x == y,
        (Moment::Day(d), Moment::At(t)) | (Moment::At(t), Moment::Day(d)) => {
            t.to_zoned(zone.clone()).date() == d
        }
    }
}

#[derive(Default)]
struct Draft {
    uid: Option<String>,
    name: Option<String>,
    location: Option<String>,
    start: Option<Start>,
    end: Option<Moment>,
    duration: Option<(i64, i64)>,
    rule: Option<String>,
    except: Vec<Moment>,
    replaces: Option<Moment>,
    cancelled: bool,
    /// The app that wrote it (`X-APPLE-CREATOR-IDENTITY`).
    creator: Option<String>,
}

/// The app SimpleCal writes an event given no hour from 09:00 to 10:00: its
/// owner often puts the hour in the name instead (« 19h30 théâtre »).
const UNTIMED_BY: &str = "jp.simplecal";

/// An hour written in a name: `19h30`, `9h`, `12 h 15`, `14:30`.
fn time_in_name(name: &str) -> Option<Time> {
    let chars: Vec<char> = name.chars().collect();
    let digits = |from: usize| {
        let mut end = from;
        while end < chars.len() && end - from < 3 && chars[end].is_ascii_digit() {
            end += 1;
        }
        end
    };
    let skip_spaces = |mut i: usize| {
        while i < chars.len() && chars[i] == ' ' {
            i += 1;
        }
        i
    };
    let mut i = 0;
    while i < chars.len() {
        let starts_number = chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_digit());
        if !starts_number {
            i += 1;
            continue;
        }
        let end = digits(i);
        let hour: String = chars[i..end].iter().collect();
        let sep = skip_spaces(end);
        if end - i <= 2 && sep < chars.len() && matches!(chars[sep], 'h' | 'H' | ':') {
            let colon = chars[sep] == ':';
            let after = skip_spaces(sep + 1);
            let m_end = digits(after);
            let minutes: String = chars[after..m_end].iter().collect();
            // `h` then a letter is a word (« 3 heures », « 2 hommes »).
            let word =
                !colon && m_end == after && chars.get(after).is_some_and(|c| c.is_alphabetic());
            let minute = match minutes.len() {
                2 => minutes.parse::<i8>().ok(),
                0 if !colon => Some(0),
                _ => None,
            };
            if let (Ok(h), Some(m), false) = (hour.parse::<i8>(), minute, word)
                && let Ok(time) = Time::new(h, m, 0, 0)
            {
                return Some(time);
            }
        }
        i = end;
    }
    None
}

fn days_after(day: Date, n: i64) -> Option<Date> {
    day.checked_add(Span::new().try_days(n).ok()?).ok()
}

impl Draft {
    fn done(self, zone: &TimeZone, agenda: &mut Agenda) {
        if self.cancelled {
            // A cancelled time of a series: the series leaves it out.
            if let (Some(uid), Some(time)) = (self.uid, self.replaces) {
                agenda.moved.entry(uid).or_default().push(time);
            }
            return;
        }
        let Some(mut start) = self.start else {
            agenda.skipped += 1;
            return;
        };
        let mut end = self.end;
        // Given no hour in SimpleCal (09:00 to 10:00 sharp): at the hour
        // written in its name, for an hour; else all day long.
        if self.creator.as_deref() == Some(UNTIMED_BY)
            && let Start::At(dt, z) = &start
            && dt.time() == Time::constant(9, 0, 0, 0)
            && let Some(Moment::At(e)) = end
            && z.to_timestamp(*dt)
                .is_ok_and(|at| e.duration_since(at) == SignedDuration::from_hours(1))
        {
            let (day, z) = (dt.date(), z.clone());
            if let Some(time) = self.name.as_deref().and_then(time_in_name) {
                let dt = day.to_datetime(time);
                end = z
                    .to_timestamp(dt)
                    .ok()
                    .and_then(|at| at.checked_add(SignedDuration::from_hours(1)).ok())
                    .map(Moment::At);
                start = Start::At(dt, z);
            } else {
                start = Start::Day(day);
                end = days_after(day, 1).map(Moment::Day);
            }
        }
        let length = match (&start, end, self.duration) {
            (Start::Day(from), Some(Moment::Day(end)), _) => {
                Length::Days(i64::from((end - *from).get_days()).max(1))
            }
            (Start::Day(_), _, Some((d, s))) => {
                Length::Days(d.saturating_add(i64::from(s > 0)).max(1))
            }
            (Start::Day(_), _, _) => Length::Days(1),
            (Start::At(dt, z), end, duration) => {
                let at = z.to_timestamp(*dt).unwrap_or(Timestamp::UNIX_EPOCH);
                let exact = match (end, duration) {
                    (Some(Moment::At(end)), _) => end.duration_since(at),
                    (Some(Moment::Day(end)), _) => zone
                        .to_timestamp(end.to_datetime(Time::midnight()))
                        .map_or(SignedDuration::ZERO, |e| e.duration_since(at)),
                    (None, Some((d, s))) => {
                        SignedDuration::from_secs(d.saturating_mul(86_400).saturating_add(s))
                    }
                    (None, None) => SignedDuration::ZERO,
                };
                Length::Exact(exact.max(SignedDuration::ZERO))
            }
        };
        let rule = match self.rule.as_deref().map(|r| rule(r, zone)) {
            None => None,
            Some(Ok(rule)) => Some(rule),
            Some(Err(())) => {
                agenda.unrepeated += 1;
                None
            }
        };
        if let (Some(uid), Some(time)) = (&self.uid, self.replaces) {
            agenda.moved.entry(uid.clone()).or_default().push(time);
        }
        agenda.events.push(Master {
            uid: self.uid,
            name: self.name.unwrap_or_default(),
            location: self.location.filter(|l| !l.is_empty()),
            start,
            length,
            rule,
            except: self.except,
            replaces: self.replaces,
        });
    }
}

/// The events of an iCalendar file; times without a zone are read in `zone`.
#[must_use]
pub fn parse(text_in: &str, zone: &TimeZone) -> Agenda {
    let mut agenda = Agenda::default();
    let mut draft: Option<Draft> = None;
    let mut nested = 0usize;
    for line in unfolded(text_in) {
        let Some(prop) = property(&line) else {
            continue;
        };
        let value = prop.value.trim().to_ascii_uppercase();
        match (prop.name.as_str(), draft.as_mut()) {
            ("BEGIN", None) if value == "VEVENT" => {
                draft = Some(Draft::default());
                nested = 0;
            }
            ("BEGIN", Some(_)) => nested += 1,
            ("END", Some(_)) if nested > 0 => nested -= 1,
            ("END", Some(_)) if value == "VEVENT" => {
                if let Some(done) = draft.take() {
                    done.done(zone, &mut agenda);
                }
            }
            (_, Some(event)) if nested == 0 => match prop.name.as_str() {
                "UID" => event.uid = Some(prop.value.trim().to_owned()),
                "SUMMARY" => event.name = Some(text(prop.value)),
                "LOCATION" => event.location = Some(text(prop.value)),
                "DTSTART" => event.start = start(&prop, zone),
                "DTEND" => {
                    event.end = if prop.param("VALUE") == Some("DATE") {
                        civil_date(prop.value.trim()).map(Moment::Day)
                    } else {
                        moment(prop.value, prop.param("TZID"), zone)
                    };
                }
                "DURATION" => event.duration = duration(prop.value),
                "RRULE" => event.rule = Some(prop.value.trim().to_owned()),
                "EXDATE" => event.except.extend(moments(&prop, zone)),
                "RECURRENCE-ID" => event.replaces = moments(&prop, zone).first().copied(),
                "STATUS" => event.cancelled = value == "CANCELLED",
                "X-APPLE-CREATOR-IDENTITY" => event.creator = Some(prop.value.trim().to_owned()),
                _ => {}
            },
            _ => {}
        }
    }
    agenda
}

/// The days of the period that holds `day`, in order, that the rule keeps.
fn candidates(rule: &Rule, anchor: Date, period: Date) -> Vec<Date> {
    let month_days = |first: Date| -> Vec<Date> {
        let mut days: Vec<Date> = Vec::new();
        let last = first.last_of_month();
        for &n in &rule.by_month_day {
            let d = if n > 0 {
                Date::new(first.year(), first.month(), n).ok()
            } else {
                days_after(last, i64::from(n) + 1).filter(|d| d.month() == first.month())
            };
            days.extend(d);
        }
        for &(rank, wd) in &rule.by_day {
            if rank == 0 {
                let mut d = first;
                while d.month() == first.month() {
                    if d.weekday() == wd {
                        days.push(d);
                    }
                    let Some(next) = days_after(d, 1) else { break };
                    d = next;
                }
            } else if let Ok(d) = first.nth_weekday_of_month(rank, wd) {
                days.push(d);
            }
        }
        if rule.by_month_day.is_empty() && rule.by_day.is_empty() {
            days.extend(Date::new(first.year(), first.month(), anchor.day()).ok());
        } else if !rule.by_month_day.is_empty() && !rule.by_day.is_empty() {
            // Both given: the days that are both (Friday the 13th).
            let weekdays: Vec<Weekday> = rule.by_day.iter().map(|(_, w)| *w).collect();
            days.retain(|d| {
                weekdays.contains(&d.weekday())
                    && rule.by_month_day.iter().any(|&n| {
                        let last = i64::from(first.days_in_month());
                        let n = i64::from(n);
                        let wanted = if n > 0 { n } else { last + n + 1 };
                        i64::from(d.day()) == wanted
                    })
            });
        }
        days
    };
    let mut days = match rule.freq {
        Freq::Daily => {
            let ok = (rule.by_day.is_empty()
                || rule.by_day.iter().any(|(_, w)| *w == period.weekday()))
                && (rule.by_month_day.is_empty()
                    || rule.by_month_day.iter().any(|&n| {
                        let last = i64::from(period.days_in_month());
                        let wanted = if n > 0 {
                            i64::from(n)
                        } else {
                            last + i64::from(n) + 1
                        };
                        i64::from(period.day()) == wanted
                    }));
            if ok { vec![period] } else { Vec::new() }
        }
        Freq::Weekly => {
            let back = i64::from(period.weekday().since(rule.week_start));
            let Some(first) = days_after(period, -back) else {
                return Vec::new();
            };
            let wanted: Vec<Weekday> = if rule.by_day.is_empty() {
                vec![anchor.weekday()]
            } else {
                rule.by_day.iter().map(|(_, w)| *w).collect()
            };
            (0..7)
                .filter_map(|i| days_after(first, i))
                .filter(|d| wanted.contains(&d.weekday()))
                .collect()
        }
        Freq::Monthly => month_days(period.first_of_month()),
        Freq::Yearly => {
            let months: Vec<i8> = if rule.by_month.is_empty() {
                vec![anchor.month()]
            } else {
                rule.by_month.clone()
            };
            let mut days = Vec::new();
            for m in months {
                let Ok(first) = Date::new(period.year(), m, 1) else {
                    continue;
                };
                if rule.by_month_day.is_empty() && rule.by_day.is_empty() {
                    days.extend(Date::new(period.year(), m, anchor.day()).ok());
                } else {
                    days.extend(month_days(first));
                }
            }
            days
        }
    };
    if !rule.by_month.is_empty() {
        days.retain(|d| rule.by_month.contains(&d.month()));
    }
    days.sort_unstable();
    days.dedup();
    days
}

/// The first day of the `k`-th period after the one that holds `anchor`.
fn period(rule: &Rule, anchor: Date, k: i64) -> Option<Date> {
    let steps = k.checked_mul(rule.interval)?;
    match rule.freq {
        Freq::Daily => days_after(anchor, steps),
        Freq::Weekly => days_after(anchor, steps.checked_mul(7)?),
        Freq::Monthly => anchor
            .first_of_month()
            .checked_add(Span::new().try_months(steps).ok()?)
            .ok(),
        Freq::Yearly => Date::new(i16::try_from(i64::from(anchor.year()) + steps).ok()?, 1, 1).ok(),
    }
}

impl Master {
    fn end_of(&self, start: Moment) -> Moment {
        match (start, self.length) {
            (Moment::Day(d), Length::Days(n)) => Moment::Day(days_after(d, n).unwrap_or(d)),
            (Moment::At(t), Length::Exact(len)) => Moment::At(t.checked_add(len).unwrap_or(t)),
            (other, _) => other,
        }
    }

    /// The starts of the event from a little before `after` until a start
    /// after `before`, in order.
    fn starts(&self, after: Date, before: Date) -> Vec<Moment> {
        let first = self.start.date();
        let Some(rule) = &self.rule else {
            return self.start.on(first).into_iter().collect();
        };
        // Without a count, the times long before the page need not be
        // walked: start a few periods before it (each period counted at
        // its longest, so never too late).
        let skip = if rule.count.is_none() {
            let longest = match rule.freq {
                Freq::Daily => 1,
                Freq::Weekly => 7,
                Freq::Monthly => 31,
                Freq::Yearly => 366,
            };
            let length = match self.length {
                Length::Days(n) => n,
                Length::Exact(len) => len.as_secs() / 86_400 + 1,
            };
            let behind = i64::from((after - first).get_days()) - length - 8;
            (behind / (longest * rule.interval)).max(0)
        } else {
            0
        };
        let mut out = Vec::new();
        let mut count = 0u32;
        let mut steps = 0usize;
        for k in skip.. {
            let Some(period) = period(rule, first, k) else {
                break;
            };
            // The period's days may start a little before it (a week).
            if days_after(period, -7).is_none_or(|p| p > before) {
                break;
            }
            for day in candidates(rule, first, period) {
                steps += 1;
                if day < first {
                    continue;
                }
                if rule.count.is_some_and(|c| count >= c) {
                    return out;
                }
                let Some(start) = self.start.on(day) else {
                    continue;
                };
                let past_until = match (&rule.until, start) {
                    (Some(Until::Day(u)), Moment::Day(d)) => d > *u,
                    (Some(Until::Day(u)), Moment::At(_)) => day > *u,
                    (Some(Until::At(u)), Moment::At(t)) => t > *u,
                    (Some(Until::At(u)), Moment::Day(d)) => d > u.to_zoned(TimeZone::UTC).date(),
                    (None, _) => false,
                };
                if past_until {
                    return out;
                }
                count += 1;
                if day > before {
                    return out;
                }
                out.push(start);
            }
            if steps > MAX_STEPS {
                break;
            }
        }
        out
    }
}

impl Agenda {
    /// The times the events happen between `from` (included) and `to`
    /// (excluded), days in `zone`, even begun before `from`: in order of
    /// start, at most `max`.
    #[must_use]
    pub fn between(&self, from: Date, to: Date, zone: &TimeZone, max: usize) -> Vec<Occurrence> {
        let midnight = |d: Date| {
            zone.to_timestamp(d.to_datetime(Time::midnight()))
                .unwrap_or(Timestamp::UNIX_EPOCH)
        };
        let (from_at, to_at) = (midnight(from), midnight(to));
        let overlaps = |start: Moment, end: Moment| match (start, end) {
            (Moment::Day(s), Moment::Day(e)) => s < to && e > from,
            (Moment::At(s), Moment::At(e)) => {
                s < to_at && (e > from_at || (e == s && s >= from_at))
            }
            _ => false,
        };
        // A day later: a time's day in its own zone may be the next one here.
        let last = days_after(to, 1).unwrap_or(to);
        let mut out = Vec::new();
        for event in &self.events {
            let moved = if event.replaces.is_none() {
                event.uid.as_ref().and_then(|u| self.moved.get(u))
            } else {
                None
            };
            for start in event.starts(from, last) {
                if event.except.iter().any(|x| same(*x, start, zone))
                    || moved.is_some_and(|m| m.iter().any(|x| same(*x, start, zone)))
                {
                    continue;
                }
                let end = event.end_of(start);
                if overlaps(start, end) {
                    out.push(Occurrence {
                        name: event.name.clone(),
                        location: event.location.clone(),
                        start,
                        end,
                    });
                }
            }
        }
        out.sort_by(|a, b| {
            sort_key(a.start, zone)
                .cmp(&sort_key(b.start, zone))
                .then_with(|| a.name.cmp(&b.name))
        });
        out.truncate(max);
        out
    }
}

/// Day events first on their day, then the times in order.
fn sort_key(m: Moment, zone: &TimeZone) -> (Date, Option<Timestamp>) {
    match m {
        Moment::Day(d) => (d, None),
        Moment::At(t) => (t.to_zoned(zone.clone()).date(), Some(t)),
    }
}

/// At most this many days in one look (a month page and its edges).
pub const MAX_DAYS: i64 = 62;
/// At most this many times per calendar in one look.
pub const MAX_TIMES: usize = 1500;

/// What the calendars hold from `from` to `to` (excluded), for the
/// dashboard's calendar page (`GET /api/agenda`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct View {
    /// `AAAA-MM-JJ`, in the house's time zone.
    pub today: String,
    pub from: String,
    pub to: String,
    pub calendars: Vec<CalendarView>,
    pub events: Vec<EventView>,
    pub holidays: Vec<crate::upcoming::HolidayView>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CalendarView {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Whose calendar it is, when one person has several (a personal and a
    /// work one…): the page shows them as one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    pub online: bool,
    /// Whether its file could be read.
    pub read: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// More times than [`MAX_TIMES`]: only the first ones are given.
    pub more: bool,
}

/// One time an event happens. A day event: `start` and `end` are days
/// (`AAAA-MM-JJ`, `end` the day after the last one). A timed one: local
/// times (`AAAA-MM-JJTHH:MM`, house's zone).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct EventView {
    pub calendar: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    pub all_day: bool,
    pub start: String,
    pub end: String,
}

fn shown(m: Moment, zone: &TimeZone) -> String {
    match m {
        Moment::Day(d) => d.to_string(),
        Moment::At(t) => t
            .to_zoned(zone.clone())
            .datetime()
            .strftime("%Y-%m-%dT%H:%M")
            .to_string(),
    }
}

impl crate::Calendar {
    /// The times of every calendar from `from`, `days` days long (at most
    /// [`MAX_DAYS`]), read now from their files.
    pub async fn agenda(&self, from: Date, days: i64) -> View {
        let zone = self.timezone();
        let today = Timestamp::now().to_zoned(zone.clone()).date();
        let to = days_after(from, days.clamp(1, MAX_DAYS)).unwrap_or(from);
        let mut texts = Vec::with_capacity(self.files.len());
        for (path, calendar) in self.files.iter().zip(self.calendars()) {
            texts.push(crate::upcoming::read_text(path, calendar).await);
        }
        self.agenda_from(today, from, to, texts)
    }

    fn agenda_from(
        &self,
        today: Date,
        from: Date,
        to: Date,
        texts: Vec<Result<String, String>>,
    ) -> View {
        let zone = self.timezone();
        let mut calendars = Vec::new();
        let mut events = Vec::new();
        for (calendar, text) in self.calendars().iter().zip(texts) {
            let (read, problem, more) = match text {
                Ok(text) => {
                    let mut times = parse(&text, &zone).between(from, to, &zone, MAX_TIMES + 1);
                    let more = times.len() > MAX_TIMES;
                    times.truncate(MAX_TIMES);
                    events.extend(times.into_iter().map(|o| EventView {
                        calendar: calendar.id.clone(),
                        name: o.name,
                        location: o.location,
                        all_day: matches!(o.start, Moment::Day(_)),
                        start: shown(o.start, &zone),
                        end: shown(o.end, &zone),
                    }));
                    (true, None, more)
                }
                Err(problem) => (false, Some(problem), false),
            };
            calendars.push(CalendarView {
                id: calendar.id.clone(),
                name: calendar.name.clone(),
                color: calendar.color.clone(),
                person: calendar.person.clone(),
                online: calendar.online,
                read,
                problem,
                more,
            });
        }
        events.sort_by(|a, b| {
            (a.start.get(..10), !a.all_day, &a.start, &a.name).cmp(&(
                b.start.get(..10),
                !b.all_day,
                &b.start,
                &b.name,
            ))
        });
        let holidays = (from.year()..=to.year())
            .flat_map(|year| crate::holidays::of_year(year, self.config.alsace_moselle))
            .filter(|h| from <= h.day && h.day < to)
            .map(|h| crate::upcoming::HolidayView {
                day: h.day.to_string(),
                name: crate::tr(&format!("f.{}", h.key)),
            })
            .collect();
        View {
            today: today.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            calendars,
            events,
            holidays,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date as d;

    fn paris() -> TimeZone {
        TimeZone::get("Europe/Paris").unwrap()
    }

    fn calendar(events: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{events}END:VCALENDAR\r\n")
    }

    fn local(m: Moment) -> String {
        match m {
            Moment::Day(d) => d.to_string(),
            Moment::At(t) => t
                .to_zoned(paris())
                .datetime()
                .strftime("%Y-%m-%dT%H:%M")
                .to_string(),
        }
    }

    fn times(text: &str, from: Date, to: Date) -> Vec<(String, String, String)> {
        parse(&calendar(text), &paris())
            .between(from, to, &paris(), 500)
            .into_iter()
            .map(|o| (o.name, local(o.start), local(o.end)))
            .collect()
    }

    #[test]
    fn a_weekly_class_comes_back_at_its_hour_across_summer_time() {
        let text = "BEGIN:VEVENT\r\nUID:judo@example.org\r\nSUMMARY:Judo\r\nLOCATION:Gymnase\r\n\
DTSTART;TZID=Europe/Paris:20270310T170000\r\nDTEND;TZID=Europe/Paris:20270310T180000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=WE;UNTIL=20270414T150000Z\r\nEXDATE;TZID=Europe/Paris:20270324T170000\r\nEND:VEVENT\r\n";
        let got = times(text, d(2027, 3, 1), d(2027, 5, 1));
        let starts: Vec<&str> = got.iter().map(|(_, s, _)| s.as_str()).collect();
        // Summer time begins on 28 March: still 17:00. The 24th is off; the
        // 14th April is the last one (UNTIL at 15:00 UTC = 17:00 here).
        assert_eq!(
            starts,
            [
                "2027-03-10T17:00",
                "2027-03-17T17:00",
                "2027-03-31T17:00",
                "2027-04-07T17:00",
                "2027-04-14T17:00"
            ]
        );
        assert_eq!(got[0].2, "2027-03-10T18:00");
        let first =
            &parse(&calendar(text), &paris()).between(d(2027, 3, 10), d(2027, 3, 11), &paris(), 9)
                [0];
        assert_eq!(first.location.as_deref(), Some("Gymnase"));
    }

    #[test]
    fn a_moved_or_cancelled_time_replaces_its_place_in_the_series() {
        let text = "BEGIN:VEVENT\r\nUID:a@x\r\nSUMMARY:Piscine\r\nDTSTART:20261207T090000\r\nDURATION:PT1H\r\n\
RRULE:FREQ=DAILY;COUNT=4\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:a@x\r\nRECURRENCE-ID:20261208T090000\r\nSUMMARY:Piscine (tard)\r\n\
DTSTART:20261208T110000\r\nDTEND:20261208T120000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:a@x\r\nRECURRENCE-ID:20261209T090000\r\nSTATUS:CANCELLED\r\nDTSTART:20261209T090000\r\nEND:VEVENT\r\n";
        let got = times(text, d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!(
            got,
            [
                (
                    "Piscine".into(),
                    "2026-12-07T09:00".into(),
                    "2026-12-07T10:00".into()
                ),
                (
                    "Piscine (tard)".into(),
                    "2026-12-08T11:00".into(),
                    "2026-12-08T12:00".into()
                ),
                (
                    "Piscine".into(),
                    "2026-12-10T09:00".into(),
                    "2026-12-10T10:00".into()
                ),
            ]
        );
    }

    #[test]
    fn monthly_and_yearly_rules_find_their_days() {
        // Every second Tuesday, and the last day of the month.
        let text = "BEGIN:VEVENT\r\nUID:c@x\r\nSUMMARY:Conseil\r\nDTSTART;VALUE=DATE:20270112\r\n\
RRULE:FREQ=MONTHLY;BYDAY=2TU;COUNT=3\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:f@x\r\nSUMMARY:Fin du mois\r\nDTSTART;VALUE=DATE:20270131\r\nRRULE:FREQ=MONTHLY;BYMONTHDAY=-1\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b@x\r\nSUMMARY:Anniversaire\r\nDTSTART;VALUE=DATE:20200229\r\nDTEND;VALUE=DATE:20200301\r\nRRULE:FREQ=YEARLY\r\nEND:VEVENT\r\n";
        let got = times(text, d(2027, 1, 1), d(2028, 4, 1));
        let of = |name: &str| -> Vec<String> {
            got.iter()
                .filter(|(n, _, _)| n == name)
                .map(|(_, s, _)| s.clone())
                .collect()
        };
        assert_eq!(of("Conseil"), ["2027-01-12", "2027-02-09", "2027-03-09"]);
        assert_eq!(
            &of("Fin du mois")[..3],
            ["2027-01-31", "2027-02-28", "2027-03-31"]
        );
        // Born a 29 February: only in leap years.
        assert_eq!(of("Anniversaire"), ["2028-02-29"]);
    }

    #[test]
    fn day_events_and_long_ones_show_on_every_day_they_touch() {
        let text = "BEGIN:VEVENT\r\nSUMMARY:Vacances\r\nDTSTART;VALUE=DATE:20261219\r\nDTEND;VALUE=DATE:20270104\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nSUMMARY:Nuit\r\nDTSTART:20261231T220000\r\nDTEND:20270101T020000\r\nEND:VEVENT\r\n";
        let got = times(text, d(2027, 1, 1), d(2027, 1, 2));
        assert_eq!(
            got,
            [
                ("Vacances".into(), "2026-12-19".into(), "2027-01-04".into()),
                (
                    "Nuit".into(),
                    "2026-12-31T22:00".into(),
                    "2027-01-01T02:00".into()
                ),
            ]
        );
    }

    #[test]
    fn a_rule_it_cannot_follow_counts_once_and_is_said() {
        let text = "BEGIN:VEVENT\r\nSUMMARY:Réunion\r\nDTSTART:20270104T100000\r\n\
RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1\r\nEND:VEVENT\r\n";
        let agenda = parse(&calendar(text), &paris());
        assert_eq!((agenda.unrepeated, agenda.skipped), (1, 0));
        assert_eq!(
            agenda
                .between(d(2027, 1, 1), d(2027, 6, 1), &paris(), 9)
                .len(),
            1
        );
    }

    #[test]
    fn weekly_on_several_days_with_an_interval() {
        let text = "BEGIN:VEVENT\r\nSUMMARY:Garde\r\nDTSTART;VALUE=DATE:20270104\r\n\
RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR\r\nEND:VEVENT\r\n";
        let got = times(text, d(2027, 1, 1), d(2027, 2, 1));
        let starts: Vec<&str> = got.iter().map(|(_, s, _)| s.as_str()).collect();
        assert_eq!(
            starts,
            ["2027-01-04", "2027-01-08", "2027-01-18", "2027-01-22"]
        );
    }

    #[test]
    fn the_school_calendar_reads_here_too() {
        let path = format!(
            "{}/../../integrations/calendar/fixtures/zone-a.ics",
            env!("CARGO_MANIFEST_DIR")
        );
        let agenda = parse(&std::fs::read_to_string(path).unwrap(), &paris());
        assert_eq!((agenda.skipped, agenda.unrepeated), (0, 0));
        let christmas = agenda.between(d(2026, 12, 21), d(2026, 12, 22), &paris(), 9);
        assert_eq!(christmas.len(), 1);
        assert_eq!(christmas[0].name, "Vacances de Noël");
    }

    #[test]
    fn nothing_odd_makes_it_panic() {
        for text in [
            "BEGIN:VEVENT\r\nDTSTART:20270101T250000\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n",
            "BEGIN:VEVENT\r\nDTSTART:2027\r\nEND:VEVENT\r\n",
            "BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20270101\r\nRRULE:FREQ=WEEKLY;INTERVAL=0\r\nEND:VEVENT\r\n",
            "BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:99991231\r\nRRULE:FREQ=YEARLY;BYMONTHDAY=-40\r\nEND:VEVENT\r\n",
            "BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20270101\r\nRRULE:FREQ=DAILY;BYDAY=1MO\r\nEND:VEVENT\r\n",
            "BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:19000101\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n",
        ] {
            let agenda = parse(&calendar(text), &paris());
            let _ = agenda.between(d(2027, 1, 1), d(2027, 3, 1), &paris(), 100);
        }
    }

    #[test]
    fn the_view_names_each_time_with_its_calendar_and_hours() {
        let house = crate::Calendar::new(
            crate::Config {
                timezone: "Europe/Paris".into(),
                alsace_moselle: false,
                calendars: vec![
                    crate::CalendarConfig {
                        id: "famille".into(),
                        name: "Famille".into(),
                        file: None,
                        quiet: false,
                        online: true,
                        color: Some("#e4572e".into()),
                        person: None,
                        managed: false,
                    },
                    crate::CalendarConfig {
                        id: "ecole".into(),
                        name: "École".into(),
                        file: None,
                        quiet: true,
                        online: false,
                        color: None,
                        person: None,
                        managed: false,
                    },
                ],
            },
            std::path::Path::new("/data"),
        )
        .unwrap();
        let famille = calendar(
            "BEGIN:VEVENT\r\nSUMMARY:Dentiste\r\nDTSTART:20261224T083000Z\r\nDURATION:PT30M\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nSUMMARY:Réveillon\r\nDTSTART;VALUE=DATE:20261224\r\nEND:VEVENT\r\n",
        );
        let view = house.agenda_from(
            d(2026, 12, 20),
            d(2026, 12, 21),
            d(2026, 12, 28),
            vec![Ok(famille), Err("absent".into())],
        );
        assert_eq!(view.from, "2026-12-21");
        assert_eq!(view.calendars[0].color.as_deref(), Some("#e4572e"));
        assert!(!view.calendars[1].read);
        let lines: Vec<(&str, bool, &str, &str)> = view
            .events
            .iter()
            .map(|e| (e.name.as_str(), e.all_day, e.start.as_str(), e.end.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                ("Réveillon", true, "2026-12-24", "2026-12-25"),
                ("Dentiste", false, "2026-12-24T09:30", "2026-12-24T10:00"),
            ]
        );
        assert_eq!(view.holidays.len(), 1, "Noël");
    }

    #[test]
    fn simplecal_untimed_events_take_the_hour_in_their_name_or_the_whole_day() {
        let text = "BEGIN:VEVENT
UID:a
SUMMARY:19h30 théâtre
DTSTART;TZID=Europe/Paris:20261204T090000
DTEND;TZID=Europe/Paris:20261204T100000
X-APPLE-CREATOR-IDENTITY:jp.simplecal
END:VEVENT
BEGIN:VEVENT
UID:b
SUMMARY:Courses
DTSTART;TZID=Europe/Paris:20261205T090000
DTEND;TZID=Europe/Paris:20261205T100000
X-APPLE-CREATOR-IDENTITY:jp.simplecal
END:VEVENT
BEGIN:VEVENT
UID:c
SUMMARY:Réunion
DTSTART;TZID=Europe/Paris:20261206T090000
DTEND;TZID=Europe/Paris:20261206T100000
END:VEVENT
";
        let shown = times(text, d(2026, 12, 1), d(2026, 12, 8));
        assert_eq!(
            shown,
            vec![
                (
                    "19h30 théâtre".into(),
                    "2026-12-04T19:30".into(),
                    "2026-12-04T20:30".into()
                ),
                ("Courses".into(), "2026-12-05".into(), "2026-12-06".into()),
                // Written by another app: 09:00 is its hour.
                (
                    "Réunion".into(),
                    "2026-12-06T09:00".into(),
                    "2026-12-06T10:00".into()
                ),
            ]
        );
    }

    #[test]
    fn hours_read_in_names() {
        let t = |s: &str| time_in_name(s).map(|t| (t.hour(), t.minute()));
        assert_eq!(t("19h30 théâtre"), Some((19, 30)));
        assert_eq!(t("Dentiste 9h"), Some((9, 0)));
        assert_eq!(t("rdv 12 h 15"), Some((12, 15)));
        assert_eq!(t("appel 14:30"), Some((14, 30)));
        assert_eq!(t("15h 30 réunion"), Some((15, 30)));
        assert_eq!(t("3 heures de route"), None);
        assert_eq!(t("Anniversaire 2026"), None);
        assert_eq!(t("25h"), None);
        assert_eq!(t("Courses"), None);
    }

    #[test]
    fn an_old_daily_event_still_shows_today() {
        let text = "BEGIN:VEVENT\r\nSUMMARY:Chien\r\nDTSTART:19900101T070000\r\nDURATION:PT15M\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n";
        let got = times(text, d(2027, 1, 1), d(2027, 1, 3));
        let starts: Vec<&str> = got.iter().map(|(_, s, _)| s.as_str()).collect();
        assert_eq!(starts, ["2027-01-01T07:00", "2027-01-02T07:00"]);
    }
}
