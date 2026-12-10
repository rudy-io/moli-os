//! TP-Link Tapo bulbs and plugs, 100 % local, through the KLAP protocol
//! (v2 handshake): power, brightness, colour temperature, colour; and, for a
//! plug with an energy meter, its power and its energy today and this month.
//!
//! The secret is the account's *auth hash* — `sha256(sha1(user) +
//! sha1(password))` — never the password itself; it lives in the encrypted
//! store as base64 (`auth_hash`), exactly as Home Assistant keeps it.

use std::net::Ipv4Addr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt as _, BlockEncrypt as _, KeyInit as _};
use anyhow::{Context as _, bail};
use http::Method;
use moli_core::{Access, Device, DeviceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_net::lan::{self, Looked, Pace};
use moli_runtime::{BoxFuture, CommandRequest, Driver, DriverCtx, KnownAddress};
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::Deserialize;
use serde_json::{Value as Json, json};

const AUTH_HASH: &str = "auth_hash";
const POLL: Duration = Duration::from_secs(5);
/// The SMART component a plug with an energy meter lists (python-kasa's
/// `Energy` module is loaded on the same name).
const METER_COMPONENT: &str = "energy_monitoring";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Its MAC address: where to find it if the box gives it another address
    /// before Moli learned it (Moli learns it once the bulb answered).
    #[serde(default)]
    pub mac: Option<String>,
}

fn default_port() -> u16 {
    80
}

#[derive(Debug)]
pub struct Tapo {
    config: Config,
    /// When the bulb may next be looked for elsewhere (kept across restarts).
    pace: Mutex<Pace>,
}

impl Tapo {
    #[must_use]
    pub fn new(config: Config) -> Self {
        Self {
            config,
            pace: Mutex::new(Pace::default()),
        }
    }
}

impl Driver for Tapo {
    fn kind(&self) -> &'static str {
        "tapo"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(self, ctx))
    }
}

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let joined: Vec<u8> = parts.concat();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest(&SHA256, &joined).as_ref());
    out
}

/// A KLAP session: key, IV base, signature key and request counter.
struct Session {
    key: [u8; 16],
    iv: [u8; 12],
    sig: [u8; 28],
    seq: i32,
    cookie: String,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("seq", &self.seq)
            .finish_non_exhaustive()
    }
}

impl Session {
    fn derive(local: &[u8; 16], remote: &[u8; 16], auth: &[u8; 32], cookie: String) -> Self {
        let mut key = [0u8; 16];
        key.copy_from_slice(&sha256(&[b"lsk", local, remote, auth])[..16]);
        let full_iv = sha256(&[b"iv", local, remote, auth]);
        let mut iv = [0u8; 12];
        iv.copy_from_slice(&full_iv[..12]);
        let seq = i32::from_be_bytes([full_iv[28], full_iv[29], full_iv[30], full_iv[31]]);
        let mut sig = [0u8; 28];
        sig.copy_from_slice(&sha256(&[b"ldk", local, remote, auth])[..28]);
        Self {
            key,
            iv,
            sig,
            seq,
            cookie,
        }
    }

    fn cbc_iv(&self) -> [u8; 16] {
        let mut iv = [0u8; 16];
        iv[..12].copy_from_slice(&self.iv);
        iv[12..].copy_from_slice(&self.seq.to_be_bytes());
        iv
    }

    /// Signature + ciphertext, and the sequence number it carries.
    fn encrypt(&mut self, plain: &[u8]) -> (Vec<u8>, i32) {
        self.seq = self.seq.wrapping_add(1);
        let cipher = Aes128::new(GenericArray::from_slice(&self.key));
        let mut data = plain.to_vec();
        let pad = 16 - data.len() % 16;
        data.extend(std::iter::repeat_n(u8::try_from(pad).unwrap_or(16), pad));
        let mut previous = self.cbc_iv();
        for block in data.as_chunks_mut::<16>().0 {
            for (b, p) in block.iter_mut().zip(previous) {
                *b ^= p;
            }
            cipher.encrypt_block(GenericArray::from_mut_slice(block));
            previous = *block;
        }
        let signature = sha256(&[&self.sig, &self.seq.to_be_bytes(), &data]);
        ([&signature[..], &data].concat(), self.seq)
    }

