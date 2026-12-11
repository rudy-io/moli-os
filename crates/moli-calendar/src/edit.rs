//! The house's calendars changed from the dashboard (#375): events added to
//! or removed from the one Moli keeps (`managed = true`), and a declared
//! calendar's file replaced by an `.ics` a person sends (the school
//! calendar each year). The driver reads a file again as soon as it changes.
//!
//! Bounded: a whole day or a few, at most a year ahead, [`MAX_EVENTS`] in the
//! house's calendar, [`MAX_FILE`] for a file. A file sent is read by
//! [`ics::parse`] before it replaces anything, and never written in place:
//! a temporary file next to it, then renamed.

use std::fmt::Write as _;
use std::path::Path;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};

use crate::upcoming::{MAX_EVENTS, MONTHS};
use crate::{Calendar, MAX_FILE, ics};

/// An event of the house's calendar lasts this many days at most.
const MAX_DAYS: i32 = 366;
/// A name of an event, in characters.
const MAX_NAME: usize = 80;

/// Why a change was refused, in the house's language.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A day written `AAAA-MM-JJ`.
#[must_use]
pub fn day_of(text: &str) -> Option<Date> {
    text.trim().parse().ok()
}

fn refused(key: &str) -> Refused {
    Refused(moli_i18n::tr(&format!("pilotes.calendar.{key}")))
}

/// What an import read: how many events, and those it could not follow.
#[derive(Debug, PartialEq, Eq)]
pub struct Imported {
    pub events: usize,
    pub skipped: usize,
    pub unrepeated: usize,
}

impl Calendar {
    /// The calendar Moli keeps, if the house declared one.
    #[must_use]
    pub fn managed(&self) -> Option<&crate::CalendarConfig> {
        self.config.calendars.iter().find(|c| c.managed)
    }

    fn today(&self) -> (TimeZone, Date) {
        let tz = TimeZone::get(&self.config.timezone).unwrap_or(TimeZone::UTC);
        let today = Timestamp::now().to_zoned(tz.clone()).date();
        (tz, today)
    }

    /// Adds an event to the house's calendar: `first` to `last`, whole days;
    /// `quiet`: its days are quiet days (`X-MOLI-QUIET`). Returns its `UID`.
    ///
    /// # Errors
    /// No house calendar, a name empty or too long, days out of order, past,
    /// too far or too long, a calendar full, or the file not written.
    pub async fn add(
        &self,
        name: &str,
        first: Date,
        last: Date,
        quiet: bool,
    ) -> Result<String, Refused> {
        let (index, _) = self.managed_index()?;
        let name = self.checked(name, first, last)?;
        let (tz, _) = self.today();
        let _writing = self.writing.lock().await;
        let path = &self.files[index];
        let mut events = own_events(path, &tz).await?;
        if events.len() >= MAX_EVENTS {
            return Err(refused("calendrier_plein"));
        }
        let uid = new_uid();
        events.push(Own {
            uid: uid.clone(),
            name,
            first,
            last,
            quiet,
        });
        events.sort_by(|a, b| (a.first, a.last, &a.name).cmp(&(b.first, b.last, &b.name)));
        write(path, &calendar_text(&events)).await?;
        Ok(uid)
    }

    /// Changes an event of the house's calendar, found by its `UID`: its
    /// name, days and whether they are quiet, within the same bounds as
    /// [`Calendar::add`].
    ///
    /// # Errors
    /// No house calendar, no such event, the bounds of [`Calendar::add`], or
    /// the file not written.
    pub async fn update(
        &self,
        uid: &str,
        name: &str,
        first: Date,
        last: Date,
        quiet: bool,
    ) -> Result<(), Refused> {
        let (index, _) = self.managed_index()?;
        let name = self.checked(name, first, last)?;
        let (tz, _) = self.today();
        let _writing = self.writing.lock().await;
        let path = &self.files[index];
        let mut events = own_events(path, &tz).await?;
        let Some(event) = events.iter_mut().find(|e| e.uid == uid) else {
            return Err(refused("evenement_inconnu"));
        };
        *event = Own {
            uid: uid.to_owned(),
            name,
            first,
            last,
            quiet,
        };
        events.sort_by(|a, b| (a.first, a.last, &a.name).cmp(&(b.first, b.last, &b.name)));
        write(path, &calendar_text(&events)).await
    }

