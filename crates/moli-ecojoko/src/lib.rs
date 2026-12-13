//! Ecojoko energy monitor through its cloud web API (the same the
//! `little_monkey` Home Assistant integration uses: no code taken, the login
//! flow and endpoints observed on a real account).
//!
//! Ecojoko has no lasting key: the driver signs in with the account
//! (`username`, `password`, from the encrypted store), POST `/login` with
//! `{"l": …, "p": …}`, and keeps the session **cookies** in memory only. It
//! signs in again once when a session ends (401/403); a refused account stops
//! it, so a bad password is never replayed. Read-only: consumption, and the
//! indoor/outdoor temperature and humidity.
//!
//! The cloud serves live data only for a few minutes after the gateway list is
//! read, then stale data without an error, so `/gateways` is re-read on a
//! keep-live interval.

use std::time::{Duration, Instant};

use anyhow::Context as _;
use http::header::{ACCEPT, COOKIE, HeaderValue, SET_COOKIE, USER_AGENT};
use moli_core::{Access, Device, DeviceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_runtime::{BoxFuture, Driver, DriverCtx};
use serde::Deserialize;
use serde_json::json;

const API_HOST: &str = "service.ecojoko.com";
/// Ecojoko serves degraded data without a browser-like User-Agent, so a
/// little_monkey-style one is kept; the project URL is added so the service
/// knows who is calling.
const UA: &str = "Mozilla/5.0 (compatible; moli-ecojoko/1.0; +https://github.com/rudy-io/moli-os)";
const USERNAME: &str = "username";
const PASSWORD: &str = "password";
const MAX_RESPONSE: usize = 1 << 20;
const TIMEOUT: Duration = Duration::from_secs(10);
/// Failed polls in a row before the monitor is shown as unreachable.
const PATIENCE: u32 = 3;
/// Longest wait between sign-in attempts after a connection failure.
const BACKOFF_CAP: Duration = Duration::from_secs(300);
/// How long the cloud keeps feeding live data after `/gateways` is read.
const KEEP_LIVE: Duration = Duration::from_secs(270);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_poll")]
    pub poll_seconds: u64,
}

fn default_poll() -> u64 {
    30
}

#[derive(Debug)]
pub struct Ecojoko {
    config: Config,
}

impl Ecojoko {
    #[must_use]
    pub fn new(config: Config) -> Self {
        Self { config }
    }
}

impl Driver for Ecojoko {
    fn kind(&self) -> &'static str {
        "ecojoko"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(self, ctx))
    }
}

/// What a request can end in, beyond an answer.
enum Failure {
    /// 401 or 403: the session ended, or the account was refused.
    Refused,
    Other(anyhow::Error),
}

/// An open session: its cookies, the gateway and its two devices, and when the
/// gateway list was last read (to keep the cloud's data live).
struct Session {
    cookie: HeaderValue,
    gateway: String,
    power_meter: String,
    temp_hum: Option<String>,
    /// Off-peak slots of the active contract, as `(start, stop)` in `HH:MM`.
    off_peak: Vec<(String, String)>,
    /// A short label of the active contract (supplier + offer).
    contract: Option<String>,
    listed: Instant,
}

fn request(path: &str) -> http::request::Builder {
    http::Request::builder()
        .uri(path)
        .header(USER_AGENT, UA)
        .header(ACCEPT, "application/json")
}

fn network() -> Failure {
    Failure::Other(anyhow::anyhow!("réseau Ecojoko"))
}

async fn get(path: &str, cookie: &HeaderValue) -> Result<Vec<u8>, Failure> {
    let builder = request(path)
        .method(http::Method::GET)
        .header(COOKIE, cookie.clone());
    let req = moli_net::empty(builder).map_err(Failure::Other)?;
    let (status, body) = moli_net::web(API_HOST, 443, true, req, TIMEOUT, MAX_RESPONSE)
        .await
        .map_err(|_| network())?;
    match status.as_u16() {
        401 | 403 => Err(Failure::Refused),
        s if (200..300).contains(&s) => Ok(body.to_vec()),
        s => Err(Failure::Other(anyhow::anyhow!("Ecojoko: statut {s}"))),
    }
}

