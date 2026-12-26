//! The driver entire, through the hub, against a made-up BlueZ at the other
//! end of a socket. The answers of its lamps are those of a real one
//! (LCA007, firmware 1.163.1); addresses are made up.

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt as _;
use moli_core::{DriverStatus, InstanceId, Kind, Origin, PointId, Value};
use moli_runtime::{BoxFuture, Driver, DriverCtx, Hub, HubOptions, spawn_driver};
use tokio_util::sync::CancellationToken;
use zbus::{Connection, Guid, Message, MessageStream, ObjectPath, Variant, message::Type};

use super::{Bluez, Config};
use crate::proto;

const FIXTURE: &str = include_str!("../../../integrations/hue-bt/fixtures/lca007.toml");
const ONE: &str = "/org/bluez/hci0/dev_02_00_00_00_00_01";
const TWO: &str = "/org/bluez/hci0/dev_02_00_00_00_00_02";
const FIRST: &str = "hue-bt:020000000001";
const SECOND: &str = "hue-bt:020000000002";

/// The real answers, by characteristic.
fn real() -> HashMap<String, Vec<u8>> {
    let bytes: HashMap<String, Vec<u8>> = toml::from_str(FIXTURE).unwrap();
    [
        ("model", proto::MODEL),
        ("abilities", proto::ABILITIES),
        ("state", proto::STATE),
        ("brightness", proto::BRIGHTNESS),
        ("white", proto::WHITE),
        ("color", proto::COLOR),
    ]
    .map(|(name, uuid)| (uuid.to_owned(), bytes[name].clone()))
    .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// The link is lost as soon as its state is read, once.
    Drops,
    /// Its state is changed elsewhere as soon as it is read, once.
    Changes,
    /// The same, as soon as it has taken an order.
    Contradicts,
    /// It takes an order after a second only.
    Slow,
    /// Another level is reported just before it takes an order.
    Dims,
    /// Writes are taken and never answered.
    Silent,
}

struct Fake {
    paired: bool,
    connected: bool,
    /// How many times it was asked whether its services are known.
    asked: u32,
    subscribed: bool,
    values: HashMap<String, Vec<u8>>,
    /// `Connect`s refused first, each after a connection that fails.
    refusals: u32,
    connects: u32,
    fault: Option<Fault>,
    written: Vec<Vec<u8>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            paired: true,
            connected: false,
            asked: 0,
            subscribed: false,
            values: real(),
            refusals: 0,
            connects: 0,
            fault: None,
            written: Vec::new(),
        }
    }

    fn property(&mut self, key: &str) -> bool {
        match key {
            "Connected" => self.connected,
            // Not at the first time of asking.
            "ServicesResolved" => {
                self.asked += 1;
                self.connected && self.asked > 1
            }
            other => panic!("{other} is not a property this driver reads"),
        }
    }
}

/// A made-up BlueZ, and the driver on it.
struct House {
    bus: Connection,
    lamps: Arc<Mutex<HashMap<&'static str, Fake>>>,
    bluez: Connection,
    hub: Hub,
    cancel: CancellationToken,
}

impl Drop for House {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The driver on a connection of its own.
struct On(Connection);

impl Driver for On {
    fn kind(&self) -> &'static str {
        "hue-bt"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(super::run(Bluez(self.0.clone()), ctx))
    }
}

/// `<lamp>/<characteristic>`, as an object.
fn at(lamp: &str, uuid: &str) -> String {
    format!("{lamp}/service003f/char{}", uuid.replace('-', ""))
}

async fn announce(bluez: &Connection, path: &str, interface: &str, key: &str, value: Variant<'_>) {
    let changed = HashMap::from([(key, value)]);
    let body = (interface, changed, Vec::<&str>::new());
    let properties = "org.freedesktop.DBus.Properties";
    bluez
        .emit_signal(None::<&str>, path, properties, "PropertiesChanged", &body)
        .await
        .unwrap();
}

async fn link(bluez: &Connection, lamp: &str, connected: bool) {
    let value = Variant::from(connected);
    announce(bluez, lamp, "org.bluez.Device1", "Connected", value).await;
}

async fn report(bluez: &Connection, lamp: &str, state: &[u8]) {
    let interface = "org.bluez.GattCharacteristic1";
    let value = Variant::from(state.to_vec());
    announce(bluez, &at(lamp, proto::STATE), interface, "Value", value).await;
}