    fn decrypt(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        let data = message.get(32..).context("short answer")?;
        if data.is_empty() || !data.len().is_multiple_of(16) {
            bail!("answer is not whole blocks");
        }
        let cipher = Aes128::new(GenericArray::from_slice(&self.key));
        let mut out = data.to_vec();
        let mut previous = self.cbc_iv();
        for block in out.as_chunks_mut::<16>().0 {
            let encrypted = *block;
            cipher.decrypt_block(GenericArray::from_mut_slice(block));
            for (b, p) in block.iter_mut().zip(previous) {
                *b ^= p;
            }
            previous = encrypted;
        }
        let pad = usize::from(*out.last().context("empty")?);
        if pad == 0 || pad > 16 || pad > out.len() {
            bail!(moli_i18n::tr!("pilotes.tapo.mauvais_bourrage"));
        }
        out.truncate(out.len() - pad);
        Ok(out)
    }
}

async fn post(
    host: &str,
    port: u16,
    path: &str,
    cookie: Option<&str>,
    body: Vec<u8>,
) -> anyhow::Result<(http::StatusCode, http::HeaderMap, moli_net::Body)> {
    let mut builder = http::Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(
            "host",
            if port == 80 {
                host.to_owned()
            } else {
                format!("{host}:{port}")
            },
        )
        .header("content-type", "application/octet-stream");
    if let Some(cookie) = cookie {
        builder = builder.header("cookie", cookie);
    }
    let request = builder.body(http_body_util::Full::new(moli_net::Body::from(body)))?;
    moli_net::plain_with_headers(host, port, request).await
}

async fn handshake(host: &str, port: u16, auth: &[u8; 32]) -> anyhow::Result<Session> {
    let mut local = [0u8; 16];
    SystemRandom::new()
        .fill(&mut local)
        .map_err(|_| anyhow::anyhow!("no randomness"))?;
    let (status, headers, body) = post(host, port, "/app/handshake1", None, local.to_vec()).await?;
    if !status.is_success() || body.len() < 48 {
        bail!(moli_i18n::tr!("pilotes.tapo.handshake1", status = status));
    }
    let mut remote = [0u8; 16];
    remote.copy_from_slice(&body[..16]);
    if sha256(&[&local, &remote, auth]) != body[16..48] {
        bail!(moli_i18n::tr!("pilotes.tapo.identifiants_refuses"));
    }
    let cookie = headers
        .get_all(http::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .find(|c| c.starts_with("TP_SESSIONID="))
        .context("no session cookie")?
        .to_owned();
    let (status, _, _) = post(
        host,
        port,
        "/app/handshake2",
        Some(&cookie),
        sha256(&[&remote, &local, auth]).to_vec(),
    )
    .await?;
    if !status.is_success() {
        bail!(moli_i18n::tr!("pilotes.tapo.handshake2", status = status));
    }
    Ok(Session::derive(&local, &remote, auth, cookie))
}

struct Bulb {
    host: String,
    port: u16,
    auth: [u8; 32],
    session: Option<Session>,
}

impl Bulb {
    async fn call(&mut self, request: &Json) -> anyhow::Result<Json> {
        let mut last = None;
        for _ in 0..2 {
            match self.attempt(request).await {
                Ok(result) => return Ok(result),
                Err(e) => {
                    // Expired or invalidated session, bulb restarted…: a
                    // fresh handshake, once.
                    self.session = None;
                    last = Some(e);
                }
            }
        }
        Err(last.expect("two attempts"))
    }

    async fn attempt(&mut self, request: &Json) -> anyhow::Result<Json> {
        if self.session.is_none() {
            self.session = Some(handshake(&self.host, self.port, &self.auth).await?);
        }
        let session = self.session.as_mut().expect("just ensured");
        let (body, seq) = session.encrypt(request.to_string().as_bytes());
        let cookie = session.cookie.clone();
        let (status, _, bytes) = post(
            &self.host,
            self.port,
            &format!("/app/request?seq={seq}"),
            Some(&cookie),
            body,
        )
        .await?;
        if !status.is_success() {
            bail!(moli_i18n::tr!(
                "pilotes.tapo.ampoule_repond",
                status = status
            ));
        }
        let session = self.session.as_ref().expect("just ensured");
        let reply: Json = serde_json::from_slice(&session.decrypt(&bytes)?)?;
        let code = reply["error_code"].as_i64().unwrap_or(0);
        if code != 0 {
            bail!(moli_i18n::tr!("pilotes.tapo.ampoule_refuse", code = code));
        }
        Ok(reply["result"].clone())
    }
}

fn spec(key: &str, label: &str, kind: Kind, unit: Option<Unit>, semantic: Semantic) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label.into(),
        kind,
        access: Access {
            read: true,
            write: true,
        },
        unit,
        semantic,
    }
}

