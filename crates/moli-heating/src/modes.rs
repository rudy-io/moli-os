//! The house's heating modes, its day types, and the week that gives each
//! day one of them: the calendar that writes its own programme's weeks.
//!
//! A **mode** is a named temperature (`Confort` 19 °C, `Eco` 17 °C,
//! `Absent` 16 °C, `Off` 0 °C…). Its temperature can be changed at any
//! time, the mode keeping its name and its place in the calendar; a mode at
//! 0 °C is *off*: the rooms go to their lowest, whatever the valves ask
//! (never below their own bounds).
//!
//! A **day type** is a day's shape: its slots, each a time and a mode
//! (`Travail`: Eco at 00:00, Absent at 08:00, Confort at 18:00…). The
//! **week** gives each of the seven days one day type, **by its name**: a
//! write to the day types that would drop a name the week still plays — a
//! deletion, or a rename — is refused. Together they are expanded into the
//! calendar's programme's weeks ([`crate::house::CALENDAR_PROGRAMME`]), one
//! day of steps per room, each mode's temperature clamped to the room's
//! bounds.
//!
//! The three live as JSON text points on `chauffage:maison` (`modes`,
//! `day_types`, `week`), written and read like the schedule's own texts;
//! every write is checked against the other two, so a rename or a deletion
//! that would orphan a slot is refused.
//!
//! ```json
//! // modes
//! [{"name": "Confort", "temp": 19}, {"name": "Eco", "temp": 17}, {"name": "Off", "temp": 0}]
//! // day_types
//! [{"name": "Travail", "slots": [{"time": "00:00", "mode": "Eco"}, {"time": "08:00", "mode": "Off"}, {"time": "18:00", "mode": "Confort"}]}]
//! // week
//! {"monday": "Travail", "tuesday": "Travail", "wednesday": "Travail", "thursday": "Travail", "friday": "Travail", "saturday": "Repos", "sunday": "Repos"}
//! ```

use serde::{Deserialize, Serialize};

use crate::house::key;
use crate::schedule::{DAYS, MAX_STEPS, Step};

/// Modes and day types the house holds: the same order of magnitude as the
/// programmes.
pub const MAX_MODES: usize = 8;
pub const MAX_DAY_TYPES: usize = 8;
/// A name's length, as the programmes'.
pub const MAX_NAME: usize = 40;
/// The highest a mode's temperature can be (°C); 0 is *off*.
pub const MAX_TEMP: f64 = 30.0;

/// A named temperature.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeDef {
    pub name: String,
    pub temp: f64,
}

/// One slot of a day: from `time` (HH:mm), the mode `mode`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub time: String,
    pub mode: String,
}

/// A day's shape: its slots, the first at 00:00.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayType {
    pub name: String,
    pub slots: Vec<Slot>,
}

/// The parsed, checked calendar: the modes, the day types, and which one
/// each day plays (Monday first), by its name. Empty pieces mean not
/// written yet; the week complete is what writes the calendar's weeks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calendar {
    pub modes: Vec<ModeDef>,
    pub day_types: Vec<DayType>,
    pub week: Vec<String>,
}

impl Slot {
    /// The slot's minute of the day, `None` when its time is not HH:mm.
    #[must_use]
    pub fn minute(&self) -> Option<u16> {
        parse_time(&self.time)
    }
}

