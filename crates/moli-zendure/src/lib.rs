//! Zendure SolarFlow through the local zenSDK HTTP API: read
//! (`GET /properties/report`) and control (`POST /properties/write`). No
//! cloud, no key — the device answers on the home network. The write body is
//! `{"sn": <serial>, "properties": {<name>: <value>}}`; the serial comes from
//! the report. Control is limited to safe setpoints: the charge/discharge
//! power limits and the SOC bounds.
//!
//! Protocol observed on a real SolarFlow 1600 AC+ (firmware 3.0.21); no code
//! taken. The device must have its local API enabled (HEMS added in the app).

use std::time::Duration;

use anyhow::Context as _;
use moli_core::{Access, Device, DeviceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_runtime::{BoxFuture, CommandRequest, Driver, DriverCtx};
use serde::Deserialize;
use serde_json::json;

const TIMEOUT: Duration = Duration::from_secs(10);
/// An order answered after the hub gave up would look failed and still run.
const ORDER_BUDGET: Duration = Duration::from_millis(4500);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The SolarFlow's address on the home network.
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_poll")]
    pub poll_seconds: u64,
}

fn default_port() -> u16 {
    80
}

fn default_poll() -> u64 {
    10
}

#[derive(Debug)]
pub struct Zendure {
    config: Config,
}

impl Zendure {
    #[must_use]
    pub fn new(config: Config) -> Self {
        Self { config }
    }
}

impl Driver for Zendure {
    fn kind(&self) -> &'static str {
        "zendure"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(self, ctx))
    }
}

fn host_header(host: &str, port: u16) -> String {
    if port == 80 {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    }
}

async fn read_report(host: &str, port: u16) -> anyhow::Result<serde_json::Value> {
    let builder = http::Request::builder()
        .method(http::Method::GET)
        .uri("/properties/report")
        .header("host", host_header(host, port));
    let (status, body) = moli_net::plain(host, port, moli_net::empty(builder)?).await?;
    if !status.is_success() {
        anyhow::bail!("statut {}", status.as_u16());
    }
    Ok(serde_json::from_slice(&body)?)
}

async fn write_property(
    host: &str,
    port: u16,
    sn: &str,
    native: &str,
    value: serde_json::Value,
) -> anyhow::Result<()> {
    let builder = http::Request::builder()
        .method(http::Method::POST)
        .uri("/properties/write")
        .header("host", host_header(host, port));
    let body = json!({ "sn": sn, "properties": { native: value } });
    let (status, _body) = moli_net::plain(host, port, moli_net::json_body(builder, &body)?).await?;
    if !status.is_success() {
        anyhow::bail!("l'appareil a refusé l'ordre (statut {})", status.as_u16());
    }
    Ok(())
}

// Point keys.
const SOC: &str = "soc";
const BAT_CHARGE: &str = "battery_charge";
const BAT_DISCHARGE: &str = "battery_discharge";
const SOLAR: &str = "solar_power";
const GRID: &str = "grid_power";
const HOME: &str = "home_power";
const REMAIN: &str = "remain_out_time";
const TEMP: &str = "temperature";
const VOLTAGE: &str = "bat_voltage";
const SIGNAL: &str = "signal";
const OUTPUT_LIMIT: &str = "output_limit";
const INPUT_LIMIT: &str = "input_limit";
const SOC_SET: &str = "soc_set";
const MIN_SOC: &str = "min_soc";
const PACK1_SOC: &str = "pack1_soc";
const PACK2_SOC: &str = "pack2_soc";

fn ro(key: &str, label: &str, unit: Option<Unit>, semantic: Semantic) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind: Kind::Numeric {
            min: None,
            max: None,
            step: None,
        },
        access: Access {
            read: true,
            write: false,
        },
        unit,
        semantic,
    }
}

fn rw(key: &str, label: &str, unit: Unit, min: f64, max: f64) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind: Kind::Numeric {
            min: Some(min),
            max: Some(max),
            step: None,
        },
        access: Access {
            read: true,
            write: true,
        },
        unit: Some(unit),
        semantic: Semantic::Config,
    }
}

