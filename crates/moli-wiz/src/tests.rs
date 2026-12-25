//! The orders a model takes, and the driver entire against fake devices on
//! 127.0.0.1 (one port each): what reaches the hub, and what reaches the
//! devices. MAC addresses are made up (02:00:00:00:00:0x).

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moli_core::{InstanceId, Origin, PointId, Value};
use moli_runtime::{Hub, HubOptions, spawn_driver};
use serde_json::{Value as Json, json};
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;

use super::Wiz;
use crate::bulb::Caps;
use crate::proto::{self, Order, Rgb};

fn config(toml: &str) -> anyhow::Result<Wiz> {
    Wiz::new(toml::from_str(toml)?)
}

#[test]
fn options_are_checked() {
    let wiz = config("").unwrap();
    assert!(wiz.broadcast.is_some() && wiz.hosts.is_empty());
    assert_eq!(wiz.poll, Duration::from_secs(5));
    let wiz = config("hosts = [\" 192.168.77.10 \"]\ndiscovery = false").unwrap();
    assert_eq!(
        wiz.hosts,
        [SocketAddrV4::new(
            Ipv4Addr::new(192, 168, 77, 10),
            proto::PORT
        )]
    );
    assert!(wiz.broadcast.is_none());
    assert!(config("discovery = false").is_err());
    assert!(config(r#"hosts = ["lampe.local"]"#).is_err());
    assert!(config("poll_secs = 0").is_err());
    assert!(config("poll_secs = 3601").is_err());
    assert!(config("colour = true").is_err());
}

const COLOUR: Caps = Caps {
    dimming: true,
    kelvin: Some((2200, 6500)),
    color: true,
};
const PLUG: Caps = Caps {
    dimming: false,
    kelvin: None,
    color: false,
};

#[test]
fn commands_become_orders_within_what_the_lamp_takes() {
    let order = |key: &str, value: Value| COLOUR.order(key, &value);
    assert_eq!(order("on", Value::Bool(false)), Ok(Order::Power(false)));
    assert_eq!(
        order("brightness", Value::Int(40)),
        Ok(Order::Brightness(40))
    );
    assert_eq!(
        order("brightness", Value::Int(1)),
        Ok(Order::Brightness(10))
    );
    assert_eq!(
        order("brightness", Value::Int(250)),
        Ok(Order::Brightness(100))
    );
    assert_eq!(
        order("color_temp", Value::Int(4000)),
        Ok(Order::White(4000))
    );
    assert_eq!(order("color_temp", Value::Int(900)), Ok(Order::White(2200)));
    assert_eq!(
        order("color_temp", Value::Int(9000)),
        Ok(Order::White(6500))
    );
    assert_eq!(
        order("color", Value::from("#800000")),
        Ok(Order::Color(Rgb { r: 255, g: 0, b: 0 }))
    );
    for (key, value) in [
        ("on", Value::Int(1)),
        ("brightness", Value::from("fort")),
        ("color", Value::from("rouge")),
        ("color", Value::Int(3)),
        ("rssi", Value::Int(-50)),
    ] {
        assert!(COLOUR.order(key, &value).is_err(), "{key}");
    }
}

#[test]
fn a_plug_only_switches() {
    assert!(PLUG.order("on", &Value::Bool(true)).is_ok());
    assert!(PLUG.order("brightness", &Value::Int(40)).is_err());
    assert!(PLUG.order("color_temp", &Value::Int(4000)).is_err());
    assert!(PLUG.order("color", &Value::from("#ff0000")).is_err());
}

// ---- fake devices --------------------------------------------------------------------

const ONE: &str = "020000000001";
const TWO: &str = "020000000002";

/// How a fake device behaves; the test changes it as it goes.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // one switch per behaviour tested
struct Fake {
    mac: String,
    module: Option<&'static str>,
    /// What `getModelConfig` and `getUserConfig` give, or an error.
    model: Option<Json>,
    user: Option<Json>,
    /// The light's state, as `getPilot` gives it.
    pilot: Json,
    /// Answers nothing at all.
    silent: bool,
    /// `setPilot`s to leave unanswered (carried out all the same).
    lost: u32,
    /// `getSystemConfig`s to leave unanswered.
    system_lost: u32,
    /// Refuses every order with this code.
    refuses: Option<i64>,
    /// What it says of every order instead of `success: true`.
    says: Option<Json>,
    /// Does not answer `getModelConfig`, not even with an error.
    model_silent: bool,
    /// Copies of each `getPilot` it misses before it hears one.
    hard_of_hearing: usize,
    /// The number of the last `getPilot`, and its copies so far.
    copies: (u64, usize),
    /// `getPilot`s it heard only because they were repeated.
    insisted: usize,
    /// Answers from another port.
    elsewhere: bool,
    /// Answers with another number than the one asked.
    wrong_id: bool,
    /// Every message received: method and parameters.
    seen: Vec<(String, Json)>,
}

impl Fake {
    fn new(mac: &str) -> Self {
        Self {
            mac: mac.into(),
            module: Some("ESP24_SHRGBC_01"),
            model: Some(json!({ "cctRange": [2200, 2700, 6500, 6500] })),
            user: None,
            pilot: json!({ "rssi": -49, "state": true, "sceneId": 0, "temp": 4000, "dimming": 100 }),
            silent: false,
            lost: 0,
            system_lost: 0,
            refuses: None,
            says: None,
            model_silent: false,
            hard_of_hearing: 0,
            copies: (0, 0),
            insisted: 0,
            elsewhere: false,
            wrong_id: false,
            seen: Vec::new(),
        }
    }

    /// A real lamp's answers.
    fn real(fixture: &str) -> Self {
        let real: Json = serde_json::from_str(fixture).unwrap();
        let mut fake = Self::new(real["getPilot"]["result"]["mac"].as_str().unwrap());
        fake.pilot = real["getPilot"]["result"].clone();
        fake.model = Some(real["getModelConfig"]["result"].clone());
        fake.module = Some(
            real["getSystemConfig"]["result"]["moduleName"]
                .as_str()
                .unwrap()
                .to_owned()
                .leak(),
        );
        fake
    }

    /// Its answer to a message, `None` for silence.
    fn answer(&mut self, message: &Json) -> Option<Json> {
        let method = message["method"].as_str().unwrap().to_owned();
        self.seen.push((method.clone(), message["params"].clone()));
        if self.silent {
            return None;
        }
        let unknown = json!({ "code": -32601, "message": "Method not found" });
        let outcome = match method.as_str() {
            proto::GET_PILOT => {
                let id = message["id"].as_u64().unwrap();
                self.copies = if self.copies.0 == id {
                    (id, self.copies.1 + 1)
                } else {
                    (id, 1)
                };
                if self.copies.1 <= self.hard_of_hearing {
                    return None;
                }
                self.insisted += usize::from(self.hard_of_hearing > 0);
                let mut pilot = self.pilot.clone();
                pilot["mac"] = json!(self.mac);
                Ok(pilot)
            }
            proto::GET_SYSTEM => {
                if self.system_lost > 0 {
                    self.system_lost -= 1;
                    return None;
                }
                let mut system = json!({ "mac": self.mac, "fwVersion": "1.39.4" });
                if let Some(module) = self.module {
                    system["moduleName"] = json!(module);
                }
                Ok(system)
            }
            proto::GET_MODEL if self.model_silent => return None,
            proto::GET_MODEL => self.model.clone().ok_or(unknown),
            proto::GET_USER => self.user.clone().ok_or(unknown),
            proto::SET_PILOT => {
                if let Some(code) = self.refuses {
                    Err(json!({ "code": code, "message": "Invalid params" }))
                } else if let Some(says) = &self.says {
                    Ok(says.clone())
                } else {
                    self.set(&message["params"]);
                    if self.lost > 0 {
                        self.lost -= 1;
                        return None;
                    }
                    Ok(json!({ "mac": self.mac, "success": true }))
                }
            }
            _ => Err(unknown),
        };
        let id = message["id"].as_u64().unwrap() + u64::from(self.wrong_id);
        Some(match outcome {
            Ok(result) => json!({ "method": method, "id": id, "env": "pro", "result": result }),
            Err(error) => json!({ "method": method, "id": id, "env": "pro", "error": error }),
        })
    }

    /// As a lamp does: a white replaces a colour, and the other way round.
    fn set(&mut self, params: &Json) {
        let pilot = self.pilot.as_object_mut().unwrap();
        let params = params.as_object().unwrap();
        if params.contains_key("temp") {
            for key in ["r", "g", "b", "c", "w"] {
                pilot.remove(key);
            }
        }
        if params.contains_key("r") {
            pilot.remove("temp");
        }
        for (key, value) in params {
            pilot.insert(key.clone(), value.clone());
        }
    }
}

struct Running {
    at: SocketAddrV4,
    fake: Arc<Mutex<Fake>>,
    stop: CancellationToken,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Running {
    async fn start(fake: Fake) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let std::net::SocketAddr::V4(at) = socket.local_addr().unwrap() else {
            unreachable!()
        };
        let fake = Arc::new(Mutex::new(fake));
        let stop = CancellationToken::new();
        let (shared, done) = (fake.clone(), stop.clone());
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            loop {
                let (n, from) = tokio::select! {
                    () = done.cancelled() => return,
                    got = socket.recv_from(&mut buf) => match got {
                        Ok(got) => got,
                        Err(_) => continue,
                    },
                };
                let message: Json = serde_json::from_slice(&buf[..n]).unwrap();
                let (answer, elsewhere) = {
                    let mut fake = shared.lock().unwrap();
                    (fake.answer(&message), fake.elsewhere)
                };
                if let Some(answer) = answer {
                    let out = if elsewhere { &other } else { &socket };
                    let _ = out.send_to(answer.to_string().as_bytes(), from).await;
                }
            }
        });
        Self { at, fake, stop }
    }

    fn change(&self, change: impl FnOnce(&mut Fake)) {
        change(&mut self.fake.lock().unwrap());
    }

    /// The parameters of the orders it received.
    fn orders(&self) -> Vec<Json> {
        self.fake
            .lock()
            .unwrap()
            .seen
            .iter()
            .filter(|(method, _)| method == proto::SET_PILOT)
            .map(|(_, params)| params.clone())
            .collect()
    }

    fn asked(&self, method: &str) -> usize {
        self.fake
            .lock()
            .unwrap()
            .seen
            .iter()
            .filter(|(m, _)| m == method)
            .count()
    }
}

