use moli_core::{InstanceId, Kind, Semantic, Value};

use super::*;

const FIXTURE: &str = include_str!("../../../integrations/valetudo/fixtures/retained.json");
const ROBOT: &str = "BraveSampleOtter";

fn instance() -> InstanceId {
    InstanceId::from("valetudo")
}

/// The fixture's messages, as `(topic under the prefix, payload)`.
fn retained() -> Vec<(String, String)> {
    let messages: Vec<serde_json::Value> = serde_json::from_str(FIXTURE).unwrap();
    messages
        .iter()
        .map(|m| {
            let topic = m["topic"].as_str().unwrap();
            (
                topic.strip_prefix("valetudo/").unwrap().to_owned(),
                m["payload"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Replays the fixture, returning every update.
fn replay(robots: &mut Robots) -> Vec<Update> {
    retained()
        .iter()
        .map(|(topic, payload)| robots.apply(&instance(), topic, payload.as_bytes()))
        .collect()
}

fn send(robots: &mut Robots, property: &str, payload: &str) -> Update {
    robots.apply(
        &instance(),
        &format!("{ROBOT}/{property}"),
        payload.as_bytes(),
    )
}

fn value_of(update: &Update, key: &str) -> Option<Value> {
    update
        .values
        .iter()
        .rev()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.clone())
}

#[test]
fn config_defaults() {
    let config: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(config.host, "127.0.0.1");
    assert_eq!(config.port, 1883);
    assert_eq!(config.topic_prefix, "valetudo");
    assert!(config.username.is_none());
    assert!(serde_json::from_str::<Config>(r#"{"surprise":1}"#).is_err());
}

#[test]
fn the_password_comes_from_the_variable_else_the_vault() {
    let config = |env: Option<&str>| -> Config {
        serde_json::from_value(serde_json::json!({ "password_env": env })).unwrap()
    };
    assert_eq!(
        password(&config(None), || Some("coffre".into())).unwrap(),
        "coffre"
    );
    assert_eq!(password(&config(None), || None).unwrap(), "");
    let missing = config(Some("MOLI_VALETUDO_TEST_ABSENT"));
    assert!(password(&missing, || Some("coffre".into())).is_err());
}

#[test]
fn the_robot_appears_with_its_nodes_and_what_came_before() {
    let mut robots = Robots::default();
    let updates = replay(&mut robots);
    // Nothing before `$nodes`, even the status that came first.
    assert!(
        updates[..3]
            .iter()
            .all(|u| u.device.is_none() && u.id.is_none())
    );
    let born = &updates[3];
    let device = born.device.as_ref().expect("published with its nodes");
    assert_eq!(device.id.as_str(), "valetudo:BraveSampleOtter");
    assert_eq!(&*device.native_name, "Robot");
    let keys: Vec<&str> = device.points.iter().map(|p| &*p.key).collect();
    // No fan before its presets are known.
    assert_eq!(
        keys,
        [
            "clean",
            "pause",
            "dock",
            "locate",
            "state",
            "battery",
            "clean_time",
            "clean_area",
            "fault",
            "detail"
        ]
    );
    // The status received earlier is published with the device.
    assert_eq!(value_of(born, "state"), Some(Value::from("docked")));
    assert_eq!(value_of(born, "clean"), Some(Value::Bool(false)));
    // Then the presets add the fan: published again.
    let presets = updates
        .iter()
        .find(|u| {
            u.device
                .as_ref()
                .is_some_and(|d| d.point("fan_speed").is_some())
        })
        .expect("fan added");
    let fan = presets.device.as_ref().unwrap().point("fan_speed").unwrap();
    assert_eq!(fan.semantic, Semantic::Config);
    assert!(fan.access.write);
    assert!(
        matches!(&fan.kind, Kind::Enum { values } if values.iter().map(|v| &**v).eq(["min", "low", "medium", "high", "max"]))
    );
    // Only twice: once with the nodes, once with the presets.
    assert_eq!(updates.iter().filter(|u| u.device.is_some()).count(), 2);
    assert!(updates.iter().any(|u| u.online == Some(true)));
}

#[test]
fn the_fixture_ends_in_a_docked_robot_with_no_fault() {
    let mut robots = Robots::default();
    let mut last: std::collections::BTreeMap<&str, Value> = std::collections::BTreeMap::new();
    for update in replay(&mut robots) {
        for (key, value) in update.values {
            last.insert(key, value);
        }
    }
    assert_eq!(last["state"], Value::from("docked"));
    assert_eq!(last["battery"], Value::Int(100));
    assert_eq!(last["fan_speed"], Value::from("max"));
    assert_eq!(last["clean_area"], Value::Float(63.0));
    assert_eq!(last["clean_time"], Value::Int(1440));
    assert_eq!(last["fault"], Value::Bool(false));
    assert_eq!(last["detail"], Value::from("No error"));
    assert_eq!(last["dock"], Value::Bool(false));
}

#[test]
fn a_status_says_session_pause_and_way_home() {
    let mut robots = Robots::default();
    replay(&mut robots);
    let paused = send(&mut robots, "StatusStateAttribute/status", "paused");
    assert_eq!(value_of(&paused, "clean"), Some(Value::Bool(true)));
    assert_eq!(value_of(&paused, "pause"), Some(Value::Bool(true)));
    let cleaning = send(&mut robots, "StatusStateAttribute/status", "cleaning");
    assert_eq!(value_of(&cleaning, "clean"), Some(Value::Bool(true)));
    assert_eq!(value_of(&cleaning, "pause"), Some(Value::Bool(false)));
    let returning = send(&mut robots, "StatusStateAttribute/status", "returning");
    assert_eq!(value_of(&returning, "clean"), Some(Value::Bool(false)));
    assert_eq!(value_of(&returning, "dock"), Some(Value::Bool(true)));
    // The status alone is no new device.
    assert!(returning.device.is_none());
}

#[test]
fn a_fault_comes_from_the_status_or_the_error() {
    let mut robots = Robots::default();
    replay(&mut robots);
    let error = send(&mut robots, "StatusStateAttribute/status", "error");
    assert_eq!(value_of(&error, "fault"), Some(Value::Bool(true)));
    let idle = send(&mut robots, "StatusStateAttribute/status", "idle");
    assert_eq!(value_of(&idle, "fault"), Some(Value::Bool(false)));
    let stuck = send(
        &mut robots,
        "StatusStateAttribute/error",
        r#"{"severity":{"kind":"transient","level":"warning"},"subsystem":"motors","message":"Stuck"}"#,
    );
    assert_eq!(value_of(&stuck, "fault"), Some(Value::Bool(true)));
    let unreadable = send(&mut robots, "StatusStateAttribute/error", "{not json");
    assert_eq!(value_of(&unreadable, "fault"), Some(Value::Bool(false)));
}

#[test]
fn availability_follows_the_homie_state() {
    let mut robots = Robots::default();
    replay(&mut robots);
    assert_eq!(send(&mut robots, "$state", "lost").online, Some(false));
    assert_eq!(robots.get(ROBOT).unwrap().online(), Some(false));
    assert_eq!(send(&mut robots, "$state", "ready").online, Some(true));
    // An emptied `$state`: gone from the broker.
    assert_eq!(send(&mut robots, "$state", "").online, Some(false));
}

#[test]
fn odd_values_are_skipped() {
    let mut robots = Robots::default();
    replay(&mut robots);
    assert!(
        send(&mut robots, "BatteryStateAttribute/level", "142")
            .values
            .is_empty()
    );
    assert!(
        send(&mut robots, "BatteryStateAttribute/level", "")
            .values
            .is_empty()
    );
    assert!(
        send(&mut robots, "CurrentStatisticsCapability/area", "-3")
            .values
            .is_empty()
    );
    assert!(send(&mut robots, "MapData/map-data", "x").values.is_empty());
    assert_eq!(
        value_of(
            &send(&mut robots, "CurrentStatisticsCapability/area", "12345"),
            "clean_area"
        ),
        Some(Value::Float(1.2))
    );
}

#[test]
fn identifiers_are_checked_and_robots_capped() {
    let mut robots = Robots::default();
    let odd = robots.apply(&instance(), "../x/$nodes", b"StatusStateAttribute");
    assert_eq!(odd, Update::default());
    assert!(robots.is_empty());
    for n in 0..MAX_ROBOTS + 3 {
        robots.apply(
            &instance(),
            &format!("Robot{n}/$nodes"),
            b"StatusStateAttribute",
        );
    }
    assert_eq!(robots.len(), MAX_ROBOTS);
}

#[test]
fn points_follow_the_nodes() {
    let mut robots = Robots::default();
    let update = robots.apply(
        &instance(),
        "Plain/$nodes",
        b"BatteryStateAttribute,StatusStateAttribute",
    );
    let device = update.device.unwrap();
    let keys: Vec<&str> = device.points.iter().map(|p| &*p.key).collect();
    assert_eq!(keys, ["state", "battery", "fault", "detail"]);
    let robot = robots.get("Plain").unwrap();
    assert_eq!(order(robot, "clean", &Value::Bool(true)), None);
    assert_eq!(order(robot, "locate", &Value::Bool(true)), None);
}

#[test]
fn orders_go_to_the_capability() {
    let mut robots = Robots::default();
    replay(&mut robots);
    let robot = robots.get(ROBOT).unwrap();
    let op = |payload: &str| {
        Some(Order {
            topic: "BasicControlCapability/operation/set",
            payload: payload.into(),
        })
    };
    assert_eq!(order(robot, "clean", &Value::Bool(true)), op("START"));
    assert_eq!(order(robot, "clean", &Value::Bool(false)), op("STOP"));
    assert_eq!(order(robot, "pause", &Value::Bool(true)), op("PAUSE"));
    assert_eq!(order(robot, "pause", &Value::Bool(false)), op("START"));
    assert_eq!(order(robot, "dock", &Value::Bool(true)), op("HOME"));
    assert_eq!(order(robot, "dock", &Value::Bool(false)), op("STOP"));
    assert_eq!(
        order(robot, "locate", &Value::Bool(true)),
        Some(Order {
            topic: "LocateCapability/locate/set",
            payload: "PERFORM".into()
        })
    );
    assert_eq!(order(robot, "locate", &Value::Bool(false)), None);
    assert_eq!(
        order(robot, "fan_speed", &Value::from("low")),
        Some(Order {
            topic: "FanSpeedControlCapability/preset/set",
            payload: "low".into()
        })
    );
    assert_eq!(order(robot, "fan_speed", &Value::from("turbo")), None);
    assert_eq!(order(robot, "battery", &Value::Int(3)), None);
}

#[test]
fn commands_need_a_broker_a_robot_online_and_an_order() {
    let mut robots = Robots::default();
    replay(&mut robots);
    assert_eq!(
        decide(false, &robots, ROBOT, "clean", &Value::Bool(true)),
        Err(moli_i18n::tr!("pilotes.valetudo.broker_injoignable"))
    );
    assert_eq!(
        decide(true, &robots, "Other", "clean", &Value::Bool(true)),
        Err(moli_i18n::tr!("pilotes.valetudo.robot_inconnu"))
    );
    assert!(decide(true, &robots, ROBOT, "clean", &Value::Bool(true)).is_ok());
    assert!(decide(true, &robots, ROBOT, "state", &Value::from("x")).is_err());
    send(&mut robots, "$state", "lost");
    assert_eq!(
        decide(true, &robots, ROBOT, "clean", &Value::Bool(true)),
        Err(moli_i18n::tr!("pilotes.valetudo.robot_hors_ligne"))
    );
}

#[test]
fn the_identifier_is_read_back_from_the_device_id() {
    let id = moli_core::DeviceId::new(&instance(), ROBOT);
    assert_eq!(identifier(&id), ROBOT);
}
