//! WLED light controllers (LED strips and lamps on an ESP8266 or ESP32),
//! 100 % local, through WLED's JSON API over HTTP: power, brightness,
//! colour, effect. No account, no secret.
//!
//! One instance = one controller, known by its MAC: it is followed when the
//! box gives it another address, and another controller at its address is
//! not taken for it. Read every few seconds, a connection each time: an
//! ESP8266 holds very few websockets and its own page and apps need them.
//!
//! An order is answered with the state it led to, and that is what is
//! published.

mod model;

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail, ensure};
use http::{Method, Request, StatusCode};
use moli_core::{DeviceId, Value};
use moli_net::lan::{self, Looked, Pace};
use moli_runtime::{BoxFuture, Driver, DriverCtx, KnownAddress};
use serde::Deserialize;
use serde_json::Value as Json;

use model::{Info, State};

/// One answer, at most: an order behind a silent reading must still be
/// answered in the hub's time.
const WAIT: Duration = Duration::from_secs(2);
/// WLED answers 503 while another client holds its only JSON buffer.
const BUSY: Duration = Duration::from_millis(200);
/// Consecutive missed readings before the light is shown offline.
const MISSES: u32 = 3;
/// Between two tries while it cannot be reached.
const RETRY: Duration = Duration::from_secs(60);
const MAX_TRANSITION_MS: u32 = 60_000;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The controller's address.
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Its MAC address: where to find it if the box gives it another address
    /// before Moli learned it (Moli learns it once the controller answered).
    #[serde(default)]
    pub mac: Option<String>,
    /// Seconds between two readings.
    #[serde(default = "default_poll")]
    pub poll_secs: u64,
    /// Fade, in milliseconds, of Moli's orders. By default the controller's.
    #[serde(default)]
    pub transition_ms: Option<u32>,
}

fn default_port() -> u16 {
    80
}

fn default_poll() -> u64 {
    5
}

#[derive(Debug)]
pub struct Wled {
    config: Config,
    /// When the controller may next be looked for elsewhere (kept across
    /// restarts).
    pace: Mutex<Pace>,
    retry: Duration,
}

impl Wled {
    /// # Errors
    /// No address, an unreadable MAC, a poll period or a fade out of bounds.
    pub fn new(config: Config) -> anyhow::Result<Self> {
        let config = Config {
            host: config.host.trim().to_owned(),
            ..config
        };
        ensure!(
            !config.host.is_empty(),
            moli_i18n::tr!("pilotes.wled.hote_manquant")
        );
        ensure!(
            config
                .mac
                .as_deref()
                .is_none_or(|m| lan::mac_hex(m).is_some()),
            moli_i18n::tr!("pilotes.wled.mac_invalide")
        );
        ensure!(
            (1..=3600).contains(&config.poll_secs),
            moli_i18n::tr!("pilotes.wled.poll_secs")
        );
        ensure!(
            config.transition_ms.is_none_or(|t| t <= MAX_TRANSITION_MS),
            moli_i18n::tr!("pilotes.wled.transition_ms")
        );
        Ok(Self {
            config,
            pace: Mutex::new(Pace::default()),
            retry: RETRY,
        })
    }
}

impl Driver for Wled {
    fn kind(&self) -> &'static str {
        "wled"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(self, ctx))
    }
}

/// One exchange with the controller's JSON API, tried again once when it
/// says it is busy.
async fn ask(host: &str, port: u16, path: &str, body: Option<&Json>) -> anyhow::Result<Json> {
    let exchange = async {
        for attempt in 0..2 {
            let method = if body.is_some() {
                Method::POST
            } else {
                Method::GET
            };
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("host", host);
            let request = match body {
                Some(body) => moli_net::json_body(request, body)?,
                None => moli_net::empty(request)?,
            };
            let (status, answer) = moli_net::plain(host, port, request).await?;
            if status == StatusCode::SERVICE_UNAVAILABLE && attempt == 0 {
                tokio::time::sleep(BUSY).await;
                continue;
            }
            if !status.is_success() {
                bail!(moli_i18n::tr!(
                    "pilotes.wled.reponse",
                    status = status.as_u16()
                ));
            }
            return serde_json::from_slice(&answer)
                .with_context(|| moli_i18n::tr!("pilotes.wled.illisible"));
        }
        bail!(moli_i18n::tr!("pilotes.wled.occupe"))
    };
    tokio::time::timeout(WAIT, exchange)
        .await
        .with_context(|| moli_i18n::tr!("pilotes.wled.pas_de_reponse"))?
}

