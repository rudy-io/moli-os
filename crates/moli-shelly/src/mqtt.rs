//! A Shelly that sleeps, read from the MQTT broker it publishes to.
//!
//! On battery (Flood Gen4…), a Shelly is never there when Moli calls: it
//! wakes on an event (water on its probe, its button) or every
//! `sys.wakeup_period` seconds, says everything and sleeps again. Measured
//! on a Flood Gen4: 2 to 3 s awake for a leak, 3 min after a press of its
//! button, a wake every 12 h. So it is heard, never asked: its MQTT settings
//! point at the house broker with « RPC status notifications over MQTT », and
//! it publishes there the same `NotifyStatus` / `NotifyFullStatus` as on
//! its websocket, on `<prefix>/events/rpc`. Read only: nothing is sent to it.
//!
//! Its devices are declared from a full status (each wake begins with one).
//! A change heard before any (Moli restarted between two wakes) still lands
//! on the devices of the previous run, by the MAC that ends the sender's id
//! (`shellyfloodg4-<mac>`). Heard: available. Silent for two wake periods
//! and an hour (25 h until the period is known): not available, which an
//! alert on availability turns into « the detector is silent » (an empty
//! battery, a device out of reach).
//!
//! The broker does not keep these messages (not retained, QoS 0): a leak
//! said while Moli was not connected is heard at the next wake, when the
//! full status still says it (the alarm lasts as long as the water).

use std::time::Duration;

use anyhow::Context as _;
use moli_net::lan;
use moli_runtime::DriverCtx;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use serde::Deserialize;
use serde_json::Value as Json;
use tokio::time::Instant;

use crate::model::{self, Layout};

/// The vault's name for the broker password (`moli-os secrets set <instance>
/// mqtt_password`); `password` stays the device's own.
pub const MQTT_PASSWORD: &str = "mqtt_password";

/// Silence allowed while the device has not said how often it wakes.
const SILENT_UNKNOWN: Duration = Duration::from_secs(25 * 3600);
/// Added to two wake periods: a wake late by a few minutes is no silence.
const MARGIN: Duration = Duration::from_secs(3600);

/// `[driver.options.mqtt]`: where the Shelly publishes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mqtt {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// The Shelly's MQTT prefix (its « MQTT prefix », by default its id:
    /// `shellyfloodg4-<mac>`).
    pub topic_prefix: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    /// The name of its Moli device (a sleeping Shelly cannot be asked for
    /// the one given in Shelly's app).
    #[serde(default)]
    pub name: Option<String>,
}

fn default_port() -> u16 {
    1883
}

/// A notification heard on `<prefix>/events/rpc`.
#[derive(Debug, PartialEq)]
struct Heard {
    /// `NotifyFullStatus`: everything, as `Shelly.GetStatus` gives it.
    full: bool,
    /// The sender's MAC (the end of its id), lower-case hex.
    mac: Option<String>,
    params: Json,
}

/// `None`: not a status (an event, a reply), or not JSON.
fn heard(payload: &[u8]) -> Option<Heard> {
    let message: Json = serde_json::from_slice(payload).ok()?;
    let full = match message["method"].as_str()? {
        "NotifyFullStatus" => true,
        "NotifyStatus" => false,
        _ => return None,
    };
    let mac = message["src"]
        .as_str()
        .and_then(|src| src.rsplit('-').next())
        .and_then(lan::mac_hex);
    Some(Heard {
        full,
        mac,
        params: message.get("params")?.clone(),
    })
}

/// How long the device may stay silent, from its wake period (`sys`).
fn silence(status: &Json) -> Option<Duration> {
    let period = status["sys"]["wakeup_period"].as_u64().filter(|p| *p > 0)?;
    Some(Duration::from_secs(period * 2) + MARGIN)
}

