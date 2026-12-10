use std::sync::Arc;
use std::time::Duration;

use moli_core::{InstanceId, Origin, PointId, Value};
use moli_runtime::{Hub, HubOptions, spawn_driver};
use tokio_util::sync::CancellationToken;

use super::*;

/// Stand-ins, as Moli's own helpers: the room's sensor, the valve's
/// thermometer, and a number that is not a temperature (no unit).
fn stand_ins() -> moli_helpers::Config {
    toml::from_str(
        r#"
        [[helper]]
        id = "piece"
        name = "Pièce"
        kind = "number"
        min = -20.0
        max = 50.0
        initial = 20.9
        [[helper]]
        id = "vanne_t"
        name = "Thermomètre de la vanne"
        kind = "number"
        min = -20.0
        max = 50.0
        initial = 22.0
        [[helper]]
        id = "volume"
        name = "Volume"
        kind = "number"
        min = 5.0
        max = 30.0
        initial = 16.0
        [[helper]]
        id = "absent"
        name = "Personne à la maison"
        kind = "switch"
        "#,
    )
    .unwrap()
}

/// A radiator valve: its setpoint in °C (5 to 30), as it was written; in
/// the « Bureau ». And a shutter whose position says it is in °C (a driver's
/// mistake): never a valve. And door contacts: a Zigbee one (`contact`, true:
/// closed), a Tuya one (`doorcontact_state`, true: open), both read-only and
/// moved from a remote (`telecommande/porte`, `telecommande/tuya`), and a
/// writable one. `written`: the setpoints written to « v ».
#[derive(Debug, Default)]
struct Valves {
    written: Arc<std::sync::Mutex<Vec<f64>>>,
}

fn binary(key: &str, write: bool, semantic: Semantic) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: key.into(),
        kind: Kind::Binary,
        access: Access { read: true, write },
        unit: None,
        semantic,
    }
}

fn setpoint_point(key: &str, unit: Unit, semantic: Semantic) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: key.into(),
        kind: Kind::Numeric {
            min: Some(5.0),
            max: Some(30.0),
            step: Some(0.5),
        },
        access: Access {
            read: true,
            write: true,
        },
        unit: Some(unit),
        semantic,
    }
}

/// The door contacts and their remote.
fn contacts(ctx: &DriverCtx) {
    for (native, points, state) in [
        (
            "porte",
            vec![binary("contact", false, Semantic::Contact)],
            ("contact", true),
        ),
        (
            "tuya",
            vec![binary("doorcontact_state", false, Semantic::Other)],
            ("doorcontact_state", false),
        ),
        (
            "fausse",
            vec![binary("contact", true, Semantic::Contact)],
            ("contact", true),
        ),
        (
            "telecommande",
            vec![
                binary("porte", true, Semantic::Other),
                binary("tuya", true, Semantic::Other),
            ],
            ("porte", true),
        ),
    ] {
        let id = ctx.device_id(native);
        ctx.upsert_device(Device {
            id: id.clone(),
            instance: ctx.instance().clone(),
            native_name: native.into(),
            manufacturer: None,
            model: None,
            description: None,
            native_room: Some("Bureau".into()),
            members: Vec::new(),
            points,
        });
        ctx.set_state(&id, state.0, Value::Bool(state.1));
    }
}

impl Driver for Valves {
    fn kind(&self) -> &'static str {
        "valves"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            contacts(ctx);
            for (native, points) in [
                (
                    "v",
                    vec![setpoint_point("sp", Unit::Celsius, Semantic::Other)],
                ),
                (
                    "entiere",
                    vec![setpoint_point("sp", Unit::Celsius, Semantic::Other)],
                ),
                (
                    "volet",
                    vec![
                        setpoint_point("sp", Unit::Celsius, Semantic::Other),
                        setpoint_point("position", Unit::Percent, Semantic::Position),
                    ],
                ),
            ] {
                let id = ctx.device_id(native);
                ctx.upsert_device(Device {
                    id: id.clone(),
                    instance: ctx.instance().clone(),
                    native_name: native.into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: Some("Bureau".into()),
                    members: Vec::new(),
                    points,
                });
                ctx.set_state(&id, "sp", Value::Float(16.0));
            }
            // Presence, as `personnes` tells it: read-only, moved by `set`.
            let presence = ctx.device_id("presence");
            let flag = |key: &str, write: bool| PointSpec {
                key: key.into(),
                label: key.into(),
                kind: Kind::Binary,
                access: Access { read: true, write },
                unit: None,
                semantic: Semantic::Other,
            };
            ctx.upsert_device(Device {
                id: presence.clone(),
                instance: ctx.instance().clone(),
                native_name: "presence".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![flag("away", false), flag("set", true)],
            });
            ctx.set_state(&presence, "away", Value::Bool(false));
            ctx.ready();
            while let Some(command) = ctx.next_command().await {
                if command.device.id == presence {
                    ctx.set_state(&presence, "away", command.value.clone());
                }
                if &*command.device.native_name == "telecommande" {
                    let (native, key) = match command.key.as_ref() {
                        "porte" => ("porte", "contact"),
                        _ => ("tuya", "doorcontact_state"),
                    };
                    ctx.set_state(&ctx.device_id(native), key, command.value.clone());
                }
                // « entiere » keeps whole degrees, cut down, without saying so.
                let value = match command.value.as_f64() {
                    Some(v) if &*command.device.native_name == "entiere" => Value::Float(v.floor()),
                    _ => command.value.clone(),
                };
                if &*command.device.native_name == "v" {
                    self.written.lock().unwrap().extend(value.as_f64());
                }
                ctx.set_state(&command.device.id, &command.key, value);
                command.reply(Ok(()));
            }
            Ok(())
        })
    }
}

fn rooms() -> Vec<Room> {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    toml::from_str::<File>(
        r#"
        [[heating]]
        id = "parents"
        name = "Chambre"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp", "maison:volume/value", "vannes:volet/sp"]
        initial = 20.0
        "#,
    )
    .unwrap()
    .heating
}

fn point(text: &str) -> PointId {
    PointId::from(text.to_owned())
}

async fn until(hub: &Hub, at: &str, value: f64) {
    for _ in 0..300 {
        if hub.state(&point(at)).and_then(|s| s.value.as_f64()) == Some(value) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "{at}: {:?}, {value} expected",
        hub.state(&point(at)).map(|s| s.value)
    );
}

async fn until_bool(hub: &Hub, at: &str, value: bool) {
    for _ in 0..300 {
        if hub.state(&point(at)).map(|s| s.value) == Some(Value::Bool(value)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "{at}: {:?}, {value} expected",
        hub.state(&point(at)).map(|s| s.value)
    );
}

async fn until_text(hub: &Hub, at: &str, value: &str) {
    for _ in 0..300 {
        if hub.state(&point(at)).map(|s| s.value) == Some(Value::from(value)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "{at}: {:?}, {value:?} expected",
        hub.state(&point(at)).map(|s| s.value)
    );
}

async fn house() -> (Hub, CancellationToken) {
    house_with(|_| {}).await
}

async fn house_with(tune: impl FnOnce(&mut Heating)) -> (Hub, CancellationToken) {
    house_of(rooms(), tune).await
}

async fn house_of(rooms: Vec<Room>, tune: impl FnOnce(&mut Heating)) -> (Hub, CancellationToken) {
    let (hub, cancel) = stand_ins_running().await;
    start(&hub, rooms, None, tune, &cancel);
    (hub, cancel)
}

async fn stand_ins_running() -> (Hub, CancellationToken) {
    stand_ins_with(HubOptions::default()).await
}

async fn stand_ins_with(options: HubOptions) -> (Hub, CancellationToken) {
    stand_ins_of(options, Valves::default()).await
}

async fn stand_ins_of(options: HubOptions, valves: Valves) -> (Hub, CancellationToken) {
    let hub = Hub::new(options).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("maison"),
        Arc::new(moli_helpers::Helpers::new(stand_ins()).unwrap()),
        cancel.clone(),
    );
    spawn_driver(
        &hub,
        InstanceId::from("vannes"),
        Arc::new(valves),
        cancel.clone(),
    );
    until(&hub, "maison:volume/value", 16.0).await;
    until(&hub, "vannes:v/sp", 16.0).await;
    (hub, cancel)
}

/// The heating, stopped by `cancel`.
fn start(
    hub: &Hub,
    rooms: Vec<Room>,
    house: Option<House>,
    tune: impl FnOnce(&mut Heating),
    cancel: &CancellationToken,
) {
    let mut heating = Heating::new(hub.clone(), rooms, house, jiff::tz::TimeZone::UTC);
    heating.settle = Duration::ZERO;
    heating.floor = Duration::ZERO;
    tune(&mut heating);
    spawn_driver(
        hub,
        InstanceId::from(INSTANCE),
        Arc::new(heating),
        cancel.clone(),
    );
}

#[tokio::test]
async fn the_valve_holds_the_room_by_the_room_sensor() {
    let (hub, cancel) = house().await;
    // The schedule's 20 °C, no shift learned yet: the valve gets 20, whatever
    // its own thermometer says (22, by the radiator).
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 20.0).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    until(&hub, "chauffage:parents/local_temperature", 20.9).await;
    until(&hub, "chauffage:parents/valve_correction", 0.0).await;

    // Held by hand: 21.5, on the half degree.
    let order = |key: &str, value: Value| {
        let hub = hub.clone();
        let at = point(&format!("chauffage:parents/{key}"));
        async move { hub.command(&at, value, Origin::Ui, None).await }
    };
    order("system_mode", Value::from("heat")).await.unwrap();
    order("occupied_heating_setpoint", Value::Float(21.5))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 21.5).await;

    // Off: the valve's lowest setpoint.
    order("system_mode", Value::from("off")).await.unwrap();
    until(&hub, "vannes:v/sp", 5.0).await;

    // Neither a number without a unit nor a shutter's point was ever written.
    until(&hub, "maison:volume/value", 16.0).await;
    until(&hub, "vannes:volet/sp", 16.0).await;

    // An order to the room is judged on its valves' rooms too.
    let room = DeviceId::from("chauffage:parents");
    assert_eq!(
        hub.device(&room).unwrap().device.members,
        [
            DeviceId::from("vannes:v"),
            DeviceId::from("maison:volume"),
            DeviceId::from("vannes:volet"),
        ]
    );
    assert!(hub.rooms_of(&room).contains(&"Bureau".to_owned()));

    // A schedule the room does not accept is refused, a good one kept as written.
    assert!(
        order("weekly_schedule_monday", Value::from("06:00/20"))
            .await
            .is_err()
    );
    order(
        "weekly_schedule_monday",
        Value::from("00:00/17  06:30/20.5 22:00/17"),
    )
    .await
    .unwrap();
    assert_eq!(
        hub.state(&point("chauffage:parents/weekly_schedule_monday"))
            .unwrap()
            .value,
        Value::from("00:00/17 06:30/20.5 22:00/17")
    );
    assert!(order("system_mode", Value::from("cool")).await.is_err());
    cancel.cancel();
}

#[tokio::test]
async fn a_valve_turned_by_hand_is_left_as_it_is_for_a_while() {
    // Looked at often, and written again as soon as it differs: without a
    // hold, Moli would put its own setpoint back at once.
    let (hub, cancel) = house_with(|h| {
        h.tick = Duration::from_millis(20);
        h.interval = Duration::ZERO;
        h.airing_hold = Duration::from_millis(400);
    })
    .await;
    let room = "chauffage:parents";
    let state = |key: &str| format!("{room}/{key}");
    until(&hub, "vannes:v/sp", 20.0).await;
    until_text(&hub, &state("valve_override"), "none").await;
    let turn = |value: f64| {
        let hub = hub.clone();
        async move {
            hub.command(&point("vannes:v/sp"), Value::Float(value), Origin::Ui, None)
                .await
                .unwrap();
        }
    };
    let order = |key: &str, value: Value| {
        let hub = hub.clone();
        let at = point(&format!("{room}/{key}"));
        async move { hub.command(&at, value, Origin::Ui, None).await.unwrap() }
    };

    // Turned to 22 by hand: kept, the room says so and until when (2 h).
    turn(22.0).await;
    until_text(&hub, &state("valve_override"), "manual").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    until(&hub, "vannes:v/sp", 22.0).await;
    let Some(Value::Text(end)) = hub
        .state(&point(&state("valve_override_until")))
        .map(|s| s.value)
    else {
        panic!("an end expected");
    };
    let end: jiff::Timestamp = end.parse().unwrap();
    let now = jiff::Timestamp::now();
    // The hold lasts its two hours — or the room's next schedule step
    // (00:00, 06:30 and 22:00 UTC) if it comes sooner — whichever first,
    // so the test holds at any hour of the day.
    let today = now.to_zoned(jiff::tz::TimeZone::UTC).date().to_string();
    let tomorrow = now
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date()
        .checked_add(jiff::Span::new().days(1))
        .unwrap()
        .to_string();
    let mut next = None;
    for day in [today, tomorrow] {
        for hms in ["T00:00:00Z", "T06:30:00Z", "T22:00:00Z"] {
            let at: jiff::Timestamp = format!("{day}{hms}").parse().unwrap();
            if at > now && next.is_none_or(|earlier| at < earlier) {
                next = Some(at);
            }
        }
    }
    let expected = next.map_or(7200, |at| {
        7200i64.min(at.duration_since(now).as_secs().max(0))
    });
    let left = end.duration_since(now).as_secs();
    assert!(
        (expected.saturating_sub(30)..=expected).contains(&left),
        "{left} s left"
    );

    // « Resume the schedule »: the room's setpoint again.
    order("valve_override", Value::from("none")).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    until_text(&hub, &state("valve_override"), "none").await;
    assert!(
        hub.command(
            &point(&state("valve_override")),
            Value::from("manual"),
            Origin::Ui,
            None
        )
        .await
        .is_err()
    );

    // Turned down to its lowest: airing. Turned up again: the room's setpoint.
    turn(5.0).await;
    until_text(&hub, &state("valve_override"), "airing").await;
    turn(21.0).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    until_text(&hub, &state("valve_override"), "none").await;

    // Airing over on its own.
    turn(5.0).await;
    until_text(&hub, &state("valve_override"), "airing").await;
    until(&hub, "vannes:v/sp", 20.0).await;
    until_text(&hub, &state("valve_override"), "none").await;

    // A change of the room's own setpoint ends a hold.
    turn(23.0).await;
    until_text(&hub, &state("valve_override"), "manual").await;
    order("system_mode", Value::from("heat")).await;
    order("occupied_heating_setpoint", Value::Float(21.0)).await;
    until(&hub, "vannes:v/sp", 21.0).await;
    until_text(&hub, &state("valve_override"), "none").await;
    cancel.cancel();
}