/// POST `/login` with the account, and keep the session cookies it sets.
async fn login(username: &str, password: &str) -> Result<HeaderValue, Failure> {
    let builder = request("/login").method(http::Method::POST);
    let credentials = json!({ "l": username, "p": password });
    let req = moli_net::json_body(builder, &credentials).map_err(Failure::Other)?;
    let (status, headers, _body) =
        moli_net::web_with_headers(API_HOST, 443, true, req, TIMEOUT, MAX_RESPONSE)
            .await
            .map_err(|_| network())?;
    if matches!(status.as_u16(), 401 | 403) {
        return Err(Failure::Refused);
    }
    if !status.is_success() {
        return Err(Failure::Other(anyhow::anyhow!(
            "Ecojoko login: statut {}",
            status.as_u16()
        )));
    }
    cookie_header(&headers).map_err(Failure::Other)
}

/// Joins the `Set-Cookie` pairs (name=value, dropping attributes) into one
/// `Cookie` header, kept sensitive so it never shows in a log.
fn cookie_header(headers: &http::HeaderMap) -> anyhow::Result<HeaderValue> {
    let mut parts = Vec::new();
    for value in headers.get_all(SET_COOKIE) {
        if let Ok(text) = value.to_str() {
            let pair = text.split(';').next().unwrap_or("").trim();
            if !pair.is_empty() {
                parts.push(pair.to_owned());
            }
        }
    }
    if parts.is_empty() {
        anyhow::bail!("pas de cookie de session Ecojoko");
    }
    let mut header = HeaderValue::from_str(&parts.join("; ")).context("cookie illisible")?;
    header.set_sensitive(true);
    Ok(header)
}

/// A gateway id or device id, as a string whether the API sends it as a number
/// or a string. These ids go straight into request paths, so an id that is not
/// made of letters, digits and `-` is refused rather than left to rewrite the
/// path with a `?`, `#` or `..`.
fn id_of(value: &serde_json::Value) -> Option<String> {
    let text = match value.as_str() {
        Some(text) => text.to_owned(),
        None => value.as_i64()?.to_string(),
    };
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        .then_some(text)
}

/// Reads `/gateways`: the first gateway, its POWER_METER and TEMP_HUM devices.
async fn discover(cookie: &HeaderValue) -> Result<(String, String, Option<String>), Failure> {
    let body = get("/gateways", cookie).await?;
    parse_gateways(&body).map_err(Failure::Other)
}

/// The first gateway of a `/gateways` answer, with its POWER_METER and (optional)
/// TEMP_HUM device ids.
fn parse_gateways(body: &[u8]) -> anyhow::Result<(String, String, Option<String>)> {
    let root: serde_json::Value = serde_json::from_slice(body)?;
    let gateways = root
        .get("gateways")
        .and_then(serde_json::Value::as_array)
        .filter(|list| !list.is_empty())
        .context("aucune passerelle Ecojoko")?;
    let first = &gateways[0];
    let gateway = first
        .get("gateway_id")
        .and_then(id_of)
        .context("passerelle sans identifiant")?;
    let mut power_meter = None;
    let mut temp_hum = None;
    if let Some(devices) = first.get("devices").and_then(serde_json::Value::as_array) {
        for device in devices {
            let kind = device
                .get("device_type")
                .and_then(serde_json::Value::as_str);
            let id = device.get("device_id").and_then(id_of);
            match kind {
                Some("POWER_METER") => power_meter = id,
                Some("TEMP_HUM") => temp_hum = id,
                _ => {}
            }
        }
    }
    let power_meter = power_meter.context("aucun compteur (POWER_METER) sur la passerelle")?;
    Ok((gateway, power_meter, temp_hum))
}

/// The active contract: its off-peak slots and a short label. A failure here
/// must not stop the session: the tariff period and contract are then unknown.
async fn read_contract(
    cookie: &HeaderValue,
    gateway: &str,
) -> (Vec<(String, String)>, Option<String>) {
    let Ok(body) = get(&format!("/gateway/{gateway}/suppliers"), cookie).await else {
        return (Vec::new(), None);
    };
    parse_contract(&body)
}

