//! The family book's days that make the house quiet, read from
//! `famille.json` in the data folder (written by the dashboard's family
//! page, never by this driver).
//!
//! - An event marked `quiet` makes each of its days quiet (`day` to `last`).
//! - With `school_holidays_quiet`, the school holidays of the book's zone
//!   are quiet days too, read from the copy the family page keeps beside the
//!   book (`vacances-scolaires-<zone>.ics`); the teachers' own days are left
//!   out.
//!
//! No book: no quiet day from it (a house without a family page).

use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::Deserialize;

use crate::ics;

/// The family book, in the data folder.
pub const FILE: &str = "famille.json";

/// The copy of a zone's school holidays kept beside the book.
#[must_use]
pub fn holidays_file(zone: &str) -> String {
    format!("vacances-scolaires-{zone}.ics")
}

/// What this driver reads of the book; the rest is left alone.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Book {
    events: Vec<BookEvent>,
    school_zone: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct BookEvent {
    name: String,
    day: String,
    last: Option<String>,
    quiet: bool,
}

/// The book as this driver keeps it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Family {
    /// Its quiet events, as days (`until`: the day after the last).
    pub quiet: Vec<ics::Event>,
    /// The school holidays' zone (`A`, `B`, `C`), if one is chosen.
    pub zone: Option<String>,
}

/// # Errors
/// The text is not a family book.
pub fn parse(text: &str) -> Result<Family, serde_json::Error> {
    let book: Book = serde_json::from_str(text)?;
    let quiet = book
        .events
        .into_iter()
        .filter(|e| e.quiet)
        .filter_map(|e| {
            let from: Date = e.day.parse().ok()?;
            let last = match e.last.as_deref() {
                Some(last) => last.parse::<Date>().ok()?.max(from),
                None => from,
            };
            Some(ics::Event {
                name: e.name.trim().to_owned(),
                from,
                until: last.tomorrow().ok()?,
                yearly: None,
            })
        })
        .collect();
    let zone = book.school_zone.trim().to_uppercase();
    let zone = matches!(zone.as_str(), "A" | "B" | "C").then_some(zone);
    Ok(Family { quiet, zone })
}

/// The pupils' holidays a school calendar file gives (teachers' own days
/// left out).
#[must_use]
pub fn school_holidays(text: &str, tz: &TimeZone) -> Vec<ics::Event> {
    ics::parse(text, tz)
        .events
        .into_iter()
        .filter(|e| !e.name.to_lowercase().contains("enseignant"))
        .map(|mut e| {
            // A day given as both start and end is that one day.
            if e.until <= e.from {
                e.until = e.from.tomorrow().unwrap_or(e.from);
            }
            e
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn the_quiet_events_of_the_book_are_its_quiet_days() {
        let family = parse(
            r#"{
              "chores": [{"id": "c1", "name": "Ranger"}],
              "school_zone": "b",
              "events": [
                {"id": "1", "name": "Ski", "day": "2027-02-13", "last": "2027-02-20", "quiet": true},
                {"id": "2", "name": "Pont", "day": "2027-05-07", "quiet": true},
                {"id": "3", "name": "Dentiste", "day": "2027-01-12", "start": "09:00"},
                {"id": "4", "name": "Mal écrit", "day": "demain", "quiet": true}
              ]
            }"#,
        )
        .unwrap();
        assert_eq!(family.zone.as_deref(), Some("B"));
        assert_eq!(family.quiet.len(), 2, "{family:?}");
        let ski = &family.quiet[0];
        assert_eq!(
            (ski.from, ski.until),
            (date(2027, 2, 13), date(2027, 2, 21))
        );
        assert!(ski.on(date(2027, 2, 20)) && !ski.on(date(2027, 2, 21)));
        let bridge = &family.quiet[1];
        assert_eq!(
            (bridge.from, bridge.until),
            (date(2027, 5, 7), date(2027, 5, 8))
        );
    }

    #[test]
    fn a_book_without_events_nor_zone_has_no_quiet_day() {
        assert_eq!(parse("{}").unwrap(), Family::default());
        assert_eq!(
            parse(r#"{"school_zone": ""}"#).unwrap().zone,
            None,
            "no zone chosen"
        );
        assert!(parse("[1, 2]").is_err());
    }

    #[test]
    fn the_school_holidays_leave_the_teachers_days_out() {
        let tz = TimeZone::get("Europe/Paris").unwrap();
        let text = std::fs::read_to_string(format!(
            "{}/../../integrations/calendar/fixtures/zone-a.ics",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let holidays = school_holidays(&text, &tz);
        assert!(!holidays.is_empty());
        assert!(
            holidays
                .iter()
                .all(|e| !e.name.to_lowercase().contains("enseignant") && e.until > e.from)
        );
        assert!(holidays.iter().any(|e| e.on(date(2026, 12, 22))));
    }
}