#[tokio::test]
async fn a_valve_that_rounds_what_it_is_given_is_not_turned_by_hand() {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    let rooms = toml::from_str::<File>(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:entiere/sp"]
        initial = 21.5
        "#,
    )
    .unwrap()
    .heating;
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
        h.interval = Duration::ZERO;
    })
    .await;
    let room = "chauffage:bureau/valve_override";
    // 21.5 written, 21 read back, look after look: still the room's.
    until(&hub, "vannes:entiere/sp", 21.0).await;
    for _ in 0..15 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        until_text(&hub, room, "none").await;
    }
    // Turned on its dial: a hand. Moli writes this valve at each look here
    // (no interval): a turn that lands just before one of its writes is
    // overwritten unseen, as on a real dial; turned again then.
    for _ in 0..5 {
        hub.command(
            &point("vannes:entiere/sp"),
            Value::Float(18.0),
            Origin::Ui,
            None,
        )
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        if hub.state(&point(room)).map(|s| s.value) == Some(Value::from("manual")) {
            break;
        }
    }
    until_text(&hub, room, "manual").await;
    until(&hub, "vannes:entiere/sp", 18.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_forced_valve_opens_wide_or_shuts_on_the_room_sensor() {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    let rooms = toml::from_str::<File>(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 20.0
        regulation = "force"
        "#,
    )
    .unwrap()
    .heating;
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
    })
    .await;
    let room = |key: &str| format!("chauffage:bureau/{key}");
    let sensor = |value: f64| {
        let hub = hub.clone();
        async move {
            hub.command(
                &point("maison:piece/value"),
                Value::Float(value),
                Origin::Ui,
                None,
            )
            .await
            .unwrap();
        }
    };
    // 20.9 for 20: over it, the valve is shut (20 − 4), no heat asked for.
    until_bool(&hub, &room("heat_demand"), false).await;
    until(&hub, "vannes:v/sp", 16.0).await;
    until(&hub, &room("valve_correction"), 0.0).await;

    // 19.5: under it by more than 0.3, the valve opens wide (20 + 4).
    sensor(19.5).await;
    until(&hub, "vannes:v/sp", 24.0).await;
    until_bool(&hub, &room("heat_demand"), true).await;

    // 20.2: inside the hysteresis, nothing changes.
    sensor(20.2).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    until(&hub, "vannes:v/sp", 24.0).await;
    until_bool(&hub, &room("heat_demand"), true).await;

    // 20.4: over it by more than 0.3, shut again.
    sensor(20.4).await;
    until_bool(&hub, &room("heat_demand"), false).await;
    until(&hub, "vannes:v/sp", 16.0).await;

    // A new setpoint moves the forced one with it: 22 for a room at 20.4.
    hub.command(
        &point(&room("system_mode")),
        Value::from("heat"),
        Origin::Ui,
        None,
    )
    .await
    .unwrap();
    hub.command(
        &point(&room("occupied_heating_setpoint")),
        Value::Float(22.0),
        Origin::Ui,
        None,
    )
    .await
    .unwrap();
    until(&hub, "vannes:v/sp", 26.0).await;

    // Off: the valve's lowest, no heat asked for.
    hub.command(
        &point(&room("system_mode")),
        Value::from("off"),
        Origin::Ui,
        None,
    )
    .await
    .unwrap();
    until(&hub, "vannes:v/sp", 5.0).await;
    until_bool(&hub, &room("heat_demand"), false).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_forced_valve_is_written_only_when_the_demand_changes() {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    let rooms = toml::from_str::<File>(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 22.0
        regulation = "force"
        "#,
    )
    .unwrap()
    .heating;
    let valves = Valves::default();
    let written = valves.written.clone();
    let (hub, cancel) = stand_ins_of(HubOptions::default(), valves).await;
    start(
        &hub,
        rooms,
        None,
        |h| h.tick = Duration::from_millis(20),
        &cancel,
    );
    let local = "chauffage:bureau/local_temperature";
    let read = |values: &'static [f64]| {
        let hub = hub.clone();
        async move {
            for &value in values {
                hub.command(
                    &point("maison:piece/value"),
                    Value::Float(value),
                    Origin::Ui,
                    None,
                )
                .await
                .unwrap();
                until(&hub, local, value).await;
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        }
    };
    // 20.9 for 22: opened wide (22 + 4), once.
    until(&hub, "vannes:v/sp", 26.0).await;
    // Noise around 22, inside the hysteresis: nothing written.
    read(&[21.8, 22.2, 21.9, 22.1, 21.75, 22.25]).await;
    // Over it once: shut (22 − 4), then noise again.
    read(&[22.4, 21.8, 22.2, 21.9, 22.1]).await;
    until(&hub, "vannes:v/sp", 18.0).await;
    // Under it once: open again, then noise again.
    read(&[21.6, 22.2, 21.8, 22.25, 21.75]).await;
    until(&hub, "vannes:v/sp", 26.0).await;
    assert_eq!(*written.lock().unwrap(), [26.0, 18.0, 26.0]);
    cancel.cancel();
}

#[tokio::test]
async fn a_boost_moves_a_forced_room_s_demand_and_valves() {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    let rooms = toml::from_str::<File>(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 20.0
        regulation = "force"
        "#,
    )
    .unwrap()
    .heating;
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
    })
    .await;
    let room = |key: &str| format!("chauffage:bureau/{key}");
    // 20.9 for 20: shut, no heat asked for.
    until_bool(&hub, &room("heat_demand"), false).await;
    until(&hub, "vannes:v/sp", 16.0).await;

    // +2: the room aims at 22, 20.9 is under it, the valve opens wide (22 + 4).
    hub.command(&point(&room("boost")), Value::Float(2.0), Origin::Ui, None)
        .await
        .unwrap();
    until_bool(&hub, &room("heat_demand"), true).await;
    until(&hub, "vannes:v/sp", 26.0).await;

    // The boost over: back to 20, shut again.
    hub.command(&point(&room("boost")), Value::Float(0.0), Origin::Ui, None)
        .await
        .unwrap();
    until_bool(&hub, &room("heat_demand"), false).await;
    until(&hub, "vannes:v/sp", 16.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_forced_room_whose_sensor_went_quiet_gives_its_setpoint_as_it_is() {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    let rooms = toml::from_str::<File>(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 20.0
        regulation = "force"
        force_offset = 3.0
        "#,
    )
    .unwrap()
    .heating;
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
        h.fresh = Duration::from_millis(500);
    })
    .await;
    // 20.9 for 20: shut. Then nothing more from the sensor: the room's 20.
    until(&hub, "vannes:v/sp", 17.0).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    until_bool(&hub, "chauffage:bureau/heat_demand", false).await;
    cancel.cancel();
}

fn order_to(
    hub: &Hub,
    key: &str,
    value: Value,
) -> impl Future<Output = Result<(), String>> + use<> {
    let hub = hub.clone();
    let at = point(&format!("chauffage:parents/{key}"));
    async move {
        hub.command(&at, value, Origin::Ui, None)
            .await
            .map_err(|e| e.to_string())
    }
}

/// How long until the room's `key` (RFC 3339), empty: `None`.
fn left(hub: &Hub, key: &str) -> Option<Duration> {
    let value = hub
        .state(&point(&format!("chauffage:parents/{key}")))
        .map(|s| s.value)?;
    let end = temporary::read(Some(&value))?;
    Some(Duration::from_millis(end.saturating_sub(now_ms())))
}

/// What the room journaled on its own, by point: (key, from, to).
fn journaled(hub: &Hub) -> Vec<(String, Value, Value)> {
    hub.journal(100)
        .iter()
        .filter(|e| e.actor.as_deref() == Some("Chauffage · Chambre"))
        .filter_map(|e| match &e.action {
            moli_core::Action::Setting { name, from, to } => Some((
                name.strip_prefix("chauffage:parents/")?.to_owned(),
                from.clone()?,
                to.clone(),
            )),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_boost_adds_to_the_setpoint_for_a_while() {
    let (hub, cancel) = house_with(|h| {
        h.tick = Duration::from_millis(20);
        h.interval = Duration::ZERO;
        h.minute = Duration::from_millis(20);
    })
    .await;
    let order = |key: &str, value: Value| order_to(&hub, key, value);
    until(&hub, "vannes:v/sp", 20.0).await;
    until(&hub, "chauffage:parents/boost", 0.0).await;
    assert_eq!(left(&hub, "boost_until"), None);
    assert!(
        order("boost_minutes", Value::Int(30)).await.is_err(),
        "no boost yet"
    );

    // +2 °C on the schedule's 20, for its 60 minutes by default.
    order("boost", Value::Float(2.0)).await.unwrap();
    until(&hub, "vannes:v/sp", 22.0).await;
    until(&hub, "chauffage:parents/boost_minutes", 60.0).await;
    let first = left(&hub, "boost_until").unwrap();
    assert!(first <= Duration::from_millis(1200), "{first:?}");
    assert!(journaled(&hub).contains(&("boost_minutes".into(), Value::Int(0), Value::Int(60))));

    // Longer, then +1 only: the end stays where it was.
    order("boost_minutes", Value::Int(600)).await.unwrap();
    until(&hub, "chauffage:parents/boost_minutes", 600.0).await;
    order("boost", Value::Float(1.0)).await.unwrap();
    until(&hub, "vannes:v/sp", 21.0).await;
    let end = left(&hub, "boost_until").unwrap();
    assert!(end > Duration::from_secs(11), "{end:?}");

    // Never above the room's max (25).
    order("system_mode", Value::from("heat")).await.unwrap();
    until(&hub, "chauffage:parents/boost", 0.0).await;
    order("occupied_heating_setpoint", Value::Float(24.0))
        .await
        .unwrap();
    order("boost", Value::Float(3.0)).await.unwrap();
    until(&hub, "vannes:v/sp", 25.0).await;

    // Over on its own: the setpoint again, and journaled.
    order("boost_minutes", Value::Int(5)).await.unwrap();
    until(&hub, "vannes:v/sp", 24.0).await;
    until(&hub, "chauffage:parents/boost", 0.0).await;
    until(&hub, "chauffage:parents/boost_minutes", 0.0).await;
    assert_eq!(left(&hub, "boost_until"), None);
    assert!(journaled(&hub).contains(&("boost".into(), Value::Float(3.0), Value::Float(0.0))));

    // Off is frost guard, boost or not.
    for bad in [3.5, 1.2, -1.0] {
        assert!(order("boost", Value::Float(bad)).await.is_err(), "{bad}");
    }
    order("system_mode", Value::from("off")).await.unwrap();
    assert!(order("boost", Value::Float(1.0)).await.is_err());
    order("boost", Value::Float(0.0)).await.unwrap();
    cancel.cancel();
}

#[tokio::test]
async fn a_setpoint_held_gives_way_to_the_schedule() {
    let mut rooms = rooms();
    rooms[0].hold_default_minutes = 15;
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
        h.interval = Duration::ZERO;
        h.minute = Duration::from_millis(20);
    })
    .await;
    let order = |key: &str, value: Value| order_to(&hub, key, value);
    until(&hub, "vannes:v/sp", 20.0).await;
    assert_eq!(left(&hub, "hold_until"), None);

    // Changed by hand: held for its 15 minutes, then the schedule's 20.
    order("occupied_heating_setpoint", Value::Float(22.0))
        .await
        .unwrap();
    until(&hub, "chauffage:parents/hold_minutes", 15.0).await;
    assert!(left(&hub, "hold_until").unwrap() <= Duration::from_millis(300));
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 20.0).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    until(&hub, "chauffage:parents/hold_minutes", 0.0).await;
    assert_eq!(left(&hub, "hold_until"), None);
    let log = journaled(&hub);
    assert!(log.contains(&("hold_minutes".into(), Value::Int(0), Value::Int(15))));
    assert!(log.contains(&("hold_minutes".into(), Value::Int(15), Value::Int(0))));

    // A scene's order either way: the hold asked for is kept.
    order("hold_minutes", Value::Int(600)).await.unwrap();
    order("occupied_heating_setpoint", Value::Float(18.0))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 18.0).await;
    until(&hub, "chauffage:parents/hold_minutes", 600.0).await;

    // A new step of the schedule waits for the end of the hold.
    for day in DAYS {
        order(&format!("weekly_schedule_{day}"), Value::from("00:00/19"))
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 18.0).await;
    order("hold_minutes", Value::Int(2)).await.unwrap();
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 19.0).await;
    until(&hub, "vannes:v/sp", 19.0).await;

    // 0: until the next step, as without a hold.
    order("hold_minutes", Value::Int(600)).await.unwrap();
    order("hold_minutes", Value::Int(0)).await.unwrap();
    until(&hub, "chauffage:parents/hold_minutes", 0.0).await;
    assert!(order("hold_minutes", Value::Int(721)).await.is_err());
    assert!(order("hold_minutes", Value::Float(1.5)).await.is_err());

    // A change of mode ends it; out of auto, nothing to hold.
    order("hold_minutes", Value::Int(600)).await.unwrap();
    order("system_mode", Value::from("heat")).await.unwrap();
    until(&hub, "chauffage:parents/hold_minutes", 0.0).await;
    assert!(order("hold_minutes", Value::Int(60)).await.is_err());
    order("occupied_heating_setpoint", Value::Float(21.0))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    until(&hub, "chauffage:parents/hold_minutes", 0.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_boost_and_a_hold_outlive_a_restart() {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("maison"),
        Arc::new(moli_helpers::Helpers::new(stand_ins()).unwrap()),
        cancel.clone(),
    );
    spawn_driver(
        &hub,
        InstanceId::from("vannes"),
        Arc::new(Valves::default()),
        cancel.clone(),
    );
    until(&hub, "vannes:v/sp", 16.0).await;
    let start = || {
        let mut heating = Heating::new(hub.clone(), rooms(), None, jiff::tz::TimeZone::UTC);
        heating.settle = Duration::ZERO;
        heating.floor = Duration::ZERO;
        heating.tick = Duration::from_millis(20);
        let stop = cancel.child_token();
        let task = spawn_driver(
            &hub,
            InstanceId::from(INSTANCE),
            Arc::new(heating),
            stop.clone(),
        );
        (task, stop)
    };
    let order = |key: &str, value: Value| order_to(&hub, key, value);

    let (task, stop) = start();
    until(&hub, "vannes:v/sp", 20.0).await;
    order("occupied_heating_setpoint", Value::Float(18.0))
        .await
        .unwrap();
    order("hold_minutes", Value::Int(180)).await.unwrap();
    order("boost", Value::Float(1.5)).await.unwrap();
    until(&hub, "vannes:v/sp", 19.5).await;
    until(&hub, "chauffage:parents/hold_minutes", 180.0).await;
    let state = |key: &str| {
        hub.state(&point(&format!("chauffage:parents/{key}")))
            .map(|s| s.value)
    };
    let ends = (state("boost_until"), state("hold_until"));
    assert!(ends.0.as_ref().is_some_and(|v| *v != Value::Null));
    stop.cancel();
    task.await.unwrap();

    let (_task, _stop) = start();
    tokio::time::sleep(Duration::from_millis(100)).await;
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 18.0).await;
    until(&hub, "chauffage:parents/boost", 1.5).await;
    until(&hub, "chauffage:parents/boost_minutes", 60.0).await;
    until(&hub, "chauffage:parents/hold_minutes", 180.0).await;
    assert_eq!((state("boost_until"), state("hold_until")), ends);
    until(&hub, "vannes:v/sp", 19.5).await;
    cancel.cancel();
}

fn parse_rooms(text: &str) -> Vec<Room> {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    toml::from_str::<File>(text).unwrap().heating
}

async fn set(hub: &Hub, at: &str, value: Value) {
    hub.command(&point(at), value, Origin::Ui, None)
        .await
        .unwrap();
}

/// Each reading in turn, a few looks apart.
async fn readings(hub: &Hub, values: &[f64]) {
    for &value in values {
        set(hub, "maison:piece/value", Value::Float(value)).await;
        tokio::time::sleep(Duration::from_millis(70)).await;
    }
}

fn valve(hub: &Hub) -> f64 {
    hub.state(&point("vannes:v/sp"))
        .and_then(|s| s.value.as_f64())
        .unwrap()
}

