//! Valetudo driver: robot vacuums freed from their maker's cloud.
//!
//! Valetudo publishes each robot on MQTT under the Homie convention
//! (`{prefix}/{identifier}/…`, see `robot`). The driver subscribes to the
//! few topics it reads, never to the map (`MapData/map-data`, large and
//! frequent): robots appear once their `$nodes` arrive, their availability
//! follows `$state`, and orders go to the `…/set` topic of the capability.
//! Nothing is asked of the robot's HTTP interface or of any cloud.

mod robot;

#[cfg(test)]
mod tests;

use std::time::Duration;

use anyhow::Context as _;
use moli_runtime::{BoxFuture, Driver, DriverCtx};
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use serde::Deserialize;

pub use robot::{MAX_ROBOTS, Order, Robot, Robots, Update, order};

/// Driver configuration (`[driver.options]` in `moli.toml`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Valetudo's « Topic prefix » (Connectivity › MQTT).
    #[serde(default = "default_topic_prefix")]
    pub topic_prefix: String,
    #[serde(default)]
    pub username: Option<String>,
    /// Name of the environment variable holding the broker password (never
    /// the password itself). Without it, the vault's `password` for this
    /// instance, if any.
    #[serde(default)]
    pub password_env: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
}

fn default_host() -> String {
    "127.0.0.1".into()
}

fn default_port() -> u16 {
    1883
}

fn default_topic_prefix() -> String {
    "valetudo".into()
}

/// The Valetudo driver.
#[derive(Debug)]
pub struct Valetudo {
    config: Config,
}

impl Valetudo {
    #[must_use]
    pub fn new(config: Config) -> Self {
        Self { config }
    }
}

impl Driver for Valetudo {
    fn kind(&self) -> &'static str {
        "valetudo"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(&self.config, ctx))
    }
}

/// The vault's name for the MQTT password (`moli-os secrets set <instance> password`).
const PASSWORD: &str = "password";

/// The MQTT password: the variable `password_env` names, else the vault's
/// (`vault` is only asked then), else none.
fn password(config: &Config, vault: impl FnOnce() -> Option<String>) -> anyhow::Result<String> {
    match &config.password_env {
        Some(var) => std::env::var(var).with_context(|| format!("env var {var} not set")),
        None => Ok(vault().unwrap_or_default()),
    }
}

/// The topics read, under `{prefix}/+/` (any robot).
const SUBSCRIPTIONS: [&str; 8] = [
    "$state",
    "$name",
    "$nodes",
    "StatusStateAttribute/+",
    "BatteryStateAttribute/level",
    "FanSpeedControlCapability/preset",
    "FanSpeedControlCapability/preset/$format",
    "CurrentStatisticsCapability/+",
];

async fn run(config: &Config, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    let client_id = config
        .client_id
        .clone()
        .unwrap_or_else(|| format!("moli-os-{}", ctx.instance()));
    let mut options = MqttOptions::new(client_id, &config.host, config.port);
    options.set_keep_alive(Duration::from_secs(30));
    if let Some(username) = &config.username {
        let password = password(config, || ctx.secret(PASSWORD))?;
        options.set_credentials(username, password);
    }

    let (client, mut events) = AsyncClient::new(options, 64);
    let prefix = config.topic_prefix.trim_end_matches('/');
    let mut robots = Robots::default();
    // Until the broker accepts us, a command would only wait in the client
    // queue, be acknowledged, and be lost: refuse it. Any poll error ends
    // the run, so the flag never outlives a connection.
    let mut connected = false;

    loop {
        tokio::select! {
            event = events.poll() => match event.context("mqtt connection")? {
                Event::Incoming(Packet::ConnAck(_)) => {
                    connected = true;
                    for topic in SUBSCRIPTIONS {
                        client.try_subscribe(format!("{prefix}/+/{topic}"), QoS::AtLeastOnce)?;
                    }
                    ctx.ready();
                    tracing::info!(instance = %ctx.instance(), "connected to the Valetudo broker");
                }
                Event::Incoming(Packet::Publish(publish)) => {
                    if let Some(rest) = publish.topic.strip_prefix(prefix).and_then(|t| t.strip_prefix('/')) {
                        let update = robots.apply(ctx.instance(), rest, &publish.payload);
                        apply(ctx, update);
                    }
                }
                _ => {}
            },
            command = ctx.next_command() => {
                let Some(command) = command else {
                    return Ok(());
                };
                let identifier = identifier(&command.device.id).to_owned();
                match decide(connected, &robots, &identifier, &command.key, &command.value) {
                    Err(reason) => command.reply(Err(reason)),
                    Ok(order) => {
                        let result = client
                            .try_publish(
                                format!("{prefix}/{identifier}/{}", order.topic),
                                QoS::AtLeastOnce,
                                false,
                                order.payload,
                            )
                            .map_err(|e| format!("mqtt publish failed: {e}"));
                        command.reply(result);
                    }
                }
            }
        }
    }
}

/// Hands one update to the hub: the device first, then its values.
fn apply(ctx: &DriverCtx, update: Update) {
    let Some(id) = update.id else {
        return;
    };
    if let Some(device) = update.device {
        ctx.upsert_device(device);
    }
    for (key, value) in update.values {
        ctx.set_state(&id, key, value);
    }
    if let Some(online) = update.online {
        ctx.set_availability(&id, online);
    }
}

/// The Valetudo identifier of a device id (`{instance}:{identifier}`).
fn identifier(id: &moli_core::DeviceId) -> &str {
    id.as_str().split_once(':').map_or("", |(_, native)| native)
}

/// Pure decision for one command: connected broker, known robot, an order
/// the robot takes.
fn decide(
    connected: bool,
    robots: &Robots,
    identifier: &str,
    key: &str,
    value: &moli_core::Value,
) -> Result<Order, String> {
    if !connected {
        return Err(moli_i18n::tr!("pilotes.valetudo.broker_injoignable"));
    }
    let Some(robot) = robots.get(identifier) else {
        return Err(moli_i18n::tr!("pilotes.valetudo.robot_inconnu"));
    };
    if robot.online() == Some(false) {
        return Err(moli_i18n::tr!("pilotes.valetudo.robot_hors_ligne"));
    }
    order(robot, key, value)
        .ok_or_else(|| moli_i18n::tr!("pilotes.valetudo.ordre_refuse", point = key))
}