impl Calendar {
    /// Whether the three pieces are all there: the week can be expanded.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.week.len() == DAYS.len() && !self.day_types.is_empty() && !self.modes.is_empty()
    }

    /// The temperature of a mode by its name.
    #[must_use]
    pub fn temp_of(&self, name: &str) -> Option<f64> {
        self.modes.iter().find(|m| m.name == name).map(|m| m.temp)
    }

    /// One day's steps for a room within its bounds: each slot's mode's
    /// temperature, clamped (0 °C, *off*, lands on the room's lowest).
    #[must_use]
    pub fn day_steps(&self, day: usize, min: f64, max: f64) -> Vec<Step> {
        let Some(day_type) = self.week.get(day).and_then(|name| {
            self.day_types
                .iter()
                .find(|day_type| &day_type.name == name)
        }) else {
            return Vec::new();
        };
        day_type
            .slots
            .iter()
            .filter_map(|slot| {
                let minute = slot.minute()?;
                let temp = self.temp_of(&slot.mode).unwrap_or(min);
                Some(Step {
                    minute,
                    temp: temp.clamp(min, max),
                })
            })
            .collect()
    }

    /// The three JSON texts, normalized (the shapes as they were read, the
    /// numbers as serde writes them); an incomplete week writes as empty.
    #[must_use]
    pub fn normalized(&self) -> (String, String, String) {
        let modes = serde_json::to_string(&self.modes).unwrap_or_default();
        let day_types = serde_json::to_string(&self.day_types).unwrap_or_default();
        let week = if self.week.len() == DAYS.len() {
            let mut map = serde_json::Map::new();
            for (day, name) in DAYS.iter().zip(&self.week) {
                map.insert((*day).to_string(), serde_json::Value::String(name.clone()));
            }
            serde_json::to_string(&serde_json::Value::Object(map)).unwrap_or_default()
        } else {
            String::new()
        };
        (modes, day_types, week)
    }
}

/// `HH:mm`, the schedule's own hour.
#[must_use]
pub fn parse_time(text: &str) -> Option<u16> {
    let (h, m) = text.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (h <= 23 && m <= 59).then(|| h * 60 + m)
}

/// A name the house accepts, as a programme's: trimmed, [`MAX_NAME`] at
/// most, at least one letter or digit once keyed.
fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name != name.trim() || name.chars().count() > MAX_NAME {
        return Err(format!(
            "name {name:?}: trimmed, {MAX_NAME} characters at most"
        ));
    }
    if key(name).is_empty() {
        return Err(format!("name {name:?}: at least one letter or digit"));
    }
    Ok(())
}

fn check_temp(temp: f64) -> Result<(), String> {
    if !temp.is_finite() || !(0.0..=MAX_TEMP).contains(&temp) {
        return Err(format!("temperature {temp}: 0 to {MAX_TEMP} °C"));
    }
    if ((temp * 2.0).round() - temp * 2.0).abs() >= 1e-9 {
        return Err(format!("temperature {temp}: on the half degree"));
    }
    Ok(())
}

/// The modes: 1 to [`MAX_MODES`], names unique once keyed, temperatures
/// 0 to [`MAX_TEMP`] on the half degree.
///
/// # Errors
///
/// The first problem found, in words.
pub fn parse_modes(text: &str) -> Result<Vec<ModeDef>, String> {
    let modes: Vec<ModeDef> =
        serde_json::from_str(text).map_err(|e| format!("not a JSON array of modes: {e}"))?;
    if !(1..=MAX_MODES).contains(&modes.len()) {
        return Err(format!("1 to {MAX_MODES} modes"));
    }
    let mut seen = Vec::new();
    for mode in &modes {
        // `programme` is the house's own word for « the calendar plays ».
        if mode.name == "programme" {
            return Err("mode \"programme\": the house's own word, not a mode's name".into());
        }
        check_name(&mode.name)?;
        check_temp(mode.temp)?;
        let keyed = key(&mode.name);
        if seen.iter().any(|s: &String| s == &keyed) {
            return Err(format!(
                "mode {:?}: another one has the same name (case and accents aside)",
                mode.name
            ));
        }
        seen.push(keyed);
    }
    Ok(modes)
}