/// Who it is and where it stands, in one request.
async fn read(host: &str, port: u16) -> anyhow::Result<(Info, State)> {
    let answer = ask(host, port, "/json/si", None).await?;
    Info::read(&answer["info"])
        .zip(State::read(&answer["state"]))
        .with_context(|| moli_i18n::tr!("pilotes.wled.illisible"))
}

impl Wled {
    /// Looks for the controller elsewhere on the home network (by its MAC);
    /// an address is taken only if WLED there says it is `mac`.
    async fn look(&self, ctx: &DriverCtx, host: &mut String, mac: &str) -> Looked {
        let Ok(old) = host.parse::<Ipv4Addr>() else {
            return Looked::Nowhere;
        };
        let port = self.config.port;
        let looked = lan::relocate(&self.pace, mac, old, |ip| async move {
            read(&ip.to_string(), port)
                .await
                .is_ok_and(|(info, _)| info.mac == mac)
        })
        .await;
        if let Looked::Found(ip) = looked {
            let new = ip.to_string();
            tracing::info!(instance = %ctx.instance(), old = %host, new = %new, "wled found at a new address");
            let address = self.address(&new, mac);
            ctx.moved(Some(ctx.device_id(mac)), host, address).await;
            *host = new;
        }
        looked
    }

    fn address(&self, host: &str, mac: &str) -> KnownAddress {
        KnownAddress {
            configured: self.config.host.clone(),
            host: host.to_owned(),
            mac: Some(mac.to_owned()),
            identity: Some(mac.to_owned()),
        }
    }

    /// Reads the controller, following it if the box gave it another
    /// address, and waits (refusing orders) while it cannot be reached.
    /// `None`: the driver is stopping.
    async fn reach(&self, ctx: &mut DriverCtx, follow: bool) -> Option<(String, Info, State)> {
        let configured = &self.config.host;
        let (mut host, expected) = self.whereabouts(ctx, follow);
        loop {
            let error = match read(&host, self.config.port).await {
                Ok((info, state)) if expected.as_ref().is_none_or(|mac| *mac == info.mac) => {
                    return Some((host, info, state));
                }
                Ok(_) => moli_i18n::tr!("pilotes.wled.un_autre"),
                Err(e) => format!("{e:#}"),
            };
            if follow {
                if host != *configured {
                    host.clone_from(configured);
                    continue;
                }
                if let Some(mac) = expected.as_deref()
                    && let Looked::Found(_) = self.look(ctx, &mut host, mac).await
                {
                    continue;
                }
            }
            if !self.pause(ctx, &error).await {
                return None;
            }
        }
    }

    /// Where to reach it first (where it answered last), and who it is
    /// (remembered, or configured). A person who gives another address or
    /// another MAC is obeyed.
    fn whereabouts(&self, ctx: &DriverCtx, follow: bool) -> (String, Option<String>) {
        let given = self.config.mac.as_deref().and_then(lan::mac_hex);
        match ctx.known_address().filter(|_| follow) {
            Some(k)
                if k.configured == self.config.host
                    && given.as_ref().is_none_or(|g| k.mac.as_ref() == Some(g)) =>
            {
                (k.host, k.mac.or(given))
            }
            _ => (self.config.host.clone(), given),
        }
    }

    /// Waits before the next try, refusing orders. `false`: the driver is
    /// stopping.
    async fn pause(&self, ctx: &mut DriverCtx, error: &str) -> bool {
        ctx.wait_for(moli_i18n::tr!(
            "pilotes.wled.injoignable_nouvel_essai",
            error = error
        ));
        let wake = tokio::time::sleep(self.retry);
        tokio::pin!(wake);
        loop {
            tokio::select! {
                () = &mut wake => return true,
                command = ctx.next_command() => match command {
                    Some(command) => command.reply(Err(moli_i18n::tr!("pilotes.wled.injoignable"))),
                    None => return false,
                },
            }
        }
    }
}

/// The controller this run talks to.
struct Light<'a> {
    wled: &'a Wled,
    host: String,
    id: DeviceId,
    info: Info,
    state: State,
    effects: Vec<Option<Arc<str>>>,
    /// When to ask for the effects (again). `None`: they are known.
    effects_due: Option<Instant>,
}