fn describe(ctx: &DriverCtx, id: &DeviceId, product: &str) -> Device {
    Device {
        id: id.clone(),
        instance: ctx.instance().clone(),
        native_name: if product.is_empty() {
            "Zendure SolarFlow".into()
        } else {
            product.into()
        },
        manufacturer: Some("Zendure".into()),
        model: (!product.is_empty()).then(|| product.into()),
        description: None,
        native_room: None,
        members: Vec::new(),
        points: vec![
            ro(
                SOC,
                "Niveau de charge",
                Some(Unit::Percent),
                Semantic::Battery,
            ),
            ro(
                BAT_CHARGE,
                "Puissance de charge",
                Some(Unit::Watt),
                Semantic::Power,
            ),
            ro(
                BAT_DISCHARGE,
                "Puissance de décharge",
                Some(Unit::Watt),
                Semantic::Power,
            ),
            ro(
                SOLAR,
                "Production solaire",
                Some(Unit::Watt),
                Semantic::Power,
            ),
            ro(GRID, "Puissance réseau", Some(Unit::Watt), Semantic::Power),
            ro(
                HOME,
                "Sortie vers la maison",
                Some(Unit::Watt),
                Semantic::Power,
            ),
            ro(
                REMAIN,
                "Autonomie estimée",
                Some(Unit::Minute),
                Semantic::Other,
            ),
            ro(
                TEMP,
                "Température",
                Some(Unit::Celsius),
                Semantic::Temperature,
            ),
            ro(
                VOLTAGE,
                "Tension batterie",
                Some(Unit::Volt),
                Semantic::Voltage,
            ),
            ro(
                SIGNAL,
                "Signal Wi-Fi",
                Some(Unit::Other("dBm".into())),
                Semantic::SignalStrength,
            ),
            ro(
                PACK1_SOC,
                "Batterie 1 — charge",
                Some(Unit::Percent),
                Semantic::Battery,
            ),
            ro(
                PACK2_SOC,
                "Batterie 2 — charge",
                Some(Unit::Percent),
                Semantic::Battery,
            ),
            rw(
                OUTPUT_LIMIT,
                "Limite de sortie (décharge)",
                Unit::Watt,
                0.0,
                1200.0,
            ),
            rw(INPUT_LIMIT, "Limite de charge", Unit::Watt, 0.0, 1200.0),
            rw(SOC_SET, "SOC cible max", Unit::Percent, 70.0, 100.0),
            rw(MIN_SOC, "SOC minimum", Unit::Percent, 0.0, 50.0),
        ],
    }
}

fn prop(report: &serde_json::Value, key: &str) -> Option<f64> {
    report
        .get("properties")
        .and_then(|p| p.get(key))
        .and_then(serde_json::Value::as_f64)
}

fn num(value: Option<f64>) -> Value {
    value.map_or(Value::Null, Value::from)
}

fn publish(ctx: &DriverCtx, id: &DeviceId, report: &serde_json::Value) {
    ctx.set_state(id, SOC, num(prop(report, "electricLevel")));
    ctx.set_state(id, BAT_CHARGE, num(prop(report, "outputPackPower")));
    ctx.set_state(id, BAT_DISCHARGE, num(prop(report, "packInputPower")));
    ctx.set_state(id, SOLAR, num(prop(report, "solarInputPower")));
    ctx.set_state(id, GRID, num(prop(report, "gridInputPower")));
    ctx.set_state(id, HOME, num(prop(report, "outputHomePower")));
    ctx.set_state(id, REMAIN, num(prop(report, "remainOutTime")));
    ctx.set_state(
        id,
        TEMP,
        num(prop(report, "hyperTmp").map(|t| (t / 100.0 * 10.0).round() / 10.0)),
    );
    ctx.set_state(
        id,
        VOLTAGE,
        num(prop(report, "BatVolt").map(|v| (v / 100.0 * 100.0).round() / 100.0)),
    );
    ctx.set_state(id, SIGNAL, num(prop(report, "rssi")));
    ctx.set_state(id, OUTPUT_LIMIT, num(prop(report, "outputLimit")));
    ctx.set_state(id, INPUT_LIMIT, num(prop(report, "inputLimit")));
    ctx.set_state(
        id,
        SOC_SET,
        num(prop(report, "socSet").map(|v| (v / 10.0).round())),
    );
    ctx.set_state(
        id,
        MIN_SOC,
        num(prop(report, "minSoc").map(|v| (v / 10.0).round())),
    );
    let packs = report.get("packData").and_then(serde_json::Value::as_array);
    let pack_soc = |i: usize| {
        packs
            .and_then(|a| a.get(i))
            .and_then(|p| p.get("socLevel"))
            .and_then(serde_json::Value::as_f64)
    };
    ctx.set_state(id, PACK1_SOC, num(pack_soc(0)));
    ctx.set_state(id, PACK2_SOC, num(pack_soc(1)));
}

/// Turns a command on a writable point into a `(native property, JSON value)`.
/// Values are already range-checked by the hub (the point's `min`/`max`).
// Watts and tenths-of-a-percent: finite, bounded by the point's min/max, so the
// rounded value fits an i64 without truncation.
#[allow(clippy::cast_possible_truncation)]
fn order(key: &str, value: &Value) -> Option<(&'static str, serde_json::Value)> {
    let n = value.as_f64()?;
    match key {
        OUTPUT_LIMIT => Some(("outputLimit", json!(n.round() as i64))),
        INPUT_LIMIT => Some(("inputLimit", json!(n.round() as i64))),
        // The device holds the SOC bounds in tenths of a percent.
        SOC_SET => Some(("socSet", json!((n * 10.0).round() as i64))),
        MIN_SOC => Some(("minSoc", json!((n * 10.0).round() as i64))),
        _ => None,
    }
}