fn range(min: f64, max: f64) -> Kind {
    Kind::Numeric {
        min: Some(min),
        max: Some(max),
        step: Some(1.0),
    }
}

fn device(ctx: &DriverCtx, id: &DeviceId, info: &Json, metered: bool) -> Device {
    let name = info["nickname"]
        .as_str()
        .and_then(base64_decode)
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_else(|| moli_i18n::tr!("pilotes.tapo.ampoule"));
    let mut points = vec![spec(
        "on",
        &moli_i18n::tr!("pilotes.tapo.allumee"),
        Kind::Binary,
        None,
        Semantic::OnOff,
    )];
    if info.get("brightness").is_some() {
        points.push(spec(
            "brightness",
            &moli_i18n::tr!("pilotes.tapo.luminosite"),
            range(1.0, 100.0),
            Some(Unit::Percent),
            Semantic::Brightness,
        ));
    }
    if info.get("color_temp").is_some() {
        points.push(spec(
            "color_temp",
            &moli_i18n::tr!("pilotes.tapo.temperature_couleur"),
            range(2500.0, 6500.0),
            Unit::parse("K"),
            Semantic::infer("color_temp", None),
        ));
    }
    if info.get("hue").is_some() {
        points.push(spec(
            "hue",
            &moli_i18n::tr!("pilotes.tapo.teinte"),
            range(0.0, 360.0),
            None,
            Semantic::infer("hue", None),
        ));
        points.push(spec(
            "saturation",
            &moli_i18n::tr!("pilotes.tapo.saturation"),
            range(0.0, 100.0),
            Some(Unit::Percent),
            Semantic::infer("saturation", None),
        ));
        // The same colour as « #rrggbb », what pages, scenes and fixtures
        // speak; empty while the bulb is in white.
        points.push(spec(
            "color",
            &moli_i18n::tr!("pilotes.tapo.couleur"),
            Kind::Text,
            None,
            Semantic::Color,
        ));
    }
    if metered {
        points.extend(meter_points());
    }
    Device {
        id: id.clone(),
        instance: ctx.instance().clone(),
        native_name: name.into(),
        manufacturer: Some("TP-Link".into()),
        model: info["model"].as_str().map(Into::into),
        description: None,
        native_room: None,
        members: Vec::new(),
        points,
    }
}

/// Whether the device has an energy meter: its `component_nego` answer lists
/// `energy_monitoring`. Any other answer means none, and changes nothing.
fn has_meter(components: &Json) -> bool {
    components["component_list"].as_array().is_some_and(|list| {
        list.iter()
            .any(|c| c["id"].as_str() == Some(METER_COMPONENT))
    })
}

