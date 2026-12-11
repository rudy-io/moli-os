//! What the house's calendars hold for the months ahead, for the dashboard
//! (`GET /api/calendars`): each calendar's coming events and the public
//! holidays, read from the same files as the driver, on request. Bounded:
//! twelve months, [`MAX_EVENTS`] events per calendar.

use std::path::Path;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use serde::Serialize;

use crate::{Calendar, CalendarConfig, MAX_FILE, holidays, ics, tr};

/// How far ahead, in months.
pub const MONTHS: i64 = 12;
/// At most this many events per calendar (the first ones).
pub const MAX_EVENTS: usize = 200;

/// The months ahead, from `today` (included) to `until` (excluded).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Upcoming {
    /// `AAAA-MM-JJ`, in the house's time zone.
    pub today: String,
    pub until: String,
    pub calendars: Vec<CalendarView>,
    pub holidays: Vec<HolidayView>,
}

// A view sent as JSON: each flag is a field the page reads by name.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CalendarView {
    pub id: String,
    pub name: String,
    /// An event of this calendar makes the day quiet.
    pub quiet: bool,
    /// Fetched from its secret address (given in the dashboard).
    pub online: bool,
    /// Whether its file could be read.
    pub read: bool,
    /// The house's own calendar: a person adds and removes its events.
    pub managed: bool,
    /// Why it could not, said for a person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub events: Vec<EventView>,
    /// More events than [`MAX_EVENTS`] in the months ahead: only the first
    /// ones are given.
    pub more: bool,
}

/// One time an event happens, as days: `first` to `last`, both included.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EventView {
    pub name: String,
    pub first: String,
    pub last: String,
    /// The event's `UID`, in the house's own calendar only (to remove it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    /// This event makes its days quiet by itself (its calendar may not).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HolidayView {
    pub day: String,
    pub name: String,
}

/// A calendar's file read, or why not.
type Read = Result<Vec<ics::Event>, String>;

async fn read(path: &Path, calendar: &CalendarConfig, tz: &TimeZone) -> Read {
    Ok(ics::parse(&read_text(path, calendar).await?, tz).events)
}

