//! Grounded electricity answers: named meters, local calendar ranges and
//! server-side sums. Circuits and appliances are never added together.

use jiff::{ToSpan as _, Zoned};
use moli_energy::{MeterInfo, Report, Summary};
use serde_json::{Value as Json, json};

use crate::house::norm;

const LIVE_MAX_AGE_MS: u64 = 5 * 60 * 1000;

fn millis(time: &Zoned) -> Result<u64, String> {
    u64::try_from(time.timestamp().as_millisecond()).map_err(|e| e.to_string())
}

/// Calendar dates are interpreted in the house timezone; `to` is exclusive.
pub(crate) fn range(args: &Json, now: &Zoned) -> Result<(u64, u64), String> {
    let day = now.start_of_day().map_err(|e| e.to_string())?;
    let checked = |result: Result<Zoned, jiff::Error>| result.map_err(|e| e.to_string());
    let monday = checked(day.checked_sub(i64::from(day.weekday().to_monday_zero_offset()).days()))?;
    let month = checked(day.first_of_month())?;
    let (from, to) = match args["period"].as_str().unwrap_or("now") {
        "today" => (day, now.clone()),
        "yesterday" => (checked(day.checked_sub(1.day()))?, day),
        "this_week" => (monday, now.clone()),
        "last_week" => (checked(monday.checked_sub(7.days()))?, monday),
        "last_7_days" => (checked(day.checked_sub(6.days()))?, now.clone()),
        "this_month" => (month, now.clone()),
        "last_month" => (checked(month.checked_sub(1.month()))?, month),
        "custom" => {
            let date = |key: &str| -> Result<Zoned, String> {
                args[key]
                    .as_str()
                    .ok_or_else(|| format!("{key} is required (YYYY-MM-DD)"))?
                    .parse::<jiff::civil::Date>()
                    .map_err(|e| e.to_string())?
                    .to_zoned(now.time_zone().clone())
                    .map_err(|e| e.to_string())
            };
            (date("from")?, date("to")?)
        }
        other => return Err(format!("unknown period {other}")),
    };
    let (from, to) = (millis(&from)?, millis(&to)?.min(millis(now)?));
    if to <= from || to - from > 366 * 24 * 3_600_000 {
        return Err("period must be in the past, nonempty and at most 366 days".into());
    }
    Ok((from, to))
}

fn selected<'a>(meters: &'a [MeterInfo], args: &Json) -> Result<Vec<&'a MeterInfo>, Json> {
    let Some(query) = args["meter"].as_str().filter(|s| !s.trim().is_empty()) else {
        return Ok(meters.iter().collect());
    };
    let query = norm(query);
    let matches: Vec<_> = meters
        .iter()
        .filter(|m| norm(&m.id) == query || norm(&m.name) == query)
        .collect();
    if matches.len() == 1 {
        Ok(matches)
    } else {
        Err(
            json!({"error":"unknown or ambiguous meter; use one exact id or name from available_meters",
            "available_meters": meters.iter().map(identity).collect::<Vec<_>>()}),
        )
    }
}

fn identity(meter: &MeterInfo) -> Json {
    json!({"id":meter.id,"name":meter.name,"role":meter.role,
        "estimated":meter.estimated,"within":meter.within,"feeds":meter.feeds})
}