struct Driven {
    hub: Hub,
    cancel: CancellationToken,
}

impl Drop for Driven {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

const FIRST: &str = "wiz:020000000001";
const SECOND: &str = "wiz:020000000002";

/// The driver on these addresses, searching again every `search`.
fn drive(hosts: &[SocketAddrV4], search: Duration, max: usize) -> Driven {
    drive_with(HubOptions::default(), hosts, search, max)
}

fn drive_with(options: HubOptions, hosts: &[SocketAddrV4], search: Duration, max: usize) -> Driven {
    drive_polling(options, hosts, search, max, Duration::from_millis(200))
}

fn drive_polling(
    options: HubOptions,
    hosts: &[SocketAddrV4],
    search: Duration,
    max: usize,
    poll: Duration,
) -> Driven {
    drive_wiz(options, wiz(hosts, search, max, poll))
}

fn wiz(hosts: &[SocketAddrV4], search: Duration, max: usize, poll: Duration) -> Wiz {
    Wiz {
        hosts: hosts.to_vec(),
        broadcast: None,
        poll,
        search_missing: search,
        search_again: search,
        search_soon: search,
        max,
    }
}

fn drive_wiz(options: HubOptions, wiz: Wiz) -> Driven {
    let hub = Hub::new(options).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(&hub, InstanceId::from("wiz"), Arc::new(wiz), cancel.clone());
    Driven { hub, cancel }
}

const RARELY: Duration = Duration::from_secs(60);
const OFTEN: Duration = Duration::from_millis(500);

impl Driven {
    fn online(&self, id: &str) -> Option<bool> {
        self.hub
            .snapshot()
            .devices
            .iter()
            .find(|d| d.device.id.as_str() == id)
            .and_then(|d| d.online)
    }