pub(crate) async fn run(config: &Mqtt, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    let client_id = config
        .client_id
        .clone()
        .unwrap_or_else(|| format!("moli-os-{}", ctx.instance()));
    let mut options = MqttOptions::new(client_id, &config.host, config.port);
    options.set_keep_alive(Duration::from_secs(30));
    if let Some(username) = &config.username {
        options.set_credentials(username, ctx.secret(MQTT_PASSWORD).unwrap_or_default());
    }
    let (client, mut events) = AsyncClient::new(options, 16);
    let topic = format!("{}/events/rpc", config.topic_prefix.trim_end_matches('/'));
    let name = config.name.as_deref();

    let mut layout: Option<Layout> = None;
    let mut silent = SILENT_UNKNOWN;
    // Moli's start counts as heard: the devices of a previous run are not
    // declared silent before the device had a chance to wake.
    let mut heard_at = Instant::now();
    let mut available: Option<bool> = None;
    loop {
        let deadline = heard_at + silent;
        tokio::select! {
            event = events.poll() => match event.context("mqtt connection")? {
                Event::Incoming(Packet::ConnAck(_)) => {
                    client.try_subscribe(topic.clone(), QoS::AtLeastOnce)?;
                    ctx.ready();
                    tracing::info!(instance = %ctx.instance(), %topic, "listening to a sleeping shelly");
                }
                Event::Incoming(Packet::Publish(publish)) if publish.topic == topic => {
                    let Some(heard) = heard(&publish.payload) else { continue };
                    if heard.full
                        && let Some(fresh) = Layout::from_status(&heard.params, heard.mac.as_deref(), name)
                    {
                        if layout.as_ref() != Some(&fresh) {
                            for device in fresh.devices(ctx.instance(), |native| ctx.device_id(native)) {
                                ctx.upsert_device(device);
                            }
                        }
                        silent = silence(&heard.params).unwrap_or(SILENT_UNKNOWN);
                        layout = Some(fresh);
                    }
                    let bare = if layout.is_none() {
                        Layout::from_status(&Json::Null, heard.mac.as_deref(), name)
                    } else {
                        None
                    };
                    let Some(current) = layout.as_ref().or(bare.as_ref()) else { continue };
                    heard_at = Instant::now();
                    if available != Some(true) {
                        for id in ctx.known_devices() {
                            ctx.set_availability(&id, true);
                        }
                        available = Some(true);
                    }
                    for (native, key, value) in model::readings(current, &heard.params) {
                        ctx.set_state(&ctx.device_id(&native), &key, value);
                    }
                }
                _ => {}
            },
            () = tokio::time::sleep_until(deadline), if available != Some(false) => {
                tracing::warn!(instance = %ctx.instance(), silent_s = silent.as_secs(), "sleeping shelly silent: not available");
                for id in ctx.known_devices() {
                    ctx.set_availability(&id, false);
                }
                available = Some(false);
            },
            command = ctx.next_command() => {
                let Some(command) = command else { return Ok(()) };
                command.reply(Err(moli_i18n::tr!("pilotes.shelly.endormi_lecture_seule")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            "{}/../../integrations/shelly/fixtures/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(path).unwrap()
    }

    #[test]
    fn a_full_status_says_who_sent_it_and_how_often_it_wakes() {
        let h = heard(&fixture("floodg4-notify-full-status.json")).unwrap();
        assert!(h.full);
        assert_eq!(h.mac.as_deref(), Some("aabbccddee03"));
        assert_eq!(
            silence(&h.params),
            Some(Duration::from_secs(2 * 43_200 + 3600))
        );
    }

    #[test]
    fn a_change_is_heard_and_the_rest_is_not() {
        let alarms: Json = serde_json::from_slice(&fixture("floodg4-notify-alarm.json")).unwrap();
        let payload = serde_json::to_vec(&alarms[0]).unwrap();
        let h = heard(&payload).unwrap();
        assert!(!h.full);
        assert_eq!(h.params["flood:0"]["alarm"], Json::Bool(true));
        assert_eq!(silence(&h.params), None);
        // An event, a reply, a sender without a MAC, garbage.
        assert!(heard(br#"{"src":"x","method":"NotifyEvent","params":{}}"#).is_none());
        assert!(heard(br#"{"id":1,"src":"x","result":{}}"#).is_none());
        assert_eq!(
            heard(br#"{"src":"pompe","method":"NotifyStatus","params":{}}"#)
                .unwrap()
                .mac,
            None
        );
        assert!(heard(b"false").is_none());
    }

    #[test]
    fn the_options_name_the_broker_and_the_prefix() {
        let m: Mqtt = serde_json::from_value(serde_json::json!({
            "host": "192.0.2.58",
            "topic_prefix": "shellyfloodg4-aabbccddee03",
            "username": "moli",
        }))
        .unwrap();
        assert_eq!(m.port, 1883);
        assert!(
            serde_json::from_value::<Mqtt>(serde_json::json!({
                "host": "192.0.2.58",
                "topic_prefix": "p",
                "password": "jamais ici",
            }))
            .is_err()
        );
    }
}