/// The active contract of a `/suppliers` answer: its off-peak slots (as
/// `(start, stop)` in `HH:MM`) and a short `supplier — offer` label.
fn parse_contract(body: &[u8]) -> (Vec<(String, String)>, Option<String>) {
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(body) else {
        return (Vec::new(), None);
    };
    let suppliers = root.get("suppliers").and_then(serde_json::Value::as_array);
    let Some(active) = suppliers.and_then(|list| {
        list.iter()
            .find(|s| s.get("is_active").and_then(serde_json::Value::as_i64) == Some(1))
    }) else {
        return (Vec::new(), None);
    };
    let mut off_peak = Vec::new();
    if let Some(slots) = active
        .get("off_peak_timeslot")
        .and_then(|t| t.get("timeslots"))
        .and_then(serde_json::Value::as_array)
    {
        for slot in slots {
            let start = slot.get("start").and_then(serde_json::Value::as_str);
            let stop = slot.get("stop").and_then(serde_json::Value::as_str);
            if let (Some(start), Some(stop)) = (start, stop) {
                off_peak.push((start.to_owned(), stop.to_owned()));
            }
        }
    }
    let supplier = active
        .get("supplier_name")
        .and_then(serde_json::Value::as_str);
    let offer = active.get("offer_name").and_then(serde_json::Value::as_str);
    let contract = match (supplier, offer) {
        (Some(s), Some(o)) => Some(format!("{s} — {o}")),
        (Some(s), None) => Some(s.to_owned()),
        _ => None,
    };
    (off_peak, contract)
}

async fn open(username: &str, password: &str) -> Result<Session, Failure> {
    let cookie = login(username, password).await?;
    let (gateway, power_meter, temp_hum) = discover(&cookie).await?;
    let (off_peak, contract) = read_contract(&cookie, &gateway).await;
    Ok(Session {
        cookie,
        gateway,
        power_meter,
        temp_hum,
        off_peak,
        contract,
        listed: Instant::now(),
    })
}

/// `HH:MM` → minutes since midnight (`24:00`, the end of an all-day slot,
/// allowed as 1440). A nonsensical time gives `None` rather than overflowing.
fn hhmm(text: &str) -> Option<u32> {
    let (h, m) = text.split_once(':')?;
    let h = h.parse::<u32>().ok()?;
    let m = m.parse::<u32>().ok()?;
    (h <= 24 && m < 60).then_some(h * 60 + m)
}

/// `"heures_creuses"` when the current Paris time falls in an off-peak slot,
/// else `"heures_pleines"`; `None` when no slots are known.
fn tariff_period(off_peak: &[(String, String)]) -> Option<&'static str> {
    if off_peak.is_empty() {
        return None;
    }
    let tz = jiff::tz::TimeZone::get("Europe/Paris").unwrap_or(jiff::tz::TimeZone::UTC);
    let now = jiff::Timestamp::now().to_zoned(tz);
    let minutes = u32::from(now.hour().max(0).unsigned_abs()) * 60
        + u32::from(now.minute().max(0).unsigned_abs());
    for (start, stop) in off_peak {
        let (Some(a), Some(b)) = (hhmm(start), hhmm(stop)) else {
            continue;
        };
        let inside = if a <= b {
            minutes >= a && minutes < b
        } else {
            minutes >= a || minutes < b
        };
        if inside {
            return Some("heures_creuses");
        }
    }
    Some("heures_pleines")
}

/// Today's date in Paris (`YYYY-MM-DD`), for the daily stat endpoints.
fn today_paris() -> String {
    let now = jiff::Timestamp::now();
    match jiff::tz::TimeZone::get("Europe/Paris") {
        Ok(tz) => now.to_zoned(tz).strftime("%Y-%m-%d").to_string(),
        Err(_) => now.strftime("%Y-%m-%d").to_string(),
    }
}

/// The last point of a daily stat series: `(value, ext_value)` = inside/outside.
fn last_in_out(body: &[u8]) -> (Option<f64>, Option<f64>) {
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(body) else {
        return (None, None);
    };
    let last = root
        .get("stat")
        .and_then(|s| s.get("data"))
        .and_then(serde_json::Value::as_array)
        .and_then(|a| a.last());
    let Some(last) = last else {
        return (None, None);
    };
    (
        last.get("value").and_then(serde_json::Value::as_f64),
        last.get("ext_value").and_then(serde_json::Value::as_f64),
    )
}