    fn keys(&self, id: &str) -> Vec<String> {
        self.hub
            .snapshot()
            .devices
            .iter()
            .find(|d| d.device.id.as_str() == id)
            .map(|d| d.device.points.iter().map(|p| p.key.to_string()).collect())
            .unwrap_or_default()
    }

    fn value(&self, id: &str, key: &str) -> Option<Value> {
        self.hub
            .state(&PointId::from(format!("{id}/{key}")))
            .map(|s| s.value)
    }

    async fn set(&self, id: &str, key: &str, value: Value) -> Result<(), String> {
        self.hub
            .command(
                &PointId::from(format!("{id}/{key}")),
                value,
                Origin::Api,
                None,
            )
            .await
            .map(drop)
            .map_err(|e| format!("{e:?}"))
    }

    async fn until(&self, what: &str, ok: impl Fn(&Self) -> bool) {
        for _ in 0..400 {
            if ok(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("never: {what}");
    }

    async fn met(&self, id: &str) {
        self.until("online", |d| d.online(id) == Some(true)).await;
    }
}

async fn one(fake: Fake) -> (Running, Driven) {
    let running = Running::start(fake).await;
    let driven = drive(&[running.at], RARELY, 100);
    (running, driven)
}

// ---- the driver against them ---------------------------------------------------------

#[tokio::test]
async fn real_answers_become_a_device_and_its_values() {
    let white = Running::start(Fake::real(include_str!(
        "../../../integrations/wiz/fixtures/shrgbc.json"
    )))
    .await;
    let red = Running::start(Fake::real(include_str!(
        "../../../integrations/wiz/fixtures/shrgb.json"
    )))
    .await;
    let driven = drive(&[white.at, red.at], RARELY, 100);
    driven.met(FIRST).await;
    driven.met(SECOND).await;
    let keys = ["on", "brightness", "color_temp", "color", "rssi"];
    assert_eq!(driven.keys(FIRST), keys);
    assert_eq!(driven.keys(SECOND), keys);
    let view = driven.hub.snapshot().devices;
    let first = view.iter().find(|d| d.device.id.as_str() == FIRST).unwrap();
    assert_eq!(&*first.device.native_name, "WiZ 0001");
    assert_eq!(first.device.model.as_deref(), Some("ESP24_SHRGBC_01"));
    let whites = &first.device.points[2].kind;
    assert!(
        matches!(whites, moli_core::Kind::Numeric { min: Some(min), max: Some(max), .. }
            if (*min - 2200.0).abs() < 0.1 && (*max - 6500.0).abs() < 0.1),
        "{whites:?}"
    );

    assert_eq!(driven.value(FIRST, "on"), Some(Value::Bool(true)));
    assert_eq!(driven.value(FIRST, "color_temp"), Some(Value::Int(4000)));
    assert_eq!(driven.value(FIRST, "rssi"), Some(Value::Int(-49)));
    assert_eq!(driven.value(SECOND, "on"), Some(Value::Bool(false)));
    assert_eq!(driven.value(SECOND, "brightness"), Some(Value::Int(84)));
    assert_eq!(driven.value(SECOND, "color"), Some(Value::from("#ff0000")));
    // It shows a colour: no white temperature.
    assert_eq!(driven.value(SECOND, "color_temp"), Some(Value::Null));
    // Watching never writes.
    assert!(white.orders().is_empty() && red.orders().is_empty());
}

#[tokio::test]
async fn orders_reach_the_lamp_and_the_readings_agree() {
    let (lamp, driven) = one(Fake::new(ONE)).await;
    driven.met(FIRST).await;
    driven
        .set(FIRST, "color", Value::from("#00ff00"))
        .await
        .unwrap();
    assert_eq!(driven.value(FIRST, "color_temp"), Some(Value::Null));
    driven
        .set(FIRST, "color_temp", Value::Int(2700))
        .await
        .unwrap();
    driven
        .set(FIRST, "brightness", Value::Int(71))
        .await
        .unwrap();
    driven.set(FIRST, "on", Value::Bool(false)).await.unwrap();
    assert_eq!(
        lamp.orders(),
        [
            json!({ "state": true, "r": 0, "g": 255, "b": 0, "c": 0, "w": 0 }),
            json!({ "state": true, "temp": 2700 }),
            json!({ "state": true, "dimming": 71 }),
            json!({ "state": false }),
        ]
    );
    // Well after the fade: read back from the lamp.
    let asked = lamp.asked(proto::GET_PILOT);
    driven
        .until("read again", |_| lamp.asked(proto::GET_PILOT) > asked + 1)
        .await;
    assert_eq!(driven.value(FIRST, "on"), Some(Value::Bool(false)));
    assert_eq!(driven.value(FIRST, "color_temp"), Some(Value::Int(2700)));
    assert_eq!(driven.value(FIRST, "brightness"), Some(Value::Int(71)));
}

#[tokio::test]
async fn a_change_made_elsewhere_is_seen() {
    let (lamp, driven) = one(Fake::new(ONE)).await;
    driven.met(FIRST).await;
    lamp.change(|f| f.set(&json!({ "state": true, "r": 0, "g": 0, "b": 128, "dimming": 30 })));
    driven
        .until("blue", |d| {
            d.value(FIRST, "color") == Some(Value::from("#0000ff"))
        })
        .await;
    assert_eq!(driven.value(FIRST, "color_temp"), Some(Value::Null));
    assert_eq!(driven.value(FIRST, "brightness"), Some(Value::Int(30)));
}

/// Answers of a real lamp (ESP24_SHRGBC_01, firmware 1.39.4), which leaves
/// `mac` and `rssi` out while a scene plays.
#[tokio::test]
async fn a_scene_does_not_keep_the_last_white_or_colour() {
    let (lamp, driven) = one(Fake::new(ONE)).await;
    driven.met(FIRST).await;
    lamp.change(|f| f.set(&json!({ "r": 0, "g": 0, "b": 255 })));
    driven
        .until("blue", |d| {
            d.value(FIRST, "color") == Some(Value::from("#0000ff"))
        })
        .await;
    // Ocean: neither a white nor a colour.
    lamp.change(|f| {
        f.pilot = json!({ "state": true, "sceneId": 1, "speed": 100, "dimming": 100 });
    });
    driven
        .until("no colour", |d| {
            d.value(FIRST, "color") == Some(Value::Null)
        })
        .await;
    assert_eq!(driven.value(FIRST, "color_temp"), Some(Value::Null));
    // Warm White: a scene that says its white.
    lamp.change(|f| {
        f.pilot = json!({ "state": true, "sceneId": 11, "temp": 2700, "dimming": 100 });
    });
    driven
        .until("warm white", |d| {
            d.value(FIRST, "color_temp") == Some(Value::Int(2700))
        })
        .await;
    // Cozy, after it: the 2700 K do not stay.
    lamp.change(|f| f.pilot = json!({ "state": true, "sceneId": 6, "dimming": 100 }));
    driven
        .until("no white", |d| {
            d.value(FIRST, "color_temp") == Some(Value::Null)
        })
        .await;
}

#[tokio::test]
async fn a_lost_acknowledgement_is_asked_again() {
    let (lamp, driven) = one(Fake::new(ONE)).await;
    driven.met(FIRST).await;
    lamp.change(|f| f.lost = 1);
    driven
        .set(FIRST, "brightness", Value::Int(40))
        .await
        .unwrap();
    assert_eq!(lamp.orders().len(), 2);
}

#[tokio::test]
async fn a_refusal_is_not_a_success_and_says_what_to_do() {
    let (lamp, driven) = one(Fake::new(ONE)).await;
    driven.met(FIRST).await;
    lamp.change(|f| f.refuses = Some(proto::INVALID_PARAMS));
    let refused = driven
        .set(FIRST, "on", Value::Bool(false))
        .await
        .unwrap_err();
    assert!(refused.contains("WiZ"), "{refused}");
    // A refusal is an answer: neither the driver nor, by this kind of
    // error, the hub sends the order again.
    assert!(refused.starts_with("DriverRefused"), "{refused}");
    assert_eq!(lamp.orders().len(), 1);
    // Only a plain yes is one.
    for says in [
        json!({ "success": false }),
        json!({ "success": "true" }),
        json!({}),
    ] {
        lamp.change(|f| {
            f.refuses = None;
            f.says = Some(says.clone());
        });
        let refused = driven
            .set(FIRST, "on", Value::Bool(false))
            .await
            .unwrap_err();
        assert!(refused.starts_with("DriverRefused"), "{says}: {refused}");
        assert_eq!(driven.value(FIRST, "on"), Some(Value::Bool(true)));
    }
}

#[tokio::test]
async fn nothing_is_sent_once_the_hub_no_longer_waits() {
    let lamp = Running::start(Fake::new(ONE)).await;
    let options = HubOptions {
        command_timeout: Duration::from_millis(900),
        ..HubOptions::default()
    };
    let driven = drive_with(options, &[lamp.at], RARELY, 100);
    driven.met(FIRST).await;
    lamp.change(|f| f.silent = true);
    let late = driven
        .set(FIRST, "brightness", Value::Int(40))
        .await
        .unwrap_err();
    // The driver answers before the hub gives up.
    assert!(late.starts_with("Driver("), "{late}");
    let sent = lamp.orders().len();
    // One if it waited behind a reading.
    assert!((1..=2).contains(&sent), "{sent}");
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(lamp.orders().len(), sent);
}

#[tokio::test]
async fn what_the_module_is_decides_the_points() {
    let device = |mac: &str, module, pilot| {
        let mut fake = Fake::new(mac);
        fake.module = module;
        fake.pilot = pilot;
        fake
    };
    let lit = json!({ "state": true, "dimming": 50, "temp": 2700 });
    let fakes = [
        (
            device("020000000011", Some("ESP01_SHTW1C_31"), lit.clone()),
            vec!["on", "brightness", "color_temp", "rssi"],
        ),
        (
            device("020000000012", Some("ESP01_SHDW_01"), lit.clone()),
            vec!["on", "brightness", "rssi"],
        ),
        (
            device(
                "020000000013",
                Some("ESP10_SOCKET_06"),
                json!({ "state": true }),
            ),
            vec!["on", "rssi"],
        ),
        (
            device("020000000014", None, lit),
            vec!["on", "brightness", "rssi"],
        ),
    ];
    let mut running = Vec::new();
    for (fake, _) in &fakes {
        running.push(Running::start(fake.clone()).await);
    }
    let hosts: Vec<_> = running.iter().map(|r| r.at).collect();
    let driven = drive(&hosts, RARELY, 100);
    for (fake, keys) in &fakes {
        let id = format!("wiz:{}", fake.mac);
        driven.met(&id).await;
        assert_eq!(driven.keys(&id), *keys, "{:?}", fake.module);
    }
}

#[tokio::test]
async fn an_older_firmware_gives_its_whites_another_way() {
    let mut fake = Fake::new(ONE);
    fake.model = None;
    fake.user = Some(json!({ "whiteRange": [2700, 6500], "extRange": [2500, 6000] }));
    let (_lamp, driven) = one(fake).await;
    driven.met(FIRST).await;
    // Out of the lamp's range: the hub refuses it.
    assert!(
        driven
            .set(FIRST, "color_temp", Value::Int(2400))
            .await
            .is_err()
    );
    assert!(
        driven
            .set(FIRST, "color_temp", Value::Int(2500))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_firmware_silent_on_the_newer_question_is_asked_the_older_one() {
    let mut fake = Fake::new(ONE);
    fake.model_silent = true;
    fake.user = Some(json!({ "extRange": [2500, 6000] }));
    let lamp = Running::start(fake).await;
    let driven = drive(&[lamp.at], OFTEN, 100);
    driven.met(FIRST).await;
    driven
        .until("its own whites", |d| {
            d.hub.snapshot().devices.iter().any(|d| {
                d.device.points.iter().any(|p| {
                    matches!(p.kind, moli_core::Kind::Numeric { min: Some(min), .. }
                        if (min - 2500.0).abs() < 0.1)
                })
            })
        })
        .await;
}

#[tokio::test]
async fn a_module_learnt_late_completes_the_lamp() {
    let mut fake = Fake::new(ONE);
    // Every resend of the first question.
    fake.system_lost = 4;
    let lamp = Running::start(fake).await;
    let driven = drive(&[lamp.at], OFTEN, 100);
    driven.met(FIRST).await;
    assert_eq!(driven.keys(FIRST), ["on", "brightness", "rssi"]);
    driven.until("complete", |d| d.keys(FIRST).len() == 5).await;
}

#[tokio::test]
async fn answers_from_elsewhere_or_to_another_question_do_not_count() {
    let mut elsewhere = Fake::new(ONE);
    elsewhere.elsewhere = true;
    let mut wrong = Fake::new(TWO);
    wrong.wrong_id = true;
    let (a, b) = (Running::start(elsewhere).await, Running::start(wrong).await);
    let driven = drive(&[a.at, b.at], OFTEN, 100);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(a.asked(proto::GET_PILOT) > 0 && b.asked(proto::GET_PILOT) > 0);
    assert_eq!(driven.online(FIRST), None);
    assert_eq!(driven.online(SECOND), None);
}

#[tokio::test]
async fn a_silent_lamp_goes_offline_refuses_orders_and_comes_back() {
    let (lamp, driven) = one(Fake::new(ONE)).await;
    driven.met(FIRST).await;
    lamp.change(|f| f.silent = true);
    driven
        .until("offline", |d| d.online(FIRST) == Some(false))
        .await;
    // Its last values stay; the driver keeps no order for later.
    assert_eq!(driven.value(FIRST, "on"), Some(Value::Bool(true)));
    assert!(driven.set(FIRST, "on", Value::Bool(false)).await.is_err());
    lamp.change(|f| f.silent = false);
    driven.met(FIRST).await;
    assert!(lamp.orders().is_empty());
}

#[tokio::test]
async fn a_search_that_hears_an_offline_lamp_brings_it_back() {
    let lamp = Running::start(Fake::new(ONE)).await;
    let poll = Duration::from_millis(1500);
    let driven = drive_polling(HubOptions::default(), &[lamp.at], OFTEN, 100, poll);
    driven.met(FIRST).await;
    lamp.change(|f| f.silent = true);
    driven
        .until("offline", |d| d.online(FIRST) == Some(false))
        .await;
    lamp.change(|f| f.silent = false);
    // Its next turn among the polls is at least 3 polls (4.5 s) away.
    let back = tokio::time::timeout(Duration::from_millis(3800), driven.met(FIRST)).await;
    assert!(back.is_ok(), "only a poll would bring it back");
}

#[tokio::test]
async fn a_lamp_the_first_search_missed_is_met_soon_after() {
    let heard = Running::start(Fake::new(ONE)).await;
    let mut deaf = Fake::new(TWO);
    deaf.silent = true;
    let missed = Running::start(deaf).await;
    let mut wiz = wiz(
        &[heard.at, missed.at],
        RARELY,
        100,
        Duration::from_millis(200),
    );
    wiz.search_soon = Duration::from_millis(100);
    let driven = drive_wiz(HubOptions::default(), wiz);
    driven.met(FIRST).await;
    assert_eq!(driven.online(SECOND), None);
    missed.change(|f| f.silent = false);
    // The usual search is a minute away.
    driven.met(SECOND).await;
}

#[tokio::test]
async fn a_lamp_is_followed_to_a_new_address_only_once_silent() {
    let old = Running::start(Fake::new(ONE)).await;
    let mut there = Fake::new(ONE);
    there.silent = true;
    there.pilot["dimming"] = json!(33);
    let new = Running::start(there).await;
    let driven = drive(&[old.at, new.at], OFTEN, 100);
    driven.met(FIRST).await;
    // Another device claims its MAC while it hears badly: it misses the
    // searches (two copies) and the polls (one), so only the claim is
    // heard; but it answers when asked insistently, and that is enough.
    old.change(|f| f.hard_of_hearing = 2);
    new.change(|f| f.silent = false);
    driven
        .until("challenged twice", |d| {
            assert_ne!(d.value(FIRST, "brightness"), Some(Value::Int(33)));
            old.fake.lock().unwrap().insisted >= 2
        })
        .await;
    assert_eq!(driven.online(FIRST), Some(true));
    // It has really moved.
    old.change(|f| f.silent = true);
    driven
        .until("followed", |d| {
            d.online(FIRST) == Some(true) && d.value(FIRST, "brightness") == Some(Value::Int(33))
        })
        .await;
    driven.set(FIRST, "on", Value::Bool(false)).await.unwrap();
    assert_eq!((old.orders().len(), new.orders().len()), (0, 1));
}

#[test]
fn a_device_has_one_move_waiting_at_most() {
    let mut bulbs = super::Bulbs {
        by_id: std::collections::HashMap::new(),
        jobs: std::collections::VecDeque::new(),
        full: false,
        max: 100,
        failed: std::collections::HashMap::new(),
        retry_after: RARELY,
    };
    let at = |n| SocketAddrV4::new(Ipv4Addr::new(192, 168, 77, n), proto::PORT);
    for n in 1..50 {
        bulbs.queue(super::Job::Move(FIRST.into(), at(n)));
        bulbs.queue(super::Job::Move(SECOND.into(), at(n)));
    }
    assert_eq!(
        bulbs.jobs,
        [
            super::Job::Move(FIRST.into(), at(49)),
            super::Job::Move(SECOND.into(), at(49)),
        ]
    );
}

#[tokio::test]
async fn an_instance_has_a_ceiling() {
    let (a, b) = (
        Running::start(Fake::new(ONE)).await,
        Running::start(Fake::new(TWO)).await,
    );
    let driven = drive(&[a.at, b.at], OFTEN, 1);
    driven.met(FIRST).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(driven.hub.snapshot().devices.len(), 1);
}