/// The meter's points: power now, and the energy of today and of this month.
/// The SMART protocol keeps no lifetime counter, so there is no `energy`
/// (python-kasa's `consumption_total` is `None` for these plugs).
fn meter_points() -> Vec<PointSpec> {
    vec![
        meter_point(
            "power",
            &moli_i18n::tr!("pilotes.tapo.puissance"),
            Unit::Watt,
            Semantic::Power,
        ),
        // Other, not Energy: a lifetime counter's semantic would read these
        // daily and monthly totals, which reset, as one that only grows.
        meter_point(
            "energy_today",
            &moli_i18n::tr!("pilotes.tapo.energie_jour"),
            Unit::KiloWattHour,
            Semantic::Other,
        ),
        meter_point(
            "energy_month",
            &moli_i18n::tr!("pilotes.tapo.energie_mois"),
            Unit::KiloWattHour,
            Semantic::Other,
        ),
    ]
}

fn meter_point(key: &str, label: &str, unit: Unit, semantic: Semantic) -> PointSpec {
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

/// The meter's readings from `get_energy_usage`: `current_power` in
/// milliwatts, `today_energy` and `month_energy` in watt-hours (as python-kasa
/// reads them). Rounded as the `kasa` driver publishes them: 0.1 W, 0.001 kWh.
fn meter_values(usage: &Json) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    if let Some(milliwatts) = usage["current_power"].as_f64() {
        out.push(("power", Value::Float((milliwatts / 100.0).round() / 10.0)));
    }
    for (key, field) in [
        ("energy_today", "today_energy"),
        ("energy_month", "month_energy"),
    ] {
        if let Some(watt_hours) = usage[field].as_f64() {
            out.push((key, Value::Float(watt_hours.round() / 1_000.0)));
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0);
    for c in text
        .bytes()
        .filter(|&c| c != b'=' && !c.is_ascii_whitespace())
    {
        buf = (buf << 6) | u32::try_from(table.iter().position(|&t| t == c)?).ok()?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buf >> bits) & 0xFF).ok()?);
        }
    }
    Some(out)
}

fn values(info: &Json) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    if let Some(on) = info["device_on"].as_bool() {
        out.push(("on", Value::Bool(on)));
    }
    for key in ["brightness", "hue", "saturation"] {
        if let Some(v) = info[key].as_i64() {
            out.push((key, Value::Int(v)));
        }
    }
    // A colour temperature of 0 means the bulb shows a colour: not
    // published then (`color_temp` keeps the last white, as `lifx` does),
    // and the colour is its hue and saturation.
    if let Some(kelvin) = info["color_temp"].as_i64() {
        let white = kelvin > 0;
        if white {
            out.push(("color_temp", Value::Int(kelvin)));
        }
        if info.get("hue").is_some() {
            let colour = (!white)
                .then(|| {
                    #[allow(clippy::cast_precision_loss)]
                    let (hue, saturation) = (
                        info["hue"].as_i64()? as f64,
                        info["saturation"].as_i64()? as f64 / 100.0,
                    );
                    moli_core::color::hs_to_hex(hue, saturation)
                })
                .flatten();
            out.push((
                "color",
                colour.map_or(Value::Null, |c| Value::Text(c.into())),
            ));
        }
    }
    out
}

