//! What `list_calendar_events` answers: the days ahead as the calendar page
//! shows them, for an agent.
//!
//! Through the remote connector, only what any calendar of the country says
//! (public and school holidays): the house's own events tell when it is
//! empty, so do its quiet days, and neither is so much as counted there.

use std::sync::Arc;

use jiff::civil::Date;
use moli_calendar::Calendar;
use moli_core::InstanceId;
use serde_json::{Value, json};

use crate::family::Family;

/// At most this many events in one answer.
const MAX_EVENTS: usize = 300;
/// The days looked at when none are asked for.
const DAYS: i64 = 31;

/// The days asked for: today, the first one, the one after the last.
struct Look {
    today: Date,
    from: Date,
    to: Date,
    days: i64,
}

fn look(
    calendars: &[(InstanceId, Arc<Calendar>)],
    from: Option<&str>,
    days: Option<i64>,
) -> Result<Look, String> {
    let zone = calendars
        .first()
        .map_or_else(jiff::tz::TimeZone::system, |(_, c)| c.timezone());
    let today = jiff::Timestamp::now().to_zoned(zone).date();
    let from = match from.map(str::trim).filter(|f| !f.is_empty()) {
        None => today,
        Some(text) => text
            .parse::<Date>()
            .ok()
            .filter(|d| (1900..=2200).contains(&d.year()))
            .ok_or("from: a day, YYYY-MM-DD")?,
    };
    let days = days
        .unwrap_or(DAYS)
        .clamp(1, moli_calendar::agenda::MAX_DAYS);
    let to = from
        .checked_add(jiff::Span::new().days(days))
        .map_err(|e| e.to_string())?;
    Ok(Look {
        today,
        from,
        to,
        days,
    })
}

/// The day before `day` (an end written as « the day after »).
fn day_before(day: &str) -> String {
    day.parse::<Date>()
        .and_then(Date::yesterday)
        .map_or_else(|_| day.to_owned(), |d| d.to_string())
}

/// The answer, or why the days asked for do not read. `remote`: through the
/// connector.
pub(crate) async fn listing(
    calendars: &[(InstanceId, Arc<Calendar>)],
    family: &Family,
    from: Option<&str>,
    days: Option<i64>,
    remote: bool,
) -> Result<Value, String> {
    let look = look(calendars, from, days)?;
    let (first, after) = (look.from.to_string(), look.to.to_string());
    let mut holidays: Vec<moli_calendar::upcoming::HolidayView> = Vec::new();
    let mut events: Vec<Value> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let mut quiet: std::collections::BTreeSet<Date> = std::collections::BTreeSet::new();
    let mut more = false;
    for (_, calendar) in calendars {
        let view = calendar.agenda(look.from, look.days).await;
        for h in view.holidays {
            if !holidays.iter().any(|k| k.day == h.day) {
                holidays.push(h);
            }
        }
        if remote {
            continue;
        }
        quiet.extend(calendar.quiet_days(look.from, look.days).await);
        more |= view.calendars.iter().any(|c| c.more);
        problems.extend(view.calendars.iter().filter_map(|c| c.problem.clone()));
        for e in view.events {
            let source = calendar.calendars().iter().find(|c| c.id == e.calendar);
            let mut event = json!({
                "calendar": source.map_or(e.calendar.as_str(), |c| c.name.as_str()),
                "name": e.name,
                "all_day": e.all_day,
                "start": e.start,
                "end": if e.all_day { day_before(&e.end) } else { e.end },
            });
            if let Some(location) = e.location {
                event["location"] = json!(location);
            }
            events.push(event);
        }
    }
    holidays.sort_by(|a, b| a.day.cmp(&b.day));
    let (_, school) = family.school_holidays().await;
    let school: Vec<Value> = school
        .iter()
        .filter(|h| h.from < after && h.until > first)
        .map(|h| json!({ "name": h.name, "first": h.from, "last": day_before(&h.until) }))
        .collect();
    let mut out = json!({
        "today": look.today.to_string(),
        "from": first,
        "to": day_before(&after),
        // Worked out by the `calendar` driver.
        "holidays": (!calendars.is_empty()).then_some(holidays),
        "school_holidays": school,
    });
    if remote {
        out["note"] = json!("Through this connector, only public and school holidays are given.");
        return Ok(out);
    }
    let book = family.book().await;
    for e in &book.events {
        if e.day >= after || e.last.as_ref().unwrap_or(&e.day) < &first {
            continue;
        }
        let at = |hour: &str| format!("{}T{hour}", e.day);
        let mut event = json!({
            "id": e.id,
            "calendar": "famille",
            "name": e.name,
            "all_day": e.start.is_none(),
            "start": e.start.as_deref().map_or_else(|| e.day.clone(), at),
            "end": e.end.as_deref().map(at).or_else(|| {
                e.start.is_none().then(|| e.last.clone().unwrap_or_else(|| e.day.clone()))
            }),
            "people": e.people,
            "quiet": e.quiet,
        });
        for (key, text) in [("location", &e.location), ("note", &e.note)] {
            if let Some(text) = text {
                event[key] = json!(text);
            }
        }
        events.push(event);
    }
    events.sort_by(|a, b| a["start"].as_str().cmp(&b["start"].as_str()));
    more |= events.len() > MAX_EVENTS;
    events.truncate(MAX_EVENTS);
    out["events"] = json!(events);
    out["more"] = json!(more);
    out["quiet_days"] = json!(
        (!calendars.is_empty()).then(|| quiet.iter().map(ToString::to_string).collect::<Vec<_>>())
    );
    out["proposals"] = json!(book.proposals);
    if !problems.is_empty() {
        out["problems"] = json!(problems);
    }
    Ok(out)
}