type Objects<'a> = HashMap<ObjectPath<'a>, HashMap<&'a str, HashMap<&'a str, Variant<'a>>>>;

fn objects(lamps: &HashMap<&'static str, Fake>) -> Objects<'static> {
    let mut out = Objects::new();
    for (path, fake) in lamps {
        let address = path[path.len() - 17..].replace('_', ":");
        let device = HashMap::from([
            ("Address", Variant::from(address)),
            ("Alias", Variant::from("Lampe")),
            ("Paired", Variant::from(fake.paired)),
            ("UUIDs", Variant::from(vec![proto::HUE.to_owned()])),
        ]);
        out.insert(
            ObjectPath::try_from(*path).unwrap(),
            HashMap::from([("org.bluez.Device1", device)]),
        );
        // What it has is listed once its services are known.
        for uuid in fake.values.keys().filter(|_| fake.asked > 1) {
            let value = HashMap::from([("UUID", Variant::from(uuid.clone()))]);
            out.insert(
                ObjectPath::try_from(at(path, uuid)).unwrap(),
                HashMap::from([("org.bluez.GattCharacteristic1", value)]),
            );
        }
    }
    // A neighbour's headset, not paired and not a lamp.
    let other = HashMap::from([("Address", Variant::from("02:00:00:00:00:99"))]);
    out.insert(
        ObjectPath::try_from("/org/bluez/hci0/dev_02_00_00_00_00_99").unwrap(),
        HashMap::from([("org.bluez.Device1", other)]),
    );
    out
}

/// Ends a write.
async fn take(bluez: &Connection, lamp: &str, write: &Message, fault: Option<Fault>) {
    if fault == Some(Fault::Silent) {
        return;
    }
    if fault == Some(Fault::Slow) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    if fault == Some(Fault::Dims) {
        report(bluez, lamp, &[1, 1, 0, 2, 1, 254]).await;
    }
    bluez.reply(&write.header(), &()).await.unwrap();
    if fault == Some(Fault::Contradicts) {
        report(bluez, lamp, &[1, 1, 0]).await;
    }
}

/// Answers one call as BlueZ does.
async fn answer(bluez: &Connection, lamps: &Mutex<HashMap<&'static str, Fake>>, message: &Message) {
    let header = message.header();
    let path = header.path().unwrap().to_string();
    let member = header.member().unwrap().to_string();
    if member == "GetManagedObjects" {
        let objects = objects(&lamps.lock().unwrap());
        bluez.reply(&header, &objects).await.unwrap();
        return;
    }
    let lamp = [ONE, TWO]
        .into_iter()
        .find(|l| path.starts_with(l))
        .unwrap();
    let with = |f: &mut dyn FnMut(&mut Fake)| f(lamps.lock().unwrap().get_mut(lamp).unwrap());
    let failed = "org.bluez.Error.Failed";
    match member.as_str() {
        "Get" => {
            let body = message.body();
            let (interface, key): (&str, &str) = body.deserialize().unwrap();
            assert_eq!(interface, "org.bluez.Device1");
            let mut yes = false;
            with(&mut |l| yes = l.property(key));
            bluez.reply(&header, &Variant::from(yes)).await
        }
        "Connect" => {
            let mut refused = false;
            with(&mut |l| {
                l.connects += 1;
                refused = l.refusals > 0;
                l.refusals = l.refusals.saturating_sub(1);
                l.connected = !refused;
            });
            link(bluez, lamp, true).await;
            if refused {
                link(bluez, lamp, false).await;
                let why = "le-connection-abort-by-local";
                bluez.reply_error(&header, failed, &why).await
            } else {
                bluez.reply(&header, &()).await
            }
        }
        "StartNotify" => {
            let mut twice = false;
            with(&mut |l| twice = std::mem::replace(&mut l.subscribed, true));
            if twice {
                let error = "org.bluez.Error.InProgress";
                bluez.reply_error(&header, error, &"In Progress").await
            } else {
                bluez.reply(&header, &()).await
            }
        }
        "StopNotify" => {
            let mut had = false;
            with(&mut |l| had = std::mem::replace(&mut l.subscribed, false));
            if had {
                bluez.reply(&header, &()).await
            } else {
                bluez
                    .reply_error(&header, failed, &"No notify session")
                    .await
            }
        }
        "ReadValue" => {
            let mut value = Vec::new();
            let mut fault = None;
            with(&mut |l| {
                let found = l.values.iter().find(|(uuid, _)| at(lamp, uuid) == path);
                value.clone_from(found.unwrap().1);
                if path == at(lamp, proto::STATE) {
                    let once = |f: &mut Fault| matches!(f, Fault::Drops | Fault::Changes);
                    fault = l.fault.take_if(once);
                    l.connected &= fault != Some(Fault::Drops);
                }
            });
            bluez.reply(&header, &value).await.unwrap();
            match fault {
                Some(Fault::Drops) => link(bluez, lamp, false).await,
                Some(Fault::Changes) => report(bluez, lamp, &[1, 1, 1]).await,
                _ => {}
            }
            Ok(())
        }
        "WriteValue" => {
            assert_eq!(path, at(lamp, proto::STATE));
            let mut fault = None;
            with(&mut |l| {
                let (value, options): (Vec<u8>, HashMap<String, zbus::OwnedVariant>) =
                    message.body().deserialize().unwrap();
                // Else BlueZ does not wait for the lamp to acknowledge it.
                let kind = options["type"].downcast_ref::<String>();
                assert_eq!(kind.unwrap(), "request");
                l.written.push(value);
                fault = l.fault;
            });
            return take(bluez, lamp, message, fault).await;
        }
        other => panic!("{other} is not a call this driver makes"),
    }
    .unwrap();
}

impl House {
    async fn with(lamps: impl IntoIterator<Item = (&'static str, Fake)>) -> Self {
        let lamps = Arc::new(Mutex::new(HashMap::from_iter(lamps)));
        let (here, there) = UnixStream::pair().unwrap();
        here.set_nonblocking(true).unwrap();
        there.set_nonblocking(true).unwrap();
        let server = zbus::connection::Builder::unix_stream(there)
            .server(Guid::generate())
            .p2p()
            .build();
        let client = zbus::connection::Builder::unix_stream(here).p2p().build();
        let (bluez, bus) = tokio::try_join!(server, client).unwrap();
        let mut calls = MessageStream::from(&bluez);
        let (end, world) = (bluez.clone(), lamps.clone());
        tokio::spawn(async move {
            while let Some(Ok(message)) = calls.next().await {
                if message.message_type() == Type::MethodCall {
                    answer(&end, &world, &message).await;
                }
            }
        });
        let hub = Hub::new(HubOptions::default()).unwrap();
        let cancel = CancellationToken::new();
        let id = InstanceId::from("hue-bt");
        spawn_driver(&hub, id, Arc::new(On(bus.clone())), cancel.clone());
        Self {
            bus,
            lamps,
            bluez,
            hub,
            cancel,
        }
    }

    fn change<T>(&self, lamp: &str, f: impl FnOnce(&mut Fake) -> T) -> T {
        f(self.lamps.lock().unwrap().get_mut(lamp).unwrap())
    }

    fn online(&self, id: &str) -> Option<bool> {
        let devices = self.hub.snapshot().devices;
        let device = devices.iter().find(|d| d.device.id.as_str() == id);
        device.and_then(|d| d.online)
    }

    fn value(&self, id: &str, key: &str) -> Option<Value> {
        let point = PointId::from(format!("{id}/{key}"));
        self.hub.state(&point).map(|s| s.value)
    }

    async fn set(&self, id: &str, key: &str, value: Value) -> Result<(), String> {
        let point = PointId::from(format!("{id}/{key}"));
        let done = self.hub.command(&point, value, Origin::Api, None).await;
        done.map(drop).map_err(|e| format!("{e:?}"))
    }

    async fn until(&self, what: &str, ok: impl Fn(&Self) -> bool) {
        for _ in 0..400 {
            if ok(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never: {what}");
    }

    async fn met(&self, id: &str) {
        self.until("online", |h| h.online(id) == Some(true)).await;
    }

    async fn lose(&self, lamp: &str) {
        self.change(lamp, |l| l.connected = false);
        link(&self.bluez, lamp, false).await;
    }
}

#[test]
fn it_takes_no_option() {
    assert!(toml::from_str::<Config>("").is_ok());
    assert!(toml::from_str::<Config>("host = \"192.168.1.x\"").is_err());
}

#[tokio::test]
async fn a_real_lamp_becomes_a_device_and_its_values() {
    let house = House::with([(ONE, Fake::new())]).await;
    house.met(FIRST).await;
    let devices = house.hub.snapshot().devices;
    assert_eq!(devices.len(), 1);
    let device = &devices[0].device;
    assert_eq!(&*device.native_name, "Lampe");
    assert_eq!(device.model.as_deref(), Some("LCA007"));
    let keys: Vec<_> = device.points.iter().map(|p| &*p.key).collect();
    assert_eq!(keys, ["on", "brightness", "color_temp", "color"]);
    let Kind::Numeric { min, max, .. } = device.points[2].kind else {
        panic!("a white is a number");
    };
    assert_eq!((min, max), (Some(2000.0), Some(6536.0)));
    assert_eq!(house.value(FIRST, "on"), Some(Value::Bool(false)));
    assert_eq!(house.value(FIRST, "brightness"), Some(Value::Int(71)));
    assert_eq!(house.value(FIRST, "color_temp"), Some(Value::Int(2703)));
}

#[tokio::test]
async fn a_device_that_is_not_dimmed_has_no_brightness() {
    let mut plug = Fake::new();
    for uuid in [proto::BRIGHTNESS, proto::WHITE, proto::COLOR] {
        plug.values.remove(uuid);
    }
    let house = House::with([(ONE, plug)]).await;
    house.met(FIRST).await;
    let devices = house.hub.snapshot().devices;
    let keys: Vec<_> = devices[0].device.points.iter().map(|p| &*p.key).collect();
    assert_eq!(keys, ["on"]);
}

#[tokio::test]
async fn orders_reach_the_lamp_and_light_it() {
    let house = House::with([(ONE, Fake::new())]).await;
    house.met(FIRST).await;
    for (key, value, bytes) in [
        ("on", Value::Bool(true), vec![1, 1, 1]),
        ("brightness", Value::Int(50), vec![1, 1, 1, 2, 1, 127]),
        ("color_temp", Value::Int(4000), vec![1, 1, 1, 3, 2, 250, 0]),
        ("on", Value::Bool(false), vec![1, 1, 0]),
    ] {
        house.set(FIRST, key, value.clone()).await.unwrap();
        assert_eq!(house.value(FIRST, key), Some(value));
        assert_eq!(house.change(ONE, |l| l.written.pop()), Some(bytes));
    }
    house
        .set(FIRST, "color", Value::from("#ff0000"))
        .await
        .unwrap();
    assert_eq!(house.value(FIRST, "on"), Some(Value::Bool(true)));
    assert_eq!(house.value(FIRST, "color"), Some(Value::from("#ff0000")));
    assert_eq!(house.value(FIRST, "color_temp"), Some(Value::Null));
    assert!(house.set(FIRST, "color", Value::from("red")).await.is_err());
}

#[tokio::test]
async fn a_change_made_elsewhere_is_published_once_it_has_settled() {
    let house = House::with([(ONE, Fake::new())]).await;
    house.met(FIRST).await;
    // As the lamp said it when switched on: a level on the way, then its own.
    report(&house.bluez, ONE, &[1, 1, 1, 2, 1, 36, 3, 2, 114, 1]).await;
    let on = |h: &House| h.value(FIRST, "on") == Some(Value::Bool(true));
    house.until("on", on).await;
    assert_eq!(house.value(FIRST, "brightness"), Some(Value::Int(71)));
    tokio::time::sleep(Duration::from_millis(400)).await;
    report(&house.bluez, ONE, &[1, 1, 1, 2, 1, 254, 3, 2, 114, 1]).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(house.value(FIRST, "brightness"), Some(Value::Int(71)));
    let full = |h: &House| h.value(FIRST, "brightness") == Some(Value::Int(100));
    house.until("full", full).await;
}

#[tokio::test]
async fn a_connection_refused_at_first_is_tried_again() {
    let mut fake = Fake::new();
    fake.refusals = 2;
    let house = House::with([(ONE, fake)]).await;
    house.met(FIRST).await;
    assert_eq!(house.change(ONE, |l| l.connects), 3);
    // The losses announced on the way are not losses of this connection.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(house.online(FIRST), Some(true));
}

#[tokio::test]
async fn a_lamp_lost_refuses_orders_then_comes_back_as_it_is() {
    let house = House::with([(ONE, Fake::new())]).await;
    house.met(FIRST).await;
    let on = vec![1, 1, 1, 2, 1, 254, 3, 2, 114, 1];
    house.change(ONE, |l| l.values.insert(proto::STATE.to_owned(), on));
    house.lose(ONE).await;
    let gone = |h: &House| h.online(FIRST) == Some(false);
    house.until("offline", gone).await;
    assert!(house.set(FIRST, "on", Value::Bool(true)).await.is_err());
    house.met(FIRST).await;
    assert_eq!(house.value(FIRST, "brightness"), Some(Value::Int(100)));
    // The order refused was not kept for later.
    assert!(house.change(ONE, |l| l.written.is_empty()));
}

#[tokio::test]
async fn a_lamp_lost_once_read_is_joined_again() {
    let mut fake = Fake::new();
    fake.fault = Some(Fault::Drops);
    let house = House::with([(ONE, fake)]).await;
    house.met(FIRST).await;
    assert_eq!(house.change(ONE, |l| (l.connected, l.connects)), (true, 2));
}

#[tokio::test]
async fn what_the_lamp_says_last_wins_over_an_answer() {
    let on = |h: &House, on: bool| h.value(FIRST, "on") == Some(Value::Bool(on));
    let mut fake = Fake::new();
    fake.fault = Some(Fault::Changes);
    let house = House::with([(ONE, fake)]).await;
    house.met(FIRST).await;
    house.until("switched on elsewhere", |h| on(h, true)).await;

    house.change(ONE, |l| l.fault = Some(Fault::Contradicts));
    let _ = house.set(FIRST, "on", Value::Bool(true)).await;
    house
        .until("switched off elsewhere", |h| on(h, false))
        .await;

    // And an order wins over what was said before it was taken.
    house.change(ONE, |l| l.fault = Some(Fault::Dims));
    // Both arrive together, and either may be seen first: hence several.
    for _ in 0..20 {
        house.set(FIRST, "on", Value::Bool(true)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(on(&house, true));
    }
    let full = |h: &House| h.value(FIRST, "brightness") == Some(Value::Int(100));
    house.until("the level said before", full).await;
    assert!(on(&house, true));
}

#[tokio::test]
async fn a_level_on_the_way_is_not_published_while_an_order_waits() {
    let house = House::with([(ONE, Fake::new())]).await;
    house.met(FIRST).await;
    house.change(ONE, |l| l.fault = Some(Fault::Slow));
    let level = |h: &House| h.value(FIRST, "brightness");
    report(&house.bluez, ONE, &[1, 1, 1, 2, 1, 36]).await;
    house
        .until("heard", |h| h.value(FIRST, "on") == Some(Value::Bool(true)))
        .await;
    let order = house.set(FIRST, "on", Value::Bool(true));
    let meanwhile = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        report(&house.bluez, ONE, &[1, 1, 1, 2, 1, 254]).await;
        tokio::time::sleep(Duration::from_millis(750)).await;
        assert_eq!(level(&house), Some(Value::Int(71)));
    };
    tokio::join!(order, meanwhile).0.unwrap();
    house
        .until("full", |h| level(h) == Some(Value::Int(100)))
        .await;
}

#[tokio::test]
async fn a_lamp_is_met_once_paired_and_left_once_forgotten() {
    let mut fake = Fake::new();
    fake.paired = false;
    let house = House::with([(ONE, fake), (TWO, Fake::new())]).await;
    house.met(SECOND).await;
    assert_eq!(house.online(FIRST), None);
    house.change(ONE, |l| l.paired = true);
    a_minute_later().await;
    house.met(FIRST).await;
    house.change(ONE, |l| l.paired = false);
    a_minute_later().await;
    house
        .until("gone", |h| h.online(FIRST) == Some(false))
        .await;
    assert_eq!(house.online(SECOND), Some(true));
}

async fn a_minute_later() {
    tokio::time::pause();
    tokio::time::advance(super::REFRESH).await;
    tokio::time::resume();
}

#[tokio::test]
async fn a_lamp_that_talks_without_end_does_not_fill_the_memory() {
    let house = House::with([(ONE, Fake::new())]).await;
    house.met(FIRST).await;
    house.change(ONE, |l| l.fault = Some(Fault::Slow));
    let order = house.set(FIRST, "on", Value::Bool(true));
    let meanwhile = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        for _ in 0..=super::MAX_HELD {
            report(&house.bluez, ONE, &[1, 1, 1]).await;
        }
    };
    assert!(tokio::join!(order, meanwhile).0.is_err());
    house.met(FIRST).await;
}

#[tokio::test]
async fn an_order_too_late_never_leaves() {
    let house = House::with([(ONE, Fake::new())]).await;
    house.met(FIRST).await;
    let bluez = Bluez(house.bus.clone());
    let now = tokio::time::Instant::now();
    let late = bluez.write(at(ONE, proto::STATE), vec![1, 1, 1], now);
    assert!(late.await.is_err());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(house.change(ONE, |l| l.written.is_empty()));
}

#[tokio::test]
async fn a_lamp_whose_state_makes_no_sense_is_not_online() {
    let mut fake = Fake::new();
    fake.values.insert(proto::STATE.to_owned(), Vec::new());
    let house = House::with([(ONE, fake)]).await;
    house
        .until("tried", |h| h.change(ONE, |l| l.connects) > 0)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_ne!(house.online(FIRST), Some(true));
}

#[tokio::test]
async fn bluez_restarted_is_taken_up_again() {
    let house = House::with([(ONE, Fake::new())]).await;
    house.met(FIRST).await;
    // Every link goes with it, and nobody is left to announce it.
    house.change(ONE, |l| l.connected = false);
    let dbus = "org.freedesktop.DBus";
    // The bus itself says so, by its name.
    let gone = Message::signal("/org/freedesktop/DBus", dbus, "NameOwnerChanged")
        .sender(dbus)
        .build(&("org.bluez", ":1.5", ""))
        .unwrap();
    house.bluez.send(&gone).await.unwrap();
    let again = |h: &House| h.change(ONE, |l| l.connects) == 2;
    house.until("connected again", again).await;
    house.met(FIRST).await;
}

#[tokio::test]
async fn a_lamp_another_program_connects_is_taken_up_at_once() {
    let mut fake = Fake::new();
    fake.refusals = 100;
    let house = House::with([(ONE, fake)]).await;
    // The next attempt is then two seconds away.
    house
        .until("tried", |h| h.change(ONE, |l| l.connects) == 3)
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    house.change(ONE, |l| l.connected = true);
    link(&house.bluez, ONE, true).await;
    let met = tokio::time::timeout(Duration::from_secs(1), house.met(FIRST));
    met.await.expect("online at once");
}

#[tokio::test]
async fn a_connection_another_program_holds_is_shared() {
    let mut fake = Fake::new();
    fake.connected = true;
    let house = House::with([(ONE, fake)]).await;
    house.met(FIRST).await;
    assert_eq!(house.change(ONE, |l| l.connects), 0);
}

#[tokio::test]
async fn an_order_without_an_answer_fails_and_the_other_lamp_still_works() {
    let mut mute = Fake::new();
    mute.fault = Some(Fault::Silent);
    let house = House::with([(ONE, mute), (TWO, Fake::new())]).await;
    house.met(FIRST).await;
    house.met(SECOND).await;
    assert!(house.set(FIRST, "on", Value::Bool(true)).await.is_err());
    assert_eq!(house.value(FIRST, "on"), Some(Value::Bool(false)));
    house.set(SECOND, "on", Value::Bool(true)).await.unwrap();
    assert_eq!(house.value(SECOND, "on"), Some(Value::Bool(true)));
}

#[tokio::test]
async fn without_a_paired_lamp_it_waits_for_a_person() {
    let mut stranger = Fake::new();
    stranger.paired = false;
    let house = House::with([(ONE, stranger)]).await;
    let waits = |h: &House| {
        let drivers = h.hub.snapshot().drivers;
        let status = drivers.first().map(|d| d.status.clone());
        matches!(status, Some(DriverStatus::Waiting { .. }))
    };
    house.until("waiting", waits).await;
    assert!(house.hub.snapshot().devices.is_empty());
    assert_eq!(house.change(ONE, |l| l.connects), 0);
}