async fn apply(bulb: &mut Bulb, command: &CommandRequest) -> anyhow::Result<()> {
    let params = match (&*command.key, &command.value) {
        ("on", Value::Bool(on)) => json!({ "device_on": on }),
        (key @ ("brightness" | "color_temp" | "hue" | "saturation"), v) => {
            #[allow(clippy::cast_possible_truncation)]
            let n = v.as_f64().context("number")?.round() as i64;
            let mut params = json!({ key: n });
            // A colour change cancels the colour temperature, and the
            // reverse.
            if key == "hue" || key == "saturation" {
                params["color_temp"] = json!(0);
            }
            params
        }
        ("color", Value::Text(hex)) => {
            let (hue, saturation) = moli_core::color::hex_to_hs(hex)
                .with_context(|| moli_i18n::tr!("pilotes.tapo.couleur_invalide", value = hex))?;
            #[allow(clippy::cast_possible_truncation)]
            let (hue, saturation) = (hue.round() as i64, (saturation * 100.0).round() as i64);
            json!({ "hue": hue, "saturation": saturation, "color_temp": 0 })
        }
        (key, _) => bail!(moli_i18n::tr!("pilotes.tapo.ne_se_regle_pas", point = key)),
    };
    bulb.call(&json!({ "method": "set_device_info", "params": params }))
        .await?;
    Ok(())
}

/// What a bulb says it is.
fn device_id(info: &Json) -> Option<&str> {
    info["device_id"].as_str()
}

/// Consecutive failed polls before the bulb is looked for elsewhere.
const LOOK_AFTER: u32 = 3;

impl Tapo {
    /// Looks for the bulb elsewhere on the home network (by its MAC); one
    /// is taken only if it completes the handshake with the account's key
    /// and says it is `expected`. Found: journaled, remembered, and `bulb`
    /// talks to it there.
    async fn look(
        &self,
        ctx: &DriverCtx,
        bulb: &mut Bulb,
        configured: &str,
        (expected, mac): (Option<&str>, Option<&str>),
    ) -> Looked {
        let (Ok(old), Some(expected), Some(mac)) = (bulb.host.parse::<Ipv4Addr>(), expected, mac)
        else {
            return Looked::Nowhere;
        };
        let (port, auth) = (bulb.port, bulb.auth);
        let looked = lan::relocate(&self.pace, mac, old, |ip| async move {
            let mut there = Bulb {
                host: ip.to_string(),
                port,
                auth,
                session: None,
            };
            there
                .call(&json!({ "method": "get_device_info" }))
                .await
                .ok()
                .as_ref()
                .and_then(device_id)
                .is_some_and(|found| found == expected)
        })
        .await;
        if let Looked::Found(ip) = looked {
            let host = ip.to_string();
            let address = KnownAddress {
                configured: configured.to_owned(),
                host: host.clone(),
                mac: Some(mac.to_owned()),
                identity: Some(expected.to_owned()),
            };
            let known = ctx
                .known_address()
                .is_some_and(|k| k.configured == configured && k.host == host);
            if known {
                ctx.remember_address(address).await;
            } else {
                tracing::info!(instance = %ctx.instance(), old = %bulb.host, new = %host, "tapo found at a new address");
                ctx.moved(Some(ctx.device_id(expected)), &bulb.host, address)
                    .await;
            }
            bulb.host = host;
            bulb.session = None;
        }
        looked
    }
}

/// Remembers where the bulb answered, with its MAC (the one the network
/// sees there, else the one it gives, else the one known before).
async fn learn(
    ctx: &DriverCtx,
    configured: &str,
    bulb: &Bulb,
    info: &Json,
    before: Option<String>,
) -> Option<String> {
    let seen = match bulb.host.parse::<Ipv4Addr>() {
        Ok(ip) => lan::mac_of(ip).await,
        Err(_) => None,
    };
    let given = info["mac"].as_str().and_then(lan::mac_hex);
    let mac = seen.or(given).or(before);
    ctx.remember_address(KnownAddress {
        configured: configured.to_owned(),
        host: bulb.host.clone(),
        mac: mac.clone(),
        identity: device_id(info).map(str::to_owned),
    })
    .await;
    mac
}