    /// The bounds of an event of the house's calendar; its name, trimmed.
    fn checked(&self, name: &str, first: Date, last: Date) -> Result<String, Refused> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control)
        {
            return Err(refused("nom_invalide"));
        }
        let (_, today) = self.today();
        let horizon = today
            .checked_add(Span::new().months(MONTHS))
            .unwrap_or(today);
        if last < first || (last - first).get_days() >= MAX_DAYS {
            return Err(refused("jours_invalides"));
        }
        if last < today || first >= horizon {
            return Err(refused("hors_horizon"));
        }
        Ok(name.to_owned())
    }

    /// Removes an event of the house's calendar by its `UID`; returns its
    /// name.
    ///
    /// # Errors
    /// No house calendar, no such event, or the file not written.
    pub async fn remove(&self, uid: &str) -> Result<String, Refused> {
        let (index, _) = self.managed_index()?;
        let (tz, _) = self.today();
        let _writing = self.writing.lock().await;
        let path = &self.files[index];
        let mut events = own_events(path, &tz).await?;
        let Some(at) = events.iter().position(|e| e.uid == uid) else {
            return Err(refused("evenement_inconnu"));
        };
        let gone = events.remove(at);
        write(path, &calendar_text(&events)).await?;
        Ok(gone.name)
    }

    /// Replaces a declared calendar's file by `bytes` (an `.ics`), once read.
    /// The house's own calendar is not replaced: its events are added one by
    /// one.
    ///
    /// # Errors
    /// An unknown calendar, the house's own one, a file too large, not an
    /// iCalendar file or with no event read, or not written.
    pub async fn import(&self, id: &str, bytes: &[u8]) -> Result<Imported, Refused> {
        let Some(index) = self.config.calendars.iter().position(|c| c.id == id) else {
            return Err(refused("calendrier_inconnu"));
        };
        if self.config.calendars[index].managed {
            return Err(refused("calendrier_maison"));
        }
        if bytes.len() as u64 > MAX_FILE {
            return Err(refused("fichier_trop_gros"));
        }
        let text = String::from_utf8_lossy(bytes);
        if !text.contains("BEGIN:VCALENDAR") {
            return Err(refused("pas_un_calendrier"));
        }
        let (tz, _) = self.today();
        let parsed = ics::parse(&text, &tz);
        if parsed.events.is_empty() {
            return Err(refused("aucun_evenement"));
        }
        let _writing = self.writing.lock().await;
        write(&self.files[index], &text).await?;
        Ok(Imported {
            events: parsed.events.len(),
            skipped: parsed.skipped,
            unrepeated: parsed.unrepeated,
        })
    }

    fn managed_index(&self) -> Result<(usize, &crate::CalendarConfig), Refused> {
        self.config
            .calendars
            .iter()
            .enumerate()
            .find(|(_, c)| c.managed)
            .ok_or_else(|| refused("pas_de_calendrier_maison"))
    }
}

/// An event of the house's calendar, as Moli writes it.
#[derive(Debug, PartialEq, Eq)]
struct Own {
    quiet: bool,
    uid: String,
    name: String,
    first: Date,
    last: Date,
}

/// The house's calendar as it is now: none yet when the file is absent.
async fn own_events(path: &Path, tz: &TimeZone) -> Result<Vec<Own>, Refused> {
    let bytes = match tokio::fs::read(path).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(refused("fichier_illisible_maison")),
    };
    let parsed = ics::parse(&String::from_utf8_lossy(&bytes), tz);
    Ok(parsed
        .events
        .into_iter()
        .map(|e| Own {
            quiet: e.quiet,
            uid: e.uid.unwrap_or_else(new_uid),
            last: e.until.yesterday().unwrap_or(e.from).max(e.from),
            first: e.from,
            name: e.name,
        })
        .collect())
}

