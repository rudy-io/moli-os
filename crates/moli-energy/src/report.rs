//! Hour slices → days and months in local time, and the headline figures.

use std::collections::BTreeMap;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan as _, Zoned};
use serde::{Deserialize, Serialize};

use crate::config::{Config, Role};
use crate::meter::HOUR_MS;
use crate::store::{EnergyError, HourRow};

/// At most this many buckets per report (a year of hours fits).
pub const MAX_BUCKETS: usize = 9_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Hour,
    Day,
    Month,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Amount {
    pub kwh: f64,
    /// Absent when no price applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
}

impl Amount {
    fn add(&mut self, kwh: f64, cost: Option<f64>) {
        self.kwh += kwh;
        if let Some(c) = cost {
            *self.cost.get_or_insert(0.0) += c;
        }
    }

    fn sum<'a>(amounts: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut total = Self::default();
        for a in amounts {
            total.add(a.kwh, a.cost);
        }
        total
    }

    /// Rounded for display and agents: Wh and tenths of a cent.
    #[must_use]
    pub fn rounded(&self) -> Self {
        Self {
            kwh: (self.kwh * 1000.0).round() / 1000.0,
            cost: self.cost.map(|c| (c * 1000.0).round() / 1000.0),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Bucket {
    /// Start, ms since epoch (local midnight for days and months).
    pub start: u64,
    pub meters: BTreeMap<String, Amount>,
}

fn zoned(ms: u64, tz: &TimeZone) -> Result<Zoned, EnergyError> {
    let ms = i64::try_from(ms).map_err(|_| EnergyError::Invalid("date out of range".into()))?;
    Timestamp::from_millisecond(ms)
        .map(|t| t.to_zoned(tz.clone()))
        .map_err(|e| EnergyError::Invalid(e.to_string()))
}

fn millis(z: &Zoned) -> u64 {
    u64::try_from(z.timestamp().as_millisecond()).unwrap_or(0)
}

fn bad(e: &jiff::Error) -> EnergyError {
    EnergyError::Invalid(e.to_string())
}

/// Start of the bucket holding `ms`.
pub fn floor(ms: u64, step: Step, tz: &TimeZone) -> Result<u64, EnergyError> {
    match step {
        Step::Hour => Ok(ms - ms % HOUR_MS),
        Step::Day => Ok(millis(&zoned(ms, tz)?.start_of_day().map_err(|e| bad(&e))?)),
        Step::Month => Ok(millis(
            &zoned(ms, tz)?
                .first_of_month()
                .and_then(|z| z.start_of_day())
                .map_err(|e| bad(&e))?,
        )),
    }
}

/// The local `hour` o'clock of the day starting at `day` (a local midnight):
/// the civil hour, so 6:00 stays 6:00 on the days DST changes.
pub fn at_hour(day: u64, hour: i8, tz: &TimeZone) -> Result<u64, EnergyError> {
    let z = zoned(day, tz)?;
    Ok(millis(&z.with().hour(hour).build().map_err(|e| bad(&e))?))
}

/// Start of the next bucket (days of 23 or 25 hours across DST). Floored
/// again: where DST skips midnight, a day starts at 01:00 and the next one
/// still starts at its own midnight.
pub fn next(start: u64, step: Step, tz: &TimeZone) -> Result<u64, EnergyError> {
    let later = match step {
        Step::Hour => return Ok(start + HOUR_MS),
        Step::Day => zoned(start, tz)?.checked_add(1.day()),
        Step::Month => zoned(start, tz)?.checked_add(1.month()),
    }
    .map_err(|e| bad(&e))?;
    floor(millis(&later), step, tz)
}

/// Longest series per step: ~a year of hours, ten years of days, fifty
/// years of months.
#[must_use]
pub fn max_count(step: Step) -> usize {
    match step {
        Step::Hour => 24 * 366,
        Step::Day => 3_660,
        Step::Month => 600,
    }
}

/// Buckets covering `[from, to)`, every one present (zeros included).
pub fn buckets(
    rows: &[HourRow],
    from: u64,
    to: u64,
    step: Step,
    tz: &TimeZone,
) -> Result<Vec<Bucket>, EnergyError> {
    let mut out = exact_buckets(rows, from, to, step, tz)?;
    for bucket in &mut out {
        for amount in bucket.meters.values_mut() {
            *amount = amount.rounded();
        }
    }
    Ok(out)
}

/// Keep precision for subsequent sums. Rounding each hour before summing a
/// week can accumulate several cents of error on small standby consumption.
pub(crate) fn exact_buckets(
    rows: &[HourRow],
    from: u64,
    to: u64,
    step: Step,
    tz: &TimeZone,
) -> Result<Vec<Bucket>, EnergyError> {
    let mut starts = Vec::new();
    let mut start = floor(from, step, tz)?;
    while start < to {
        if starts.len() >= MAX_BUCKETS {
            return Err(EnergyError::Invalid(format!(
                "more than {MAX_BUCKETS} buckets: widen the step"
            )));
        }
        starts.push(start);
        start = next(start, step, tz)?;
    }
    let mut out: Vec<Bucket> = starts
        .iter()
        .map(|&start| Bucket {
            start,
            meters: BTreeMap::new(),
        })
        .collect();
    for row in rows {
        // The last bucket starting at or before this hour.
        let i = starts.partition_point(|&s| s <= row.hour);
        if let Some(bucket) = i.checked_sub(1).and_then(|i| out.get_mut(i)) {
            bucket
                .meters
                .entry(row.meter.clone())
                .or_default()
                .add(row.kwh, row.cost);
        }
    }
    Ok(out)
}

/// A stretch of time (today, this month…) and what was consumed.
#[derive(Clone, Debug, Serialize)]
pub struct Period {
    pub from: u64,
    pub to: u64,
    /// The headline: the more complete of the billed meters (grid) and the
    /// whole-home measure, else the circuits.
    pub total: Amount,
    pub meters: BTreeMap<String, Amount>,
    /// Whole-home measure minus the circuits: what no circuit explains.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmeasured: Option<Amount>,
    /// What the solar panels made (`solar` meters).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub production: Option<Amount>,
    /// What went to the grid (`export` meters); its cost is what it earned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export: Option<Amount>,
    /// Natural gas (`gas` meters), in kWh: never in `total`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gas: Option<Amount>,
    /// What went into the home battery (`charge` meters).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_charge: Option<Amount>,
    /// What came out of it (`discharge` meters).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_discharge: Option<Amount>,
    #[serde(flatten)]
    pub solar: Option<SolarShare>,
}

/// How the home shared its own production (with `solar` and `export`
/// meters): `total` stays what was bought, the bill.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SolarShare {
    /// Kept at home: production − export (kWh), used or stored.
    pub self_consumed: f64,
    /// What the home really used (kWh): bought + self-consumed, less what
    /// the battery stored, plus what it gave back.
    pub consumption: f64,
    /// Self-consumed / production (« autoconsommation »), 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub self_consumption_rate: Option<f64>,
    /// What the home used without buying it / consumption
    /// (« autoproduction »), 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub self_sufficiency: Option<f64>,
}

impl SolarShare {
    /// `stored`: what the battery kept over the period (charge − discharge;
    /// negative when it gave back more than it took), 0 without a battery.
    fn of(bought: f64, production: f64, export: f64, stored: f64) -> Self {
        // Meters are read at different moments: never more out than made.
        let self_consumed = (production - export).clamp(0.0, production.max(0.0));
        let bought = bought.max(0.0);
        let consumption = (bought + self_consumed - stored).max(0.0);
        let round = |v: f64| (v * 1000.0).round() / 1000.0;
        let ratio = |part: f64, whole: f64| (whole > 0.0).then(|| round((part / whole).min(1.0)));
        Self {
            self_consumed: round(self_consumed),
            consumption: round(consumption),
            self_consumption_rate: ratio(self_consumed, production),
            self_sufficiency: ratio((consumption - bought).max(0.0), consumption),
        }
    }
}

impl Period {
    pub(crate) fn of(config: &Config, rows: &[HourRow], from: u64, to: u64) -> Self {
        let mut meters: BTreeMap<String, Amount> = BTreeMap::new();
        for row in rows.iter().filter(|r| from <= r.hour && r.hour < to) {
            meters
                .entry(row.meter.clone())
                .or_default()
                .add(row.kwh, row.cost);
        }
        let of_role = |role: Role| {
            let ids: Vec<&str> = config
                .meters
                .iter()
                .filter(|m| m.role == role)
                .map(|m| m.id.as_str())
                .collect();
            (!ids.is_empty()).then(|| {
                Amount::sum(
                    ids.iter()
                        .filter_map(|id| meters.get(*id))
                        .collect::<Vec<_>>(),
                )
            })
        };
        let (grid, whole, circuits) = (
            of_role(Role::Grid),
            of_role(Role::Total),
            of_role(Role::Circuit),
        );
        let (production, export) = (of_role(Role::Solar), of_role(Role::Export));
        let gas = of_role(Role::Gas);
        let (charge, discharge) = (of_role(Role::Charge), of_role(Role::Discharge));
        // What the battery kept over the period (negative: it gave back more).
        let stored = (charge.is_some() || discharge.is_some()).then(|| {
            charge.as_ref().map_or(0.0, |a| a.kwh) - discharge.as_ref().map_or(0.0, |a| a.kwh)
        });
        // With panels or a battery, the whole-home clamp sees only what was
        // bought: the circuits also ran on what the home made and used, and
        // on what the battery gave back (not on what it stored).
        let made_here = production
            .as_ref()
            .zip(export.as_ref())
            .map(|(p, e)| (p.kwh - e.kwh).clamp(0.0, p.kwh.max(0.0)));
        let local = (made_here.is_some() || stored.is_some())
            .then(|| made_here.unwrap_or(0.0) - stored.unwrap_or(0.0));
        let unmeasured = match (&whole, &circuits) {
            (Some(w), Some(c)) => Some(Amount {
                kwh: (w.kwh + local.unwrap_or(0.0) - c.kwh).max(0.0),
                cost: w
                    .cost
                    .zip(c.cost)
                    .filter(|_| local.is_none())
                    .map(|(w, c)| (w - c).max(0.0)),
            }),
            _ => None,
        };
        // Both measure the same home; the lower one is missing data (the
        // Linky lags by up to a whole kWh, the clamp has no old history).
        let total = match (grid, whole) {
            (Some(g), Some(w)) => Some(if w.kwh > g.kwh { w } else { g }),
            (g, w) => g.or(w),
        }
        .or(circuits)
        .unwrap_or_default();
        let solar = production
            .as_ref()
            .zip(export.as_ref())
            .map(|(p, e)| SolarShare::of(total.kwh, p.kwh, e.kwh, stored.unwrap_or(0.0)));
        Self {
            from,
            to,
            total: total.rounded(),
            meters: meters.into_iter().map(|(k, a)| (k, a.rounded())).collect(),
            unmeasured: unmeasured.map(|a| a.rounded()),
            production: production.map(|a| a.rounded()),
            export: export.map(|a| a.rounded()),
            gas: gas.map(|a| a.rounded()),
            battery_charge: charge.map(|a| a.rounded()),
            battery_discharge: discharge.map(|a| a.rounded()),
            solar,
        }
    }
}

/// This month at the pace so far (after a full day of data): `so_far` from
/// `from` (the month's start) up to `reach` (now, or how far the late
/// meters told), stretched to `month_end`.
#[allow(clippy::cast_precision_loss)] // ms spans
pub(crate) fn projection(so_far: &Amount, from: u64, reach: u64, month_end: u64) -> Option<Amount> {
    let elapsed = reach.saturating_sub(from);
    if elapsed < 24 * HOUR_MS || month_end <= from {
        return None;
    }
    let factor = (month_end - from) as f64 / elapsed as f64;
    Some(
        Amount {
            kwh: so_far.kwh * factor,
            cost: so_far.cost.map(|c| c * factor),
        }
        .rounded(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paris() -> TimeZone {
        TimeZone::get("Europe/Paris").unwrap()
    }

    fn at(s: &str) -> u64 {
        let z: Zoned = s.parse().unwrap();
        millis(&z)
    }

    #[test]
    // Sums of exact inputs (2.0, 11.0): equal to the bit, as in the other tests.
    #[allow(clippy::float_cmp)]
    fn gas_is_counted_apart_from_the_electricity() {
        let config: Config = toml::from_str(
            "[[meter]]\nid = \"day\"\nname = \"Jour\"\npoint = \"p:m/day\"\nrole = \"grid\"\n\
             [[meter]]\nid = \"gas\"\nname = \"Gaz\"\npoint = \"p:m/gas\"\nrole = \"gas\"\nkwh_per_unit = 11.3868\n",
        )
        .unwrap();
        config.check().unwrap();
        let row = |meter: &str, kwh, cost| HourRow {
            meter: meter.into(),
            hour: 0,
            kwh,
            cost: Some(cost),
        };
        let p = Period::of(
            &config,
            &[row("day", 2.0, 0.6), row("gas", 11.0, 1.5)],
            0,
            HOUR_MS,
        );
        assert_eq!(p.total.kwh, 2.0, "the electricity alone");
        let gas = p.gas.unwrap();
        assert_eq!((gas.kwh, gas.cost), (11.0, Some(1.5)));
        // A gas meter converts with its own factor only.
        let bad: Config = toml::from_str(
            "[[meter]]\nid = \"g\"\nname = \"g\"\npoint = \"a:b/c\"\nrole = \"gas\"\nkwh_per_unit = 0\n",
        )
        .unwrap();
        assert!(bad.check().is_err());
    }

    #[test]
    fn days_follow_local_midnight_across_dst() {
        let tz = paris();
        // 26 October 2025: clocks go back, the day lasts 25 hours.
        let day = at("2025-10-26T00:00[Europe/Paris]");
        assert_eq!(floor(day + 5 * HOUR_MS, Step::Day, &tz).unwrap(), day);
        assert_eq!(next(day, Step::Day, &tz).unwrap() - day, 25 * HOUR_MS);
        let month = at("2025-10-01T00:00[Europe/Paris]");
        assert_eq!(floor(day, Step::Month, &tz).unwrap(), month);
        assert_eq!(
            next(month, Step::Month, &tz).unwrap(),
            at("2025-11-01T00:00[Europe/Paris]")
        );
    }

    #[test]
    fn weekly_analysis_rounds_once_and_keeps_unknown_hourly_tariffs() {
        let tz = paris();
        let mut rows: Vec<_> = (0..168)
            .map(|hour| HourRow {
                meter: "charger".into(),
                hour: hour * HOUR_MS,
                kwh: 0.0036,
                cost: Some(0.0006),
            })
            .collect();
        let exact = exact_buckets(&rows, 0, 168 * HOUR_MS, Step::Hour, &tz).unwrap();
        let sum = Amount::sum(exact.iter().map(|b| &b.meters["charger"])).rounded();
        assert_eq!(sum.cost, Some(0.101));
        assert_eq!(sum.kwh, 0.605);
        let displayed = buckets(&rows, 0, 168 * HOUR_MS, Step::Hour, &tz).unwrap();
        let premature = Amount::sum(displayed.iter().map(|b| &b.meters["charger"])).rounded();
        assert_eq!(
            premature.cost,
            Some(0.168),
            "display rounding must not feed an analysis"
        );
        rows[12].cost = None;
        let exact = exact_buckets(&rows, 0, 168 * HOUR_MS, Step::Hour, &tz).unwrap();
        assert_eq!(exact[12].meters["charger"].cost, None);
    }

    #[test]
    fn rows_land_in_their_local_day_and_empty_days_exist() {
        let tz = paris();
        let d1 = at("2026-10-01T00:00[Europe/Paris]");
        let row = |hour: u64, kwh: f64| HourRow {
            meter: "hp".into(),
            hour,
            kwh,
            cost: Some(kwh * 0.2),
        };
        // 23:00 local on the 1st is 21:00 UTC: still the 1st.
        let rows = [
            row(d1 + 23 * HOUR_MS, 1.0),
            row(d1 + 2 * HOUR_MS, 0.5),
            row(d1 + 49 * HOUR_MS, 2.0),
        ];
        let b = buckets(&rows, d1, d1 + 72 * HOUR_MS, Step::Day, &tz).unwrap();
        assert_eq!(b.len(), 3);
        assert!(
            (b[0].meters["hp"].kwh - 1.5).abs() < 1e-9,
            "kwh={}",
            b[0].meters["hp"].kwh
        );
        assert_eq!(b[0].meters["hp"].cost, Some(0.3));
        assert!(b[1].meters.is_empty());
        assert!(
            (b[2].meters["hp"].kwh - 2.0).abs() < 1e-9,
            "kwh={}",
            b[2].meters["hp"].kwh
        );
        assert!(buckets(&rows, 0, u64::MAX / 4, Step::Hour, &tz).is_err());
    }

    #[test]
    fn headline_prefers_the_bill_and_explains_the_rest() {
        let config: Config = toml::from_str(
            r#"
            [[meter]]
            id = "hc"
            name = "HC"
            point = "z2m:l/t1"
            role = "grid"
            [[meter]]
            id = "hp"
            name = "HP"
            point = "z2m:l/t2"
            role = "grid"
            [[meter]]
            id = "general"
            name = "Général"
            point = "p:em/e1"
            role = "total"
            [[meter]]
            id = "ce"
            name = "Chauffe-eau"
            point = "p:em/e4"
            role = "circuit"
            "#,
        )
        .unwrap();
        let row = |meter: &str, kwh: f64, cost: Option<f64>| HourRow {
            meter: meter.into(),
            hour: 0,
            kwh,
            cost,
        };
        let rows = [
            row("hc", 4.0, Some(0.5)),
            row("hp", 6.0, Some(1.0)),
            row("general", 9.5, Some(1.4)),
            row("ce", 3.0, Some(0.4)),
        ];
        let p = Period::of(&config, &rows, 0, HOUR_MS);
        assert_eq!(
            p.total,
            Amount {
                kwh: 10.0,
                cost: Some(1.5)
            }
        );
        assert_eq!(
            p.unmeasured,
            Some(Amount {
                kwh: 6.5,
                cost: Some(1.0)
            })
        );
        assert_eq!(p.meters.len(), 4);
        // The Linky lagging behind the clamp: the clamp wins.
        let lagging = [row("hc", 1.0, Some(0.1)), row("general", 2.5, Some(0.4))];
        let p = Period::of(&config, &lagging, 0, HOUR_MS);
        assert_eq!(
            p.total,
            Amount {
                kwh: 2.5,
                cost: Some(0.4)
            }
        );

        let month = Period::of(&config, &rows, 0, 2 * 24 * HOUR_MS);
        assert_eq!(
            projection(&month.total, 0, HOUR_MS, 30 * 24 * HOUR_MS),
            None
        );
        let pace = projection(&month.total, 0, 2 * 24 * HOUR_MS, 30 * 24 * HOUR_MS).unwrap();
        assert!((pace.kwh - 150.0).abs() < 1e-9, "pace.kwh={}", pace.kwh);
    }

    #[test]
    fn panels_tell_what_the_home_made_used_and_sent_out() {
        let config: Config = toml::from_str(
            r#"
            [[meter]]
            id = "achat"
            name = "Acheté"
            point = "pince:m/energy"
            role = "total"
            [[meter]]
            id = "injecte"
            name = "Injecté"
            point = "pince:m/energy_returned"
            role = "export"
            price = 0.04
            [[meter]]
            id = "toit"
            name = "Toit"
            point = "onduleur:o/total"
            role = "solar"
            [[meter]]
            id = "ce"
            name = "Chauffe-eau"
            point = "relais:s/energy"
            role = "circuit"
            "#,
        )
        .unwrap();
        config.check().unwrap();
        let row = |meter: &str, kwh: f64, cost: Option<f64>| HourRow {
            meter: meter.into(),
            hour: 0,
            kwh,
            cost,
        };
        let rows = [
            row("achat", 4.0, Some(0.8)),
            row("injecte", 3.0, Some(0.12)),
            row("toit", 10.0, None),
            row("ce", 5.0, Some(1.0)),
        ];
        let p = Period::of(&config, &rows, 0, HOUR_MS);
        // The bill stays what was bought.
        assert!((p.total.kwh - 4.0).abs() < 1e-9, "kwh={}", p.total.kwh);
        assert!(
            (p.production.as_ref().unwrap().kwh - 10.0).abs() < 1e-9,
            "kwh={}",
            p.production.as_ref().unwrap().kwh
        );
        assert_eq!(p.export.as_ref().unwrap().cost, Some(0.12));
        let share = p.solar.unwrap();
        assert!(
            (share.self_consumed - 7.0).abs() < 1e-9,
            "self_consumed={}",
            share.self_consumed
        );
        assert!(
            (share.consumption - 11.0).abs() < 1e-9,
            "consumption={}",
            share.consumption
        );
        assert_eq!(share.self_consumption_rate, Some(0.7));
        assert_eq!(share.self_sufficiency, Some(0.636));
        // The circuits ran on the panels too: 4 bought + 7 made − 5 = 6.
        let unmeasured_kwh = p.unmeasured.as_ref().unwrap().kwh;
        assert!((unmeasured_kwh - 6.0).abs() < 1e-9, "kwh={unmeasured_kwh}");
        // Meters read at different moments: never more sent out than made.
        let skewed = [
            row("toit", 1.0, None),
            row("injecte", 1.2, None),
            row("achat", 0.5, None),
        ];
        let share = Period::of(&config, &skewed, 0, HOUR_MS).solar.unwrap();
        assert!(
            (share.self_consumed - 0.0).abs() < 1e-9,
            "self_consumed={}",
            share.self_consumed
        );
        assert_eq!(share.self_consumption_rate, Some(0.0));
        // A solar meter has no price; `period` is for billed meters.
        let bad: Config = toml::from_str(
            r#"
            [[meter]]
            id = "toit"
            name = "Toit"
            point = "onduleur:o/total"
            role = "solar"
            price = 0.1
            "#,
        )
        .unwrap();
        assert!(bad.check().is_err());
    }

    #[test]
    fn a_battery_stores_what_the_home_does_not_use_now() {
        let config: Config = toml::from_str(
            r#"
            [[meter]]
            id = "achat"
            name = "Acheté"
            point = "pince:m/energy"
            role = "total"
            [[meter]]
            id = "injecte"
            name = "Injecté"
            point = "pince:m/energy_returned"
            role = "export"
            [[meter]]
            id = "toit"
            name = "Toit"
            point = "onduleur:o/total"
            role = "solar"
            [[meter]]
            id = "entre"
            name = "Charge"
            point = "bms:b/charged"
            role = "charge"
            [[meter]]
            id = "sort"
            name = "Décharge"
            point = "bms:b/discharged"
            role = "discharge"
            [[meter]]
            id = "ce"
            name = "Chauffe-eau"
            point = "relais:s/energy"
            role = "circuit"
            "#,
        )
        .unwrap();
        config.check().unwrap();
        let row = |meter: &str, kwh: f64| HourRow {
            meter: meter.into(),
            hour: 0,
            kwh,
            cost: None,
        };
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // A sunny hour: 10 made, 1 sent out, 4 into the battery, 2 bought.
        let day = [
            row("achat", 2.0),
            row("injecte", 1.0),
            row("toit", 10.0),
            row("entre", 4.0),
            row("sort", 0.0),
            row("ce", 3.0),
        ];
        let p = Period::of(&config, &day, 0, HOUR_MS);
        assert!(close(p.battery_charge.as_ref().unwrap().kwh, 4.0));
        assert!(close(p.battery_discharge.as_ref().unwrap().kwh, 0.0));
        let share = p.solar.unwrap();
        // Kept: 9; used now: 2 + 9 − 4 = 7, of which 5 not bought.
        assert!(close(share.self_consumed, 9.0), "{}", share.self_consumed);
        assert!(close(share.consumption, 7.0), "{}", share.consumption);
        assert_eq!(share.self_consumption_rate, Some(0.9));
        assert_eq!(share.self_sufficiency, Some(0.714));
        // The circuits ran on 2 bought + 9 kept − 4 stored − 3 = 4 left.
        assert!(close(p.unmeasured.as_ref().unwrap().kwh, 4.0));
        // The evening: no sun, the battery gives back 3, 1 bought.
        let night = [
            row("achat", 1.0),
            row("injecte", 0.0),
            row("toit", 0.0),
            row("entre", 0.0),
            row("sort", 3.0),
            row("ce", 0.0),
        ];
        let share = Period::of(&config, &night, 0, HOUR_MS).solar.unwrap();
        assert!(close(share.consumption, 4.0), "{}", share.consumption);
        assert_eq!(share.self_sufficiency, Some(0.75));
        assert_eq!(share.self_consumption_rate, None);
        // Without a battery, nothing changes: no battery fields.
        let plain: Config = toml::from_str(
            r#"
            [[meter]]
            id = "achat"
            name = "Acheté"
            point = "pince:m/energy"
            role = "total"
            "#,
        )
        .unwrap();
        let p = Period::of(&plain, &[row("achat", 1.0)], 0, HOUR_MS);
        assert!(p.battery_charge.is_none() && p.battery_discharge.is_none());
    }
}