const POWER: &str = "power";
const TEMP_IN: &str = "temp_interieure";
const TEMP_OUT: &str = "temp_exterieure";
const HUM_IN: &str = "humidite_interieure";
const HUM_OUT: &str = "humidite_exterieure";
const CONSO_JOUR: &str = "conso_jour";
const CONSO_JOUR_HC: &str = "conso_jour_hc";
const CONSO_JOUR_HP: &str = "conso_jour_hp";
const COUT_JOUR: &str = "cout_jour";
const CONSO_SEMAINE: &str = "conso_semaine";
const COUT_SEMAINE: &str = "cout_semaine";
const PERIODE: &str = "periode_tarifaire";
const CONTRAT: &str = "contrat";

fn spec(key: &str, label: &str, unit: Unit, semantic: Semantic) -> PointSpec {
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
        unit: Some(unit),
        semantic,
    }
}

fn euro() -> Unit {
    Unit::Other("€".into())
}

fn spec_enum(key: &str, label: &str, values: &[&str]) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind: Kind::Enum {
            values: values.iter().map(|v| (*v).into()).collect(),
        },
        access: Access {
            read: true,
            write: false,
        },
        unit: None,
        semantic: Semantic::Other,
    }
}

fn spec_text(key: &str, label: &str) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind: Kind::Text,
        access: Access {
            read: true,
            write: false,
        },
        unit: None,
        semantic: Semantic::Other,
    }
}

fn describe(ctx: &DriverCtx, id: &DeviceId) -> Device {
    Device {
        id: id.clone(),
        instance: ctx.instance().clone(),
        native_name: "Ecojoko".into(),
        manufacturer: Some("Ecojoko".into()),
        model: None,
        description: None,
        native_room: None,
        members: Vec::new(),
        points: vec![
            spec(
                POWER,
                "Consommation temps réel",
                Unit::Watt,
                Semantic::Power,
            ),
            spec(
                TEMP_IN,
                "Température intérieure",
                Unit::Celsius,
                Semantic::Temperature,
            ),
            spec(
                TEMP_OUT,
                "Température extérieure",
                Unit::Celsius,
                Semantic::Temperature,
            ),
            spec(
                HUM_IN,
                "Humidité intérieure",
                Unit::Percent,
                Semantic::Humidity,
            ),
            spec(
                HUM_OUT,
                "Humidité extérieure",
                Unit::Percent,
                Semantic::Humidity,
            ),
            spec(
                CONSO_JOUR,
                "Consommation du jour",
                Unit::KiloWattHour,
                Semantic::Energy,
            ),
            spec(
                CONSO_JOUR_HC,
                "Consommation du jour (HC)",
                Unit::KiloWattHour,
                Semantic::Energy,
            ),
            spec(
                CONSO_JOUR_HP,
                "Consommation du jour (HP)",
                Unit::KiloWattHour,
                Semantic::Energy,
            ),
            spec(COUT_JOUR, "Coût du jour", euro(), Semantic::Other),
            spec(
                CONSO_SEMAINE,
                "Consommation de la semaine",
                Unit::KiloWattHour,
                Semantic::Energy,
            ),
            spec(COUT_SEMAINE, "Coût de la semaine", euro(), Semantic::Other),
            spec_enum(
                PERIODE,
                "Période tarifaire",
                &["heures_creuses", "heures_pleines"],
            ),
            spec_text(CONTRAT, "Contrat"),
        ],
    }
}

fn num(value: Option<f64>) -> Value {
    value.map_or(Value::Null, Value::from)
}

/// The instant power (W) of a `realtime_conso` answer: `real_time.value`.
fn parse_realtime(body: &[u8]) -> Option<f64> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.get("real_time")
                .and_then(|r| r.get("value"))
                .and_then(serde_json::Value::as_f64)
        })
}