/// A temporary file next to `path`, then renamed: never half a calendar.
async fn write(path: &Path, text: &str) -> Result<(), Refused> {
    let failed = |e: std::io::Error| {
        tracing::warn!(error = %e, file = %path.display(), "calendar not written");
        refused("non_ecrit")
    };
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(failed)?;
    }
    let tmp = path.with_extension(format!(
        "ics.{}.tmp",
        std::process::id() ^ u32::try_from(Timestamp::now().subsec_nanosecond()).unwrap_or(0)
    ));
    tokio::fs::write(&tmp, text).await.map_err(failed)?;
    tokio::fs::rename(&tmp, path).await.map_err(failed)
}

fn new_uid() -> String {
    let now = Timestamp::now();
    format!(
        "{}-{:09}@moli",
        now.as_second(),
        now.subsec_nanosecond().unsigned_abs()
    )
}

/// `SUMMARY` text: backslashes, commas, semicolons escaped.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | ',' | ';') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn day(date: Date) -> String {
    format!("{:04}{:02}{:02}", date.year(), date.month(), date.day())
}

/// The house's calendar as an iCalendar file: whole days, `DTEND` the day
/// after the last one.
fn calendar_text(events: &[Own]) -> String {
    let stamp = Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
    let mut out = String::from(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Moli OS//calendrier de la maison//FR\r\n",
    );
    for e in events {
        let end = e.last.tomorrow().unwrap_or(e.last);
        let _ = write!(
            out,
            "BEGIN:VEVENT\r\nUID:{}\r\nDTSTAMP:{stamp}\r\nDTSTART;VALUE=DATE:{}\r\n\
             DTEND;VALUE=DATE:{}\r\nSUMMARY:{}\r\n{}END:VEVENT\r\n",
            e.uid,
            day(e.first),
            day(end),
            escaped(&e.name),
            if e.quiet { "X-MOLI-QUIET:TRUE\r\n" } else { "" }
        );
    }
    out.push_str("END:VCALENDAR\r\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CalendarConfig, Config};
    use jiff::civil::date as d;

    fn calendar(dir: &Path) -> Calendar {
        let entry = |id: &str, managed: bool| CalendarConfig {
            id: id.into(),
            name: format!("Calendrier {id}"),
            file: Some(format!("calendars/{id}.ics")),
            quiet: !managed,
            online: false,
            color: None,
            person: None,
            managed,
        };
        Calendar::new(
            Config {
                timezone: "Europe/Paris".into(),
                alsace_moselle: false,
                calendars: vec![entry("maison", true), entry("vacances", false)],
            },
            dir,
        )
        .unwrap()
    }

    fn dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("moli-calendar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn soon(days: i64) -> Date {
        let (_, today) = calendar(&dir("today")).today();
        today.checked_add(Span::new().days(days)).unwrap()
    }

    #[tokio::test]
    async fn an_event_added_is_read_back_and_removed_by_its_uid() {
        let dir = dir("add");
        let cal = calendar(&dir);
        let uid = cal
            .add(" Congés ; été, \\ ", soon(3), soon(7), true)
            .await
            .unwrap();
        let other = cal
            .add("Belle-famille", soon(1), soon(1), false)
            .await
            .unwrap();
        let ahead = cal.upcoming().await;
        let house = &ahead.calendars[0];
        assert!(house.managed && house.read, "{house:?}");
        let names: Vec<(&str, &str, &str, Option<&str>)> = house
            .events
            .iter()
            .map(|e| {
                (
                    e.name.as_str(),
                    e.first.as_str(),
                    e.last.as_str(),
                    e.uid.as_deref(),
                )
            })
            .collect();
        let (one, three, seven) = (
            soon(1).to_string(),
            soon(3).to_string(),
            soon(7).to_string(),
        );
        assert_eq!(
            names,
            [
                (
                    "Belle-famille",
                    one.as_str(),
                    one.as_str(),
                    Some(other.as_str())
                ),
                (
                    "Congés ; été, \\",
                    three.as_str(),
                    seven.as_str(),
                    Some(uid.as_str())
                ),
            ]
        );
        // Quiet days of its own: the time off, not the visit.
        assert_eq!(
            house.events.iter().map(|e| e.quiet).collect::<Vec<_>>(),
            [false, true]
        );
        // The school calendar names no event to remove.
        assert!(ahead.calendars[1].events.iter().all(|e| e.uid.is_none()));
        // Changed: no longer quiet, one more day; the bounds hold.
        cal.update(&uid, "Congés ; été, \\", soon(3), soon(8), false)
            .await
            .unwrap();
        let changed = cal.upcoming().await;
        let event = changed.calendars[0]
            .events
            .iter()
            .find(|e| e.uid.as_deref() == Some(uid.as_str()))
            .unwrap();
        assert_eq!(
            (event.last.as_str(), event.quiet),
            (soon(8).to_string().as_str(), false)
        );
        assert!(cal.update(&uid, "", soon(3), soon(8), false).await.is_err());
        assert!(
            cal.update("inconnu", "x", soon(3), soon(8), false)
                .await
                .is_err()
        );
        assert_eq!(cal.remove(&uid).await.unwrap(), "Congés ; été, \\");
        assert_eq!(cal.upcoming().await.calendars[0].events.len(), 1);
        assert!(cal.remove(&uid).await.is_err(), "already gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_house_calendar_keeps_to_its_bounds() {
        let dir = dir("bounds");
        let cal = calendar(&dir);
        assert!(
            cal.add("", soon(1), soon(1), false).await.is_err(),
            "no name"
        );
        assert!(
            cal.add(&"x".repeat(81), soon(1), soon(1), false)
                .await
                .is_err(),
            "too long"
        );
        assert!(
            cal.add("Ligne\nautre", soon(1), soon(1), false)
                .await
                .is_err()
        );
        assert!(
            cal.add("À l'envers", soon(5), soon(1), false)
                .await
                .is_err()
        );
        assert!(cal.add("Passé", soon(-9), soon(-2), false).await.is_err());
        assert!(
            cal.add("Trop loin", soon(400), soon(401), false)
                .await
                .is_err()
        );
        assert!(
            cal.add("Trop long", soon(1), soon(400), false)
                .await
                .is_err()
        );
        // Begun yesterday, not over: still a coming event.
        assert!(cal.add("En cours", soon(-1), soon(2), false).await.is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_import_replaces_a_declared_calendar_once_it_reads() {
        let dir = dir("import");
        let cal = calendar(&dir);
        let fixture = std::fs::read(format!(
            "{}/../../integrations/calendar/fixtures/zone-a.ics",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        assert_eq!(
            cal.import("vacances", &fixture).await.unwrap(),
            Imported {
                events: 10,
                skipped: 0,
                unrepeated: 0
            }
        );
        let written = std::fs::read(dir.join("calendars/vacances.ics")).unwrap();
        assert_eq!(written, fixture);
        // A broken file, a file with no event, an unknown calendar, the
        // house's own one: refused, the calendar in place untouched.
        for (id, bytes) in [
            ("vacances", b"<html>oops</html>".as_slice()),
            (
                "vacances",
                b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:x\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
                    .as_slice(),
            ),
            ("inconnu", fixture.as_slice()),
            ("maison", fixture.as_slice()),
        ] {
            assert!(cal.import(id, bytes).await.is_err(), "{id}");
        }
        assert_eq!(
            std::fs::read(dir.join("calendars/vacances.ics")).unwrap(),
            fixture
        );
        let too_big = vec![b'x'; usize::try_from(MAX_FILE).unwrap() + 1];
        assert!(cal.import("vacances", &too_big).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_house_calendar_is_written_as_icalendar() {
        let text = calendar_text(&[Own {
            quiet: true,
            uid: "1-1@moli".into(),
            name: "Congés, été".into(),
            first: d(2027, 3, 3),
            last: d(2027, 3, 7),
        }]);
        assert!(text.contains(
            "DTSTART;VALUE=DATE:20270303\r\nDTEND;VALUE=DATE:20270308\r\nSUMMARY:Congés\\, été\r\n"
        ));
        let parsed = ics::parse(&text, &TimeZone::UTC);
        assert_eq!(parsed.events[0].name, "Congés, été");
        assert_eq!(
            (parsed.events[0].from, parsed.events[0].until),
            (d(2027, 3, 3), d(2027, 3, 8))
        );
        assert_eq!(parsed.events[0].uid.as_deref(), Some("1-1@moli"));
        assert!(parsed.events[0].quiet, "a quiet day of its own");
    }
}