async fn handle_command(config: &Config, sn: Option<&str>, command: CommandRequest) {
    if command.abandoned() {
        command.reply(Err("trop tard".to_owned()));
        return;
    }
    let Some(sn) = sn else {
        command.reply(Err("appareil pas encore identifié".to_owned()));
        return;
    };
    let Some((native, value)) = order(&command.key, &command.value) else {
        command.reply(Err("point non pilotable".to_owned()));
        return;
    };
    let outcome = tokio::time::timeout(
        ORDER_BUDGET,
        write_property(&config.host, config.port, sn, native, value),
    )
    .await
    .unwrap_or_else(|_| Err(anyhow::anyhow!("pas de réponse de l'appareil")));
    match outcome {
        Ok(()) => command.reply(Ok(())),
        Err(error) => command.reply(Err(error.to_string())),
    }
}

async fn run(driver: &Zendure, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    for id in ctx.known_devices() {
        ctx.set_availability(&id, false);
    }
    let config = &driver.config;
    let every = Duration::from_secs(config.poll_seconds.clamp(5, 3600));
    let mut tick = tokio::time::interval(every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut id: Option<DeviceId> = None;
    let mut sn: Option<String> = None;
    loop {
        tokio::select! {
            order = ctx.next_command() => {
                let Some(order) = order else { return Ok(()) };
                handle_command(config, sn.as_deref(), order).await;
            }
            _ = tick.tick() => {
                let outcome = tokio::time::timeout(TIMEOUT, read_report(&config.host, config.port))
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("pas de réponse en {}s", TIMEOUT.as_secs())));
                match outcome {
                    Ok(report) => {
                        let serial = report
                            .get("sn")
                            .and_then(serde_json::Value::as_str)
                            .context("report sans numéro de série")?
                            .to_owned();
                        let product = report
                            .get("product")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let device_id = id.get_or_insert_with(|| ctx.device_id(&serial)).clone();
                        if sn.as_deref() != Some(serial.as_str()) {
                            ctx.upsert_device(describe(ctx, &device_id, &product));
                            sn = Some(serial);
                        }
                        publish(ctx, &device_id, &report);
                        ctx.set_availability(&device_id, true);
                        ctx.ready();
                    }
                    Err(error) => {
                        if let Some(device_id) = &id {
                            ctx.set_availability(device_id, false);
                        }
                        tracing::warn!(instance = %ctx.instance(), host = %config.host, error = %error, "Zendure");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &[u8] = include_bytes!("../../../integrations/zendure/fixtures/report.json");

    fn report() -> serde_json::Value {
        serde_json::from_slice(REPORT).unwrap()
    }

    #[test]
    fn a_real_report_gives_every_reading() {
        let r = report();
        assert_eq!(
            r.get("sn").and_then(serde_json::Value::as_str),
            Some("HEDEXAMPLE00001")
        );
        assert_eq!(prop(&r, "electricLevel"), Some(30.0));
        assert_eq!(prop(&r, "outputLimit"), Some(107.0));
        assert_eq!(prop(&r, "inputLimit"), Some(0.0));
        // The device holds the SOC bounds in tenths of a percent; the voltage
        // in centivolts and the temperature in centidegrees.
        assert_eq!(prop(&r, "socSet").map(|v| (v / 10.0).round()), Some(100.0));
        assert_eq!(prop(&r, "minSoc").map(|v| (v / 10.0).round()), Some(30.0));
        assert_eq!(prop(&r, "BatVolt").map(|v| (v / 100.0).round()), Some(49.0));
        assert_eq!(
            prop(&r, "hyperTmp").map(|v| (v / 100.0 * 10.0).round() / 10.0),
            Some(28.8)
        );
        assert_eq!(prop(&r, "rssi"), Some(-76.0));
        // Two battery packs, each with its own state of charge.
        let packs = r
            .get("packData")
            .and_then(serde_json::Value::as_array)
            .unwrap();
        assert_eq!(packs.len(), 2);
        assert_eq!(
            packs[0].get("socLevel").and_then(serde_json::Value::as_f64),
            Some(30.0)
        );
        assert_eq!(
            packs[1].get("socLevel").and_then(serde_json::Value::as_f64),
            Some(31.0)
        );
    }

    #[test]
    fn writable_points_map_to_the_device_properties() {
        // Power limits pass through as whole watts.
        assert_eq!(
            order(OUTPUT_LIMIT, &Value::from(125.0)),
            Some(("outputLimit", json!(125)))
        );
        assert_eq!(
            order(INPUT_LIMIT, &Value::from(300.0)),
            Some(("inputLimit", json!(300)))
        );
        // SOC bounds are sent in tenths of a percent.
        assert_eq!(
            order(SOC_SET, &Value::from(90.0)),
            Some(("socSet", json!(900)))
        );
        assert_eq!(
            order(MIN_SOC, &Value::from(20.0)),
            Some(("minSoc", json!(200)))
        );
        // A read-only reading is never writable.
        assert!(order(SOC, &Value::from(50.0)).is_none());
    }
}
