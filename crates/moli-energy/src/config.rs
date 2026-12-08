//! `[energy]` in `moli.toml`: which points are energy meters, what a kWh
//! costs. Edited by humans; no surface changes it.

use std::collections::{BTreeMap, HashSet};

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Days and months are cut in this zone (IANA name).
    #[serde(default = "default_timezone")]
    pub timezone: String,
    #[serde(default = "default_currency")]
    pub currency: String,
    /// The most a meter can draw (kW): a reading implying more is a bad
    /// one. 36 kVA is the largest French residential contract.
    #[serde(default = "default_max_power")]
    pub max_power_kw: f64,
    /// The subscription, per month (taxes included): what the bill adds to
    /// the kWh. Only the « Énergie » device's estimated bill uses it.
    #[serde(default)]
    pub monthly_fee: Option<f64>,
    /// Point holding the monthly budget (a helper, in the currency): the
    /// « Énergie » device says when the estimated bill goes over it.
    #[serde(default)]
    pub budget: Option<String>,
    /// Price by tariff period, for meters without their own price.
    #[serde(default)]
    pub tariff: Option<Tariff>,
    /// What the supplier's meter draws right now, for the live gauge.
    #[serde(default)]
    pub live: Option<Live>,
    /// A home battery right now: its charge and power, for the live views
    /// (what went in and out is counted by `charge` / `discharge` meters).
    #[serde(default)]
    pub battery: Option<Battery>,
    #[serde(default, rename = "meter")]
    pub meters: Vec<MeterConfig>,
    /// Loads Moli switches on the panels' surplus and in off-peak hours.
    #[serde(default, rename = "load")]
    pub loads: Vec<crate::load::LoadConfig>,
    /// Plugs that measure their draw are counted without being declared,
    /// as appliances (`plugs::meters`). `false` keeps to the meters above.
    #[serde(default = "yes")]
    pub auto_plugs: bool,
}

fn yes() -> bool {
    true
}

fn default_timezone() -> String {
    "Europe/Paris".into()
}

fn default_currency() -> String {
    "€".into()
}

fn default_max_power() -> f64 {
    36.0
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tariff {
    /// Point holding the current period (Linky PTEC: « HP.. », « HC.. »).
    pub period: String,
    /// Price per kWh by period name; names compare without dots, spaces
    /// or case (« HP.. » is « hp »).
    pub prices: BTreeMap<String, f64>,
}

/// The live draw at the supplier's meter (Linky PAPP, in VA).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Live {
    /// Instantaneous power point (W or VA).
    pub power: String,
    /// Full scale, in the point's unit: the contract (9 kVA → 9000).
    pub max: f64,
    /// From here the draw is « soutenue » (the gauge turns orange, then red
    /// at twice as much). By default a quarter of `max`.
    #[serde(default)]
    pub warn: Option<f64>,
}

impl Live {
    #[must_use]
    pub fn warn(&self) -> f64 {
        self.warn.unwrap_or(self.max / 4.0)
    }

    fn check(&self) -> Result<(), String> {
        check_point(&self.power).map_err(|e| format!("[energy.live] {e}"))?;
        if !(self.max.is_finite() && self.max > 0.0) {
            return Err(format!("[energy.live] max {} must be above 0", self.max));
        }
        if let Some(warn) = self.warn
            && !(warn.is_finite() && warn > 0.0 && warn <= self.max)
        {
            return Err(format!(
                "[energy.live] warn {warn} must be above 0 and at most max"
            ));
        }
        Ok(())
    }
}

/// A home battery's state right now.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Battery {
    /// State of charge point, in %.
    #[serde(default)]
    pub soc: Option<String>,
    /// Power point (W), positive while it charges, negative while it
    /// discharges.
    #[serde(default)]
    pub power: Option<String>,
    /// `power` is positive while the battery discharges instead (an
    /// inverter that counts what it gives the home).
    #[serde(default)]
    pub discharge_positive: bool,
    /// Usable capacity (kWh), to say how much the charge holds.
    #[serde(default)]
    pub capacity_kwh: Option<f64>,
}