impl Light<'_> {
    /// The effects of this build. Without them the light still works, and
    /// they are asked for again later, not at each reading.
    async fn learn_effects(&mut self, ctx: &DriverCtx) {
        match ask(&self.host, self.wled.config.port, "/json/eff", None).await {
            Ok(list) => {
                self.effects = model::effects(&list);
                self.effects_due = None;
                ctx.clear_warning();
            }
            Err(e) => {
                self.effects_due = Some(Instant::now() + self.wled.retry);
                ctx.warn(moli_i18n::tr!(
                    "pilotes.wled.effets_illisibles",
                    error = format!("{e:#}")
                ));
            }
        }
    }

    fn declare(&self, ctx: &DriverCtx) {
        ctx.upsert_device(model::device(
            self.id.clone(),
            ctx.instance(),
            &self.info,
            &self.effects,
        ));
    }

    fn publish(&self, ctx: &DriverCtx) {
        for (key, value) in model::values(&self.info, &self.state, &self.effects) {
            ctx.set_state(&self.id, key, value);
        }
    }

    async fn refresh(&mut self, ctx: &DriverCtx) -> anyhow::Result<()> {
        let (mut info, state) = read(&self.host, self.wled.config.port).await?;
        ensure!(
            info.mac == self.info.mac,
            moli_i18n::tr!("pilotes.wled.un_autre")
        );
        // The signal's point stays once published, whatever one answer lacks.
        info.rssi = info.rssi.or(self.info.rssi);
        let renewed = info.version != self.info.version || info.effects != self.info.effects;
        let changed =
            !info.same_device(&self.info) || self.info.rssi.is_none() && info.rssi.is_some();
        self.info = info;
        self.state = state;
        let ask = renewed || self.effects_due.is_some_and(|due| due <= Instant::now());
        if ask {
            self.learn_effects(ctx).await;
        }
        if changed || ask {
            self.declare(ctx);
        }
        self.publish(ctx);
        Ok(())
    }

    async fn order(&mut self, key: &str, value: &Value) -> Result<(), String> {
        let config = &self.wled.config;
        let body = model::order(key, value, &self.state, &self.effects, config.transition_ms)?;
        let failed = |e: anyhow::Error| format!("{e:#}");
        let answer = ask(&self.host, config.port, "/json/state", Some(&body))
            .await
            .map_err(failed)?;
        // `{"error": n}`: the order was not understood.
        if answer.get("error").is_some_and(|e| e.as_u64() != Some(0)) {
            return Err(moli_i18n::tr!("pilotes.wled.refuse"));
        }
        self.state = match State::read(&answer) {
            Some(state) => state,
            // An older WLED only says `success`.
            None => read(&self.host, config.port).await.map_err(failed)?.1,
        };
        Ok(())
    }
}

async fn run(wled: &Wled, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    // Restored readings are stale until the controller answers in this run.
    for id in ctx.known_devices() {
        ctx.set_availability(&id, false);
    }
    let follow = wled
        .config
        .host
        .parse::<Ipv4Addr>()
        .is_ok_and(|ip| ip.is_private());
    let Some((host, info, state)) = wled.reach(ctx, follow).await else {
        return Ok(());
    };
    let mut light = Light {
        wled,
        id: ctx.device_id(&info.mac),
        host,
        info,
        state,
        effects: Vec::new(),
        effects_due: None,
    };
    light.learn_effects(ctx).await;
    light.declare(ctx);
    ctx.set_availability(&light.id, true);
    light.publish(ctx);
    ctx.ready();
    if follow {
        ctx.remember_address(wled.address(&light.host, &light.info.mac))
            .await;
    }
    wled.pace
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .reset();

    let mut tick = tokio::time::interval(Duration::from_secs(wled.config.poll_secs));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await;
    let mut misses = 0;
    loop {
        tokio::select! {
            biased;
            command = ctx.next_command() => {
                let Some(command) = command else { return Ok(()) };
                let result = light.order(&command.key, &command.value).await;
                if result.is_ok() {
                    light.publish(ctx);
                }
                command.reply(result);
            }
            _ = tick.tick() => match light.refresh(ctx).await {
                Ok(()) => misses = 0,
                Err(e) => {
                    misses += 1;
                    if misses >= MISSES {
                        ctx.set_availability(&light.id, false);
                        // The supervisor starts it again, and it is looked
                        // for elsewhere if needed.
                        return Err(e.context(moli_i18n::tr!("pilotes.wled.injoignable")));
                    }
                }
            },
        }
    }
}

#[cfg(test)]
mod tests;