pub(crate) fn live(summary: &Summary, args: &Json, now: u64) -> Json {
    let meters = match selected(&summary.meters, args) {
        Ok(meters) => meters,
        Err(error) => return error,
    };
    let mut rows: Vec<_> = meters
        .into_iter()
        .map(|m| {
            let age = m.power_ts.map(|ts| now.saturating_sub(ts));
            let fresh = age.is_some_and(|age| age <= LIVE_MAX_AGE_MS) && m.power_w.is_some();
            let mut row = identity(m);
            row["power_w"] = json!(if fresh { m.power_w } else { None });
            row["last_power_w"] = json!(m.power_w);
            row["measured_at"] = json!(m.power_ts);
            row["age_seconds"] = json!(age.map(|age| age / 1000));
            row["fresh"] = json!(fresh);
            row
        })
        .collect();
    rows.sort_by(|a, b| {
        b["power_w"]
            .as_f64()
            .unwrap_or(-f64::MAX)
            .total_cmp(&a["power_w"].as_f64().unwrap_or(-f64::MAX))
    });
    json!({"period":"now","as_of":now,"currency":summary.currency,"timezone":summary.timezone,
        "meters_by_power":rows,"grid_reading":summary.live,
        "rules":"Compare circuit and appliance rankings separately. They overlap: never sum them. A shared circuit is not one appliance. Only fresh power_w is current; last_power_w is historical. VA is apparent power, not watts. Unmetered appliances cannot be ranked."})
}

pub(crate) fn totals(report: &Report, args: &Json) -> Json {
    let meters = match selected(&report.meters, args) {
        Ok(meters) => meters,
        Err(error) => return error,
    };
    let rows: Vec<_> = meters
        .into_iter()
        .map(|m| {
            let readings: Vec<_> = report
                .buckets
                .iter()
                .filter_map(|b| b.meters.get(&m.id))
                .collect();
            let known = !readings.is_empty();
            let priced = known && readings.iter().all(|a| a.cost.is_some());
            let recorded_cost: Option<f64> =
                priced.then(|| readings.iter().filter_map(|a| a.cost).sum());
            let sum = moli_energy::Amount {
                kwh: readings.iter().map(|a| a.kwh).sum(),
                // Round directly to spoken cents, never via the report's
                // thousandths (1.65488 -> 1.655 -> 1.66 would be wrong).
                cost: recorded_cost.map(|cost| (cost * 100.0).round() / 100.0),
            }
            .rounded();
            let mut row = identity(m);
            row["kwh"] = json!(known.then_some(sum.kwh));
            row["cost"] = json!(sum.cost);
            row["cost_before_rounding"] = json!(recorded_cost);
            row["recorded_buckets"] = json!(readings.len());
            row["missing_buckets"] = json!(report.buckets.len() - readings.len());
            row["recorded_hours_with_cost"] =
                json!(readings.iter().filter(|a| a.cost.is_some()).count());
            row["partial"] = json!(readings.len() < report.buckets.len());
            row
        })
        .collect();
    json!({"from":report.from,"to_exclusive":report.to,"timezone":report.timezone,
        "currency":report.currency,"step":report.step,"meters":rows,
        "rules":"Sums use recorded energy and costs, excluding subscription. Say cost (rounded directly to two decimal places); cost_before_rounding retains precision. Costs are recorded sums, not a certified complete bill: the hourly archive cannot detect missing tariffs within an hour. Null means unknown, never zero. Missing buckets mean incomplete recording; this cannot prove continuous meter coverage within a bucket. Estimated meters remain estimates. Do not add overlapping circuit and appliance totals."})
}