/// Waits a minute for a bulb switched off at the wall, refusing orders.
/// `false`: the driver is stopping.
async fn wait_a_minute(ctx: &mut DriverCtx, error: &str) -> bool {
    ctx.wait_for(moli_i18n::tr!(
        "pilotes.tapo.injoignable_nouvel_essai",
        error = error
    ));
    let wake = tokio::time::sleep(Duration::from_secs(60));
    tokio::pin!(wake);
    loop {
        tokio::select! {
            () = &mut wake => return true,
            command = ctx.next_command() => match command {
                Some(command) => command.reply(Err(moli_i18n::tr!("pilotes.tapo.injoignable"))),
                None => return false,
            },
        }
    }
}

impl Tapo {
    /// The bulb's first answer: waits for it (refusing orders) while it cannot
    /// be reached, and follows it if the box gave it another address. `None`:
    /// the driver is stopping.
    async fn reach(
        &self,
        ctx: &mut DriverCtx,
        bulb: &mut Bulb,
        (configured, first): (&str, &str),
        follow: bool,
        (expected, mac): (Option<&str>, Option<&str>),
    ) -> Option<Json> {
        loop {
            let answer = bulb.call(&json!({ "method": "get_device_info" })).await;
            let another = answer
                .as_ref()
                .ok()
                .and_then(device_id)
                .zip(expected)
                .is_some_and(|(found, wanted)| found != wanted);
            let (other, error) = match answer {
                Ok(info) if !another => return Some(info),
                Ok(info) => (Some(info), moli_i18n::tr!("pilotes.tapo.une_autre")),
                Err(e) => (None, format!("{e:#}")),
            };
            if follow {
                if bulb.host != configured {
                    // Not (or no longer) there: the configured address first.
                    configured.clone_into(&mut bulb.host);
                    bulb.session = None;
                    continue;
                }
                let looked = self.look(ctx, bulb, configured, (expected, mac)).await;
                if let Looked::Found(_) = looked {
                    continue;
                }
                if let Some(info) = other
                    && mac.is_none()
                {
                    // Another bulb at the configured address, and ours cannot
                    // be looked for: a person replaced it. (With its MAC
                    // known, never alone: a bulb off at the wall for hours is
                    // normal, and every bulb of the account shakes hands; a
                    // person who replaces one gives its MAC in `mac`.)
                    return Some(info);
                }
                // Next round: where it answered last, then the configured address.
                if first != configured {
                    first.clone_into(&mut bulb.host);
                    bulb.session = None;
                }
            } else if let Some(info) = other {
                // Nothing to follow: whatever answers at the configured address.
                return Some(info);
            }
            if !wait_a_minute(ctx, &error).await {
                return None;
            }
        }
    }
}

/// A bulb of the home network is followed if the box gives it another
/// address: where to reach it first (where it answered last), who it is
/// (remembered, or the one bulb this instance published before) and its MAC
/// (remembered, or configured). A person who gives another address, or
/// another bulb's MAC, is obeyed: whatever answers there is taken.
fn whereabouts(
    ctx: &DriverCtx,
    config: &Config,
    follow: bool,
) -> (String, Option<String>, Option<String>) {
    let given = config.mac.as_deref().and_then(lan::mac_hex);
    let only = || match ctx.known_devices().as_slice() {
        [only] => only.as_str().split_once(':').map(|(_, n)| n.to_owned()),
        _ => None,
    };
    match ctx.known_address().filter(|_| follow) {
        Some(k)
            if k.configured != config.host
                || given.as_ref().is_some_and(|g| k.mac.as_ref() != Some(g)) =>
        {
            (config.host.clone(), None, given)
        }
        Some(k) => (k.host, k.identity.or_else(only), k.mac.or(given)),
        None => (config.host.clone(), only(), given),
    }
}

/// Whether the device has an energy meter, asked once at the start. A device
/// that cannot say it has none: nothing else changes.
async fn meter_announced(bulb: &mut Bulb, ctx: &DriverCtx) -> bool {
    match bulb.call(&json!({ "method": "component_nego" })).await {
        Ok(components) => has_meter(&components),
        Err(e) => {
            tracing::debug!(instance = %ctx.instance(), error = %format!("{e:#}"), "tapo components unread");
            false
        }
    }
}