/// The day types: 1 to [`MAX_DAY_TYPES`], names unique once keyed, 1 to
/// [`MAX_STEPS`] slots each, the first at 00:00, the times increasing, each
/// slot's mode among `modes`.
///
/// # Errors
///
/// The first problem found, in words.
pub fn parse_day_types(text: &str, modes: &[ModeDef]) -> Result<Vec<DayType>, String> {
    let day_types: Vec<DayType> =
        serde_json::from_str(text).map_err(|e| format!("not a JSON array of day types: {e}"))?;
    if !(1..=MAX_DAY_TYPES).contains(&day_types.len()) {
        return Err(format!("1 to {MAX_DAY_TYPES} day types"));
    }
    let mut seen = Vec::new();
    for day_type in &day_types {
        check_name(&day_type.name)?;
        let keyed = key(&day_type.name);
        if seen.iter().any(|s: &String| s == &keyed) {
            return Err(format!(
                "day type {:?}: another one has the same name (case and accents aside)",
                day_type.name
            ));
        }
        seen.push(keyed);
        if !(1..=MAX_STEPS).contains(&day_type.slots.len()) {
            return Err(format!(
                "day type {:?}: 1 to {MAX_STEPS} slots",
                day_type.name
            ));
        }
        let mut last = None;
        for slot in &day_type.slots {
            let Some(minute) = slot.minute() else {
                return Err(format!(
                    "day type {:?}: slot {:?}: a time as HH:mm",
                    day_type.name, slot.time
                ));
            };
            if last.is_some_and(|m| m >= minute) {
                return Err(format!(
                    "day type {:?}: slots out of order at {:?}",
                    day_type.name, slot.time
                ));
            }
            last = Some(minute);
            if !modes.iter().any(|m| m.name == slot.mode) {
                return Err(format!(
                    "day type {:?}: slot at {:?}: no mode {:?}",
                    day_type.name, slot.time, slot.mode
                ));
            }
        }
        if day_type.slots[0].minute() != Some(0) {
            return Err(format!(
                "day type {:?}: its first slot at 00:00",
                day_type.name
            ));
        }
    }
    Ok(day_types)
}

/// The week: each of the seven days, once, to one of `day_types`, kept by
/// its name.
///
/// # Errors
///
/// The first problem found, in words.
pub fn parse_week(text: &str, day_types: &[DayType]) -> Result<Vec<String>, String> {
    let week: std::collections::BTreeMap<String, String> =
        serde_json::from_str(text).map_err(|e| format!("not a JSON object of days: {e}"))?;
    if week.len() != DAYS.len() || !DAYS.iter().all(|day| week.contains_key(*day)) {
        return Err("the seven days, monday to sunday, each once".to_string());
    }
    DAYS.iter()
        .map(|day| {
            let name = week
                .get(*day)
                .ok_or_else(|| format!("day {day}: missing"))?;
            if !day_types.iter().any(|d| &d.name == name) {
                return Err(format!("day {day}: no day type {name:?}"));
            }
            Ok(name.clone())
        })
        .collect()
}