#[tokio::test]
async fn an_open_door_cuts_the_room_until_it_closes() {
    let rooms = parse_rooms(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 22.0
        openings = ["vannes:porte/contact", "vannes:tuya/doorcontact_state"]
        opening_delay = 1
        "#,
    );
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
    })
    .await;
    let room = |key: &str| format!("chauffage:bureau/{key}");
    // 20.9 for 22: heat asked for, the valve at 22.
    until(&hub, "vannes:v/sp", 22.0).await;
    until_bool(&hub, &room("heat_demand"), true).await;
    until_text(&hub, &room("opening"), "none").await;

    // The door opens (false: open): nothing for opening_delay, then cut.
    set(&hub, "vannes:telecommande/porte", Value::Bool(false)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    until_text(&hub, &room("opening"), "none").await;
    assert_eq!(valve(&hub), 22.0);
    until_text(&hub, &room("opening"), "contact").await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_bool(&hub, &room("heat_demand"), false).await;

    // Closed: the room's setpoint and demand again, at once.
    set(&hub, "vannes:telecommande/porte", Value::Bool(true)).await;
    until_text(&hub, &room("opening"), "none").await;
    until(&hub, "vannes:v/sp", 22.0).await;
    until_bool(&hub, &room("heat_demand"), true).await;

    // A Tuya contact says true when open.
    set(&hub, "vannes:telecommande/tuya", Value::Bool(true)).await;
    until_text(&hub, &room("opening"), "contact").await;
    until(&hub, "vannes:v/sp", 5.0).await;
    set(&hub, "vannes:telecommande/tuya", Value::Bool(false)).await;
    until(&hub, "vannes:v/sp", 22.0).await;

    // Bypassed: an open door changes nothing; the bypass lifted, it does.
    set(&hub, &room("opening_bypass"), Value::Bool(true)).await;
    set(&hub, "vannes:telecommande/porte", Value::Bool(false)).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    until_text(&hub, &room("opening"), "none").await;
    assert_eq!(valve(&hub), 22.0);
    until_bool(&hub, &room("heat_demand"), true).await;
    set(&hub, &room("opening_bypass"), Value::Bool(false)).await;
    until_text(&hub, &room("opening"), "contact").await;
    until(&hub, "vannes:v/sp", 5.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_writable_point_is_never_a_contact() {
    let rooms = parse_rooms(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 22.0
        openings = ["vannes:fausse/contact", "vannes:telecommande/porte"]
        opening_delay = 0
        "#,
    );
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
    })
    .await;
    until(&hub, "vannes:v/sp", 22.0).await;
    // An agent writing them would cut the room's heating: left out.
    set(&hub, "vannes:fausse/contact", Value::Bool(false)).await;
    set(&hub, "vannes:telecommande/porte", Value::Bool(true)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    until_text(&hub, "chauffage:bureau/opening", "none").await;
    assert_eq!(valve(&hub), 22.0);
    cancel.cancel();
}

#[tokio::test]
async fn an_open_door_never_raises_a_valve() {
    // The opening's 25 °C, over every setpoint the rooms would give.
    for regulation in ["shift", "force"] {
        for initial in [20.0, 22.0] {
            let rooms = parse_rooms(&format!(
                r#"
                [[heating]]
                id = "bureau"
                name = "Bureau"
                sensor = "maison:piece/value"
                valves = ["vannes:v/sp"]
                initial = {initial:.1}
                regulation = "{regulation}"
                openings = ["vannes:porte/contact"]
                opening_delay = 0
                opening_action = 25
                "#
            ));
            let (hub, cancel) = house_of(rooms, |h| {
                h.tick = Duration::from_millis(20);
            })
            .await;
            // 20.9: shift 20 or 22; force 16 (over 20) or 26 (under 22).
            let normal = match (regulation, initial > 21.0) {
                ("shift", _) => initial,
                (_, false) => 16.0,
                (_, true) => 26.0,
            };
            until(&hub, "vannes:v/sp", normal).await;
            set(&hub, "vannes:telecommande/porte", Value::Bool(false)).await;
            until_text(&hub, "chauffage:bureau/opening", "contact").await;
            until_bool(&hub, "chauffage:bureau/heat_demand", false).await;
            for _ in 0..30 {
                let sent = valve(&hub);
                assert!(sent <= normal, "{regulation} {initial}: {sent} > {normal}");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            // Force, no heat asked for while open: shut (22 − 4).
            if regulation == "force" && initial > 21.0 {
                until(&hub, "vannes:v/sp", 18.0).await;
            }
            cancel.cancel();
        }
    }
}

#[test]
fn the_opening_s_setpoint_is_never_over_the_normal_one() {
    let bounds = (5.0, 30.0);
    assert_eq!(
        opened(Some(OpeningAction::Setpoint(25.0)), 20.0, bounds),
        20.0
    );
    assert_eq!(
        opened(Some(OpeningAction::Setpoint(12.0)), 20.0, bounds),
        12.0
    );
    assert_eq!(
        opened(Some(OpeningAction::Setpoint(2.0)), 20.0, bounds),
        5.0
    );
    assert_eq!(opened(Some(OpeningAction::Off), 20.0, (7.0, 30.0)), 7.0);
    assert_eq!(opened(Some(OpeningAction::Off), 5.0, bounds), 5.0);
    assert_eq!(opened(None, 20.0, bounds), 20.0);
}

#[tokio::test]
async fn a_forced_room_open_is_shut_and_resumes() {
    let rooms = parse_rooms(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 22.0
        regulation = "force"
        openings = ["vannes:porte/contact"]
        opening_delay = 0
        "#,
    );
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
    })
    .await;
    until(&hub, "vannes:v/sp", 26.0).await;
    set(&hub, "vannes:telecommande/porte", Value::Bool(false)).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_bool(&hub, "chauffage:bureau/heat_demand", false).await;
    set(&hub, "vannes:telecommande/porte", Value::Bool(true)).await;
    until(&hub, "vannes:v/sp", 26.0).await;
    until_bool(&hub, "chauffage:bureau/heat_demand", true).await;
    cancel.cancel();
}

/// A room with drop detection, its time shortened: the slope over 2 s, on
/// 200 ms at least; a minute of `auto_opening_max` is 20 ms (30: 600 ms).
async fn dropping(regulation: &str, tune: impl FnOnce(&mut Heating)) -> (Hub, CancellationToken) {
    let rooms = parse_rooms(&format!(
        r#"
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 22.0
        regulation = "{regulation}"
        auto_opening = true
        "#
    ));
    house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
        h.slope_window = Duration::from_secs(2);
        h.slope_span = Duration::from_millis(200);
        h.minute = Duration::from_millis(20);
        tune(h);
    })
    .await
}

#[tokio::test]
async fn a_fast_fall_is_an_open_window_until_the_room_warms_again() {
    for (regulation, heating) in [("shift", 22.0), ("force", 26.0)] {
        // Recovery must come from warming, not a 600 ms timeout under test load.
        // The maximum duration and cooldown are exercised separately below.
        let (hub, cancel) = dropping(regulation, |h| h.minute = Duration::from_secs(1)).await;
        let opening = "chauffage:bureau/opening";
        until(&hub, "vannes:v/sp", heating).await;
        until_bool(&hub, "chauffage:bureau/heat_demand", true).await;
        readings(&hub, &[20.6, 20.3, 20.0, 19.7, 19.4, 19.1]).await;
        until_text(&hub, opening, "drop").await;
        until(&hub, "vannes:v/sp", 5.0).await;
        until_bool(&hub, "chauffage:bureau/heat_demand", false).await;
        // Warmer again: over.
        readings(&hub, &[19.5, 19.8, 20.1]).await;
        until_text(&hub, opening, "none").await;
        until(&hub, "vannes:v/sp", heating).await;
        until_bool(&hub, "chauffage:bureau/heat_demand", true).await;
        cancel.cancel();
    }
}

#[tokio::test]
async fn one_low_reading_or_a_silent_sensor_is_no_open_window() {
    let (hub, cancel) = dropping("shift", |h| h.fresh = Duration::from_millis(300)).await;
    let opening = "chauffage:bureau/opening";
    until(&hub, "vannes:v/sp", 22.0).await;
    // One reading far down, the others where they were.
    readings(&hub, &[20.8, 20.9, 15.0, 20.9, 20.8, 20.9, 20.8]).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    until_text(&hub, opening, "none").await;
    // Quiet for longer than the window, back much lower and steady.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    readings(&hub, &[15.0, 15.1, 15.0, 15.1, 15.0]).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    until_text(&hub, opening, "none").await;
    assert_eq!(valve(&hub), 22.0);
    cancel.cancel();
}

#[tokio::test]
async fn a_drop_ends_after_auto_opening_max_and_waits_as_long() {
    // A minute of 40 ms: 1.2 s at most, then 1.2 s before another.
    let (hub, cancel) = dropping("shift", |h| h.minute = Duration::from_millis(40)).await;
    let opening = "chauffage:bureau/opening";
    until(&hub, "vannes:v/sp", 22.0).await;
    // Falling on and on, 0.1 °C every 70 ms.
    let falling = tokio::spawn({
        let hub = hub.clone();
        async move {
            let values: Vec<f64> = (0..90).map(|i| 20.6 - f64::from(i) * 0.1).collect();
            readings(&hub, &values).await;
        }
    });
    until_text(&hub, opening, "drop").await;
    until_text(&hub, opening, "none").await;
    until(&hub, "vannes:v/sp", 22.0).await;
    for _ in 0..70 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        until_text(&hub, opening, "none").await;
    }
    until_text(&hub, opening, "drop").await;
    falling.abort();
    cancel.cancel();
}

#[test]
fn the_opening_action_is_off_or_a_setpoint() {
    let room = |text: &str| {
        format!(
            "[[heating]]\nid = \"a\"\nname = \"A\"\nsensor = \"x:y/t\"\nvalves = [\"x:v/sp\"]\n{text}"
        )
    };
    let action = |text: &str| parse_rooms(&room(text))[0].opening_action;
    assert_eq!(action(""), OpeningAction::Off);
    assert_eq!(action("opening_action = \"off\""), OpeningAction::Off);
    assert_eq!(action("opening_action = 7"), OpeningAction::Setpoint(7.0));
    assert_eq!(action("opening_action = 7.5"), OpeningAction::Setpoint(7.5));
    let plain = &parse_rooms(&room(""))[0];
    assert!(!plain.detects_openings());
    assert_eq!(
        (
            plain.opening_delay,
            plain.auto_opening_drop,
            plain.auto_opening_max
        ),
        (60, 3.0, 30)
    );
    let eco = "id = \"a\"\nname = \"A\"\nsensor = \"x:y/t\"\nvalves = [\"x:v/sp\"]\nopening_action = \"eco\"";
    assert!(toml::from_str::<Room>(eco).is_err());
    assert!(toml::from_str::<Room>(&eco.replace("eco", "off")).is_ok());
}

#[tokio::test]
async fn an_open_door_never_raises_a_boosted_valve() {
    // 20 + 3: shift 23; force 27 (20.9 under 23). Open, with 25 °C for the
    // opening: never over them, and forced shut in `force` (23 − 4).
    for (regulation, normal, open) in [("shift", 23.0, 23.0), ("force", 27.0, 19.0)] {
        let rooms = parse_rooms(&format!(
            r#"
            [[heating]]
            id = "bureau"
            name = "Bureau"
            sensor = "maison:piece/value"
            valves = ["vannes:v/sp"]
            initial = 20.0
            regulation = "{regulation}"
            openings = ["vannes:porte/contact"]
            opening_delay = 0
            opening_action = 25
            "#
        ));
        let (hub, cancel) = house_of(rooms, |h| {
            h.tick = Duration::from_millis(20);
        })
        .await;
        until_text(&hub, "chauffage:bureau/opening", "none").await;
        set(&hub, "chauffage:bureau/boost", Value::Float(3.0)).await;
        until(&hub, "vannes:v/sp", normal).await;
        set(&hub, "vannes:telecommande/porte", Value::Bool(false)).await;
        until_text(&hub, "chauffage:bureau/opening", "contact").await;
        for _ in 0..30 {
            let sent = valve(&hub);
            assert!(sent <= normal, "{regulation}: {sent} > {normal}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        until(&hub, "vannes:v/sp", open).await;
        until(&hub, "chauffage:bureau/boost", 3.0).await;
        cancel.cancel();
    }
}

#[tokio::test]
async fn a_boost_and_a_hold_keep_running_while_the_room_is_open() {
    let rooms = parse_rooms(
        r#"
        [[heating]]
        id = "parents"
        name = "Chambre"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 20.0
        openings = ["vannes:porte/contact"]
        opening_delay = 0
        "#,
    );
    let (hub, cancel) = house_of(rooms, |h| {
        h.tick = Duration::from_millis(20);
        h.minute = Duration::from_millis(20);
    })
    .await;
    let order = |key: &str, value: Value| order_to(&hub, key, value);
    until(&hub, "vannes:v/sp", 20.0).await;
    order("occupied_heating_setpoint", Value::Float(21.0))
        .await
        .unwrap();
    order("hold_minutes", Value::Int(600)).await.unwrap();
    order("boost", Value::Float(2.0)).await.unwrap();
    order("boost_minutes", Value::Int(600)).await.unwrap();
    until(&hub, "vannes:v/sp", 23.0).await;
    let (boost_end, hold_end) = (left(&hub, "boost_until"), left(&hub, "hold_until"));

    // Open: cut, the boost and the hold untouched, their ends where they were.
    set(&hub, "vannes:telecommande/porte", Value::Bool(false)).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_bool(&hub, "chauffage:parents/heat_demand", false).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    until(&hub, "chauffage:parents/boost", 2.0).await;
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 21.0).await;
    let near = |a: Option<Duration>, b: Option<Duration>| {
        let (a, b) = (a.unwrap(), b.unwrap());
        a.checked_sub(b)
            .is_some_and(|d| d < Duration::from_millis(500))
    };
    assert!(near(boost_end, left(&hub, "boost_until")));
    assert!(near(hold_end, left(&hub, "hold_until")));

    // Closed: both again.
    set(&hub, "vannes:telecommande/porte", Value::Bool(true)).await;
    until(&hub, "vannes:v/sp", 23.0).await;
    until_bool(&hub, "chauffage:parents/heat_demand", true).await;
    cancel.cancel();
}

#[tokio::test]
async fn nobody_home_an_open_door_changes_nothing_and_is_still_open_on_return() {
    let rooms = parse_rooms(
        r#"
        [[heating]]
        id = "parents"
        name = "Chambre"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 22.0
        openings = ["vannes:porte/contact"]
        opening_delay = 0
        opening_action = 12
        "#,
    );
    let (hub, cancel) = stand_ins_running().await;
    start_away(&hub, rooms, "off", &cancel);
    let room = |key: &str| format!("chauffage:parents/{key}");
    until(&hub, "vannes:v/sp", 22.0).await;
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_bool(&hub, &room("heat_demand"), false).await;

    // Opened while nobody is home: the frost guard stays, nothing shown.
    set(&hub, "vannes:telecommande/porte", Value::Bool(false)).await;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(valve(&hub), 5.0);
        until_text(&hub, &room("opening"), "none").await;
    }

    // Back with the door still open: the room stays cut, the opening's 12.
    away(&hub, false).await;
    until_bool(&hub, "chauffage:maison/away", false).await;
    until_text(&hub, &room("opening"), "contact").await;
    until(&hub, "vannes:v/sp", 12.0).await;
    until_bool(&hub, &room("heat_demand"), false).await;
    set(&hub, "vannes:telecommande/porte", Value::Bool(true)).await;
    until(&hub, "vannes:v/sp", 22.0).await;
    until_bool(&hub, &room("heat_demand"), true).await;
    cancel.cancel();
}