/// One read cycle: realtime power, plus temperature and humidity when the
/// gateway has a TEMP_HUM device. The two stat reads are allowed to fail on
/// their own: a missing temperature must not hide the consumption.
async fn read_once(ctx: &DriverCtx, id: &DeviceId, session: &Session) -> Result<(), Failure> {
    let realtime = get(
        &format!(
            "/gateway/{}/device/{}/realtime_conso",
            session.gateway, session.power_meter
        ),
        &session.cookie,
    )
    .await?;
    ctx.set_state(id, POWER, num(parse_realtime(&realtime)));

    if let Some(th) = &session.temp_hum {
        let date = today_paris();
        // Temperature and humidity are optional: a refusal (401/403) or any
        // other error on these reads leaves the value absent. It must not tear
        // the session down, or a forbidden optional endpoint would spin the
        // driver through login → refused → login forever.
        let (temp_in, temp_out) = get(
            &format!(
                "/gateway/{}/device/{th}/tempstat/d4/{date}",
                session.gateway
            ),
            &session.cookie,
        )
        .await
        .map_or((None, None), |body| last_in_out(&body));
        ctx.set_state(id, TEMP_IN, num(temp_in));
        ctx.set_state(id, TEMP_OUT, num(temp_out));

        let (hum_in, hum_out) = get(
            &format!("/gateway/{}/device/{th}/humstat/d4/{date}", session.gateway),
            &session.cookie,
        )
        .await
        .map_or((None, None), |body| last_in_out(&body));
        ctx.set_state(id, HUM_IN, num(hum_in));
        ctx.set_state(id, HUM_OUT, num(hum_out));
    }

    // Daily and weekly grid consumption, with the HC/HP split and the cost.
    // Optional, like the temperature reads: a failure leaves the figures as
    // they were, never resets the session.
    let date = today_paris();
    if let Ok(body) = get(
        &format!(
            "/gateway/{}/device/{}/powerstat/w/{date}",
            session.gateway, session.power_meter
        ),
        &session.cookie,
    )
    .await
    {
        publish_powerstat(ctx, id, &body);
    }

    // Current tariff period and the contract, from the cached active contract.
    ctx.set_state(
        id,
        PERIODE,
        tariff_period(&session.off_peak).map_or(Value::Null, Value::from),
    );
    ctx.set_state(
        id,
        CONTRAT,
        session.contract.as_deref().map_or(Value::Null, Value::from),
    );
    Ok(())
}

/// Today's index in the weekly series (Monday = 0), in Paris time.
fn weekday_index() -> usize {
    let tz = jiff::tz::TimeZone::get("Europe/Paris").unwrap_or(jiff::tz::TimeZone::UTC);
    let offset = jiff::Timestamp::now()
        .to_zoned(tz)
        .weekday()
        .to_monday_zero_offset();
    offset.clamp(0, 6).unsigned_abs() as usize
}

/// The week's total and one day's figures from a `powerstat/w` answer.
#[derive(Debug, Default, PartialEq)]
struct Powerstat {
    conso_semaine: Option<f64>,
    cout_semaine: Option<f64>,
    conso_jour: Option<f64>,
    cout_jour: Option<f64>,
    conso_jour_hp: Option<f64>,
    conso_jour_hc: Option<f64>,
}

/// Reads the weekly total (`stat.period`) and the chosen day of `stat.data`. The
/// HC/HP split is the day's `subconsumption` (id 2 = heures pleines, 3 = creuses).
fn parse_powerstat(body: &[u8], day: usize) -> Powerstat {
    let mut out = Powerstat::default();
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(body) else {
        return out;
    };
    let stat = root.get("stat");
    if let Some(period) = stat.and_then(|s| s.get("period")) {
        out.conso_semaine = period.get("kwh").and_then(serde_json::Value::as_f64);
        out.cout_semaine = period.get("price").and_then(serde_json::Value::as_f64);
    }
    let Some(day) = stat
        .and_then(|s| s.get("data"))
        .and_then(serde_json::Value::as_array)
        .and_then(|a| a.get(day))
    else {
        return out;
    };
    out.conso_jour = day.get("kwh").and_then(serde_json::Value::as_f64);
    out.cout_jour = day.get("value").and_then(serde_json::Value::as_f64);
    if let Some(subs) = day
        .get("subconsumption")
        .and_then(serde_json::Value::as_array)
    {
        for sub in subs {
            let kwh = sub.get("kwh").and_then(serde_json::Value::as_f64);
            match sub.get("id").and_then(serde_json::Value::as_i64) {
                Some(2) => out.conso_jour_hp = kwh,
                Some(3) => out.conso_jour_hc = kwh,
                _ => {}
            }
        }
    }
    out
}