/// A calendar's file as text, or why it cannot be read (said for a person).
pub(crate) async fn read_text(path: &Path, calendar: &CalendarConfig) -> Result<String, String> {
    let problem = |key: &str, error: String| {
        moli_i18n::tr!(
            &format!("pilotes.calendar.{key}"),
            nom = calendar.name,
            fichier = calendar.file_name(),
            erreur = error
        )
    };
    let meta = match tokio::fs::metadata(path).await {
        Ok(meta) => meta,
        // The house's own calendar before its first event: empty.
        Err(e) if calendar.managed && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(String::new());
        }
        // An online calendar not fetched yet (its address just given): no
        // file is expected until then.
        Err(e) => {
            let key = if calendar.online {
                "premiere_lecture"
            } else {
                "fichier_absent"
            };
            return Err(problem(key, e.to_string()));
        }
    };
    if meta.len() > MAX_FILE {
        return Err(problem(
            "fichier_illisible",
            format!("more than {} MiB", MAX_FILE / 1024 / 1024),
        ));
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| problem("fichier_illisible", e.to_string()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

impl Calendar {
    /// The months ahead, read now from the calendars' files.
    pub async fn upcoming(&self) -> Upcoming {
        let tz = TimeZone::get(&self.config.timezone).unwrap_or(TimeZone::UTC);
        let today = Timestamp::now().to_zoned(tz.clone()).date();
        let mut files = Vec::with_capacity(self.files.len());
        for (path, calendar) in self.files.iter().zip(&self.config.calendars) {
            files.push(read(path, calendar, &tz).await);
        }
        self.upcoming_from(today, files)
    }

    /// The months ahead from `today`, each calendar's file already read (in
    /// the order of the configuration).
    fn upcoming_from(&self, today: Date, files: Vec<Read>) -> Upcoming {
        let until = today
            .checked_add(Span::new().months(MONTHS))
            .unwrap_or(today);
        let calendars = self
            .config
            .calendars
            .iter()
            .zip(files)
            .map(|(calendar, file)| view(calendar, file, today, until))
            .collect();
        let mut days = Vec::new();
        for year in today.year()..=until.year() {
            days.extend(
                holidays::of_year(year, self.config.alsace_moselle)
                    .into_iter()
                    .filter(|h| today <= h.day && h.day < until)
                    .map(|h| HolidayView {
                        day: h.day.to_string(),
                        name: tr(&format!("f.{}", h.key)),
                    }),
            );
        }
        Upcoming {
            today: today.to_string(),
            until: until.to_string(),
            calendars,
            holidays: days,
        }
    }
}

fn view(calendar: &CalendarConfig, file: Read, today: Date, until: Date) -> CalendarView {
    let (events, more, problem) = match file {
        Ok(events) => {
            // The house's own calendar names its events, to remove one.
            let managed = calendar.managed;
            let uid =
                move |e: &'_ ics::Event| -> Option<String> { e.uid.clone().filter(|_| managed) };
            let mut times: Vec<(Date, Date, &str, Option<String>, bool)> = events
                .iter()
                .flat_map(|e| {
                    e.during(today, until)
                        .into_iter()
                        .map(move |(from, to)| (from, to, e.name.as_str(), uid(e), e.quiet))
                })
                .collect();
            times.sort_unstable();
            times.dedup();
            let more = times.len() > MAX_EVENTS;
            times.truncate(MAX_EVENTS);
            let events = times
                .into_iter()
                .map(|(from, to, name, uid, quiet)| EventView {
                    name: name.to_owned(),
                    uid,
                    quiet,
                    first: from.to_string(),
                    // `to` is the day after the last one; a one-day event
                    // has `to` = `from` + 1.
                    last: to.yesterday().unwrap_or(from).max(from).to_string(),
                })
                .collect();
            (events, more, None)
        }
        Err(problem) => (Vec::new(), false, Some(problem)),
    };
    CalendarView {
        id: calendar.id.clone(),
        name: calendar.name.clone(),
        quiet: calendar.quiet,
        online: calendar.online,
        read: problem.is_none(),
        managed: calendar.managed,
        problem,
        events,
        more,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;
    use jiff::civil::date;

    fn school() -> Vec<ics::Event> {
        let tz = TimeZone::get("Europe/Paris").unwrap();
        let text = std::fs::read_to_string(format!(
            "{}/../../integrations/calendar/fixtures/zone-a.ics",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        ics::parse(&text, &tz).events
    }

    fn house(calendars: Vec<CalendarConfig>) -> Calendar {
        Calendar::new(
            Config {
                timezone: "Europe/Paris".into(),
                alsace_moselle: false,
                calendars,
            },
            Path::new("/data"),
        )
        .unwrap()
    }

    fn declared(id: &str, quiet: bool) -> CalendarConfig {
        CalendarConfig {
            id: id.into(),
            name: format!("Calendrier {id}"),
            file: Some(format!("calendars/{id}.ics")),
            quiet,
            online: false,
            color: None,
            person: None,
            managed: false,
        }
    }

    fn event(name: &str, from: Date, until: Date) -> ics::Event {
        ics::Event {
            uid: None,
            quiet: false,
            name: name.into(),
            from,
            until,
            yearly: None,
        }
    }

    #[test]
    fn the_months_ahead_hold_the_coming_events_and_holidays() {
        let made = house(vec![declared("vacances", true)]);
        let ahead = made.upcoming_from(date(2026, 12, 4), vec![Ok(school())]);
        assert_eq!(ahead.today, "2026-12-04");
        assert_eq!(ahead.until, "2027-12-04");
        let vacances = &ahead.calendars[0];
        assert!(vacances.read && vacances.quiet && !vacances.more);
        assert_eq!(vacances.problem, None);
        let christmas = &vacances.events[0];
        assert!(christmas.name.contains("Noël"), "{christmas:?}");
        assert!(
            christmas.first.as_str() <= christmas.last.as_str(),
            "{christmas:?}"
        );
        // In date order, nothing before today nor after the twelve months.
        assert!(vacances.events.windows(2).all(|w| w[0].first <= w[1].first));
        assert!(
            vacances
                .events
                .iter()
                .all(|e| e.last.as_str() >= "2026-12-04" && e.first.as_str() < "2027-12-04")
        );
        // Christmas Day comes first, Armistice 2027 is in, Christmas 2027 is not.
        assert_eq!(ahead.holidays[0].day, "2026-12-25");
        assert!(ahead.holidays.iter().any(|h| h.day == "2027-11-11"));
        assert!(ahead.holidays.iter().all(|h| h.day.as_str() < "2027-12-04"));
    }

    #[test]
    fn an_event_begun_before_today_is_still_shown() {
        let made = house(vec![declared("conges", false)]);
        let leave = event("Congés", date(2026, 12, 1), date(2026, 12, 8));
        let ahead = made.upcoming_from(date(2026, 12, 4), vec![Ok(vec![leave])]);
        assert_eq!(
            ahead.calendars[0].events,
            [EventView {
                name: "Congés".into(),
                first: "2026-12-01".into(),
                last: "2026-12-07".into(),
                uid: None,
                quiet: false,
            }]
        );
        // Over before today: gone.
        let past = event("Passé", date(2026, 11, 1), date(2026, 12, 4));
        let ahead = made.upcoming_from(date(2026, 12, 4), vec![Ok(vec![past])]);
        assert!(ahead.calendars[0].events.is_empty());
    }

    #[test]
    fn a_yearly_event_comes_back_within_the_months() {
        let made = house(vec![declared("anniversaires", false)]);
        let mut birthday = event("Anniversaire", date(2020, 3, 10), date(2020, 3, 11));
        birthday.yearly = Some(ics::Yearly {
            interval: 1,
            count: None,
            until: None,
        });
        let ahead = made.upcoming_from(date(2026, 12, 4), vec![Ok(vec![birthday])]);
        let days: Vec<_> = ahead.calendars[0]
            .events
            .iter()
            .map(|e| (e.first.as_str(), e.last.as_str()))
            .collect();
        assert_eq!(days, [("2027-03-10", "2027-03-10")]);
    }

    #[test]
    fn the_events_are_bounded() {
        let made = house(vec![declared("charge", false)]);
        let start = date(2026, 12, 4);
        let many: Vec<_> = (0..300)
            .map(|i| {
                let day = start.checked_add(Span::new().days(i)).unwrap();
                event("Jour", day, day.tomorrow().unwrap())
            })
            .collect();
        let ahead = made.upcoming_from(start, vec![Ok(many)]);
        assert_eq!(ahead.calendars[0].events.len(), MAX_EVENTS);
        assert!(ahead.calendars[0].more);
    }

    #[test]
    fn a_calendar_that_cannot_be_read_says_why() {
        let made = house(vec![declared("vacances", true), declared("conges", false)]);
        let ahead = made.upcoming_from(
            date(2026, 12, 4),
            vec![Err("absent".into()), Ok(Vec::new())],
        );
        assert!(!ahead.calendars[0].read);
        assert_eq!(ahead.calendars[0].problem.as_deref(), Some("absent"));
        assert!(ahead.calendars[1].read && ahead.calendars[1].events.is_empty());
    }

    #[tokio::test]
    async fn the_files_are_read_from_the_data_folder() {
        let dir = std::env::temp_dir().join(format!("moli-calendar-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("calendars")).unwrap();
        std::fs::copy(
            format!(
                "{}/../../integrations/calendar/fixtures/zone-a.ics",
                env!("CARGO_MANIFEST_DIR")
            ),
            dir.join("calendars/vacances.ics"),
        )
        .unwrap();
        let made = Calendar::new(
            Config {
                timezone: "Europe/Paris".into(),
                alsace_moselle: false,
                calendars: vec![declared("vacances", true), declared("absent", false)],
            },
            &dir,
        )
        .unwrap();
        let ahead = made.upcoming().await;
        assert!(ahead.calendars[0].read);
        assert!(!ahead.calendars[1].read);
        assert!(ahead.calendars[1].problem.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