#[test]
fn bad_rooms_are_refused() {
    assert!(check(&rooms()).is_ok());
    let cases: [fn(&mut Room); 30] = [
        |r| r.id = "a:b".into(),
        |r| r.name = " ".into(),
        |r| r.sensor = "piece".into(),
        |r| r.valves.clear(),
        |r| r.valves[0] = "vannes:v".into(),
        |r| r.valves[0] = "chauffage:autre/occupied_heating_setpoint".into(),
        |r| r.min = 26.0,
        |r| r.initial = 20.3,
        |r| r.initial = 26.0,
        |r| {
            r.correction = false;
            r.regulation = Some(Regulation::Force);
        },
        |r| r.force_offset = 0.0,
        |r| r.force_offset = 12.0,
        |r| r.hysteresis = -0.1,
        |r| r.hysteresis = 0.0,
        |r| r.hysteresis = 0.05,
        |r| r.hysteresis = 2.1,
        |r| r.max_boost = 0.0,
        |r| r.max_boost = 1.2,
        |r| r.max_boost = 10.5,
        |r| r.boost_default_minutes = 0,
        |r| r.hold_default_minutes = 721,
        |r| r.openings = vec!["porte".into()],
        |r| r.openings = vec!["chauffage:autre/opening".into()],
        |r| r.openings = vec!["vannes:porte/contact".into(); 2],
        |r| r.openings = vec!["vannes:porte/contact".into(); 9],
        |r| r.opening_delay = 3601,
        |r| r.auto_opening_drop = 0.5,
        |r| r.auto_opening_max = 121,
        |r| r.opening_action = OpeningAction::Setpoint(4.0),
        |r| r.opening_action = OpeningAction::Setpoint(7.2),
    ];
    for (i, change) in cases.iter().enumerate() {
        let mut list = rooms();
        change(&mut list[0]);
        assert!(check(&list).is_err(), "case {i}");
    }
    let mut twice = rooms();
    twice.push(twice[0].clone());
    assert!(check(&twice).is_err());
}

const TWO: &str = r#"
    [heating_house]
    programmes = ["Normal", "Télétravail"]
"#;

fn table(text: &str) -> House {
    #[derive(Deserialize)]
    struct File {
        heating_house: House,
    }
    toml::from_str::<File>(text).unwrap().heating_house
}

/// Today in the tests' zone (UTC), and another day.
fn days() -> (&'static str, &'static str) {
    let today = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .weekday()
        .to_monday_zero_offset();
    let today = usize::try_from(today).unwrap();
    (DAYS[today], DAYS[(today + 3) % 7])
}

async fn order(hub: &Hub, at: &str, value: Value) -> Result<(), String> {
    hub.command(&point(at), value, Origin::Ui, None)
        .await
        .map_err(|e| e.to_string())
}

#[tokio::test]
async fn each_room_keeps_a_week_per_programme_and_plays_the_house_s() {
    let (hub, cancel) = stand_ins_running().await;
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &cancel);
    let (today, other) = days();
    let room = |key: &str| format!("chauffage:parents/{key}");
    until_text(&hub, "chauffage:maison/programme", "Normal").await;
    until_text(&hub, "chauffage:maison/today_as", "none").await;
    until_text(&hub, "chauffage:maison/system_mode", "auto").await;
    until(&hub, "vannes:v/sp", 20.0).await;
    until_text(&hub, &room("weekly_schedule_normal_monday"), "00:00/20").await;
    assert_eq!(
        hub.state(&point(&room("weekly_schedule_teletravail_monday")))
            .map(|s| s.value),
        Some(Value::Null)
    );
    // An order to the house is judged on its rooms' and valves' rooms.
    assert!(
        hub.rooms_of(&DeviceId::from("chauffage:maison"))
            .contains(&"Bureau".to_owned())
    );

    // Another programme's day: kept, not played.
    let teletravail = room(&format!("weekly_schedule_teletravail_{today}"));
    order(&hub, &teletravail, Value::from("00:00/22"))
        .await
        .unwrap();
    until_text(&hub, &room(&format!("weekly_schedule_{today}")), "00:00/20").await;
    until(&hub, &room("occupied_heating_setpoint"), 20.0).await;

    // The house plays it: every room's step in force, and its days.
    order(
        &hub,
        "chauffage:maison/programme",
        Value::from("Télétravail"),
    )
    .await
    .unwrap();
    until(&hub, &room("occupied_heating_setpoint"), 22.0).await;
    until(&hub, "vannes:v/sp", 22.0).await;
    until_text(&hub, &room(&format!("weekly_schedule_{today}")), "00:00/22").await;
    // A day never set is the first programme's.
    until_text(&hub, &room(&format!("weekly_schedule_{other}")), "00:00/20").await;

    // `weekly_schedule_<day>` writes the playing programme's.
    order(
        &hub,
        &room(&format!("weekly_schedule_{today}")),
        Value::from("00:00/21"),
    )
    .await
    .unwrap();
    until_text(&hub, &teletravail, "00:00/21").await;
    until(&hub, "vannes:v/sp", 21.0).await;
    until_text(
        &hub,
        &room(&format!("weekly_schedule_normal_{today}")),
        "00:00/20",
    )
    .await;

    // Emptied: the first programme's again. The first one's cannot be.
    order(&hub, &teletravail, Value::from("")).await.unwrap();
    until(&hub, "vannes:v/sp", 20.0).await;
    let normal = room(&format!("weekly_schedule_normal_{today}"));
    assert!(order(&hub, &normal, Value::from("")).await.is_err());

    cancel.cancel();
}

#[tokio::test]
async fn today_as_another_day_the_whole_house_and_a_restart() {
    let (hub, cancel) = stand_ins_running().await;
    let heating = CancellationToken::new();
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &heating);
    let (today, other) = days();
    let room = |key: &str| format!("chauffage:parents/{key}");
    let teletravail = room(&format!("weekly_schedule_teletravail_{today}"));
    until_text(&hub, "chauffage:maison/programme", "Normal").await;
    order(
        &hub,
        "chauffage:maison/programme",
        Value::from("Télétravail"),
    )
    .await
    .unwrap();
    until(&hub, "vannes:v/sp", 20.0).await;

    // Today played as another day, then as itself again.
    order(
        &hub,
        &room(&format!("weekly_schedule_teletravail_{other}")),
        Value::from("00:00/18"),
    )
    .await
    .unwrap();
    order(&hub, "chauffage:maison/today_as", Value::from(other))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 18.0).await;
    order(&hub, "chauffage:maison/today_as", Value::from("none"))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 20.0).await;

    // The whole house to frost guard, and back.
    order(&hub, "chauffage:maison/system_mode", Value::from("off"))
        .await
        .unwrap();
    until_text(&hub, &room("system_mode"), "off").await;
    until(&hub, "vannes:v/sp", 5.0).await;
    order(&hub, "chauffage:maison/system_mode", Value::from("auto"))
        .await
        .unwrap();
    until_text(&hub, &room("system_mode"), "auto").await;
    until(&hub, "vannes:v/sp", 20.0).await;

    // Restarted: the programme, `today_as` and every week are kept.
    order(&hub, &teletravail, Value::from("00:00/19.5"))
        .await
        .unwrap();
    order(&hub, "chauffage:maison/today_as", Value::from(today))
        .await
        .unwrap();
    heating.cancel();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let heating = CancellationToken::new();
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &heating);
    tokio::time::sleep(Duration::from_millis(50)).await;
    until_text(&hub, "chauffage:maison/programme", "Télétravail").await;
    until_text(&hub, "chauffage:maison/today_as", today).await;
    until_text(&hub, &teletravail, "00:00/19.5").await;
    until_text(
        &hub,
        &room(&format!("weekly_schedule_{today}")),
        "00:00/19.5",
    )
    .await;
    until(&hub, &room("occupied_heating_setpoint"), 19.5).await;
    heating.cancel();
    cancel.cancel();
}

const MODES_JSON: &str = r#"[
    {"name": "Confort", "temp": 19},
    {"name": "Eco", "temp": 17},
    {"name": "Off", "temp": 0},
    {"name": "Burn", "temp": 30}
]"#;
const DAY_TYPES_JSON: &str = r#"[
    {"name": "Travail", "slots": [
        {"time": "00:00", "mode": "Eco"},
        {"time": "08:00", "mode": "Off"},
        {"time": "18:00", "mode": "Confort"}
    ]},
    {"name": "Repos", "slots": [
        {"time": "00:00", "mode": "Eco"},
        {"time": "09:00", "mode": "Confort"},
        {"time": "22:00", "mode": "Eco"}
    ]}
]"#;

/// A week where every day plays the same day type.
fn week_json(day: &str) -> String {
    format!(
        r#"{{"monday": "{day}", "tuesday": "{day}", "wednesday": "{day}", "thursday": "{day}", "friday": "{day}", "saturday": "{day}", "sunday": "{day}"}}"#
    )
}

/// A house with the two programmes and the whole calendar written.
async fn house_with_calendar() -> (Hub, CancellationToken) {
    let (hub, cancel) = stand_ins_running().await;
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &cancel);
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    order(&hub, "chauffage:maison/modes", Value::from(MODES_JSON))
        .await
        .unwrap();
    order(
        &hub,
        "chauffage:maison/day_types",
        Value::from(DAY_TYPES_JSON),
    )
    .await
    .unwrap();
    order(
        &hub,
        "chauffage:maison/week",
        Value::from(week_json("Travail").as_str()),
    )
    .await
    .unwrap();
    (hub, cancel)
}