/// Daily/weekly grid consumption and cost from `powerstat/w`. Only a reading the
/// answer actually carries is published, so a partial answer never clobbers a
/// good value with nothing.
fn publish_powerstat(ctx: &DriverCtx, id: &DeviceId, body: &[u8]) {
    let p = parse_powerstat(body, weekday_index());
    let put = |key: &str, value: Option<f64>| {
        if let Some(value) = value {
            ctx.set_state(id, key, Value::from(value));
        }
    };
    put(CONSO_SEMAINE, p.conso_semaine);
    put(COUT_SEMAINE, p.cout_semaine);
    put(CONSO_JOUR, p.conso_jour);
    put(COUT_JOUR, p.cout_jour);
    put(CONSO_JOUR_HP, p.conso_jour_hp);
    put(CONSO_JOUR_HC, p.conso_jour_hc);
}

async fn park(ctx: &DriverCtx, id: Option<&DeviceId>, reason: String) -> anyhow::Result<()> {
    if let Some(id) = id {
        ctx.set_availability(id, false);
    }
    ctx.wait_for(reason);
    ctx.cancelled().await;
    Ok(())
}

/// Reads the monitor and shows it; a refused session is closed so the next tick
/// signs in again. Re-lists the gateway past the keep-live window so the cloud
/// keeps sending live values.
async fn refresh(
    ctx: &DriverCtx,
    id: &DeviceId,
    session: &mut Option<Session>,
    failures: &mut u32,
    published: &mut bool,
) {
    let Some(open) = session.as_mut() else {
        return;
    };
    if open.listed.elapsed() >= KEEP_LIVE {
        match discover(&open.cookie).await {
            Ok((gateway, power_meter, temp_hum)) => {
                open.gateway = gateway;
                open.power_meter = power_meter;
                open.temp_hum = temp_hum;
                open.listed = Instant::now();
            }
            Err(Failure::Refused) => {
                *session = None;
                return;
            }
            Err(Failure::Other(error)) => {
                tracing::warn!(instance = %ctx.instance(), error = %error, "Ecojoko");
            }
        }
    }
    let Some(open) = session.as_ref() else {
        return;
    };
    match read_once(ctx, id, open).await {
        Ok(()) => {
            *failures = 0;
            if !*published {
                ctx.upsert_device(describe(ctx, id));
                *published = true;
            }
            ctx.set_availability(id, true);
            ctx.ready();
        }
        Err(Failure::Refused) => *session = None,
        Err(Failure::Other(error)) => {
            *failures += 1;
            tracing::warn!(instance = %ctx.instance(), error = %error, "Ecojoko");
        }
    }
}

/// A sign-in backoff that doubles with each connection failure (15 s, 30 s, …)
/// and is capped at [`BACKOFF_CAP`], to spare Ecojoko's cloud on an outage.
fn backoff_delay(step: u32) -> Duration {
    let secs = 15u64.saturating_mul(1u64 << step.min(8));
    Duration::from_secs(secs).min(BACKOFF_CAP)
}