/// The three together: each checked, and the day types and the week
/// checked against the modes and the day types.
///
/// # Errors
///
/// The first problem found, in words.
pub fn parse_calendar(
    modes_text: &str,
    day_types_text: &str,
    week_text: &str,
) -> Result<Calendar, String> {
    let modes = parse_modes(modes_text)?;
    let day_types = parse_day_types(day_types_text, &modes)?;
    let week = parse_week(week_text, &day_types)?;
    Ok(Calendar {
        modes,
        day_types,
        week,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODES: &str = r#"[
        {"name": "Confort", "temp": 19},
        {"name": "Eco", "temp": 17},
        {"name": "Off", "temp": 0}
    ]"#;
    const DAY_TYPES: &str = r#"[
        {"name": "Travail", "slots": [
            {"time": "00:00", "mode": "Eco"},
            {"time": "08:00", "mode": "Off"},
            {"time": "18:00", "mode": "Confort"}
        ]},
        {"name": "Repos", "slots": [
            {"time": "00:00", "mode": "Eco"},
            {"time": "07:30", "mode": "Confort"},
            {"time": "22:30", "mode": "Eco"}
        ]}
    ]"#;
    const WEEK: &str = r#"{
        "monday": "Travail", "tuesday": "Travail", "wednesday": "Travail",
        "thursday": "Travail", "friday": "Travail",
        "saturday": "Repos", "sunday": "Repos"
    }"#;

    #[test]
    fn the_three_read_together_and_expand_a_day() {
        let calendar = parse_calendar(MODES, DAY_TYPES, WEEK).unwrap();
        assert_eq!(calendar.modes.len(), 3);
        assert_eq!(
            calendar.week,
            vec![
                "Travail", "Travail", "Travail", "Travail", "Travail", "Repos", "Repos"
            ]
        );
        assert_eq!(calendar.temp_of("Confort"), Some(19.0));
        // A work day, in a room of 5..25: Off (0 °C) lands on the lowest.
        let steps = calendar.day_steps(0, 5.0, 25.0);
        assert_eq!(
            steps,
            vec![
                Step {
                    minute: 0,
                    temp: 17.0
                },
                Step {
                    minute: 480,
                    temp: 5.0
                },
                Step {
                    minute: 1080,
                    temp: 19.0
                },
            ]
        );
        // A mode over a room's maximum is clamped to it.
        let hot = parse_calendar(
            r#"[{"name": "Burn", "temp": 30}]"#,
            r#"[{"name": "Jour", "slots": [{"time": "00:00", "mode": "Burn"}]}]"#,
            r#"{"monday": "Jour", "tuesday": "Jour", "wednesday": "Jour", "thursday": "Jour", "friday": "Jour", "saturday": "Jour", "sunday": "Jour"}"#,
        )
        .unwrap();
        assert_eq!(hot.day_steps(0, 5.0, 25.0)[0].temp, 25.0);
    }

    #[test]
    fn a_calendar_that_orphans_nothing_is_what_is_written_back() {
        let calendar = parse_calendar(MODES, DAY_TYPES, WEEK).unwrap();
        let (modes, day_types, week) = calendar.normalized();
        assert_eq!(parse_calendar(&modes, &day_types, &week).unwrap(), calendar);
        assert!(week.contains("\"saturday\":\"Repos\""));
    }

    #[test]
    fn what_no_house_does_is_refused() {
        // Not JSON, or empty, or over the maximum.
        assert!(parse_modes("non").is_err());
        assert!(parse_modes("[]").is_err());
        let nine = (0..9)
            .map(|i| format!(r#"{{"name": "M{i}", "temp": 1}}"#))
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse_modes(&format!("[{nine}]")).is_err());
        // Names and temperatures.
        assert!(parse_modes(r#"[{"name": " Confort", "temp": 19}]"#).is_err());
        assert!(
            parse_modes(r#"[{"name": "Eco", "temp": 19}, {"name": "éco", "temp": 17}]"#).is_err()
        );
        assert!(parse_modes(r#"[{"name": "Eco", "temp": 30.5}]"#).is_err());
        assert!(parse_modes(r#"[{"name": "Eco", "temp": -1}]"#).is_err());
        assert!(parse_modes(r#"[{"name": "Eco", "temp": 19.2}]"#).is_err());
        assert!(parse_modes(r#"[{"name": "Eco", "temp": 19, "color": "red"}]"#).is_err());
        // The house's own word is not a mode's name.
        assert!(parse_modes(r#"[{"name": "programme", "temp": 19}]"#).is_err());
        // Day types: order, first slot, known modes, slot count.
        assert!(parse_day_types(r#"[{"name": "T", "slots": []}]"#, &calendar_modes()).is_err());
        assert!(
            parse_day_types(
                r#"[{"name": "T", "slots": [{"time": "06:00", "mode": "Eco"}]}]"#,
                &calendar_modes()
            )
            .is_err()
        );
        assert!(parse_day_types(
            r#"[{"name": "T", "slots": [{"time": "08:00", "mode": "Eco"}, {"time": "08:00", "mode": "Eco"}]}]"#,
            &calendar_modes()
        )
        .is_err());
        assert!(
            parse_day_types(
                r#"[{"name": "T", "slots": [{"time": "00:00", "mode": "Inconnu"}]}]"#,
                &calendar_modes()
            )
            .is_err()
        );
        assert!(
            parse_day_types(
                r#"[{"name": "T", "slots": [{"time": "6:00", "mode": "Eco"}]}]"#,
                &calendar_modes()
            )
            .is_err()
        );
        // Week: the seven days, known types.
        assert!(parse_week(r#"{"monday": "Repos"}"#, &calendar_day_types()).is_err());
        assert!(parse_week(&WEEK.replace("Repos", "Vacances"), &calendar_day_types()).is_err());
    }

    fn calendar_modes() -> Vec<ModeDef> {
        parse_modes(MODES).unwrap()
    }

    fn calendar_day_types() -> Vec<DayType> {
        parse_day_types(DAY_TYPES, &calendar_modes()).unwrap()
    }
}