#[tokio::test]
async fn the_calendar_writes_the_week_and_a_mode_is_applied_now() {
    let (hub, cancel) = house_with_calendar().await;
    let (today, _other) = days();
    let room = |key: &str| format!("chauffage:parents/{key}");
    // The calendar's own programme's week: Eco, Off (the room's lowest),
    // Confort — the modes' temperatures, clamped to the room. The house's
    // own programmes, set by hand, are left as they are.
    let expected = "00:00/17 08:00/5 18:00/19";
    until_text(
        &hub,
        &room(&format!("weekly_schedule_calendrier_{today}")),
        expected,
    )
    .await;
    until_text(
        &hub,
        &room(&format!("weekly_schedule_normal_{today}")),
        "00:00/20",
    )
    .await;

    // A mode applied now: every room to its temperature, held.
    order(&hub, "chauffage:maison/mode", Value::from("Confort"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Confort").await;
    until(&hub, &room("occupied_heating_setpoint"), 19.0).await;

    // The burn test, clamped to the room's maximum, for a length.
    order(&hub, "chauffage:maison/mode_minutes", Value::Float(120.0))
        .await
        .unwrap();
    order(&hub, "chauffage:maison/mode", Value::from("Burn"))
        .await
        .unwrap();
    until(&hub, &room("occupied_heating_setpoint"), 25.0).await;
    let shown = hub
        .state(&point("chauffage:maison/mode_until"))
        .map(|s| s.value);
    assert!(
        matches!(shown.as_ref(), Some(Value::Text(t)) if !t.is_empty()),
        "{shown:?}"
    );

    // Back to the calendar: the step in force is the chosen programme's
    // (Normal plays: its own 20, the calendar's weeks untouched).
    order(&hub, "chauffage:maison/mode", Value::from("programme"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    until(&hub, &room("hold_minutes"), 0.0).await;
    until(&hub, &room("occupied_heating_setpoint"), 20.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_mode_s_temperature_changed_under_it_moves_the_calendar_and_the_rooms() {
    let (hub, cancel) = house_with_calendar().await;
    let (today, _other) = days();
    let room = |key: &str| format!("chauffage:parents/{key}");
    order(&hub, "chauffage:maison/mode", Value::from("Confort"))
        .await
        .unwrap();
    until(&hub, &room("occupied_heating_setpoint"), 19.0).await;

    // Confort given 21 °C: the mode keeps its name and its place, the
    // rooms and the calendar take the temperature.
    let changed = MODES_JSON.replace("\"Confort\", \"temp\": 19", "\"Confort\", \"temp\": 21");
    order(
        &hub,
        "chauffage:maison/modes",
        Value::from(changed.as_str()),
    )
    .await
    .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Confort").await;
    until(&hub, &room("occupied_heating_setpoint"), 21.0).await;
    until_text(
        &hub,
        &room(&format!("weekly_schedule_calendrier_{today}")),
        "00:00/17 08:00/5 18:00/21",
    )
    .await;
    cancel.cancel();
}

#[tokio::test]
async fn off_mode_cuts_every_room_and_its_end_plays_the_calendar() {
    let (hub, cancel) = house_with_calendar().await;
    let room = |key: &str| format!("chauffage:parents/{key}");
    order(&hub, "chauffage:maison/mode", Value::from("Off"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Off").await;
    until_text(&hub, &room("system_mode"), "off").await;
    until(&hub, "vannes:v/sp", 5.0).await;
    // Ended: the rooms to `auto` again, the calendar's step in force.
    order(&hub, "chauffage:maison/mode", Value::from("programme"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    until_text(&hub, &room("system_mode"), "auto").await;
    cancel.cancel();
}

#[tokio::test]
async fn only_the_rooms_a_mode_cut_go_back_to_auto() {
    let (hub, cancel) = house_with_calendar().await;
    let room = "chauffage:parents";
    let cut = || {
        hub.state(&point("chauffage:maison/mode_cut"))
            .map(|s| s.value)
    };
    let lifted = || {
        journaled(&hub).iter().any(|(key, from, to)| {
            key == "system_mode" && from == &Value::from("off") && to == &Value::from("auto")
        })
    };
    // The room off by hand: a warm mode leaves it as it is…
    order_to(&hub, "system_mode", Value::from("off"))
        .await
        .unwrap();
    order(&hub, "chauffage:maison/mode", Value::from("Confort"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Confort").await;
    assert_eq!(cut().unwrap(), Value::from("[]"));
    // …an Off mode does not cut it either (it was already off), and its
    // end leaves it off, not journaled.
    order(&hub, "chauffage:maison/mode", Value::from("Off"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Off").await;
    assert_eq!(cut().unwrap(), Value::from("[]"));
    order(&hub, "chauffage:maison/mode", Value::from("programme"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    until_text(&hub, &format!("{room}/system_mode"), "off").await;
    assert!(!lifted());
    // A room on when the Off mode comes: cut, and its end lifts it.
    order_to(&hub, "system_mode", Value::from("auto"))
        .await
        .unwrap();
    until_text(&hub, &format!("{room}/system_mode"), "auto").await;
    order(&hub, "chauffage:maison/mode", Value::from("Off"))
        .await
        .unwrap();
    until_text(&hub, &format!("{room}/system_mode"), "off").await;
    assert_eq!(cut().unwrap(), Value::from(r#"["parents"]"#));
    order(&hub, "chauffage:maison/mode", Value::from("programme"))
        .await
        .unwrap();
    until_text(&hub, &format!("{room}/system_mode"), "auto").await;
    assert!(lifted());
    cancel.cancel();
}

#[tokio::test]
async fn a_warm_mode_heats_the_rooms_the_house_cut() {
    let (hub, cancel) = house_with_calendar().await;
    let room = |key: &str| format!("chauffage:parents/{key}");
    // The house's own switch cuts every room…
    order(&hub, "chauffage:maison/system_mode", Value::from("off"))
        .await
        .unwrap();
    until_text(&hub, &room("system_mode"), "off").await;
    // …a warm mode applied now lifts them back to its temperature, the
    // house to `auto`, the cut rooms kept for the mode's end.
    order(&hub, "chauffage:maison/mode", Value::from("Confort"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Confort").await;
    until_text(&hub, "chauffage:maison/system_mode", "auto").await;
    until_text(&hub, &room("system_mode"), "auto").await;
    until(&hub, &room("occupied_heating_setpoint"), 19.0).await;
    assert_eq!(
        hub.state(&point("chauffage:maison/mode_cut"))
            .map(|s| s.value),
        Some(Value::from(r#"["parents"]"#))
    );
    cancel.cancel();
}

#[tokio::test]
async fn no_room_stays_cut_when_a_warm_mode_replaces_an_off_mode() {
    let (hub, cancel) = house_with_calendar().await;
    let room = |key: &str| format!("chauffage:parents/{key}");
    // An Off mode cuts every room, kept in `mode_cut`…
    order(&hub, "chauffage:maison/mode", Value::from("Off"))
        .await
        .unwrap();
    until_text(&hub, &room("system_mode"), "off").await;
    // …a warm mode applied over it lifts them (the list carries on)…
    order(&hub, "chauffage:maison/mode", Value::from("Confort"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Confort").await;
    until(&hub, &room("occupied_heating_setpoint"), 19.0).await;
    // …and its end leaves none of them cut.
    order(&hub, "chauffage:maison/mode", Value::from("programme"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    until_text(&hub, &room("system_mode"), "auto").await;
    let cut = hub
        .state(&point("chauffage:maison/mode_cut"))
        .map(|s| s.value);
    let gone = matches!(cut, None | Some(Value::Null)) || cut == Some(Value::from("[]"));
    assert!(gone, "{cut:?}");
    cancel.cancel();
}

#[tokio::test]
async fn a_room_cut_by_hand_during_a_mode_stays_cut_at_its_end() {
    let (hub, cancel) = house_with_calendar().await;
    let room = |key: &str| format!("chauffage:parents/{key}");
    // The house's switch cuts every room, kept for a warm mode's end…
    order(&hub, "chauffage:maison/system_mode", Value::from("off"))
        .await
        .unwrap();
    order(&hub, "chauffage:maison/mode", Value::from("Confort"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Confort").await;
    until_text(&hub, &room("system_mode"), "auto").await;
    // …the room switched off by hand leaves the mode's memory…
    order_to(&hub, "system_mode", Value::from("off"))
        .await
        .unwrap();
    until_text(&hub, &room("system_mode"), "off").await;
    assert_eq!(
        hub.state(&point("chauffage:maison/mode_cut"))
            .map(|s| s.value),
        Some(Value::from("[]"))
    );
    // …and the mode's end leaves it off, not lifted.
    order(&hub, "chauffage:maison/mode", Value::from("programme"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    until_text(&hub, &room("system_mode"), "off").await;
    cancel.cancel();
}

#[tokio::test]
async fn a_house_calling_it_calendrier_gives_the_calendar_its_place() {
    let (hub, cancel) = stand_ins_running().await;
    let house = r#"
        [heating_house]
        programmes = ["Normal", "calendrier"]
    "#;
    start(&hub, rooms(), Some(table(house)), |_| {}, &cancel);
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    order(&hub, "chauffage:maison/modes", Value::from(MODES_JSON))
        .await
        .unwrap();
    order(
        &hub,
        "chauffage:maison/day_types",
        Value::from(DAY_TYPES_JSON),
    )
    .await
    .unwrap();
    let (today, _other) = days();
    order(
        &hub,
        "chauffage:maison/week",
        Value::from(week_json("Travail").as_str()),
    )
    .await
    .unwrap();
    // The calendar writes the house's « calendrier »: a programme's key
    // is its weeks' identity, so it is the calendar's programme.
    until_text(
        &hub,
        &format!("chauffage:parents/weekly_schedule_calendrier_{today}"),
        "00:00/17 08:00/5 18:00/19",
    )
    .await;
    cancel.cancel();
}

#[tokio::test]
async fn an_off_mode_ended_while_moli_was_off_lifts_its_rooms() {
    let (hub, cancel) = stand_ins_running().await;
    let quick = |h: &mut Heating| h.minute = Duration::from_millis(100);
    let heating = CancellationToken::new();
    start(&hub, rooms(), Some(table(TWO)), quick, &heating);
    let room = "chauffage:parents/system_mode";
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    // A mode for one minute (a test minute is 100 ms), Off: the room cut.
    order(&hub, "chauffage:maison/modes", Value::from(MODES_JSON))
        .await
        .unwrap();
    order(&hub, "chauffage:maison/mode_minutes", Value::Int(1))
        .await
        .unwrap();
    order(&hub, "chauffage:maison/mode", Value::from("Off"))
        .await
        .unwrap();
    until_text(&hub, room, "off").await;
    // The end comes while Moli is stopped: the restart lifts the cutting,
    // as its end would have.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let heating = restart(heating, |c| {
        start(&hub, rooms(), Some(table(TWO)), quick, c);
    })
    .await;
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    until_text(&hub, room, "auto").await;
    heating.cancel();
    cancel.cancel();
}

#[tokio::test]
async fn the_calendar_leaves_the_hand_set_weeks_alone() {
    let (hub, cancel) = stand_ins_running().await;
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &cancel);
    let (today, _other) = days();
    let room = |key: &str| format!("chauffage:parents/{key}");
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    // A day set by hand on the first programme.
    let normal = room(&format!("weekly_schedule_normal_{today}"));
    order(&hub, &normal, Value::from("00:00/22")).await.unwrap();
    until(&hub, "vannes:v/sp", 22.0).await;
    // The calendar completes: its own programme's weeks, the hand's kept.
    order(&hub, "chauffage:maison/modes", Value::from(MODES_JSON))
        .await
        .unwrap();
    order(
        &hub,
        "chauffage:maison/day_types",
        Value::from(DAY_TYPES_JSON),
    )
    .await
    .unwrap();
    order(
        &hub,
        "chauffage:maison/week",
        Value::from(week_json("Travail").as_str()),
    )
    .await
    .unwrap();
    until_text(
        &hub,
        &room(&format!("weekly_schedule_calendrier_{today}")),
        "00:00/17 08:00/5 18:00/19",
    )
    .await;
    until_text(&hub, &normal, "00:00/22").await;
    until(&hub, "vannes:v/sp", 22.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_house_s_choice_ends_the_mode_in_force() {
    let (hub, cancel) = house_with_calendar().await;
    order(&hub, "chauffage:maison/mode", Value::from("Confort"))
        .await
        .unwrap();
    until_text(&hub, "chauffage:maison/mode", "Confort").await;
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 19.0).await;
    // The house's programme written over the mode: the mode ends there,
    // its hold dropped, the new programme plays.
    order(
        &hub,
        "chauffage:maison/programme",
        Value::from("Télétravail"),
    )
    .await
    .unwrap();
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    until(&hub, "chauffage:parents/hold_minutes", 0.0).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn an_agent_cannot_apply_a_mode_during_an_absence() {
    let (hub, cancel) = stand_ins_running().await;
    start_away(&hub, rooms(), "off", &cancel);
    until(&hub, "vannes:v/sp", 20.0).await;
    // The calendar written, so modes exist.
    order(&hub, "chauffage:maison/modes", Value::from(MODES_JSON))
        .await
        .unwrap();
    order(
        &hub,
        "chauffage:maison/day_types",
        Value::from(DAY_TYPES_JSON),
    )
    .await
    .unwrap();
    order(
        &hub,
        "chauffage:maison/week",
        Value::from(week_json("Travail").as_str()),
    )
    .await
    .unwrap();
    // Nobody home: an agent's mode refused (it would heat an empty
    // house), a person's lifts the absence and applies it.
    away(&hub, true).await;
    until_bool(&hub, "chauffage:maison/away", true).await;
    assert!(
        !try_as(
            &hub,
            "chauffage:maison/mode",
            Value::from("Confort"),
            Origin::Automation
        )
        .await
    );
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    assert!(
        try_as(
            &hub,
            "chauffage:maison/mode",
            Value::from("Confort"),
            Origin::Ui
        )
        .await
    );
    until_text(&hub, "chauffage:maison/mode", "Confort").await;
    until_bool(&hub, "chauffage:maison/away_lifted", true).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_calendar_that_orphans_a_slot_is_refused() {
    let (hub, cancel) = house_with_calendar().await;
    // A mode a day type leans on, renamed: refused, nothing written.
    let renamed = MODES_JSON.replace("\"Confort\"", "\"Confort2\"");
    assert!(
        order(
            &hub,
            "chauffage:maison/modes",
            Value::from(renamed.as_str())
        )
        .await
        .is_err()
    );
    // A week naming a day type that is not there: refused.
    assert!(
        order(
            &hub,
            "chauffage:maison/week",
            Value::from(week_json("Vacances").as_str())
        )
        .await
        .is_err()
    );
    // A mode that is not there: refused.
    assert!(
        order(&hub, "chauffage:maison/mode", Value::from("Vacances"))
            .await
            .is_err()
    );
    // The calendar untouched by the refusals.
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    let (today, _other) = days();
    until_text(
        &hub,
        &format!("chauffage:parents/weekly_schedule_calendrier_{today}"),
        "00:00/17 08:00/5 18:00/19",
    )
    .await;
    cancel.cancel();
}

/// The day types with Travail alone: dropping the one the weekend plays.
const TRAVAIL_ONLY: &str = r#"[
    {"name": "Travail", "slots": [
        {"time": "00:00", "mode": "Eco"},
        {"time": "08:00", "mode": "Off"},
        {"time": "18:00", "mode": "Confort"}
    ]}
]"#;

#[tokio::test]
async fn a_day_type_the_week_plays_is_kept_and_resolved_by_its_name() {
    let (hub, cancel) = house_with_calendar().await;
    // A week where the weekend plays Repos.
    let mixed = r#"{
        "monday": "Travail", "tuesday": "Travail", "wednesday": "Travail",
        "thursday": "Travail", "friday": "Travail",
        "saturday": "Repos", "sunday": "Repos"
    }"#;
    order(&hub, "chauffage:maison/week", Value::from(mixed))
        .await
        .unwrap();
    let saturday = "chauffage:parents/weekly_schedule_calendrier_saturday";
    // Saturday plays Repos: Eco, Confort, Eco, clamped to the room.
    until_text(&hub, saturday, "00:00/17 09:00/19 22:00/17").await;

    // Repos dropped while the weekend plays it: refused, the list stands.
    assert!(
        order(
            &hub,
            "chauffage:maison/day_types",
            Value::from(TRAVAIL_ONLY)
        )
        .await
        .is_err()
    );
    until_text(&hub, "chauffage:maison/day_types", DAY_TYPES_NORM).await;

    // Repos renamed: the old name would disappear, so it is refused too.
    let renamed = DAY_TYPES_JSON.replace("\"Repos\"", "\"Week-end\"");
    assert!(
        order(
            &hub,
            "chauffage:maison/day_types",
            Value::from(renamed.as_str())
        )
        .await
        .is_err()
    );
    until_text(&hub, "chauffage:maison/day_types", DAY_TYPES_NORM).await;
    until_text(&hub, "chauffage:maison/week", MIXED_WEEK).await;

    // The two day types swapped: the week names them, so Saturday still
    // plays the very same shape.
    let swapped = r#"[
        {"name": "Repos", "slots": [
            {"time": "00:00", "mode": "Eco"},
            {"time": "09:00", "mode": "Confort"},
            {"time": "22:00", "mode": "Eco"}
        ]},
        {"name": "Travail", "slots": [
            {"time": "00:00", "mode": "Eco"},
            {"time": "08:00", "mode": "Off"},
            {"time": "18:00", "mode": "Confort"}
        ]}
    ]"#;
    order(&hub, "chauffage:maison/day_types", Value::from(swapped))
        .await
        .unwrap();
    until_text(&hub, saturday, "00:00/17 09:00/19 22:00/17").await;

    // A type no day plays is dropped freely.
    order(
        &hub,
        "chauffage:maison/week",
        Value::from(week_json("Travail").as_str()),
    )
    .await
    .unwrap();
    order(
        &hub,
        "chauffage:maison/day_types",
        Value::from(TRAVAIL_ONLY),
    )
    .await
    .unwrap();
    until_text(&hub, "chauffage:maison/day_types", TRAVAIL_ONLY_NORM).await;
    cancel.cancel();
}

/// The day types as their point reads back (normalized, compact).
const DAY_TYPES_NORM: &str = r#"[{"name":"Travail","slots":[{"time":"00:00","mode":"Eco"},{"time":"08:00","mode":"Off"},{"time":"18:00","mode":"Confort"}]},{"name":"Repos","slots":[{"time":"00:00","mode":"Eco"},{"time":"09:00","mode":"Confort"},{"time":"22:00","mode":"Eco"}]}]"#;
const TRAVAIL_ONLY_NORM: &str = r#"[{"name":"Travail","slots":[{"time":"00:00","mode":"Eco"},{"time":"08:00","mode":"Off"},{"time":"18:00","mode":"Confort"}]}]"#;

/// The mixed week, as its point reads back (days in order, names quoted).
const MIXED_WEEK: &str = r#"{"friday":"Travail","monday":"Travail","saturday":"Repos","sunday":"Repos","thursday":"Travail","tuesday":"Travail","wednesday":"Travail"}"#;

#[tokio::test]
async fn day_types_and_a_week_need_the_modes_first() {
    let (hub, cancel) = stand_ins_running().await;
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &cancel);
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    assert!(
        order(
            &hub,
            "chauffage:maison/day_types",
            Value::from(DAY_TYPES_JSON)
        )
        .await
        .is_err()
    );
    assert!(
        order(
            &hub,
            "chauffage:maison/week",
            Value::from(week_json("Travail").as_str())
        )
        .await
        .is_err()
    );
    cancel.cancel();
}

#[tokio::test]
async fn the_calendar_and_the_mode_survive_a_restart() {
    let (hub, cancel) = stand_ins_running().await;
    let heating = CancellationToken::new();
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &heating);
    let (today, _other) = days();
    let day = format!("chauffage:parents/weekly_schedule_calendrier_{today}");
    until_text(&hub, "chauffage:maison/mode", "programme").await;
    order(&hub, "chauffage:maison/modes", Value::from(MODES_JSON))
        .await
        .unwrap();
    order(
        &hub,
        "chauffage:maison/day_types",
        Value::from(DAY_TYPES_JSON),
    )
    .await
    .unwrap();
    order(
        &hub,
        "chauffage:maison/week",
        Value::from(week_json("Travail").as_str()),
    )
    .await
    .unwrap();
    until_text(&hub, &day, "00:00/17 08:00/5 18:00/19").await;
    order(&hub, "chauffage:maison/mode", Value::from("Eco"))
        .await
        .unwrap();
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 17.0).await;

    heating.cancel();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let heating = CancellationToken::new();
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &heating);
    // The mode in force, its temperature, and the week, as they were.
    until_text(&hub, "chauffage:maison/mode", "Eco").await;
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 17.0).await;
    until_text(&hub, &day, "00:00/17 08:00/5 18:00/19").await;
    heating.cancel();
    cancel.cancel();
}

/// The heating with an absence point, looked at often: a minute is 50 ms.
fn start_away(hub: &Hub, rooms: Vec<Room>, away_mode: &str, cancel: &CancellationToken) {
    start_away_on(hub, rooms, "vannes:presence/away", away_mode, cancel);
}

fn start_away_on(
    hub: &Hub,
    rooms: Vec<Room>,
    point: &str,
    away_mode: &str,
    cancel: &CancellationToken,
) {
    let table = table(&format!(
        r#"
        [heating_house]
        programmes = ["Normal", "Vacances"]
        away = "{point}"
        away_delay = 2
        away_mode = "{away_mode}"
        "#
    ));
    start(
        hub,
        rooms,
        Some(table),
        |h| {
            h.tick = Duration::from_millis(20);
            h.minute = Duration::from_millis(50);
        },
        cancel,
    );
}

async fn away(hub: &Hub, on: bool) {
    order(hub, "vannes:presence/set", Value::Bool(on))
        .await
        .unwrap();
}

async fn order_as(hub: &Hub, at: &str, value: Value, origin: Origin) {
    hub.command(&point(at), value, origin, None).await.unwrap();
}

/// The heating stopped, then started again on the same hub (its points as
/// the state cache gives them back).
async fn restart(
    heating: CancellationToken,
    again: impl FnOnce(&CancellationToken),
) -> CancellationToken {
    heating.cancel();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let heating = CancellationToken::new();
    again(&heating);
    heating
}

#[tokio::test]
async fn nobody_home_the_rooms_play_frost_guard_over_what_was_chosen() {
    let (hub, cancel) = stand_ins_running().await;
    let heating = CancellationToken::new();
    start_away(&hub, rooms(), "off", &heating);
    let room = |key: &str| format!("chauffage:parents/{key}");
    until(&hub, "vannes:v/sp", 20.0).await;
    until_bool(&hub, "chauffage:maison/away", false).await;

    // Gone: the valves at their lowest after the delay; nothing the house or
    // the room chose is written over.
    away(&hub, true).await;
    until_bool(&hub, "chauffage:maison/away", true).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_text(&hub, &room("system_mode"), "auto").await;
    until(&hub, &room("occupied_heating_setpoint"), 20.0).await;
    until_text(&hub, "chauffage:maison/system_mode", "auto").await;
    until_text(&hub, "chauffage:maison/programme", "Normal").await;

    // Restarted while nobody is home: still away, at once.
    let heating = restart(heating, |c| start_away(&hub, rooms(), "off", c)).await;
    until_bool(&hub, "chauffage:maison/away", true).await;
    until(&hub, "vannes:v/sp", 5.0).await;

    // Back: the room's own again.
    away(&hub, false).await;
    until_bool(&hub, "chauffage:maison/away", false).await;
    until(&hub, "vannes:v/sp", 20.0).await;

    // A room held in `heat` is frost-guarded too, and holds again on return.
    order(&hub, &room("system_mode"), Value::from("heat"))
        .await
        .unwrap();
    order(&hub, &room("occupied_heating_setpoint"), Value::Float(22.0))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 22.0).await;
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_text(&hub, &room("system_mode"), "heat").await;
    away(&hub, false).await;
    until(&hub, "vannes:v/sp", 22.0).await;
    order(&hub, &room("system_mode"), Value::from("auto"))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 20.0).await;
    heating.cancel();
    cancel.cancel();
}

#[tokio::test]
async fn only_a_person_setting_the_house_lifts_the_absence_kept_across_a_restart() {
    let (hub, cancel) = stand_ins_running().await;
    let heating = CancellationToken::new();
    start_away(&hub, rooms(), "off", &heating);
    until(&hub, "vannes:v/sp", 20.0).await;
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;

    // An automation changes the choice played on return, nothing more.
    let programme = "chauffage:maison/programme";
    order_as(&hub, programme, Value::from("Vacances"), Origin::Automation).await;
    until_text(&hub, programme, "Vacances").await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_bool(&hub, "chauffage:maison/away_lifted", false).await;

    // A person: lifted until the return, and after a restart too.
    order_as(&hub, programme, Value::from("Normal"), Origin::Ui).await;
    until_bool(&hub, "chauffage:maison/away_lifted", true).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    let heating = restart(heating, |c| start_away(&hub, rooms(), "off", c)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    until_bool(&hub, "chauffage:maison/away_lifted", true).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    away(&hub, false).await;
    until_bool(&hub, "chauffage:maison/away", false).await;
    until_bool(&hub, "chauffage:maison/away_lifted", false).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    heating.cancel();
    cancel.cancel();
}

#[tokio::test]
async fn a_person_ordering_a_room_takes_it_out_of_the_absence_until_it_ends() {
    let (hub, cancel) = stand_ins_running().await;
    let heating = CancellationToken::new();
    start_away(&hub, rooms(), "off", &heating);
    let room = |key: &str| format!("chauffage:parents/{key}");
    until(&hub, "vannes:v/sp", 20.0).await;
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;

    // An automation's setpoint is the room's on return only.
    let setpoint = room("occupied_heating_setpoint");
    order_as(&hub, &setpoint, Value::Float(21.0), Origin::Automation).await;
    until(&hub, &setpoint, 21.0).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_bool(&hub, &room("away_lifted"), false).await;

    // A person's: the room out of the absence, after a restart too.
    order_as(&hub, &setpoint, Value::Float(22.0), Origin::Ui).await;
    until_bool(&hub, &room("away_lifted"), true).await;
    until(&hub, "vannes:v/sp", 22.0).await;
    until_bool(&hub, "chauffage:maison/away", true).await;
    let heating = restart(heating, |c| start_away(&hub, rooms(), "off", c)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    until_bool(&hub, &room("away_lifted"), true).await;
    until(&hub, "vannes:v/sp", 20.0).await;

    // The absence over: the room is like the others again.
    away(&hub, false).await;
    until_bool(&hub, &room("away_lifted"), false).await;
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    heating.cancel();
    cancel.cancel();
}

#[tokio::test]
async fn nobody_home_the_rooms_play_the_away_programme() {
    let (hub, cancel) = stand_ins_running().await;
    start_away(&hub, rooms(), "Vacances", &cancel);
    let (today, _) = days();
    let room = |key: &str| format!("chauffage:parents/{key}");
    let day = room(&format!("weekly_schedule_{today}"));
    until_text(&hub, "chauffage:maison/programme", "Normal").await;
    order(
        &hub,
        &room(&format!("weekly_schedule_vacances_{today}")),
        Value::from("00:00/16"),
    )
    .await
    .unwrap();
    until(&hub, "vannes:v/sp", 20.0).await;

    // The away programme played; the house's choice and its days stay.
    away(&hub, true).await;
    until(&hub, &room("occupied_heating_setpoint"), 16.0).await;
    until(&hub, "vannes:v/sp", 16.0).await;
    until_text(&hub, &day, "00:00/20").await;
    until_text(&hub, "chauffage:maison/programme", "Normal").await;

    // `weekly_schedule_<day>` writes the chosen programme, played on return.
    order(&hub, &day, Value::from("00:00/18")).await.unwrap();
    until_text(
        &hub,
        &room(&format!("weekly_schedule_normal_{today}")),
        "00:00/18",
    )
    .await;
    until_text(
        &hub,
        &room(&format!("weekly_schedule_vacances_{today}")),
        "00:00/16",
    )
    .await;
    until(&hub, "vannes:v/sp", 16.0).await;
    away(&hub, false).await;
    until(&hub, &room("occupied_heating_setpoint"), 18.0).await;
    until(&hub, "vannes:v/sp", 18.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_forced_room_is_frost_guarded_while_nobody_is_home() {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    let forced = || {
        toml::from_str::<File>(
            r#"
            [[heating]]
            id = "bureau"
            name = "Bureau"
            sensor = "maison:piece/value"
            valves = ["vannes:v/sp"]
            initial = 20.0
            regulation = "force"
            "#,
        )
        .unwrap()
        .heating
    };
    let (hub, cancel) = stand_ins_running().await;
    start_away(&hub, forced(), "off", &cancel);
    // Under its setpoint: wide open (20 + 4), heat asked for.
    order(&hub, "maison:piece/value", Value::Float(19.5))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 24.0).await;
    until_bool(&hub, "chauffage:bureau/heat_demand", true).await;
    // Nobody home: the valve's lowest, not the forced setpoint.
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until_bool(&hub, "chauffage:bureau/heat_demand", false).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    away(&hub, false).await;
    until(&hub, "vannes:v/sp", 24.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_writable_absence_point_is_never_followed() {
    let (hub, cancel) = stand_ins_running().await;
    start_away_on(&hub, rooms(), "maison:absent/on", "off", &cancel);
    until(&hub, "vannes:v/sp", 20.0).await;
    order(&hub, "maison:absent/on", Value::Bool(true))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    until_bool(&hub, "chauffage:maison/away", false).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn an_agent_s_order_to_the_house_waits_for_a_person_when_a_room_is_protected() {
    let options = HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_rooms: vec!["Chambre".into()],
            ..Default::default()
        },
        ..HubOptions::default()
    };
    let (hub, cancel) = stand_ins_with(options).await;
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &cancel);
    until_text(&hub, "chauffage:maison/programme", "Normal").await;
    let at = point("chauffage:maison/programme");
    let value = Value::from("Télétravail");
    assert!(hub.would_hold(&at, Some(&value), Origin::Mcp).is_some());
    assert!(hub.would_hold(&at, Some(&value), Origin::Ui).is_none());
    let mode = point("chauffage:maison/system_mode");
    assert!(
        hub.would_hold(&mode, Some(&Value::from("off")), Origin::Mcp)
            .is_some()
    );
    // A mode applied now is an order to the house too: held for an agent.
    let mode_now = point("chauffage:maison/mode");
    assert!(
        hub.would_hold(&mode_now, Some(&Value::from("Confort")), Origin::Mcp)
            .is_some()
    );
    assert!(
        hub.would_hold(&mode_now, Some(&Value::from("Confort")), Origin::Ui)
            .is_none()
    );
    cancel.cancel();
}

#[tokio::test]
async fn without_the_programmes_each_room_keeps_the_first_one_s_week() {
    let (hub, cancel) = stand_ins_running().await;
    let heating = CancellationToken::new();
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &heating);
    let (today, _) = days();
    let room = |key: &str| format!("chauffage:parents/{key}");
    let day = room(&format!("weekly_schedule_{today}"));
    until_text(&hub, "chauffage:maison/programme", "Normal").await;
    order(
        &hub,
        "chauffage:maison/programme",
        Value::from("Télétravail"),
    )
    .await
    .unwrap();
    order(&hub, &day, Value::from("00:00/22")).await.unwrap();
    until(&hub, "vannes:v/sp", 22.0).await;

    // `[heating_house]` removed: Normal's week, not the one played last.
    let heating = restart(heating, |c| start(&hub, rooms(), None, |_| {}, c)).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    until_text(&hub, &day, "00:00/20").await;
    until(&hub, "vannes:v/sp", 20.0).await;
    assert!(hub.device(&DeviceId::from("chauffage:maison")).is_none());
    heating.cancel();
    cancel.cancel();
}

async fn try_as(hub: &Hub, at: &str, value: Value, origin: Origin) -> bool {
    hub.command(&point(at), value, origin, None).await.is_ok()
}

#[tokio::test]
async fn the_absence_ends_boosts_and_holds_and_a_programme_change_applies_over_a_hold() {
    let (hub, cancel) = stand_ins_running().await;
    start_away(&hub, rooms(), "off", &cancel);
    let room = |key: &str| format!("chauffage:parents/{key}");
    until(&hub, "vannes:v/sp", 20.0).await;

    // Held at 21: a change of the house's programme applies all the same.
    order(&hub, &room("occupied_heating_setpoint"), Value::Float(21.0))
        .await
        .unwrap();
    order(&hub, &room("hold_minutes"), Value::Int(600))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 21.0).await;
    let (today, _) = days();
    order(
        &hub,
        &room(&format!("weekly_schedule_vacances_{today}")),
        Value::from("00:00/19"),
    )
    .await
    .unwrap();
    order(&hub, "chauffage:maison/programme", Value::from("Vacances"))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 19.0).await;
    assert!(left(&hub, "hold_until").is_none());
    order(&hub, "chauffage:maison/programme", Value::from("Normal"))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 20.0).await;

    // A boost and a hold, then nobody home: both end, the valves at their
    // lowest; back, the schedule's 20, not 22.
    order(&hub, &room("boost"), Value::Float(2.0))
        .await
        .unwrap();
    order(&hub, &room("boost_minutes"), Value::Int(600))
        .await
        .unwrap();
    order(&hub, &room("hold_minutes"), Value::Int(600))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 22.0).await;
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    until(&hub, &room("boost"), 0.0).await;
    assert!(left(&hub, "hold_until").is_none());
    away(&hub, false).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn the_house_s_mode_ends_boosts_and_holds() {
    let (hub, cancel) = stand_ins_running().await;
    start(
        &hub,
        rooms(),
        Some(table(TWO)),
        |h| h.tick = Duration::from_millis(20),
        &cancel,
    );
    let room = |key: &str| format!("chauffage:parents/{key}");
    until(&hub, "vannes:v/sp", 20.0).await;
    order(&hub, &room("boost"), Value::Float(2.0))
        .await
        .unwrap();
    order(&hub, &room("boost_minutes"), Value::Int(600))
        .await
        .unwrap();
    order(&hub, &room("hold_minutes"), Value::Int(600))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 22.0).await;
    order(&hub, "chauffage:maison/system_mode", Value::from("off"))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 5.0).await;
    until(&hub, &room("boost"), 0.0).await;
    assert!(left(&hub, "hold_until").is_none());
    order(&hub, "chauffage:maison/system_mode", Value::from("auto"))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 20.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_person_s_boost_or_hold_takes_the_room_out_of_the_absence_once_taken() {
    let (hub, cancel) = stand_ins_running().await;
    let heating = CancellationToken::new();
    start_away(&hub, rooms(), "off", &heating);
    let room = |key: &str| format!("chauffage:parents/{key}");
    until(&hub, "vannes:v/sp", 20.0).await;
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;

    // Refused by the room (no boost to lengthen): nothing lifted.
    assert!(!try_as(&hub, &room("boost_minutes"), Value::Int(30), Origin::Ui).await);
    tokio::time::sleep(Duration::from_millis(150)).await;
    until_bool(&hub, &room("away_lifted"), false).await;
    until(&hub, "vannes:v/sp", 5.0).await;

    // A person's boost: out of the absence, the schedule's 20 and the boost.
    assert!(try_as(&hub, &room("boost"), Value::Float(2.0), Origin::Ui).await);
    until_bool(&hub, &room("away_lifted"), true).await;
    until(&hub, "vannes:v/sp", 22.0).await;
    away(&hub, false).await;
    until_bool(&hub, &room("away_lifted"), false).await;
    order(&hub, &room("boost"), Value::Float(0.0))
        .await
        .unwrap();
    until(&hub, "vannes:v/sp", 20.0).await;

    // A person's hold: the same.
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    assert!(try_as(&hub, &room("hold_minutes"), Value::Int(120), Origin::Ui).await);
    until_bool(&hub, &room("away_lifted"), true).await;
    until(&hub, "vannes:v/sp", 20.0).await;
    assert!(left(&hub, "hold_until").is_some());

    // A room in `heat` cannot be held: the order refused, still away.
    away(&hub, false).await;
    until_bool(&hub, &room("away_lifted"), false).await;
    order(&hub, &room("system_mode"), Value::from("heat"))
        .await
        .unwrap();
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    assert!(!try_as(&hub, &room("hold_minutes"), Value::Int(120), Origin::Ui).await);
    tokio::time::sleep(Duration::from_millis(150)).await;
    until_bool(&hub, &room("away_lifted"), false).await;
    until(&hub, "vannes:v/sp", 5.0).await;
    heating.cancel();
    cancel.cancel();
}

#[tokio::test]
async fn a_person_s_hold_outlives_the_return_and_ending_one_never_lifts_the_absence() {
    let (hub, cancel) = stand_ins_running().await;
    start_away(&hub, rooms(), "off", &cancel);
    let room = |key: &str| format!("chauffage:parents/{key}");
    until(&hub, "vannes:v/sp", 20.0).await;
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 5.0).await;

    // Ending a boost or a hold, or none: the room stays away.
    for (key, value) in [
        ("boost", Value::Float(0.0)),
        ("boost_minutes", Value::Int(0)),
        ("hold_minutes", Value::Int(0)),
    ] {
        assert!(try_as(&hub, &room(key), value, Origin::Ui).await, "{key}");
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    until_bool(&hub, &room("away_lifted"), false).await;
    until(&hub, "vannes:v/sp", 5.0).await;

    // Held at 22 for 2 h by a person: out of the absence, and still held
    // once someone is back.
    order(&hub, &room("occupied_heating_setpoint"), Value::Float(22.0))
        .await
        .unwrap();
    order(&hub, &room("hold_minutes"), Value::Int(120))
        .await
        .unwrap();
    until_bool(&hub, &room("away_lifted"), true).await;
    until(&hub, "vannes:v/sp", 22.0).await;
    away(&hub, false).await;
    until_bool(&hub, "chauffage:maison/away", false).await;
    until_bool(&hub, &room("away_lifted"), false).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    until(&hub, &room("occupied_heating_setpoint"), 22.0).await;
    until(&hub, "vannes:v/sp", 22.0).await;
    assert!(left(&hub, "hold_until").is_some());
    cancel.cancel();
}

#[tokio::test]
async fn a_hold_over_during_the_absence_gives_the_played_programme_s_step() {
    let (hub, cancel) = stand_ins_running().await;
    let mut held = rooms();
    held[0].hold_default_minutes = 4;
    start_away(&hub, held, "Vacances", &cancel);
    let (today, _) = days();
    let room = |key: &str| format!("chauffage:parents/{key}");
    until_text(&hub, "chauffage:maison/programme", "Normal").await;
    order(
        &hub,
        &room(&format!("weekly_schedule_vacances_{today}")),
        Value::from("00:00/16"),
    )
    .await
    .unwrap();
    away(&hub, true).await;
    until(&hub, "vannes:v/sp", 16.0).await;

    // An automation's setpoint, held for a while (the room stays away):
    // over, the away programme's 16, not the chosen one's 20.
    order_as(
        &hub,
        &room("occupied_heating_setpoint"),
        Value::Float(21.0),
        Origin::Automation,
    )
    .await;
    until(&hub, "vannes:v/sp", 21.0).await;
    until_bool(&hub, &room("away_lifted"), false).await;
    until(&hub, "vannes:v/sp", 16.0).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    until(&hub, "vannes:v/sp", 16.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn without_the_programmes_after_a_real_restart_the_first_one_s_week() {
    let dir = std::env::temp_dir().join(format!(
        "moli-heating-programmes-{}-{}",
        std::process::id(),
        now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let options = || HubOptions {
        state_path: Some(dir.join("state.json")),
        ..HubOptions::default()
    };
    let (today, _) = days();
    let day = format!("chauffage:parents/weekly_schedule_{today}");

    let (hub, cancel) = stand_ins_with(options()).await;
    start(&hub, rooms(), Some(table(TWO)), |_| {}, &cancel);
    until_text(&hub, "chauffage:maison/programme", "Normal").await;
    order(
        &hub,
        "chauffage:maison/programme",
        Value::from("Télétravail"),
    )
    .await
    .unwrap();
    order(&hub, &day, Value::from("00:00/22")).await.unwrap();
    until(&hub, "vannes:v/sp", 22.0).await;
    hub.persist_state().await.unwrap();
    cancel.cancel();
    tokio::time::sleep(Duration::from_millis(50)).await;

    // A new hub from the state on disk, the heating without `[heating_house]`.
    let (hub, cancel) = stand_ins_with(options()).await;
    start(&hub, rooms(), None, |_| {}, &cancel);
    until_text(&hub, &day, "00:00/20").await;
    until(&hub, "chauffage:parents/occupied_heating_setpoint", 20.0).await;
    for _ in 0..100 {
        if hub.device(&DeviceId::from("chauffage:maison")).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(hub.device(&DeviceId::from("chauffage:maison")).is_none());
    cancel.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bad_house_is_refused() {
    let good = || {
        table(
            r#"
            [heating_house]
            programmes = ["Normal", "Télétravail", "Vacances d'été"]
            away = "personnes:maison/everyone_away"
            away_mode = "Vacances d'été"
            "#,
        )
    };
    assert!(house::check(&good(), &rooms()).is_ok());
    assert_eq!(house::key("Vacances d'été"), "vacances_d_ete");
    assert_eq!(house::key(" Télé-travail 2 "), "tele_travail_2");
    let cases: [fn(&mut House); 8] = [
        |h| h.programmes.clear(),
        |h| h.programmes[1] = String::new(),
        |h| h.programmes[1] = " Normal".into(),
        |h| h.programmes[1] = "normal".into(),
        |h| h.programmes[1] = "!!".into(),
        |h| h.away = Some("chauffage:parents/system_mode".into()),
        |h| h.away_mode = "Absent".into(),
        |h| h.away_delay = 2000,
    ];
    for (i, change) in cases.iter().enumerate() {
        let mut table = good();
        change(&mut table);
        assert!(house::check(&table, &rooms()).is_err(), "case {i}");
    }
    let mut taken = rooms();
    taken[0].id = house::DEVICE.into();
    assert!(house::check(&good(), &taken).is_err());
    assert!(house::check(&good(), &[]).is_err());
}

/// Two boiler relays, `a` and `b`, each a writable `on`. Every order is
/// counted, and what `a` was told and did is kept. With `refuse`, refused;
/// with `fail`, answered by an error. Once, for an ON: with `late`, an error
/// too, but carried out 150 ms later; with `slow`, accepted, but carried out
/// 150 ms later; with `unknown`, carried out unreported, its outcome unknown.
#[derive(Clone, Debug, Default)]
struct Relays {
    orders: Arc<std::sync::atomic::AtomicUsize>,
    refuse: Arc<std::sync::atomic::AtomicBool>,
    fail: Arc<std::sync::atomic::AtomicBool>,
    late: Arc<std::sync::atomic::AtomicBool>,
    slow: Arc<std::sync::atomic::AtomicBool>,
    unknown: Arc<std::sync::atomic::AtomicBool>,
    told: Arc<std::sync::Mutex<Vec<(std::time::Instant, bool)>>>,
    done: Arc<std::sync::Mutex<Vec<(std::time::Instant, bool)>>>,
}

impl Relays {
    fn orders(&self) -> usize {
        self.orders.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn set(flag: &std::sync::atomic::AtomicBool, on: bool) {
        flag.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    fn take(flag: &std::sync::atomic::AtomicBool) -> bool {
        flag.swap(false, std::sync::atomic::Ordering::SeqCst)
    }

    /// When `a` switched, from off, and to what.
    fn switches(&self) -> Vec<(std::time::Instant, bool)> {
        let mut last = false;
        let mut switches = Vec::new();
        for &(at, on) in self.done.lock().unwrap().iter() {
            if on != last {
                switches.push((at, on));
                last = on;
            }
        }
        switches
    }

    fn did(&self) -> Vec<bool> {
        self.switches().iter().map(|&(_, on)| on).collect()
    }

    /// The shortest time `a` stayed on or off between two switches.
    fn shortest(&self) -> Option<Duration> {
        self.switches().windows(2).map(|w| w[1].0 - w[0].0).min()
    }

    /// The values `a` was told, with when.
    fn told(&self) -> Vec<(std::time::Instant, bool)> {
        self.told.lock().unwrap().clone()
    }
}

impl Driver for Relays {
    fn kind(&self) -> &'static str {
        "relays"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            for native in ["a", "b"] {
                let id = ctx.device_id(native);
                ctx.upsert_device(Device {
                    id: id.clone(),
                    instance: ctx.instance().clone(),
                    native_name: native.into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: Some("Chaufferie".into()),
                    members: Vec::new(),
                    points: vec![PointSpec {
                        key: "on".into(),
                        label: "on".into(),
                        kind: Kind::Binary,
                        access: Access {
                            read: true,
                            write: true,
                        },
                        unit: None,
                        semantic: Semantic::OnOff,
                    }],
                });
                ctx.set_state(&id, "on", Value::Bool(false));
            }
            ctx.ready();
            let a = ctx.device_id("a");
            while let Some(command) = ctx.next_command().await {
                self.orders
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let (id, key, value) = (
                    command.device.id.clone(),
                    command.key.clone(),
                    command.value.clone(),
                );
                let on = match value {
                    Value::Bool(on) if id == a => Some(on),
                    _ => None,
                };
                if let Some(on) = on {
                    self.told
                        .lock()
                        .unwrap()
                        .push((std::time::Instant::now(), on));
                }
                let did = |at| {
                    if let Some(on) = on {
                        self.done.lock().unwrap().push((at, on));
                    }
                };
                if self.refuse.load(std::sync::atomic::Ordering::SeqCst) {
                    command.reply_refused("asleep".into());
                } else if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                    command.reply(Err("no answer".into()));
                } else if on == Some(true) && Self::take(&self.late) {
                    command.reply(Err("no answer".into()));
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    did(std::time::Instant::now());
                    ctx.set_state(&id, &key, value);
                } else if on == Some(true) && Self::take(&self.slow) {
                    command.reply(Ok(()));
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    did(std::time::Instant::now());
                    ctx.set_state(&id, &key, value);
                } else if on == Some(true) && Self::take(&self.unknown) {
                    did(std::time::Instant::now());
                    command.reply_outcome_unknown();
                } else {
                    did(std::time::Instant::now());
                    ctx.set_state(&id, &key, value);
                    command.reply(Ok(()));
                }
            }
            Ok(())
        })
    }
}

fn two_rooms() -> Vec<Room> {
    #[derive(Deserialize)]
    struct File {
        heating: Vec<Room>,
    }
    toml::from_str::<File>(
        r#"
        [[heating]]
        id = "parents"
        name = "Chambre"
        sensor = "maison:piece/value"
        valves = ["vannes:v/sp"]
        initial = 20.0
        [[heating]]
        id = "bureau"
        name = "Bureau"
        sensor = "maison:vanne_t/value"
        valves = ["vannes:entiere/sp"]
        initial = 20.0
        "#,
    )
    .unwrap()
    .heating
}

fn sources(text: &str) -> Vec<Source> {
    #[derive(Deserialize)]
    struct File {
        heating_source: Vec<Source>,
    }
    toml::from_str::<File>(text).unwrap().heating_source
}

/// The relays, beside the stand-ins.
async fn relays_on(hub: &Hub, cancel: &CancellationToken) -> Relays {
    let relays = Relays::default();
    spawn_driver(
        hub,
        InstanceId::from("relais"),
        Arc::new(relays.clone()),
        cancel.clone(),
    );
    until_bool(hub, "relais:b/on", false).await;
    relays
}

/// Looked at every 20 ms, a minute of 100 ms.
fn quick(h: &mut Heating, sources: Vec<Source>) {
    h.tick = Duration::from_millis(20);
    h.minute = Duration::from_millis(100);
    h.sources = sources;
}

/// The house with its relays and its sources.
async fn boiler_house(
    rooms: Vec<Room>,
    sources: Vec<Source>,
    tune: impl FnOnce(&mut Heating),
) -> (Hub, CancellationToken, Relays) {
    let (hub, cancel) = stand_ins_running().await;
    let relays = relays_on(&hub, &cancel).await;
    start(
        &hub,
        rooms,
        None,
        |h| {
            quick(h, sources);
            tune(h);
        },
        &cancel,
    );
    (hub, cancel, relays)
}

async fn sensor(hub: &Hub, at: &str, value: f64) {
    hub.command(&point(at), Value::Float(value), Origin::Ui, None)
        .await
        .unwrap();
}

fn number(hub: &Hub, at: &str) -> f64 {
    hub.state(&point(at))
        .and_then(|s| s.value.as_f64())
        .unwrap_or(f64::NAN)
}

const BOILER: &str = r#"
    [[heating_source]]
    id = "chaudiere"
    name = "Chaudière"
    switch = "relais:a/on"
"#;

#[tokio::test]
async fn the_source_starts_when_a_room_asks_and_stops_when_none_does() {
    let (hub, cancel, relays) = boiler_house(
        rooms(),
        sources(&format!("{BOILER}min_on = 0\nmin_off = 0\nkeepalive = 0\n")),
        |_| {},
    )
    .await;
    let source = |key: &str| format!("chauffage:chaudiere/{key}");
    // 20.9 for 20: nobody asks, the relay is told so once.
    until_bool(&hub, &source("demand"), false).await;
    until_text(&hub, &source("demanding"), "").await;
    until_bool(&hub, &source("on"), false).await;
    for _ in 0..50 {
        if relays.orders() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(relays.orders(), 1);
    assert_eq!(
        hub.device(&DeviceId::from("chauffage:chaudiere"))
            .unwrap()
            .device
            .members,
        [DeviceId::from("relais:a")]
    );

    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    until_bool(&hub, &source("on"), true).await;
    until_bool(&hub, &source("demand"), true).await;
    until_text(&hub, &source("demanding"), "Chambre").await;
    until(&hub, &source("starts_today"), 1.0).await;

    sensor(&hub, "maison:piece/value", 21.0).await;
    until_bool(&hub, "relais:a/on", false).await;
    until_text(&hub, &source("demanding"), "").await;

    // A room switched off asks for nothing, whatever its sensor.
    sensor(&hub, "maison:piece/value", 19.0).await;
    until_bool(&hub, "relais:a/on", true).await;
    until(&hub, &source("starts_today"), 2.0).await;
    hub.command(
        &point("chauffage:parents/system_mode"),
        Value::from("off"),
        Origin::Ui,
        None,
    )
    .await
    .unwrap();
    until_bool(&hub, "relais:a/on", false).await;
    cancel.cancel();
}

#[tokio::test]
async fn the_source_waits_its_delay_and_never_short_cycles() {
    // A minute of 100 ms: 60 s of delay is 100 ms, 4 minutes 400 ms.
    let (hub, cancel, _) = boiler_house(
        rooms(),
        sources(&format!(
            "{BOILER}delay = 60\nmin_on = 4\nmin_off = 4\nkeepalive = 0\n"
        )),
        |_| {},
    )
    .await;
    until_bool(&hub, "relais:a/on", false).await;
    tokio::time::sleep(Duration::from_millis(450)).await;
    let asked = std::time::Instant::now();
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    assert!(asked.elapsed() >= Duration::from_millis(100), "delay");

    let on = std::time::Instant::now();
    sensor(&hub, "maison:piece/value", 21.0).await;
    until_bool(&hub, "relais:a/on", false).await;
    assert!(
        on.elapsed() >= Duration::from_millis(330),
        "min_on: {:?}",
        on.elapsed()
    );

    let off = std::time::Instant::now();
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    assert!(
        off.elapsed() >= Duration::from_millis(330),
        "min_off: {:?}",
        off.elapsed()
    );
    until(&hub, "chauffage:chaudiere/starts_today", 2.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn the_state_is_sent_again_at_the_keepalive_pace_and_retried_when_refused() {
    // Every minute (100 ms), unchanged: not at every look (20 ms).
    let (hub, cancel, relays) = boiler_house(
        rooms(),
        sources(&format!("{BOILER}keepalive = 1\n")),
        |_| {},
    )
    .await;
    until_bool(&hub, "chauffage:chaudiere/on", false).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let before = relays.orders();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let sent = relays.orders() - before;
    assert!((3..=12).contains(&sent), "{sent} orders in 600 ms");

    // Refused: tried again at the same pace, not at every look.
    relays
        .refuse
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let before = relays.orders();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let tried = relays.orders() - before;
    assert!((3..=12).contains(&tried), "{tried} tries in 600 ms");
    cancel.cancel();
}

fn refuse(relays: &Relays, refused: bool) {
    relays
        .refuse
        .store(refused, std::sync::atomic::Ordering::SeqCst);
}

#[tokio::test]
async fn min_on_and_min_off_count_from_the_order_the_relay_took() {
    // A minute of 100 ms: an order every 200 ms, 4 minutes 400 ms.
    let (hub, cancel, relays) = boiler_house(
        rooms(),
        sources(&format!(
            "{BOILER}min_on = 4
min_off = 4
keepalive = 2
"
        )),
        |_| {},
    )
    .await;
    let source = |key: &str| format!("chauffage:chaudiere/{key}");
    until_bool(&hub, "relais:a/on", false).await;
    tokio::time::sleep(Duration::from_millis(450)).await;

    // Start refused: the relay is still off, and so is the source.
    refuse(&relays, true);
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, &source("demand"), true).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        hub.state(&point(&source("on"))).map(|s| s.value),
        Some(Value::Bool(false))
    );
    assert_eq!(number(&hub, &source("starts_today")), 0.0);

    // Taken when tried again; the demand ends at once: still min_on.
    refuse(&relays, false);
    until_bool(&hub, "relais:a/on", true).await;
    let on = std::time::Instant::now();
    until(&hub, &source("starts_today"), 1.0).await;
    sensor(&hub, "maison:piece/value", 21.0).await;
    until_bool(&hub, "relais:a/on", false).await;
    assert!(
        on.elapsed() >= Duration::from_millis(330),
        "min_on: {:?}",
        on.elapsed()
    );

    // The same for a stop refused, then taken: min_off from then.
    sensor(&hub, "maison:piece/value", 19.5).await;
    tokio::time::sleep(Duration::from_millis(450)).await;
    until_bool(&hub, "relais:a/on", true).await;
    tokio::time::sleep(Duration::from_millis(450)).await;
    refuse(&relays, true);
    sensor(&hub, "maison:piece/value", 21.0).await;
    until_bool(&hub, &source("demand"), false).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        hub.state(&point("relais:a/on")).map(|s| s.value),
        Some(Value::Bool(true))
    );
    assert_eq!(
        hub.state(&point(&source("on"))).map(|s| s.value),
        Some(Value::Bool(true))
    );
    refuse(&relays, false);
    until_bool(&hub, "relais:a/on", false).await;
    let off = std::time::Instant::now();
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    assert!(
        off.elapsed() >= Duration::from_millis(330),
        "min_off: {:?}",
        off.elapsed()
    );
    cancel.cancel();
}

/// The house's relay, its source off and past the start's `min_off`.
async fn cycling_house(times: &str) -> (Hub, CancellationToken, Relays) {
    let (hub, cancel, relays) =
        boiler_house(rooms(), sources(&format!("{BOILER}{times}")), |_| {}).await;
    until_bool(&hub, "relais:a/on", false).await;
    tokio::time::sleep(Duration::from_millis(450)).await;
    (hub, cancel, relays)
}

/// The first ON `a` was told from its `from`th order on: its index, when.
async fn first_on(relays: &Relays, from: usize) -> (usize, std::time::Instant) {
    for _ in 0..600 {
        let told = relays.told();
        if let Some(i) = told[from..].iter().position(|&(_, on)| on) {
            return (from + i, told[from + i].0);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("relais:a never told ON: {:?}", relays.told());
}

#[tokio::test]
async fn an_order_carried_out_after_an_error_is_not_undone_before_min_on() {
    // An error, then the relay obeys and says so (the hub sent it again,
    // or it was slow): it runs its min_on, counted from its report.
    let (hub, cancel, relays) = cycling_house("min_on = 4\nmin_off = 4\nkeepalive = 2\n").await;
    Relays::set(&relays.late, true);
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    sensor(&hub, "maison:piece/value", 21.0).await;
    until(&hub, "chauffage:chaudiere/starts_today", 1.0).await;
    until_bool(&hub, "relais:a/on", false).await;
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    assert_eq!(relays.did(), [true, false, true]);
    let shortest = relays.shortest().unwrap();
    assert!(shortest >= Duration::from_millis(330), "{shortest:?}");
    until(&hub, "chauffage:chaudiere/starts_today", 2.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn an_order_accepted_but_carried_out_late_counts_from_the_relay_s_report() {
    // Accepted, then carried out late (a bridge that took it while
    // restarting, the hub sending it again): min_on from the relay's report.
    let (hub, cancel, relays) = cycling_house("min_on = 4\nmin_off = 4\nkeepalive = 2\n").await;
    Relays::set(&relays.slow, true);
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    sensor(&hub, "maison:piece/value", 21.0).await;
    until_bool(&hub, "relais:a/on", false).await;
    Relays::set(&relays.slow, true);
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    assert_eq!(relays.did(), [true, false, true]);
    let shortest = relays.shortest().unwrap();
    assert!(shortest >= Duration::from_millis(330), "{shortest:?}");
    until(&hub, "chauffage:chaudiere/starts_today", 2.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn an_order_carried_out_unreported_is_not_undone_before_min_on() {
    // Carried out, its outcome unknown, the relay saying nothing.
    let (hub, cancel, relays) = cycling_house("min_on = 4\nmin_off = 4\nkeepalive = 1\n").await;
    Relays::set(&relays.unknown, true);
    let from = relays.told().len();
    sensor(&hub, "maison:piece/value", 19.5).await;
    first_on(&relays, from).await;
    sensor(&hub, "maison:piece/value", 21.0).await;
    for _ in 0..300 {
        if relays.did().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(relays.did(), [true, false]);
    let switches = relays.switches();
    let ran = switches[1].0 - switches[0].0;
    assert!(ran >= Duration::from_millis(330), "{ran:?}");
    cancel.cancel();
}

#[tokio::test]
async fn an_order_in_doubt_no_longer_asked_for_is_neither_sent_again_nor_undone() {
    // An error, not carried out; the demand is over at once: the source
    // does not send it again (the hub's own follow-up may), and OFF waits
    // min_on all the same.
    let (hub, cancel, relays) = cycling_house("min_on = 4\nmin_off = 4\nkeepalive = 1\n").await;
    Relays::set(&relays.fail, true);
    let from = relays.told().len();
    sensor(&hub, "maison:piece/value", 19.5).await;
    let (on, failed) = first_on(&relays, from).await;
    Relays::set(&relays.fail, false);
    sensor(&hub, "maison:piece/value", 21.0).await;
    until_bool(&hub, "chauffage:chaudiere/demand", false).await;
    for _ in 0..300 {
        if relays.told().len() > on + 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let told = relays.told().split_off(on);
    assert!(!told[1].1, "{told:?}");
    let waited = told[1].0 - failed;
    assert!(waited >= Duration::from_millis(330), "{waited:?}");
    assert!(!relays.did().contains(&true));
    assert_eq!(number(&hub, "chauffage:chaudiere/starts_today"), 0.0);
    // That OFF taken, the doubt is over: ON again only after min_off.
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    let again = relays
        .told()
        .into_iter()
        .find(|&(at, on)| on && at > told[1].0)
        .unwrap();
    let rested = again.0 - told[1].0;
    assert!(rested >= Duration::from_millis(330), "{rested:?}");
    cancel.cancel();
}

#[tokio::test]
async fn an_order_in_doubt_still_asked_for_is_tried_again() {
    let (hub, cancel, relays) = cycling_house("min_on = 4\nmin_off = 40\nkeepalive = 1\n").await;
    Relays::set(&relays.fail, true);
    let from = relays.told().len();
    sensor(&hub, "maison:piece/value", 19.5).await;
    let (on, failed) = first_on(&relays, from).await;
    Relays::set(&relays.fail, false);
    until_bool(&hub, "relais:a/on", true).await;
    // At the keepalive pace, not after min_off.
    let waited = failed.elapsed();
    assert!(waited < Duration::from_secs(2), "{waited:?}");
    assert!(relays.told()[on..].iter().all(|&(_, on)| on));
    until(&hub, "chauffage:chaudiere/starts_today", 1.0).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_restart_counts_as_a_switch() {
    // A room asks from the start: the relay waits min_off all the same.
    let (hub, cancel, _) = boiler_house(
        rooms(),
        sources(&format!("{BOILER}min_on = 0\nmin_off = 4\nkeepalive = 0\n")),
        |_| {},
    )
    .await;
    until_bool(&hub, "chauffage:chaudiere/on", false).await;
    sensor(&hub, "maison:piece/value", 19.5).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        hub.state(&point("relais:a/on")).map(|s| s.value),
        Some(Value::Bool(false))
    );
    until_bool(&hub, "relais:a/on", true).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_restart_takes_the_relay_s_reported_state() {
    // The relay runs when Moli starts: on, no start counted, and it runs
    // min_on all the same though nobody asks.
    let (hub, cancel) = stand_ins_running().await;
    let relays = relays_on(&hub, &cancel).await;
    hub.command(&point("relais:a/on"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    start(
        &hub,
        rooms(),
        None,
        |h| quick(h, sources(&format!("{BOILER}min_on = 4\nkeepalive = 0\n"))),
        &cancel,
    );
    until_bool(&hub, "chauffage:chaudiere/on", true).await;
    assert_eq!(number(&hub, "chauffage:chaudiere/starts_today"), 0.0);
    let restored = std::time::Instant::now();
    until_bool(&hub, "relais:a/on", false).await;
    assert!(
        restored.elapsed() >= Duration::from_millis(250),
        "{:?}",
        restored.elapsed()
    );
    assert_eq!(relays.did(), [true, false]);
    cancel.cancel();
}

#[tokio::test]
async fn a_refused_order_is_tried_again_within_retry_whatever_the_keepalive() {
    let (hub, cancel, relays) = boiler_house(
        rooms(),
        sources(&format!(
            "{BOILER}min_on = 0\nmin_off = 0\nkeepalive = 240\n"
        )),
        |_| {},
    )
    .await;
    until_bool(&hub, "chauffage:chaudiere/on", false).await;
    refuse(&relays, true);
    let from = relays.told().len();
    sensor(&hub, "maison:piece/value", 19.5).await;
    first_on(&relays, from).await;
    assert_eq!(
        hub.state(&point("chauffage:chaudiere/on")).map(|s| s.value),
        Some(Value::Bool(false))
    );
    refuse(&relays, false);
    // RETRY, 15 minutes, is 1.5 s; the keepalive would be 24 s.
    until_bool(&hub, "relais:a/on", true).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_start_refused_then_no_longer_asked_never_counts() {
    let (hub, cancel, relays) = boiler_house(
        rooms(),
        sources(&format!(
            "{BOILER}min_on = 4
min_off = 0
keepalive = 2
"
        )),
        |_| {},
    )
    .await;
    let source = |key: &str| format!("chauffage:chaudiere/{key}");
    until_bool(&hub, "relais:a/on", false).await;
    refuse(&relays, true);
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, &source("demand"), true).await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    // The demand is over before the order is tried again: off it stays.
    sensor(&hub, "maison:piece/value", 21.0).await;
    until_bool(&hub, &source("demand"), false).await;
    refuse(&relays, false);
    let before = relays.orders();
    while relays.orders() == before {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        hub.state(&point("relais:a/on")).map(|s| s.value),
        Some(Value::Bool(false))
    );
    assert_eq!(
        hub.state(&point(&source("on"))).map(|s| s.value),
        Some(Value::Bool(false))
    );
    assert_eq!(number(&hub, &source("starts_today")), 0.0);
    assert_eq!(number(&hub, &source("runtime_today")), 0.0);
    cancel.cancel();
}

#[tokio::test]
async fn without_keepalive_the_state_is_sent_once_after_the_start_quiet_period() {
    let (hub, cancel, relays) =
        boiler_house(rooms(), sources(&format!("{BOILER}keepalive = 0\n")), |h| {
            h.settle = Duration::from_millis(300);
        })
        .await;
    until_bool(&hub, "chauffage:chaudiere/on", false).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(relays.orders(), 0, "nothing while Moli starts");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(relays.orders(), 1, "then once");
    cancel.cancel();
}

#[tokio::test]
async fn each_source_heeds_its_own_rooms() {
    let (hub, cancel, _) = boiler_house(
        two_rooms(),
        sources(
            r#"
            [[heating_source]]
            id = "chaudiere"
            name = "Chaudière"
            switch = "relais:a/on"
            rooms = ["parents"]
            min_on = 0
            min_off = 0
            [[heating_source]]
            id = "pac"
            name = "PAC"
            switch = "relais:b/on"
            rooms = ["bureau"]
            min_on = 0
            min_off = 0
            "#,
        ),
        |_| {},
    )
    .await;
    until_bool(&hub, "chauffage:pac/on", false).await;
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    until_bool(&hub, "chauffage:pac/demand", false).await;
    until_bool(&hub, "relais:b/on", false).await;

    sensor(&hub, "maison:vanne_t/value", 18.0).await;
    until_bool(&hub, "relais:b/on", true).await;
    until_text(&hub, "chauffage:pac/demanding", "Bureau").await;
    until_text(&hub, "chauffage:chaudiere/demanding", "Chambre").await;
    cancel.cancel();
}

#[tokio::test]
async fn the_source_starts_only_when_enough_rooms_ask() {
    let (hub, cancel, _) = boiler_house(
        two_rooms(),
        sources(&format!("{BOILER}min_rooms = 2\nmin_on = 0\nmin_off = 0\n")),
        |_| {},
    )
    .await;
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_text(&hub, "chauffage:chaudiere/demanding", "Chambre").await;
    until_bool(&hub, "chauffage:chaudiere/demand", false).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    until_bool(&hub, "relais:a/on", false).await;

    sensor(&hub, "maison:vanne_t/value", 18.0).await;
    until_text(&hub, "chauffage:chaudiere/demanding", "Chambre, Bureau").await;
    until_bool(&hub, "chauffage:chaudiere/demand", true).await;
    until_bool(&hub, "relais:a/on", true).await;
    cancel.cancel();
}

#[tokio::test]
async fn the_day_counts_are_kept_across_a_restart() {
    let (hub, cancel) = stand_ins_running().await;
    relays_on(&hub, &cancel).await;
    let boiler = || sources(&format!("{BOILER}min_on = 0\nmin_off = 0\n"));
    let heating = CancellationToken::new();
    start(&hub, two_rooms(), None, |h| quick(h, boiler()), &heating);
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let runtime = number(&hub, "chauffage:chaudiere/runtime_today");
    let heated = number(&hub, "chauffage:parents/heating_minutes_today");
    assert!(runtime >= 5.0, "{runtime} minutes on");
    assert!(heated >= 5.0, "{heated} minutes of demand");
    assert_eq!(number(&hub, "chauffage:bureau/heating_minutes_today"), 0.0);
    until(&hub, "chauffage:chaudiere/starts_today", 1.0).await;

    let heating = restart(heating, |c| {
        start(&hub, two_rooms(), None, |h| quick(h, boiler()), c);
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(number(&hub, "chauffage:chaudiere/runtime_today") >= runtime);
    assert!(number(&hub, "chauffage:parents/heating_minutes_today") >= heated);
    // Still on, as before: not a new start.
    until_bool(&hub, "chauffage:chaudiere/on", true).await;
    until(&hub, "chauffage:chaudiere/starts_today", 1.0).await;
    heating.cancel();
    cancel.cancel();
}

#[tokio::test]
async fn nobody_home_the_boiler_stops_and_a_room_taken_out_starts_it_again() {
    let (hub, cancel) = stand_ins_running().await;
    relays_on(&hub, &cancel).await;
    let house = table(
        r#"
        [heating_house]
        programmes = ["Normal"]
        away = "vannes:presence/away"
        away_delay = 2
        away_mode = "off"
        "#,
    );
    start(
        &hub,
        rooms(),
        Some(house),
        |h| quick(h, sources(&format!("{BOILER}min_on = 0\nmin_off = 0\n"))),
        &cancel,
    );
    sensor(&hub, "maison:piece/value", 19.5).await;
    until_bool(&hub, "relais:a/on", true).await;

    // Frost guard while nobody is home: the room asks for nothing.
    away(&hub, true).await;
    until_bool(&hub, "chauffage:parents/heat_demand", false).await;
    until_bool(&hub, "relais:a/on", false).await;

    // A person takes the room out of the absence: it asks again.
    order_as(
        &hub,
        "chauffage:parents/occupied_heating_setpoint",
        Value::Float(21.0),
        Origin::Ui,
    )
    .await;
    until_bool(&hub, "chauffage:parents/away_lifted", true).await;
    until_bool(&hub, "relais:a/on", true).await;
    until_text(&hub, "chauffage:chaudiere/demanding", "Chambre").await;
    cancel.cancel();
}

#[tokio::test]
async fn a_boost_over_the_room_starts_the_boiler() {
    let (hub, cancel, _) = boiler_house(
        rooms(),
        sources(&format!("{BOILER}min_on = 0\nmin_off = 0\n")),
        |_| {},
    )
    .await;
    // 20.9 for 20: nothing asked. +2: 22, the room asks.
    until_bool(&hub, "chauffage:chaudiere/demand", false).await;
    order_to(&hub, "boost", Value::Float(2.0)).await.unwrap();
    until_bool(&hub, "chauffage:parents/heat_demand", true).await;
    until_bool(&hub, "relais:a/on", true).await;
    order_to(&hub, "boost", Value::Float(0.0)).await.unwrap();
    until_bool(&hub, "relais:a/on", false).await;
    cancel.cancel();
}
