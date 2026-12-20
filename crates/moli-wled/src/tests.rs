//! The options, and the driver entire against a fake controller on
//! 127.0.0.1: what reaches the hub, and what reaches the light.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use moli_core::{InstanceId, Origin, PointId, Value};
use moli_runtime::{Hub, HubOptions, spawn_driver};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::Wled;

const SI: &str = include_str!("../../../integrations/wled/fixtures/si.json");
const EFF: &str = include_str!("../../../integrations/wled/fixtures/eff.json");
const ID: &str = "lampe:aabbccddeeff";

fn config(toml: &str) -> anyhow::Result<Wled> {
    Wled::new(toml::from_str(toml)?)
}

#[test]
fn options_are_checked() {
    let wled = config(r#"host = " 192.168.77.10 ""#).unwrap();
    assert_eq!(
        (
            wled.config.host.as_str(),
            wled.config.port,
            wled.config.poll_secs
        ),
        ("192.168.77.10", 80, 5)
    );
    assert!(config(r#"host = "wled.local""#).is_ok());
    for bad in [
        "",
        r#"host = " ""#,
        r#"host = "192.168.77.10"
           mac = "aa:bb""#,
        r#"host = "192.168.77.10"
           poll_secs = 0"#,
        r#"host = "192.168.77.10"
           transition_ms = 60001"#,
        r#"host = "192.168.77.10"
           colour = true"#,
    ] {
        assert!(config(bad).is_err(), "{bad}");
    }
}

/// A fake controller's side of things.
struct Fake {
    si: Json,
    /// The orders it received.
    orders: Vec<Json>,
    /// Answers still to refuse with a 503.
    busy: u32,
    /// Takes connections and says nothing.
    silent: bool,
    /// Answers an order with `success` alone, as older versions do.
    terse: bool,
    /// Does not give its effects.
    mute: bool,
    /// Times its effects were asked for.
    asked: u32,
}

fn merge(into: &mut Json, change: &Json) {
    for (key, value) in change.as_object().unwrap() {
        if key == "seg" {
            for seg in value.as_array().unwrap() {
                let id = usize::try_from(seg["id"].as_u64().unwrap()).unwrap();
                merge(&mut into["seg"][id], seg);
            }
        } else if key != "v" && key != "tt" && key != "id" {
            into[key] = value.clone();
        }
    }
}

impl Fake {
    fn answer(&mut self, method: &str, path: &str, body: &[u8]) -> (u16, String) {
        if self.busy > 0 {
            self.busy -= 1;
            return (503, r#"{"error":3}"#.into());
        }
        match (method, path) {
            ("GET", "/json/si") => (200, self.si.to_string()),
            ("GET", "/json/eff") => {
                self.asked += 1;
                if self.mute {
                    (500, "{}".into())
                } else {
                    (200, EFF.into())
                }
            }
            ("POST", "/json/state") => {
                let order: Json = serde_json::from_slice(body).unwrap();
                merge(&mut self.si["state"], &order);
                self.orders.push(order);
                if self.terse {
                    (200, r#"{"success":true}"#.into())
                } else {
                    (200, self.si["state"].to_string())
                }
            }
            _ => (404, "{}".into()),
        }
    }
}

struct House {
    hub: Hub,
    fake: Arc<Mutex<Fake>>,
    cancel: CancellationToken,
}

impl Drop for House {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

async fn serve(listener: TcpListener, fake: Arc<Mutex<Fake>>) {
    loop {
        let (mut tcp, _) = listener.accept().await.unwrap();
        let fake = fake.clone();
        tokio::spawn(async move {
            let mut seen = Vec::new();
            let (head, length) = loop {
                let mut buf = [0u8; 2048];
                let n = tcp.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                seen.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&seen).into_owned();
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")?
                                .trim()
                                .parse()
                                .ok()
                        })
                        .unwrap_or(0);
                    if seen.len() >= end + 4 + length {
                        break (text[..end].to_owned(), end + 4);
                    }
                }
            };
            if fake.lock().unwrap().silent {
                tokio::time::sleep(Duration::from_secs(30)).await;
                return;
            }
            let mut words = head.split_whitespace();
            let (method, path) = (words.next().unwrap(), words.next().unwrap());
            let (status, body) = fake.lock().unwrap().answer(method, path, &seen[length..]);
            let _ = tcp
                .write_all(
                    format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
        });
    }
}

impl House {
    async fn start(options: &str, prepare: impl FnOnce(&mut Fake)) -> Self {
        Self::start_retrying(Duration::from_millis(200), options, prepare).await
    }

    async fn start_retrying(
        retry: Duration,
        options: &str,
        prepare: impl FnOnce(&mut Fake),
    ) -> Self {
        let mut fake = Fake {
            si: serde_json::from_str(SI).unwrap(),
            orders: Vec::new(),
            busy: 0,
            silent: false,
            terse: false,
            mute: false,
            asked: 0,
        };
        prepare(&mut fake);
        let fake = Arc::new(Mutex::new(fake));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve(listener, fake.clone()));
        let mut wled = config(&format!(
            "host = \"127.0.0.1\"\nport = {port}\npoll_secs = 1\n{options}"
        ))
        .unwrap();
        wled.retry = retry;
        let hub = Hub::new(HubOptions::default()).unwrap();
        let cancel = CancellationToken::new();
        spawn_driver(
            &hub,
            InstanceId::from("lampe"),
            Arc::new(wled),
            cancel.clone(),
        );
        Self { hub, fake, cancel }
    }

    fn online(&self) -> Option<bool> {
        self.hub
            .snapshot()
            .devices
            .iter()
            .find(|d| d.device.id.as_str() == ID)
            .and_then(|d| d.online)
    }

    fn value(&self, key: &str) -> Option<Value> {
        self.hub
            .state(&PointId::from(format!("{ID}/{key}")))
            .map(|s| s.value)
    }

    async fn set(&self, key: &str, value: Value) -> Result<(), String> {
        self.hub
            .command(
                &PointId::from(format!("{ID}/{key}")),
                value,
                Origin::Api,
                None,
            )
            .await
            .map(drop)
            .map_err(|e| format!("{e:?}"))
    }

    async fn until(&self, what: &str, ok: impl Fn(&Self) -> bool) {
        for _ in 0..600 {
            if ok(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("never: {what}");
    }
}

#[tokio::test]
async fn orders_reach_the_light_and_its_answer_is_published() {
    let house = House::start("transition_ms = 300", |_| {}).await;
    house.until("online", |h| h.online() == Some(true)).await;
    assert_eq!(house.value("brightness"), Some(Value::Int(75)));
    assert_eq!(house.value("effect"), Some(Value::from("Colorful")));

    house.set("color", Value::from("#0a141e")).await.unwrap();
    assert_eq!(house.value("color"), Some(Value::from("#0a141e")));
    // The colour asked is the colour shown: the effect stopped.
    assert_eq!(house.value("effect"), Some(Value::from("no_effect")));
    assert_eq!(
        house.fake.lock().unwrap().orders,
        [json!({ "on": true, "v": true, "tt": 3,
                 "seg": [{ "id": 0, "fx": 0, "col": [[10, 20, 30]] }] })]
    );
    house.set("on", Value::Bool(false)).await.unwrap();
    assert_eq!(house.value("on"), Some(Value::Bool(false)));
    // An unknown effect never leaves.
    assert!(house.set("effect", Value::from("RSVD")).await.is_err());
    assert_eq!(house.fake.lock().unwrap().orders.len(), 2);
}

#[tokio::test]
async fn the_moods_find_the_words_they_use() {
    let house = House::start("", |_| {}).await;
    house.until("online", |h| h.online() == Some(true)).await;
    for (word, number) in [
        ("no_effect", 0),
        ("candle", 88),
        ("fire", 66),
        ("flame", 45),
    ] {
        house.set("effect", Value::from(word)).await.unwrap();
        assert_eq!(house.value("effect"), Some(Value::from(word)));
        let order = house.fake.lock().unwrap().orders.last().cloned();
        assert_eq!(order.unwrap()["seg"][0]["fx"], number, "{word}");
    }
}

#[tokio::test]
async fn effects_not_given_are_asked_for_later_then_published() {
    let house = House::start_retrying(Duration::from_secs(3), "", |fake| fake.mute = true).await;
    house.until("online", |h| h.online() == Some(true)).await;
    // Read again every second, the light works; its effects can wait.
    house.fake.lock().unwrap().si["state"]["bri"] = json!(255);
    house
        .until("read again", |h| {
            h.value("brightness") == Some(Value::Int(100))
        })
        .await;
    assert_eq!(house.fake.lock().unwrap().asked, 1);
    assert!(house.set("effect", Value::from("candle")).await.is_err());
    house.fake.lock().unwrap().mute = false;
    house
        .until("effects", |h| h.value("effect").is_some())
        .await;
    assert_eq!(house.fake.lock().unwrap().asked, 2);
    house.set("effect", Value::from("candle")).await.unwrap();
}

#[tokio::test]
async fn a_change_made_elsewhere_and_a_new_name_are_seen() {
    let house = House::start("", |_| {}).await;
    house.until("online", |h| h.online() == Some(true)).await;
    {
        let mut fake = house.fake.lock().unwrap();
        fake.si["state"]["bri"] = json!(255);
        fake.si["info"]["name"] = json!("Étagère");
    }
    house
        .until("read again", |h| {
            h.value("brightness") == Some(Value::Int(100))
        })
        .await;
    let view = house.hub.snapshot().devices.pop().unwrap();
    assert_eq!(&*view.device.native_name, "Étagère");
}

#[tokio::test]
async fn a_busy_controller_is_asked_again_and_an_older_one_read_back() {
    let house = House::start("", |fake| {
        fake.busy = 1;
        fake.terse = true;
    })
    .await;
    house.until("online", |h| h.online() == Some(true)).await;
    house.set("brightness", Value::Int(40)).await.unwrap();
    assert_eq!(house.value("brightness"), Some(Value::Int(40)));
}

#[tokio::test]
async fn a_silent_controller_goes_offline_and_comes_back() {
    let house = House::start("", |_| {}).await;
    house.until("online", |h| h.online() == Some(true)).await;
    house.fake.lock().unwrap().silent = true;
    // An order fails rather than being believed.
    assert!(house.set("on", Value::Bool(false)).await.is_err());
    assert_eq!(house.value("on"), Some(Value::Bool(true)));
    house.until("offline", |h| h.online() == Some(false)).await;
    house.fake.lock().unwrap().silent = false;
    house.until("back", |h| h.online() == Some(true)).await;
}

#[tokio::test]
async fn another_controller_at_this_address_is_not_taken() {
    let house = House::start("mac = \"02:00:00:00:00:01\"", |_| {}).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(house.hub.snapshot().devices.is_empty());
}