/// The meter's readings, published with the bulb's, when it has a meter. A
/// meter that does not answer is said, not counted as the plug gone (as the
/// `kasa` driver does).
async fn read_meter(bulb: &mut Bulb, ctx: &DriverCtx, id: &DeviceId, metered: bool) {
    if !metered {
        return;
    }
    match bulb.call(&json!({ "method": "get_energy_usage" })).await {
        Ok(usage) => {
            for (key, value) in meter_values(&usage) {
                ctx.set_state(id, key, value);
            }
        }
        Err(e) => {
            tracing::debug!(instance = %ctx.instance(), error = %format!("{e:#}"), "tapo meter unread");
        }
    }
}

async fn run(tapo: &Tapo, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    let config = &tapo.config;
    let Some(auth) = ctx
        .secret(AUTH_HASH)
        .as_deref()
        .and_then(base64_decode)
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
    else {
        ctx.wait_for(moli_i18n::tr!(
            "pilotes.tapo.hash_manquant",
            instance = ctx.instance(),
            key = AUTH_HASH
        ));
        ctx.cancelled().await;
        return Ok(());
    };
    let configured = config.host.clone();
    let follow = configured
        .parse::<Ipv4Addr>()
        .is_ok_and(|ip| ip.is_private());
    let (first, expected, mut mac) = whereabouts(ctx, config, follow);
    let mut bulb = Bulb {
        host: first.clone(),
        port: config.port,
        auth,
        session: None,
    };
    let Some(info) = tapo
        .reach(
            ctx,
            &mut bulb,
            (&configured, &first),
            follow,
            (expected.as_deref(), mac.as_deref()),
        )
        .await
    else {
        return Ok(());
    };
    let native = device_id(&info).unwrap_or(&config.host).to_owned();
    let id = ctx.device_id(&native);
    let metered = meter_announced(&mut bulb, ctx).await;
    ctx.upsert_device(device(ctx, &id, &info, metered));
    ctx.ready();
    if follow {
        mac = learn(ctx, &configured, &bulb, &info, mac).await;
    }
    tapo.pace
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .reset();
    let mut tick = tokio::time::interval(POLL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut online = None;
    let mut failures = 0u32;
    loop {
        tokio::select! {
            command = ctx.next_command() => {
                let Some(command) = command else { return Ok(()) };
                let result = apply(&mut bulb, &command).await.map_err(|e| format!("{e:#}"));
                if result.is_ok() {
                    ctx.set_state(&id, &command.key, command.value.clone());
                }
                command.reply(result);
            }
            _ = tick.tick() => match bulb.call(&json!({ "method": "get_device_info" })).await {
                Ok(info) => {
                    if device_id(&info).is_some_and(|found| found != native) {
                        // Another bulb answers at this address now.
                        anyhow::bail!(moli_i18n::tr!("pilotes.tapo.une_autre"));
                    }
                    if failures > 0 {
                        failures = 0;
                        tapo.pace.lock().unwrap_or_else(PoisonError::into_inner).reset();
                    }
                    if online != Some(true) {
                        online = Some(true);
                        ctx.set_availability(&id, true);
                    }
                    for (key, value) in values(&info) {
                        ctx.set_state(&id, key, value);
                    }
                    read_meter(&mut bulb, ctx, &id, metered).await;
                }
                Err(e) => {
                    failures += 1;
                    if online != Some(false) {
                        online = Some(false);
                        ctx.set_availability(&id, false);
                        tracing::warn!(instance = %ctx.instance(), error = %format!("{e:#}"), "tapo unreachable");
                    }
                    if follow && failures >= LOOK_AFTER {
                        let wanted = (Some(native.as_str()), mac.as_deref());
                        tapo.look(ctx, &mut bulb, &configured, wanted).await;
                    }
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_matches_python_kasa_byte_for_byte() {
        // Generated with python-kasa's KlapEncryptionSession (the library
        // Home Assistant runs) and a dummy auth hash.
        let local: [u8; 16] = std::array::from_fn(|i| u8::try_from(i).unwrap());
        let remote: [u8; 16] = std::array::from_fn(|i| u8::try_from(i + 16).unwrap());
        let auth = sha256(&[b"test-auth"]);
        let mut session = Session::derive(&local, &remote, &auth, String::new());
        let (payload, seq) = session.encrypt(br#"{"method":"get_device_info"}"#);
        assert_eq!(seq, 1_857_442_340);
        let hex = payload.iter().fold(String::new(), |mut out, b| {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
            out
        });
        assert_eq!(
            hex,
            "40fdc393ec66a8c5b8054c87de40de802f781b51d0e7aeaa203c67ad8b7530017fa34caad325815b6bb902108eaa6929dd0420d99100acbedfe385b2ac0242b1"
        );
        assert_eq!(
            session.decrypt(&payload).unwrap(),
            br#"{"method":"get_device_info"}"#
        );
    }

    #[test]
    fn device_info_reads_as_points() {
        let info = json!({"device_on": true, "brightness": 40, "color_temp": 2700, "hue": 0, "saturation": 100,
                          "nickname": "VG9pbGV0dGVz", "model": "L530", "device_id": "80221"});
        let v: std::collections::HashMap<_, _> = values(&info).into_iter().collect();
        assert_eq!(v["on"], Value::Bool(true));
        assert_eq!(v["brightness"], Value::Int(40));
        assert_eq!(v["color_temp"], Value::Int(2700));
        assert_eq!(v["color"], Value::Null);
        let colour = json!({"device_on": true, "color_temp": 0, "hue": 240, "saturation": 100});
        let v: std::collections::HashMap<_, _> = values(&colour).into_iter().collect();
        assert!(!v.contains_key("color_temp"));
        assert_eq!(v["color"], Value::Text("#0000ff".into()));
        assert_eq!(base64_decode("VG9pbGV0dGVz").unwrap(), b"Toilettes");
    }

    #[test]
    fn only_a_device_that_lists_a_meter_has_one() {
        // Fictitious component lists: a bulb without a meter, a plug with one.
        let bulb = json!({"component_list": [{"id": "device", "ver_code": 1}]});
        let plug = json!({"component_list": [
            {"id": "device", "ver_code": 1},
            {"id": "energy_monitoring", "ver_code": 2}
        ]});
        assert!(!has_meter(&bulb));
        assert!(has_meter(&plug));
        assert!(!has_meter(&json!({})), "no list, no meter");
    }

    #[test]
    fn meter_points_are_read_only_with_their_units() {
        let points = meter_points();
        assert_eq!(
            points.iter().map(|p| &*p.key).collect::<Vec<_>>(),
            ["power", "energy_today", "energy_month"]
        );
        assert!(points.iter().all(|p| p.access.read && !p.access.write));
        assert_eq!(points[0].unit, Some(Unit::Watt));
        assert_eq!(points[1].unit, Some(Unit::KiloWattHour));
        assert_eq!(points[2].unit, Some(Unit::KiloWattHour));
    }

    #[test]
    fn energy_usage_reads_as_points() {
        // Fictitious answer: power in milliwatts, the energy of the day and of
        // the month in watt-hours.
        let usage = json!({"current_power": 20_400, "today_energy": 1_234,
                           "month_energy": 56_789, "today_runtime": 12});
        let v: std::collections::HashMap<_, _> = meter_values(&usage).into_iter().collect();
        assert_eq!(v["power"], Value::Float(20.4));
        assert_eq!(v["energy_today"], Value::Float(1.234));
        assert_eq!(v["energy_month"], Value::Float(56.789));
        assert!(
            meter_values(&json!({"today_runtime": 12})).is_empty(),
            "no reading: nothing published"
        );
    }
}