/// Cloud conversation only; the trained house-model contract stays frozen.
pub(crate) fn definition() -> Json {
    json!({
        "type": "function",
        "function": {
            "name": "energy",
            "description": moli_i18n::tr!("assistant.tools.energy.description"),
            "parameters": {
                "type": "object",
                "properties": {
                    "period": {"type":"string","enum":["now","today","yesterday","this_week","last_week","last_7_days","this_month","last_month","custom"]},
                    "meter": {"type":"string","description":moli_i18n::tr!("assistant.tools.energy.meter")},
                    "from": {"type":"string","description":moli_i18n::tr!("assistant.tools.energy.from")},
                    "to": {"type":"string","description":moli_i18n::tr!("assistant.tools.energy.to")},
                    "step": { "type": "string", "enum": ["hour", "day", "month"] }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use moli_energy::{Amount, Bucket, Step};

    #[test]
    fn weeks_follow_local_monday_and_dst_and_custom_dates_are_exclusive() {
        let now: Zoned = "2026-03-29T12:00:00+02:00[Europe/Paris]".parse().unwrap();
        let (from, to) = range(&json!({"period":"this_week"}), &now).unwrap();
        let monday: Zoned = "2026-03-23T00:00:00+01:00[Europe/Paris]".parse().unwrap();
        assert_eq!(from, millis(&monday).unwrap());
        assert_eq!(to, millis(&now).unwrap());
        let (from, to) = range(
            &json!({"period":"custom","from":"2026-03-28","to":"2026-03-30"}),
            &now,
        )
        .unwrap();
        assert_eq!(to, millis(&now).unwrap(), "never count the future");
        assert_eq!(to - from, 35 * 3_600_000, "DST is calendar arithmetic");
        assert!(
            range(
                &json!({"period":"custom","from":"2026-03-30","to":"2026-03-31"}),
                &now
            )
            .is_err()
        );
    }

    #[test]
    fn current_ranking_marks_stale_unknown_and_estimated_data() {
        let mut summary = crate::tests::sample_summary(true);
        for meter in &mut summary.meters {
            meter.power_ts = Some(990_000);
        }
        summary.meters[0].power_ts = Some(1);
        let result = live(&summary, &json!({}), 1_000_000);
        let rows = result["meters_by_power"].as_array().unwrap();
        assert_eq!(rows[0]["name"], "Cuisine");
        let stale = rows.iter().find(|m| m["id"] == "t").unwrap();
        assert!(stale["power_w"].is_null());
        assert_eq!(stale["fresh"], false);
        assert_eq!(result["grid_reading"]["unit"], "VA");
        assert_eq!(
            rows.iter().find(|m| m["id"] == "l").unwrap()["estimated"],
            true
        );
    }

    #[test]
    fn period_sums_keep_meters_separate_and_missing_data_unknown() {
        let report = Report {
            step: Step::Hour,
            from: 0,
            to: 3,
            currency: "EUR".into(),
            timezone: "UTC".into(),
            meters: crate::tests::sample_summary(true).meters,
            buckets: vec![
                Bucket {
                    start: 0,
                    meters: [(
                        "a".into(),
                        Amount {
                            kwh: 2.0,
                            cost: Some(0.4),
                        },
                    )]
                    .into(),
                },
                Bucket {
                    start: 1,
                    meters: [(
                        "a".into(),
                        Amount {
                            kwh: 3.0,
                            cost: Some(0.3),
                        },
                    )]
                    .into(),
                },
                Bucket {
                    start: 2,
                    meters: std::collections::BTreeMap::default(),
                },
            ],
        };
        let result = totals(&report, &json!({"meter":"Lave-linge"}));
        assert_eq!(result["meters"].as_array().unwrap().len(), 1);
        assert_eq!(result["meters"][0]["kwh"], 5.0);
        assert_eq!(result["meters"][0]["cost"], 0.7);
        assert_eq!(result["meters"][0]["missing_buckets"], 1);
        let mut boundary = report.clone();
        boundary.buckets[0].meters.get_mut("a").unwrap().cost = Some(1.654_884_7);
        boundary.buckets[1].meters.get_mut("a").unwrap().cost = Some(0.0);
        assert_eq!(
            totals(&boundary, &json!({"meter":"a"}))["meters"][0]["cost"],
            1.65,
            "round once to cents, not first to thousandths and again to cents"
        );
        assert!(totals(&report, &json!({"meter":"Cuisine"}))["meters"][0]["kwh"].is_null());
        let mut report = report;
        report.buckets[1].meters.get_mut("a").unwrap().cost = None;
        assert!(totals(&report, &json!({"meter":"a"}))["meters"][0]["cost"].is_null());
        assert!(totals(&report, &json!({"meter":"invented"}))["error"].is_string());
    }
}