impl Battery {
    fn check(&self) -> Result<(), String> {
        for point in self.soc.iter().chain(&self.power) {
            check_point(point).map_err(|e| format!("[energy.battery] {e}"))?;
        }
        if let Some(kwh) = self.capacity_kwh
            && !(kwh.is_finite() && kwh > 0.0 && kwh < 1000.0)
        {
            return Err(format!(
                "[energy.battery] capacity_kwh {kwh} must be above 0 and below 1000"
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeterConfig {
    /// Storage key: never rename it (history is filed under it).
    pub id: String,
    pub name: String,
    /// A cumulative counter, in Wh or kWh (an index, or a counter that
    /// restarts each day or month); with `integrate`, a power point (W or
    /// kW) whose energy Moli adds up itself.
    pub point: String,
    pub role: Role,
    /// Fixed price per kWh (a Linky « heures creuses » index). With
    /// `price_point`: the price when that point has no value (and the one
    /// imported history is priced with).
    #[serde(default)]
    pub price: Option<f64>,
    /// Point holding the supplier's price per kWh now (a supplier's driver:
    /// `engie:contract-…/electricity_offtake_peak`), followed as it changes.
    #[serde(default)]
    pub price_point: Option<String>,
    /// Added to `price_point`'s value per kWh: what the supplier's price
    /// leaves out (network costs, taxes, certificates), VAT included.
    #[serde(default)]
    pub price_extra: Option<f64>,
    /// kWh per unit of `point` when it is not in Wh or kWh: a gas index in
    /// m³ (the supplier's conversion factor, about 11.4 kWh/m³).
    #[serde(default)]
    pub kwh_per_unit: Option<f64>,
    /// Instantaneous power point (W), for the live view.
    #[serde(default)]
    pub power: Option<String>,
    #[serde(default)]
    pub reset: Reset,
    /// Tariff period this counter runs in (a Linky « HC » index only moves
    /// in « heures creuses »): its energy is spread over that time only.
    #[serde(default)]
    pub period: Option<String>,
    /// `point` is a power: energy = power × time, held between readings.
    /// For plugs whose own counter cannot be trusted (a Tuya `add_ele`
    /// restarts at every report).
    #[serde(default)]
    pub integrate: bool,
    /// An appliance's circuit (a `circuit` or `total` meter id), when it is
    /// known: shown inside it. Without it, it is part of what no circuit
    /// explains.
    #[serde(default)]
    pub within: Option<String>,
    /// Devices this meter feeds (a circuit behind a clim): their cards show
    /// its power. Shared with others when it feeds more than them.
    #[serde(default)]
    pub feeds: Vec<String>,
    /// An appliance that measures nothing: a smart light, whose power Moli
    /// estimates from its model's measured profile and its state (`point`:
    /// any point of the light, or of a fixture `lumieres:…`). Shown « ≈ ».
    #[serde(default)]
    pub estimate: bool,
    /// `point` holds consumption already split by hour, as JSON text
    /// (`[{"hour": ms, "kwh": …}]`): a service that reports a day late. Each
    /// hour is filed as it is, never spread over the time of the report.
    #[serde(default)]
    pub history: bool,
    /// A plug feeding two things, one of them only sometimes at work (a 3D
    /// printer next to a computer): this meter, on the same point as the
    /// meter `of`, takes what the plug draws above « just before » while
    /// `while` is on; `of` keeps the rest. Both are shown « ≈ ».
    #[serde(default)]
    pub share: Option<Share>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    /// The meter that keeps the rest (same point, `integrate`).
    pub of: String,
    /// A yes/no point: the second thing is at work (a printer's `printing`).
    #[serde(rename = "while")]
    pub when: String,
}

impl MeterConfig {
    /// The point that says the power now, for the live views.
    #[must_use]
    pub fn power_point(&self) -> Option<&str> {
        self.power
            .as_deref()
            .or_else(|| self.integrate.then_some(self.point.as_str()))
    }
}

/// What a meter measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Billed by the supplier (Linky indexes): the reference for kWh and cost.
    Grid,
    /// The whole home, measured finely (a clamp on the main feed).
    Total,
    /// One circuit of the panel: part of the total.
    Circuit,
    /// One appliance (a plug, a machine's own meter): shown on its own,
    /// never added to the total nor taken from what circuits leave over.
    Appliance,
    /// What solar panels produce (an inverter's lifetime index): never
    /// billed; with `export`, tells what the home used of it.
    Solar,
    /// What the home sends to the grid (the returned energy of a clamp on
    /// the main feed, a Linky injection index): `price` is what it earns.
    Export,
    /// Natural gas (a P1 meter's gas index, in m³ with `kwh_per_unit`):
    /// shown and priced on its own, never mixed with the electricity, and
    /// priced only by its own `price` / `price_point`.
    Gas,
    /// What went into a home battery (its charged-energy index): never
    /// billed; what is stored now is not used now.
    Charge,
    /// What came out of a home battery (its discharged-energy index): never
    /// billed; used at home without being bought.
    Discharge,
}

impl Role {
    /// Meters that count energy the home takes (grid, whole home, circuits,
    /// appliances), as opposed to what it makes, stores or sends out.
    #[must_use]
    pub fn consumes(self) -> bool {
        !matches!(
            self,
            Self::Solar | Self::Export | Self::Gas | Self::Charge | Self::Discharge
        )
    }

    /// Meters whose energy has no price: production and a battery's
    /// in and out (an `export` meter's price is what selling earns).
    #[must_use]
    pub fn unpriced(self) -> bool {
        matches!(self, Self::Solar | Self::Charge | Self::Discharge)
    }
}

/// What a decrease of the counter means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reset {
    /// A fall to under half is a restart (daily or monthly counter, device
    /// reboot); a smaller fall is a bad reading, ignored.
    #[default]
    Auto,
    /// The counter never restarts (an index): every fall is ignored.
    Never,
}

impl Config {
    /// A meter that shares its plug with another (`share`, either side).
    #[must_use]
    pub fn shares_a_plug(&self, meter: &MeterConfig) -> bool {
        meter.share.is_some()
            || self
                .meters
                .iter()
                .any(|o| o.share.as_ref().is_some_and(|s| s.of == meter.id))
    }

    fn check_share(&self, m: &MeterConfig) -> Result<(), String> {
        let Some(share) = &m.share else {
            return Ok(());
        };
        check_point(&share.when).map_err(|e| format!("meter {:?}: while {e}", m.id))?;
        let fits = self
            .meters
            .iter()
            .find(|o| o.id == share.of)
            .is_some_and(|o| {
                o.id != m.id && o.point == m.point && o.integrate && o.share.is_none()
            });
        let taken = self
            .meters
            .iter()
            .any(|o| o.id != m.id && o.share.as_ref().is_some_and(|s| s.of == share.of));
        if m.role != Role::Appliance || !m.integrate || m.power.is_some() || !fits || taken {
            return Err(format!(
                "meter {:?}: `share` is for an integrated appliance, `of` naming another integrated meter on the same point, shared by no one else",
                m.id
            ));
        }
        Ok(())
    }

    pub fn check(&self) -> Result<(), String> {
        TimeZone::get(&self.timezone).map_err(|e| format!("timezone {:?}: {e}", self.timezone))?;
        let mut ids = HashSet::new();
        for m in &self.meters {
            if m.id.is_empty()
                || !m
                    .id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                return Err(format!(
                    "meter id {:?}: letters, digits, '_' or '-' only",
                    m.id
                ));
            }
            if !ids.insert(&m.id) {
                return Err(format!("duplicate meter id {:?}", m.id));
            }
            for point in std::iter::once(&m.point).chain(&m.power) {
                check_point(point).map_err(|e| format!("meter {:?}: {e}", m.id))?;
            }
            if let Some(bad) = m.feeds.iter().find(|d| !d.contains(':') || d.contains('/')) {
                return Err(format!(
                    "meter {:?}: feeds {bad:?} is not a device id",
                    m.id
                ));
            }
            if let Some(within) = &m.within {
                let inside = self
                    .meters
                    .iter()
                    .any(|o| &o.id == within && matches!(o.role, Role::Circuit | Role::Total));
                if m.role != Role::Appliance || !inside {
                    return Err(format!(
                        "meter {:?}: `within` is for an appliance, naming a circuit or total meter",
                        m.id
                    ));
                }
            }
            if !m.role.consumes() && m.period.is_some() {
                return Err(format!(
                    "meter {:?}: `period` is for a meter the supplier bills",
                    m.id
                ));
            }
            if m.role.unpriced() && m.price.is_some() {
                return Err(format!(
                    "meter {:?}: solar production and a battery's in and out have no price (an `export` meter's price is what selling earns)",
                    m.id
                ));
            }
            if m.estimate && (m.role != Role::Appliance || m.integrate || m.power.is_some()) {
                return Err(format!(
                    "meter {:?}: `estimate` is for an appliance, without `integrate` nor `power`",
                    m.id
                ));
            }
            check_history(m)?;
            check_meter_price(m)?;
            self.check_share(m)?;
        }
        let mut load_ids = HashSet::new();
        for load in &self.loads {
            load.check()?;
            if !load_ids.insert(&load.id) {
                return Err(format!("duplicate load id {:?}", load.id));
            }
        }
        if let Some(live) = &self.live {
            live.check()?;
        }
        self.check_battery_meters()?;
        if let Some(battery) = &self.battery {
            battery.check()?;
        }
        if let Some(fee) = self.monthly_fee {
            check_price(fee).map_err(|e| format!("monthly_fee: {e}"))?;
        }
        if let Some(budget) = &self.budget {
            check_point(budget).map_err(|e| format!("budget: {e}"))?;
        }
        if let Some(t) = &self.tariff {
            check_point(&t.period).map_err(|e| format!("[energy.tariff] {e}"))?;
            for (period, price) in &t.prices {
                check_price(*price).map_err(|e| format!("[energy.tariff] {period}: {e}"))?;
            }
        }
        Ok(())
    }

    /// A battery is read both ways or not at all: `charge` alone would have
    /// the house store every day and never get anything back.
    /// Their powers say what goes in and what comes out, each positive: one
    /// point for both is signed, and belongs in `[energy.battery] power`.
    fn check_battery_meters(&self) -> Result<(), String> {
        let has = |role: &Role| self.meters.iter().any(|m| &m.role == role);
        if has(&Role::Charge) != has(&Role::Discharge) {
            return Err("a battery needs both a `charge` and a `discharge` meter: with one alone, the house would store every day and never get anything back".into());
        }
        let powers = |role: Role| {
            self.meters
                .iter()
                .filter(move |m| m.role == role)
                .filter_map(MeterConfig::power_point)
        };
        if let Some(both) = powers(Role::Charge).find(|p| powers(Role::Discharge).any(|q| q == *p))
        {
            return Err(format!(
                "power {both:?} is on both a `charge` and a `discharge` meter: a signed battery power goes in [energy.battery] power"
            ));
        }
        Ok(())
    }

    /// The price of a kWh in this period, if the tariff knows it.
    #[must_use]
    pub fn period_price(&self, period: &str) -> Option<f64> {
        let wanted = period_key(period);
        self.tariff
            .as_ref()?
            .prices
            .iter()
            .find(|(name, _)| period_key(name) == wanted)
            .map(|(_, price)| *price)
    }
}

/// Period names compare without dots, spaces or case.
#[must_use]
pub fn period_key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn check_point(point: &str) -> Result<(), String> {
    match point.split_once('/') {
        Some((device, key)) if device.contains(':') && !key.is_empty() => Ok(()),
        _ => Err(format!("{point:?} is not a point id (instance:device/key)")),
    }
}

/// A meter filed from a service a day late (`history`): one that consumes,
/// or a gas meter (GRDF), in kWh.
fn check_history(m: &MeterConfig) -> Result<(), String> {
    // A gas meter read a day late (GRDF) files its hours like a Linky.
    let late = m.role.consumes() || m.role == Role::Gas;
    if m.history && (!late || m.integrate || m.estimate || m.period.is_some()) {
        return Err(format!(
            "meter {:?}: `history` is for a meter that consumes or a gas meter, without `integrate`, `estimate` nor `period`",
            m.id
        ));
    }
    // Its hours come in kWh already, each priced by `price` alone.
    if m.history && m.role == Role::Gas && (m.kwh_per_unit.is_some() || m.price_point.is_some()) {
        return Err(format!(
            "meter {:?}: a gas meter with `history` gives kWh priced by `price`: no `kwh_per_unit` nor `price_point`",
            m.id
        ));
    }
    Ok(())
}

/// A meter's price: fixed, or from a point plus what it leaves out.
fn check_meter_price(m: &MeterConfig) -> Result<(), String> {
    if let Some(price) = m.price {
        check_price(price).map_err(|e| format!("meter {:?}: {e}", m.id))?;
    }
    if let Some(point) = &m.price_point {
        check_point(point).map_err(|e| format!("meter {:?}: price_point: {e}", m.id))?;
        if m.role.unpriced() {
            return Err(format!(
                "meter {:?}: solar production and a battery's in and out have no price",
                m.id
            ));
        }
    }
    if let Some(f) = m.kwh_per_unit
        && (!(f.is_finite() && f > 0.0 && f < 100.0) || m.integrate)
    {
        return Err(format!(
            "meter {:?}: kwh_per_unit {f} must be above 0 and below 100, without `integrate`",
            m.id
        ));
    }
    if let Some(extra) = m.price_extra {
        if m.price_point.is_none() {
            return Err(format!(
                "meter {:?}: `price_extra` is added to `price_point`",
                m.id
            ));
        }
        if !(extra.is_finite() && (0.0..5.0).contains(&extra)) {
            return Err(format!(
                "meter {:?}: price_extra {extra} must be from 0 to 5 per kWh",
                m.id
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_price(price: f64) -> Result<(), String> {
    if price.is_finite() && price >= 0.0 {
        Ok(())
    } else {
        Err(format!("price {price} must be a positive number"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<(), String> {
        toml::from_str::<Config>(text)
            .map_err(|e| e.to_string())?
            .check()
    }

    #[test]
    fn checks_ids_points_prices_and_zone() {
        let ok = r#"
            [tariff]
            period = "z2m:linky/ptec"
            prices = { "HP" = 0.17, "HC" = 0.13 }
            [[meter]]
            id = "hc"
            name = "Heures creuses"
            point = "z2m:linky/tier1"
            role = "grid"
            price = 0.13
        "#;
        parse(ok).unwrap();
        assert!(parse(&ok.replace("\"hc\"", "\"h c\"")).is_err());
        assert!(parse(&ok.replace("z2m:linky/tier1", "tier1")).is_err());
        assert!(parse(&ok.replace("price = 0.13", "price = -1.0")).is_err());
        assert!(parse(&format!("timezone = \"Mars/Base\"\n{ok}")).is_err());
        assert!(parse(&ok.replace("role = \"grid\"", "role = \"solar\"")).is_err());
        let live = "[live]\npower = \"z2m:linky/apparent_power\"\nmax = 9000\n";
        parse(&format!("{live}{ok}")).unwrap();
        assert!(parse(&format!("{}{ok}", live.replace("9000", "0"))).is_err());
        assert!(parse(&format!("{}{ok}", live.replace("z2m:linky/", ""))).is_err());
        parse(&format!("{live}warn = 2000\n{ok}")).unwrap();
        assert!(parse(&format!("{live}warn = 9500\n{ok}")).is_err());
        let plug = "[[meter]]\nid = \"tv\"\nname = \"Télé\"\npoint = \"tuya:plug/cur_power\"\nrole = \"appliance\"\nintegrate = true\n";
        parse(&format!("{ok}{plug}")).unwrap();
        assert!(
            parse(&format!("{ok}{plug}within = \"hc\"\n")).is_err(),
            "inside a grid meter"
        );
        let circuit = "[[meter]]\nid = \"c3\"\nname = \"Circuit 3\"\npoint = \"em:x/e3\"\nrole = \"circuit\"\n";
        parse(&format!("{ok}{circuit}{plug}within = \"c3\"\n")).unwrap();
        let late = "[[meter]]\nid = \"linky\"\nname = \"Linky\"\npoint = \"enedis:linky/hours\"\nrole = \"grid\"\nhistory = true\n";
        assert!(parse(&format!("{ok}{late}")).is_ok());
        assert!(parse(&format!("{ok}{late}integrate = true\n")).is_err());
        let gas = "[[meter]]\nid = \"gaz\"\nname = \"Gaz\"\npoint = \"grdf:gazpar/hours\"\nrole = \"gas\"\nhistory = true\nprice = 0.12\n";
        assert!(parse(&format!("{ok}{gas}")).is_ok());
        assert!(parse(&format!("{ok}{gas}kwh_per_unit = 11.3\n")).is_err());
        assert!(parse(&format!("{ok}{gas}price_point = \"x:y/z\"\n")).is_err());
        let made = gas
            .replace("\"gas\"", "\"solar\"")
            .replace("price = 0.12\n", "");
        assert!(
            parse(&format!("{ok}{made}")).is_err(),
            "production is never late hours"
        );
        let lamp = "[[meter]]\nid = \"lampe\"\nname = \"Lampe\"\npoint = \"hue:l/on\"\nrole = \"appliance\"\nestimate = true\n";
        parse(&format!("{ok}{lamp}")).unwrap();
        assert!(parse(&format!("{ok}{}", lamp.replace("appliance", "circuit"))).is_err());
        assert!(parse(&format!("{ok}{lamp}integrate = true\n")).is_err());
        let bill = "monthly_fee = 19.56\nbudget = \"maison:budget/value\"\n";
        parse(&format!("{bill}{ok}")).unwrap();
        assert!(parse(&format!("{}{ok}", bill.replace("19.56", "-1.0"))).is_err());
        assert!(parse(&format!("{}{ok}", bill.replace("maison:", ""))).is_err());
    }

    #[test]
    fn a_battery_has_no_price_and_points_for_its_state() {
        let stored = "[[meter]]\nid = \"in\"\nname = \"Charge\"\npoint = \"bms:b/charged\"\nrole = \"charge\"\nreset = \"never\"\n[[meter]]\nid = \"out\"\nname = \"Décharge\"\npoint = \"bms:b/discharged\"\nrole = \"discharge\"\n";
        parse(stored).unwrap();
        assert!(parse(&format!("{stored}price = 0.2\n")).is_err());
        assert!(parse(&format!("{stored}price_point = \"x:y/z\"\n")).is_err());
        assert!(parse(&format!("{stored}period = \"HC\"\n")).is_err());
        let state =
            "[battery]\nsoc = \"bms:b/soc\"\npower = \"bms:b/power\"\ncapacity_kwh = 10.5\n";
        parse(&format!("{state}{stored}")).unwrap();
        parse("[battery]\nsoc = \"bms:b/soc\"\n").unwrap();
        assert!(parse(&state.replace("bms:b/soc", "soc")).is_err());
        assert!(parse(&state.replace("10.5", "0")).is_err());
        assert!(parse(&format!("{state}volts = \"bms:b/v\"\n")).is_err());
        assert!(!Role::Charge.consumes() && !Role::Discharge.consumes());
        // One way only: refused (charge alone stores every day, never gives back).
        let (charge, discharge) = stored.split_at(stored.find("[[meter]]\nid = \"out\"").unwrap());
        assert!(parse(charge).is_err());
        assert!(parse(discharge).is_err());
        // Two positive powers (a Jackery, integrated): each its own point.
        let powers = stored
            .replace("bms:b/charged", "jk:b/charge_power")
            .replace("bms:b/discharged", "jk:b/discharge_power")
            .replace("reset = \"never\"\n", "")
            .replace(
                "role = \"charge\"\n",
                "role = \"charge\"\nintegrate = true\n",
            )
            .replace(
                "role = \"discharge\"\n",
                "role = \"discharge\"\nintegrate = true\n",
            );
        parse(&powers).unwrap();
        // One signed point for both ways: its place is [battery] power.
        let signed =
            format!("{charge}power = \"bms:b/power\"\n{discharge}power = \"bms:b/power\"\n");
        assert!(parse(&signed).is_err());
        parse(&signed.replacen("bms:b/power", "bms:b/power_in", 1)).unwrap();
    }

    #[test]
    fn a_share_names_another_meter_on_the_same_plug() {
        let pc = "[[meter]]\nid = \"pc\"\nname = \"PC\"\npoint = \"tuya:strip/cur_power\"\nrole = \"appliance\"\nintegrate = true\n";
        let printer = "[[meter]]\nid = \"u1\"\nname = \"U1\"\npoint = \"tuya:strip/cur_power\"\nrole = \"appliance\"\nintegrate = true\nshare = { of = \"pc\", while = \"imprimante:u1/printing\" }\n";
        parse(&format!("{pc}{printer}")).unwrap();
        assert!(parse(&format!("{pc}{}", printer.replace("\"pc\",", "\"nope\","))).is_err());
        assert!(
            parse(&format!(
                "{pc}{}",
                printer.replace("of = \"pc\"", "of = \"u1\"")
            ))
            .is_err(),
            "itself"
        );
        assert!(
            parse(&format!(
                "{pc}{}",
                printer.replace("tuya:strip/cur_power", "tuya:other/cur_power")
            ))
            .is_err()
        );
        assert!(
            parse(&format!(
                "{pc}{}",
                printer.replace("integrate = true\n", "")
            ))
            .is_err()
        );
        assert!(parse(&format!("{pc}{}", printer.replace("imprimante:u1/", ""))).is_err());
        let second = printer.replace("\"u1\"", "\"cam\"");
        assert!(
            parse(&format!("{pc}{printer}{second}")).is_err(),
            "shared twice"
        );
    }

    #[test]
    fn period_names_ignore_dots_and_case() {
        let c: Config = toml::from_str(
            "[tariff]\nperiod = \"a:b/c\"\nprices = { \"HP\" = 0.17, \"HC\" = 0.13 }",
        )
        .unwrap();
        assert_eq!(c.period_price("HP.."), Some(0.17));
        assert_eq!(c.period_price(" hc "), Some(0.13));
        assert_eq!(c.period_price("BASE"), None);
    }
}