async fn run(driver: &Ecojoko, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    for id in ctx.known_devices() {
        ctx.set_availability(&id, false);
    }
    let (Some(username), Some(password)) = (ctx.secret(USERNAME), ctx.secret(PASSWORD)) else {
        return park(
            ctx,
            None,
            "compte Ecojoko manquant (username, password)".to_owned(),
        )
        .await;
    };
    let id = ctx.device_id("maison");
    let every = Duration::from_secs(driver.config.poll_seconds.clamp(5, 3600));
    let mut tick = tokio::time::interval(every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut session: Option<Session> = None;
    let mut failures = 0u32;
    let mut published = false;
    // Sign-in backoff: how many connection failures in a row, and the soonest
    // the next sign-in may be attempted.
    let mut conn_fails = 0u32;
    let mut next_signin = Instant::now();
    loop {
        tokio::select! {
            order = ctx.next_command() => {
                let Some(order) = order else { return Ok(()) };
                order.reply(Err("Ecojoko est en lecture seule".to_owned()));
            }
            _ = tick.tick() => {
                // Only try to sign in once the backoff from the last failure
                // has elapsed.
                let opened_now = if session.is_none() && Instant::now() >= next_signin {
                    match open(username.as_str(), password.as_str()).await {
                        Ok(opened) => {
                            session = Some(opened);
                            conn_fails = 0;
                            true
                        }
                        Err(Failure::Refused) => {
                            return park(ctx, Some(&id), "compte Ecojoko refusé".to_owned()).await;
                        }
                        Err(Failure::Other(error)) => {
                            failures += 1;
                            conn_fails += 1;
                            next_signin = Instant::now() + backoff_delay(conn_fails);
                            tracing::warn!(instance = %ctx.instance(), error = %error, "Ecojoko");
                            false
                        }
                    }
                } else {
                    false
                };
                refresh(ctx, &id, &mut session, &mut failures, &mut published).await;
                // Signed in this tick, yet a read was refused straight away
                // (refresh cleared the session): the account authenticates but
                // is refused for reads. Park instead of spinning on login.
                if opened_now && session.is_none() {
                    return park(
                        ctx,
                        Some(&id),
                        "compte Ecojoko refusé en lecture".to_owned(),
                    )
                    .await;
                }
                if failures >= PATIENCE {
                    ctx.set_availability(&id, false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateways_give_the_first_gateway_and_its_devices() {
        let body = include_bytes!("../../../integrations/ecojoko/fixtures/gateways.json");
        let (gateway, power_meter, temp_hum) = parse_gateways(body).unwrap();
        assert_eq!(gateway, "gw-000001");
        assert_eq!(power_meter, "pm-000001");
        assert_eq!(temp_hum.as_deref(), Some("th-000001"));
    }

    #[test]
    fn realtime_reads_the_instant_power() {
        let body = include_bytes!("../../../integrations/ecojoko/fixtures/realtime_conso.json");
        assert_eq!(parse_realtime(body), Some(437.0));
    }

    #[test]
    fn a_stat_series_takes_its_last_point_inside_and_outside() {
        let temp = include_bytes!("../../../integrations/ecojoko/fixtures/tempstat.json");
        assert_eq!(last_in_out(temp), (Some(21.3), Some(11.2)));
        let hum = include_bytes!("../../../integrations/ecojoko/fixtures/humstat.json");
        assert_eq!(last_in_out(hum), (Some(46.8), Some(69.0)));
    }

    #[test]
    fn powerstat_splits_the_day_into_off_and_on_peak() {
        let body = include_bytes!("../../../integrations/ecojoko/fixtures/powerstat.json");
        // Monday = index 0 in the weekly series.
        let p = parse_powerstat(body, 0);
        assert_eq!(p.conso_semaine, Some(42.5));
        assert_eq!(p.cout_semaine, Some(8.9));
        assert_eq!(p.conso_jour, Some(6.2));
        assert_eq!(p.cout_jour, Some(1.3));
        assert_eq!(p.conso_jour_hp, Some(4.0));
        assert_eq!(p.conso_jour_hc, Some(2.2));
        // A day outside the series leaves only the weekly total.
        let out_of_week = parse_powerstat(body, 99);
        assert_eq!(out_of_week.conso_jour, None);
        assert_eq!(out_of_week.conso_semaine, Some(42.5));
    }

    #[test]
    fn the_active_contract_is_the_one_in_force() {
        let body = include_bytes!("../../../integrations/ecojoko/fixtures/suppliers.json");
        let (off_peak, contract) = parse_contract(body);
        assert_eq!(off_peak, [("22:00".to_owned(), "06:00".to_owned())]);
        assert_eq!(
            contract.as_deref(),
            Some("Fournisseur Exemple — Offre Exemple HC/HP")
        );
    }

    #[test]
    fn off_peak_slots_decide_the_tariff_period() {
        // No slots: the period is unknown.
        let none: Vec<(String, String)> = Vec::new();
        assert_eq!(tariff_period(&none), None);
        // A whole-day slot is off-peak whatever the hour the test runs at.
        let all_day = [("00:00".to_owned(), "24:00".to_owned())];
        assert_eq!(tariff_period(&all_day), Some("heures_creuses"));
        // A zero-length slot is never off-peak.
        let never = [("06:00".to_owned(), "06:00".to_owned())];
        assert_eq!(tariff_period(&never), Some("heures_pleines"));
    }
}
