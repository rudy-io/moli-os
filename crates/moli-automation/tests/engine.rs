//! The engine against a real hub and a fake driver: a switch and a lamp.

use std::sync::Arc;
use std::time::Duration;

use moli_automation::{
    Actor, Author, Automation, AutomationError, Automations, Config, Graph, Mode, RunStatus, Step,
    StepStatus, Writer,
};
use moli_core::{
    Access, Device, Event, InstanceId, Kind, Origin, PointId, PointSpec, Semantic, Value,
};
use moli_runtime::{BoxFuture, Driver, DriverCtx, Hub, HubOptions, spawn_driver};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
struct Fake;

#[derive(Debug)]
struct WeatherObservation {
    daylight: Option<bool>,
    online: bool,
}
impl Driver for WeatherObservation {
    fn kind(&self) -> &'static str {
        "weather-test"
    }
    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let Some(daylight) = self.daylight else {
                ctx.cancelled().await;
                return Ok(());
            };
            let id = ctx.device_id("weather");
            let mut point = onoff("daylight");
            point.access.write = false;
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "Synthetic weather".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: vec![],
                points: vec![point],
            });
            ctx.set_state(&id, "daylight", Value::Bool(daylight));
            ctx.set_availability(&id, self.online);
            ctx.ready();
            ctx.cancelled().await;
            Ok(())
        })
    }
}

fn onoff(key: &str) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: key.into(),
        kind: Kind::Binary,
        access: Access {
            read: true,
            write: true,
        },
        unit: None,
        semantic: Semantic::OnOff,
    }
}

/// A heater (target, measured temperature) and the household's settings: a
/// comfort temperature, a word, a setting without value.
fn heating(ctx: &mut DriverCtx) {
    let number = |key: &str, write: bool| PointSpec {
        key: key.into(),
        label: key.into(),
        kind: Kind::Numeric {
            min: Some(5.0),
            max: Some(30.0),
            step: Some(0.5),
        },
        access: Access { read: true, write },
        unit: None,
        semantic: Semantic::Other,
    };
    let heater = ctx.device_id("heater");
    ctx.upsert_device(Device {
        id: heater.clone(),
        instance: ctx.instance().clone(),
        native_name: "heater".into(),
        manufacturer: None,
        model: None,
        description: None,
        native_room: None,
        members: Vec::new(),
        points: vec![number("target", true), number("temperature", false)],
    });
    ctx.set_state(&heater, "target", Value::Float(18.0));
    ctx.set_state(&heater, "temperature", Value::Float(19.0));
    let settings = ctx.device_id("settings");
    ctx.upsert_device(Device {
        id: settings.clone(),
        instance: ctx.instance().clone(),
        native_name: "settings".into(),
        manufacturer: None,
        model: None,
        description: None,
        native_room: None,
        members: Vec::new(),
        points: vec![
            PointSpec {
                label: "Comfort".into(),
                ..number("comfort", true)
            },
            PointSpec {
                kind: Kind::Text,
                ..number("word", true)
            },
            number("empty", true),
            PointSpec {
                label: "Shift".into(),
                kind: Kind::Numeric {
                    min: Some(-3.0),
                    max: Some(3.0),
                    step: Some(0.5),
                },
                ..number("shift", true)
            },
        ],
    });
    ctx.set_state(&settings, "comfort", Value::Float(21.5));
    ctx.set_state(&settings, "shift", Value::Float(0.0));
    ctx.set_state(&settings, "word", Value::Text("warm".into()));
    // A thermometer that stopped answering (its last value stays), and a lock.
    let away = ctx.device_id("away");
    ctx.upsert_device(Device {
        id: away.clone(),
        instance: ctx.instance().clone(),
        native_name: "away".into(),
        manufacturer: None,
        model: None,
        description: None,
        native_room: None,
        members: Vec::new(),
        points: vec![number("value", false)],
    });
    ctx.set_state(&away, "value", Value::Float(20.0));
    ctx.set_availability(&away, false);
    ctx.upsert_device(Device {
        id: ctx.device_id("lock"),
        instance: ctx.instance().clone(),
        native_name: "lock".into(),
        manufacturer: None,
        model: None,
        description: None,
        native_room: None,
        members: Vec::new(),
        points: vec![PointSpec {
            kind: Kind::Text,
            ..number("code", true)
        }],
    });
}

/// A gate and a garage door: impulses (#430), no state of their own; the
/// door's relay is broken (its driver says so).
fn impulses(ctx: &mut DriverCtx) {
    for name in ["gate", "door"] {
        ctx.upsert_device(Device {
            id: ctx.device_id(name),
            instance: ctx.instance().clone(),
            native_name: name.into(),
            manufacturer: None,
            model: None,
            description: None,
            native_room: None,
            members: Vec::new(),
            points: vec![PointSpec {
                key: "pulse".into(),
                label: "Impulsion".into(),
                kind: Kind::Enum {
                    values: vec!["cycle".into()],
                },
                access: Access {
                    read: false,
                    write: true,
                },
                unit: None,
                semantic: Semantic::Control,
            }],
        });
    }
}

impl Driver for Fake {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            for name in ["switch", "lamp"] {
                let id = ctx.device_id(name);
                ctx.upsert_device(Device {
                    id: id.clone(),
                    instance: ctx.instance().clone(),
                    native_name: name.into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: None,
                    members: Vec::new(),
                    points: vec![onoff("on")],
                });
                ctx.set_state(&id, "on", Value::Bool(false));
            }
            // A speaker that can announce (write-only words).
            ctx.upsert_device(Device {
                id: ctx.device_id("speaker"),
                instance: ctx.instance().clone(),
                native_name: "speaker".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![PointSpec {
                    key: "announce".into(),
                    label: "Annonce".into(),
                    kind: Kind::Text,
                    access: Access {
                        read: false,
                        write: true,
                    },
                    unit: None,
                    semantic: Semantic::Other,
                }],
            });
            // A scene switch: each press is an occurrence (`pulse_state`).
            ctx.upsert_device(Device {
                id: ctx.device_id("button"),
                instance: ctx.instance().clone(),
                native_name: "button".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![PointSpec {
                    key: "press".into(),
                    label: "Appui".into(),
                    kind: Kind::Text,
                    access: Access {
                        read: true,
                        write: true,
                    },
                    unit: None,
                    semantic: Semantic::Other,
                }],
            });
            impulses(ctx);
            heating(ctx);
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                if &*cmd.key == "pulse" {
                    let broken = cmd.device.id.as_str().ends_with(":door");
                    cmd.reply(if broken {
                        Err("relay stuck".into())
                    } else {
                        Ok(())
                    });
                    continue;
                }
                if &*cmd.key == "press" {
                    ctx.pulse_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                } else {
                    ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                }
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

async fn setup() -> (Hub, Automations, CancellationToken) {
    setup_with_options(HubOptions::default()).await
}

async fn setup_with_options(options: HubOptions) -> (Hub, Automations, CancellationToken) {
    let hub = Hub::new(options).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Fake),
        cancel.clone(),
    );
    for _ in 0..200 {
        if hub.current_state(&PointId::from("fake:lamp/on")).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (autos, _task) = Automations::start(&hub, Config::default(), None, cancel.clone())
        .await
        .unwrap();
    (hub, autos, cancel)
}

#[tokio::test]
async fn an_offline_observation_cannot_satisfy_a_rule_for_a_live_actuator() {
    let (hub, autos, cancel) = setup().await;
    let sensor_cancel = CancellationToken::new();
    let sensor = spawn_driver(
        &hub,
        InstanceId::from("observation"),
        Arc::new(Fake),
        sensor_cancel.clone(),
    );
    for _ in 0..200 {
        if hub.state(&PointId::from("observation:switch/on")).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    sensor_cancel.cancel();
    sensor.await.unwrap();
    assert_eq!(
        hub.state(&PointId::from("observation:switch/on"))
            .unwrap()
            .value,
        Value::Bool(false)
    );
    let a = approved(&autos, serde_json::json!({
        "nodes":[{"id":"t","type":"manual"},
            {"id":"c","type":"if","rules":[{"kind":"state","point":"observation:switch/on","op":"eq","value":false}]},
            {"id":"s","type":"set","point":"fake:lamp/on","value":true}],
        "edges":[{"from":"t","to":"c"},{"from":"c","port":"yes","to":"s"}]
    })).await;
    autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    for _ in 0..200 {
        if autos
            .runs(Some(&a.id), 1)
            .first()
            .is_some_and(|run| run.status != RunStatus::Running)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(autos.runs(Some(&a.id), 1)[0].status, RunStatus::Done);
    assert_eq!(
        hub.state(&PointId::from("fake:lamp/on")).unwrap().value,
        Value::Bool(false)
    );
    cancel.cancel();
}

async fn assert_sun_rules(hub: &Hub, autos: &Automations, daylight: Option<bool>) {
    for period in ["day", "night"] {
        hub.command(
            &PointId::from("fake:lamp/on"),
            Value::Bool(false),
            Origin::Api,
            None,
        )
        .await
        .unwrap();
        let a = approved(
            autos,
            serde_json::json!({
                "nodes":[{"id":"t","type":"manual"},
                    {"id":"c","type":"if","rules":[{"kind":"sun","is":period}]},
                    {"id":"s","type":"set","point":"fake:lamp/on","value":true}],
                "edges":[{"from":"t","to":"c"},{"from":"c","port":"yes","to":"s"}]
            }),
        )
        .await;
        autos
            .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
            .await
            .unwrap();
        for _ in 0..200 {
            if autos
                .runs(Some(&a.id), 1)
                .first()
                .is_some_and(|run| run.status != RunStatus::Running)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(autos.runs(Some(&a.id), 1)[0].status, RunStatus::Done);
        assert_eq!(
            hub.state(&PointId::from("fake:lamp/on")).unwrap().value,
            Value::Bool(daylight.is_some_and(|day| day == (period == "day"))),
            "the {period} rule follows daylight={daylight:?}"
        );
    }
}

async fn wait_for_weather(hub: &Hub, instance: &str, online: bool) {
    let id = format!("{instance}:weather").into();
    for _ in 0..200 {
        if hub
            .device(&id)
            .is_some_and(|view| view.online == Some(online))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("weather fixture did not reach its expected availability");
}

#[tokio::test]
async fn offline_weather_keeps_day_and_night_rules_available_without_a_position() {
    for daylight in [true, false] {
        let (hub, autos, cancel) = setup().await;
        let weather = spawn_driver(
            &hub,
            "observation".into(),
            Arc::new(WeatherObservation {
                daylight: Some(daylight),
                online: false,
            }),
            cancel.clone(),
        );
        wait_for_weather(&hub, "observation", false).await;
        assert!(
            hub.current_state(&PointId::from("observation:weather/daylight"))
                .is_none()
        );
        assert_sun_rules(&hub, &autos, Some(daylight)).await;
        cancel.cancel();
        weather.await.unwrap();
    }
}

#[tokio::test]
async fn a_restart_uses_cached_daylight_before_the_weather_source_returns() {
    for daylight in [true, false] {
        let dir =
            std::env::temp_dir().join(format!("moli-sun-reboot-{}-{daylight}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let options = || HubOptions {
            state_path: Some(dir.join("state.json")),
            ..HubOptions::default()
        };
        let (hub, _, cancel) = setup_with_options(options()).await;
        let weather = spawn_driver(
            &hub,
            "observation".into(),
            Arc::new(WeatherObservation {
                daylight: Some(daylight),
                online: false,
            }),
            cancel.clone(),
        );
        wait_for_weather(&hub, "observation", false).await;
        hub.persist_state().await.unwrap();
        cancel.cancel();
        weather.await.unwrap();
        let (reboot, autos, cancel) = setup_with_options(options()).await;
        let weather = spawn_driver(
            &reboot,
            "observation".into(),
            Arc::new(WeatherObservation {
                daylight: None,
                online: false,
            }),
            cancel.clone(),
        );
        wait_for_weather(&reboot, "observation", false).await;
        assert!(
            reboot
                .current_state(&PointId::from("observation:weather/daylight"))
                .is_none()
        );
        assert_sun_rules(&reboot, &autos, Some(daylight)).await;
        cancel.cancel();
        weather.await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
async fn fresh_daylight_takes_precedence_over_another_offline_source() {
    for daylight in [true, false] {
        let (hub, autos, cancel) = setup().await;
        let stale = spawn_driver(
            &hub,
            "a-offline".into(),
            Arc::new(WeatherObservation {
                daylight: Some(!daylight),
                online: false,
            }),
            cancel.clone(),
        );
        let fresh = spawn_driver(
            &hub,
            "z-fresh".into(),
            Arc::new(WeatherObservation {
                daylight: Some(daylight),
                online: true,
            }),
            cancel.clone(),
        );
        wait_for_weather(&hub, "a-offline", false).await;
        wait_for_weather(&hub, "z-fresh", true).await;
        assert_sun_rules(&hub, &autos, Some(daylight)).await;
        cancel.cancel();
        stale.await.unwrap();
        fresh.await.unwrap();
    }
}

#[tokio::test]
async fn missing_daylight_does_not_guess_day_or_night() {
    let (hub, autos, cancel) = setup().await;
    assert_sun_rules(&hub, &autos, None).await;
    cancel.cancel();
}

#[tokio::test]
async fn a_held_trigger_does_not_fire_after_its_source_goes_offline() {
    let (hub, autos, cancel) = setup().await;
    let sensor_cancel = CancellationToken::new();
    let sensor = spawn_driver(
        &hub,
        "observation".into(),
        Arc::new(Fake),
        sensor_cancel.clone(),
    );
    for _ in 0..200 {
        if hub.state(&PointId::from("observation:switch/on")).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    approved(&autos,serde_json::json!({
        "nodes":[{"id":"t","type":"when_state","point":"observation:switch/on","to":true,"for_s":1},
            {"id":"s","type":"set","point":"fake:lamp/on","value":true}],
        "edges":[{"from":"t","to":"s"}]
    })).await;
    hub.command(
        &PointId::from("observation:switch/on"),
        Value::Bool(true),
        Origin::Api,
        None,
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    sensor_cancel.cancel();
    sensor.await.unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(
        hub.state(&PointId::from("fake:lamp/on")).unwrap().value,
        Value::Bool(false)
    );
    assert!(autos.runs(None, 10).is_empty());
    cancel.cancel();
}

fn automation(graph: serde_json::Value) -> Automation {
    Automation {
        id: String::new(),
        name: "Test".into(),
        enabled: true,
        mode: Mode::Restart,
        graph: serde_json::from_value::<Graph>(graph).unwrap(),
        author: Author::Human,
        approved: None,
        approved_version: None,
        approved_with_code: false,
        note: None,
        created: 0,
        updated: 0,
    }
}

fn switch_lights_lamp() -> serde_json::Value {
    serde_json::json!({
        "nodes": [
            { "id": "t", "type": "when_state", "point": "fake:switch/on", "to": true },
            { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
        ],
        "edges": [{ "from": "t", "to": "s" }]
    })
}

const HUMAN: Actor = Actor {
    human: true,
    admin: false,
    author: Author::Human,
};
const AGENT: Actor = Actor {
    human: false,
    admin: false,
    author: Author::Agent,
};

async fn lamp_turns(hub: &Hub, on: bool) -> bool {
    for _ in 0..100 {
        if hub.state(&PointId::from("fake:lamp/on")).map(|s| s.value) == Some(Value::Bool(on)) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

async fn flip_switch(hub: &Hub, on: bool) {
    hub.command(
        &PointId::from("fake:switch/on"),
        Value::Bool(on),
        Origin::Api,
        None,
    )
    .await
    .unwrap();
}

/// A person saves, looks, and approves what they saw.
async fn approved(autos: &Automations, graph: serde_json::Value) -> Automation {
    let a = autos.save(automation(graph), HUMAN).await.unwrap();
    assert!(!a.is_live(), "saving alone never approves");
    autos.approve(&a.id, &a.fingerprint(), HUMAN).await.unwrap()
}

#[tokio::test]
async fn listed_fingerprints_follow_every_change() {
    let (_hub, autos, cancel) = setup().await;
    let listed = |autos: &Automations, id: &str| {
        autos
            .list_fingerprinted()
            .into_iter()
            .find(|(a, _)| a.id == id)
            .map(|(_, f)| f)
    };
    let a = approved(&autos, switch_lights_lamp()).await;
    assert_eq!(listed(&autos, &a.id), Some(a.fingerprint()));
    // Another version saved: the listing says so at once.
    let mut changed = a.clone();
    changed.graph.nodes[1].step = Step::Set {
        point: "fake:lamp/on".into(),
        value: serde_json::json!(false),
    };
    let changed = autos.save(changed, HUMAN).await.unwrap();
    assert_ne!(changed.fingerprint(), a.fingerprint());
    assert_eq!(listed(&autos, &a.id), Some(changed.fingerprint()));
    // Back to the approved version (an in-place change).
    let back = autos.restore(&a.id, HUMAN).await.unwrap();
    assert_eq!(listed(&autos, &a.id), Some(back.fingerprint()));
    assert_eq!(back.fingerprint(), a.fingerprint());
    autos.delete(&a.id, HUMAN).await.unwrap();
    assert_eq!(listed(&autos, &a.id), None);
    cancel.cancel();
}

async fn press(hub: &Hub, what: &str) {
    hub.command(
        &PointId::from("fake:button/press"),
        Value::from(what),
        Origin::Api,
        None,
    )
    .await
    .unwrap();
}

/// A press repeated is a new press: the lamp lit by a click, put out from
/// the dashboard, lights again at the next click, the same value as before.
#[tokio::test]
async fn the_same_press_twice_runs_twice() {
    let (hub, autos, _c) = setup().await;
    let a = approved(
        &autos,
        serde_json::json!({
            "nodes": [
                { "id": "t", "type": "when_state", "point": "fake:button/press", "to": "click" },
                { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }),
    )
    .await;
    // The first press ever seen counts too.
    press(&hub, "click").await;
    assert!(lamp_turns(&hub, true).await, "the first click lights");
    hub.command(
        &PointId::from("fake:lamp/on"),
        Value::Bool(false),
        Origin::Api,
        None,
    )
    .await
    .unwrap();
    assert!(lamp_turns(&hub, false).await);
    press(&hub, "click").await;
    assert!(lamp_turns(&hub, true).await, "the same click lights again");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(autos.runs(Some(&a.id), 10).len(), 2);
}

async fn pulse(hub: &Hub, device: &str, origin: Origin) -> Result<(), moli_runtime::CommandError> {
    hub.command(
        &PointId::from(format!("fake:{device}/pulse").as_str()),
        Value::from("cycle"),
        origin,
        None,
    )
    .await
}

fn on_pulse(device: &str, then: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "nodes": [
            { "id": "t", "type": "when_state", "point": format!("fake:{device}/pulse"), "to": "cycle" },
            then
        ],
        "edges": [{ "from": "t", "to": "s" }]
    })
}

async fn finished_runs(autos: &Automations, id: &str, n: usize) -> Vec<moli_automation::Run> {
    for _ in 0..200 {
        let runs = autos.runs(Some(id), 50);
        if runs.len() >= n {
            return runs;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    autos.runs(Some(id), 50)
}

/// An impulse has no state: each one its driver confirms is an event of its
/// own (#430), the same twice in a row runs twice, and says who gave it.
#[tokio::test]
async fn each_impulse_fires_and_says_who_gave_it() {
    let (hub, autos, _c) = setup().await;
    let mut events = hub.subscribe();
    let a = approved(
        &autos,
        on_pulse(
            "gate",
            &serde_json::json!({ "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }),
        ),
    )
    .await;
    let check = autos.check(&a.graph);
    assert_eq!(
        check.summary,
        "Quand gate reçoit une impulsion, allumer lamp."
    );
    assert!(check.problems.is_empty(), "{:?}", check.problems);
    // With a « before », an impulse never fires: said.
    let mut held = a.graph.clone();
    if let Step::WhenState { for_s, .. } = &mut held.nodes[0].step {
        *for_s = 5;
    }
    assert!(!autos.check(&held).problems.is_empty());
    pulse(&hub, "gate", Origin::Ui).await.unwrap();
    assert!(lamp_turns(&hub, true).await, "the impulse lights");
    pulse(&hub, "gate", Origin::System).await.unwrap();
    let runs = finished_runs(&autos, &a.id, 2).await;
    assert_eq!(runs.len(), 2, "the same impulse twice runs twice");
    assert!(
        runs.iter().all(|r| r.why.contains("gate → impulsion")),
        "{runs:?}"
    );
    assert!(
        runs.iter().any(|r| r.why.contains("(Tableau de bord)")),
        "{runs:?}"
    );
    assert!(runs.iter().any(|r| r.why.contains("(Système)")), "{runs:?}");
    let mut origins = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Pulsed { point, origin, .. } = event {
            assert_eq!(point, PointId::from("fake:gate/pulse"));
            origins.push(origin);
        }
    }
    assert_eq!(origins, [Origin::Ui, Origin::System]);
}

/// An order its driver refused, or one the hub never sent, is no impulse.
#[tokio::test]
async fn a_failed_or_invalid_impulse_is_no_event() {
    let (hub, autos, _c) = setup().await;
    let mut events = hub.subscribe();
    let a = approved(
        &autos,
        on_pulse(
            "door",
            &serde_json::json!({ "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }),
        ),
    )
    .await;
    assert!(
        pulse(&hub, "door", Origin::Ui).await.is_err(),
        "the relay is stuck"
    );
    assert!(
        hub.command(
            &PointId::from("fake:gate/pulse"),
            Value::from("open"),
            Origin::Ui,
            None
        )
        .await
        .is_err(),
        "« open » is no impulse"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(autos.runs(Some(&a.id), 10).is_empty());
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, Event::Pulsed { .. }), "{event:?}");
    }
}

/// An automation that pulses the gate its own impulse starts is a loop: the
/// anti-loop guard switches it off, as for any other trigger.
#[tokio::test]
async fn an_impulse_loop_is_switched_off() {
    let (hub, autos, _c) = setup().await;
    let a = approved(
        &autos,
        on_pulse("gate", &serde_json::json!({ "id": "s", "type": "set", "point": "fake:gate/pulse", "value": "cycle" })),
    )
    .await;
    pulse(&hub, "gate", Origin::Ui).await.unwrap();
    for _ in 0..300 {
        if autos.get(&a.id).is_some_and(|a| !a.enabled) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let off = autos.get(&a.id).unwrap();
    assert!(!off.enabled, "the loop is switched off");
    assert!(off.note.is_some());
}

#[tokio::test]
async fn an_approved_automation_acts() {
    let (hub, autos, _c) = setup().await;
    let a = approved(&autos, switch_lights_lamp()).await;
    assert!(a.is_live());
    assert_eq!(
        autos.check(&a.graph).summary,
        "Quand switch s'allume, allumer lamp."
    );

    flip_switch(&hub, true).await;
    assert!(lamp_turns(&hub, true).await, "the lamp follows the switch");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let runs = autos.runs(Some(&a.id), 10);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, RunStatus::Done);
    let journal = hub.journal(5);
    assert!(
        journal.iter().any(|e| e.origin == Origin::Automation),
        "journaled as an automation"
    );
}

#[tokio::test]
async fn an_agents_draft_waits_for_a_person() {
    let (hub, autos, _c) = setup().await;
    let a = autos
        .save(automation(switch_lights_lamp()), AGENT)
        .await
        .unwrap();
    assert!(!a.is_live(), "an agent's automation is a draft");
    assert!(
        autos
            .set_enabled(&a.id, true, Some(&a.fingerprint()), AGENT)
            .await
            .is_err()
    );
    assert!(autos.approve(&a.id, &a.fingerprint(), AGENT).await.is_err());
    assert!(
        autos
            .run_now(&a.id, false, Some(&a.fingerprint()), AGENT)
            .await
            .is_err(),
        "agents only get dry runs"
    );

    flip_switch(&hub, true).await;
    assert!(
        !lamp_turns(&hub, true).await,
        "nothing happens before approval"
    );

    autos.approve(&a.id, &a.fingerprint(), HUMAN).await.unwrap();
    flip_switch(&hub, false).await;
    flip_switch(&hub, true).await;
    assert!(lamp_turns(&hub, true).await, "approved, it runs");
}

#[tokio::test]
async fn approving_what_you_did_not_see_is_refused() {
    let (_hub, autos, _c) = setup().await;
    let a = autos
        .save(automation(switch_lights_lamp()), AGENT)
        .await
        .unwrap();
    let seen = a.fingerprint();
    // Someone changes it while the person reads.
    let mut b = a.clone();
    b.graph.nodes[1].step = Step::Set {
        point: "fake:lamp/on".into(),
        value: serde_json::json!(false),
    };
    autos.save(b, AGENT).await.unwrap();
    assert!(matches!(
        autos.approve(&a.id, &seen, HUMAN).await,
        Err(AutomationError::Conflict)
    ));
    assert!(!autos.get(&a.id).unwrap().is_live());
}

#[tokio::test]
async fn an_agent_cannot_switch_it_back_on() {
    let (_hub, autos, _c) = setup().await;
    let a = approved(&autos, switch_lights_lamp()).await;
    autos.set_enabled(&a.id, false, None, AGENT).await.unwrap();
    let mut again = autos.get(&a.id).unwrap();
    again.enabled = true;
    let saved = autos.save(again, AGENT).await.unwrap();
    assert!(!saved.enabled, "an agent's save cannot switch on");
    assert!(
        autos
            .set_enabled(&a.id, true, Some(&a.fingerprint()), AGENT)
            .await
            .is_err()
    );
    assert!(!autos.get(&a.id).unwrap().is_live());
}

/// The name heads its messages (Telegram, notices) and the note is read
/// before trusting it: once a person approved it, an agent changes neither.
#[tokio::test]
async fn only_a_person_renames_an_approved_automation() {
    let (_hub, autos, _c) = setup().await;
    // A draft: whoever wrote it names it as they like.
    let draft = autos
        .save(automation(switch_lights_lamp()), AGENT)
        .await
        .unwrap();
    let mut renamed = draft.clone();
    renamed.name = "Entrée".into();
    let draft = autos.save(renamed, AGENT).await.unwrap();
    assert_eq!(draft.name, "Entrée");

    let a = autos
        .approve(&draft.id, &draft.fingerprint(), HUMAN)
        .await
        .unwrap();
    let edits: [fn(&mut Automation); 2] = [
        |it| it.name = "Rien à signaler".into(),
        |it| it.note = Some("Tout va bien.".into()),
    ];
    for edit in edits {
        let mut edited = a.clone();
        edit(&mut edited);
        match autos.save(edited, AGENT).await {
            Err(AutomationError::HumanOnly(why)) => {
                assert_eq!(why, moli_i18n::tr!("moteur.refus.nom_note"));
            }
            other => panic!("{other:?}"),
        }
        let kept = autos.get(&a.id).unwrap();
        assert_eq!((kept.name.as_str(), kept.note.as_deref()), ("Entrée", None));
        assert!(kept.is_live());
    }
    // A change of logic under the same name is still an agent's to make
    // (it loses the approval): only the name and the note are a person's.
    let mut other = a.clone();
    other.graph.nodes[1].step = Step::Set {
        point: "fake:lamp/on".into(),
        value: serde_json::json!(false),
    };
    assert!(!autos.save(other, AGENT).await.unwrap().is_live());
    // A person renames it as they like.
    let mut renamed = autos.restore(&a.id, HUMAN).await.unwrap();
    renamed.name = "Rien à signaler".into();
    let renamed = autos.save(renamed, HUMAN).await.unwrap();
    assert_eq!(renamed.name, "Rien à signaler");
    assert!(renamed.is_live());
}

#[tokio::test]
async fn a_real_run_needs_the_approved_version() {
    let (_hub, autos, _c) = setup().await;
    let a = autos
        .save(automation(switch_lights_lamp()), HUMAN)
        .await
        .unwrap();
    assert!(
        autos
            .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
            .await
            .is_err(),
        "not approved yet"
    );
    let a = autos.approve(&a.id, &a.fingerprint(), HUMAN).await.unwrap();
    assert!(matches!(
        autos.run_now(&a.id, false, Some("other"), HUMAN).await,
        Err(AutomationError::Conflict)
    ));
    assert!(
        autos
            .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
            .await
            .is_ok()
    );
    // Switched off, a real run would be cancelled at birth: refused, not « running ».
    autos.set_enabled(&a.id, false, None, HUMAN).await.unwrap();
    assert!(matches!(
        autos
            .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
            .await,
        Err(AutomationError::Invalid(_))
    ));
}

#[tokio::test]
async fn a_dry_run_reads_but_never_acts() {
    let (hub, autos, _c) = setup().await;
    let a = autos
        .save(automation(switch_lights_lamp()), AGENT)
        .await
        .unwrap();
    let run = autos.run_now(&a.id, true, None, AGENT).await.unwrap();
    assert!(run.dry);
    assert_eq!(run.steps.len(), 1);
    assert!(!lamp_turns(&hub, true).await);
}

#[tokio::test]
async fn held_for_waits_and_gives_up_if_it_changes_back() {
    let (hub, autos, _c) = setup().await;
    let mut graph = switch_lights_lamp();
    graph["nodes"][0]["for_s"] = serde_json::json!(1);
    approved(&autos, graph).await;

    flip_switch(&hub, true).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    flip_switch(&hub, false).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(
        hub.state(&PointId::from("fake:lamp/on")).unwrap().value,
        Value::Bool(false),
        "released too early"
    );

    flip_switch(&hub, true).await;
    assert!(lamp_turns(&hub, true).await, "held one second: fires");
}

#[tokio::test]
async fn switching_off_cancels_the_queue() {
    let (hub, autos, _c) = setup().await;
    let mut a = automation(serde_json::json!({
        "nodes": [
            { "id": "t", "type": "when_state", "point": "fake:switch/on" },
            { "id": "w", "type": "wait", "seconds": 1 },
            { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
        ],
        "edges": [{ "from": "t", "to": "w" }, { "from": "w", "to": "s" }]
    }));
    a.mode = Mode::Queued;
    let a = autos.save(a, HUMAN).await.unwrap();
    let a = autos.approve(&a.id, &a.fingerprint(), HUMAN).await.unwrap();
    for on in [true, false, true] {
        flip_switch(&hub, on).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    autos.set_enabled(&a.id, false, None, AGENT).await.unwrap();
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert_eq!(
        hub.state(&PointId::from("fake:lamp/on")).unwrap().value,
        Value::Bool(false),
        "no queued run survives switching off"
    );
}

#[tokio::test]
async fn a_changed_graph_needs_a_new_approval() {
    let (_hub, autos, _c) = setup().await;
    let mut a = approved(&autos, switch_lights_lamp()).await;
    a.graph.nodes[1].step = Step::Set {
        point: "fake:lamp/on".into(),
        value: serde_json::json!(false),
    };
    let a = autos.save(a, AGENT).await.unwrap();
    assert!(!a.is_live(), "an agent's edit is not approved");
    let checked = autos.check(&a.graph);
    assert!(checked.ok(), "{:?}", checked.problems);
    assert!(a.approved_version.is_some(), "the approved version is kept");
    let back = autos.restore(&a.id, HUMAN).await.unwrap();
    assert!(back.is_live(), "back to the version the person approved");
}

/// A measurement that stops arriving keeps its last value: a threshold can
/// never see that. « Stale » asks when it last moved.
#[tokio::test]
async fn a_stale_point_is_a_rule() {
    let (hub, autos, _c) = setup().await;
    let graph = serde_json::json!({
        "nodes": [
            { "id": "t", "type": "manual" },
            { "id": "c", "type": "if", "rules": [
                { "kind": "stale", "point": "fake:switch/on", "for_s": 1 }
            ]},
            { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
        ],
        "edges": [{ "from": "t", "to": "c" }, { "from": "c", "port": "yes", "to": "s" }]
    });
    let a = approved(&autos, graph).await;
    assert!(
        autos.check(&a.graph).ok(),
        "{:?}",
        autos.check(&a.graph).problems
    );

    tokio::time::sleep(Duration::from_millis(1200)).await;
    autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    assert!(
        lamp_turns(&hub, true).await,
        "a point nothing refreshed is stale"
    );
}

#[tokio::test]
async fn a_point_that_keeps_moving_is_not_stale() {
    let (hub, autos, _c) = setup().await;
    let graph = serde_json::json!({
        "nodes": [
            { "id": "t", "type": "manual" },
            { "id": "c", "type": "if", "rules": [
                { "kind": "stale", "point": "fake:switch/on", "for_s": 3600 }
            ]},
            { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
        ],
        "edges": [{ "from": "t", "to": "c" }, { "from": "c", "port": "yes", "to": "s" }]
    });
    let a = approved(&autos, graph).await;
    autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !lamp_turns(&hub, true).await,
        "seen a second ago is not stale"
    );
    // A point that never had a value is stale from the start (nothing to trust).
    let graph = serde_json::json!({
        "nodes": [
            { "id": "t", "type": "manual" },
            { "id": "c", "type": "if", "rules": [
                { "kind": "stale", "point": "fake:speaker/announce", "for_s": 3600 }
            ]},
            { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
        ],
        "edges": [{ "from": "t", "to": "c" }, { "from": "c", "port": "yes", "to": "s" }]
    });
    let b = approved(&autos, graph).await;
    autos
        .run_now(&b.id, false, Some(&b.fingerprint()), HUMAN)
        .await
        .unwrap();
    assert!(
        lamp_turns(&hub, true).await,
        "a point that never reported is stale by definition"
    );
}

#[tokio::test]
async fn an_agent_switching_it_off_ends_its_runs_and_is_journaled() {
    let (hub, autos, _c) = setup().await;
    let graph = serde_json::json!({
        "nodes": [
            { "id": "t", "type": "when_state", "point": "fake:switch/on", "to": true },
            { "id": "w", "type": "wait", "seconds": 600 },
            { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
        ],
        "edges": [{ "from": "t", "to": "w" }, { "from": "w", "to": "s" }]
    });
    let a = autos.save(automation(graph), HUMAN).await.unwrap();
    let a = autos.approve(&a.id, &a.fingerprint(), HUMAN).await.unwrap();
    flip_switch(&hub, true).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        autos.runs(Some(&a.id), 1).is_empty(),
        "still waiting (finished runs only)"
    );

    // Through a plain save (PUT), not set_enabled: off must still mean off.
    let mut off = a.clone();
    off.enabled = false;
    let saved = autos.save(off, AGENT).await.unwrap();
    assert!(!saved.enabled);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let runs = autos.runs(Some(&a.id), 1);
    assert_eq!(runs.len(), 1, "the waiting run ended");
    assert_eq!(runs[0].status, RunStatus::Cancelled);
    assert!(!lamp_turns(&hub, true).await, "and never acted");

    let changes: Vec<_> = hub
        .journal(20)
        .iter()
        .filter_map(|e| match &e.action {
            moli_core::Action::Automation { id, change, .. } if *id == a.id => {
                Some((e.origin, *change))
            }
            _ => None,
        })
        .collect();
    // Newest first, as the journal is read.
    assert_eq!(
        changes,
        vec![
            (Origin::Api, moli_core::AutomationChange::Updated),
            (Origin::Ui, moli_core::AutomationChange::Approved),
            (Origin::Ui, moli_core::AutomationChange::Created),
        ]
    );
}

/// A writer that keeps the prompts it is given, and never reads `on`.
#[derive(Debug, Default)]
struct Scribe(std::sync::Mutex<Vec<String>>);

impl Writer for Scribe {
    fn write(&self, prompt: String) -> BoxFuture<'_, anyhow::Result<String>> {
        self.0.lock().unwrap().push(prompt);
        Box::pin(async { Ok("Bonsoir".to_owned()) })
    }

    fn withholds(&self, key: &str) -> bool {
        key == "on"
    }
}

#[tokio::test]
async fn a_writer_never_reads_what_it_withholds() {
    let (_hub, autos, _c) = setup().await;
    let scribe = Arc::new(Scribe::default());
    autos.set_writer(scribe.clone());
    let a = approved(
        &autos,
        serde_json::json!({
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "w", "type": "write", "prompt": "Lampe : {{fake:lamp/on}}. Il est {{heure}}." }
            ],
            "edges": [{ "from": "t", "to": "w" }]
        }),
    )
    .await;
    autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    for _ in 0..100 {
        if !autos.runs(Some(&a.id), 1).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let prompts = scribe.0.lock().unwrap().clone();
    assert_eq!(prompts.len(), 1, "{prompts:?}");
    // Withheld: « ? », as an unknown value; the rest is filled in.
    assert!(prompts[0].starts_with("Lampe : ?. Il est "), "{prompts:?}");
    assert!(!prompts[0].contains("{{"), "{prompts:?}");
}

#[tokio::test]
async fn said_aloud_through_every_speaker() {
    let (hub, autos, _c) = setup().await;
    assert!(autos.abilities().voice, "the fake speaker can announce");
    let graph = serde_json::json!({
        "nodes": [
            { "id": "t", "type": "when_state", "point": "fake:switch/on", "to": true },
            { "id": "n", "type": "notify", "message": "Quelqu'un est à la porte", "channels": ["voix"] }
        ],
        "edges": [{ "from": "t", "to": "n" }]
    });
    let a = autos.save(automation(graph), HUMAN).await.unwrap();
    assert!(
        autos.check(&a.graph).summary.contains("à voix haute"),
        "{}",
        autos.check(&a.graph).summary
    );
    autos.approve(&a.id, &a.fingerprint(), HUMAN).await.unwrap();
    flip_switch(&hub, true).await;
    let said = PointId::from("fake:speaker/announce");
    for _ in 0..100 {
        if hub.state(&said).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        hub.state(&said).map(|s| s.value),
        Some(Value::Text("Quelqu'un est à la porte".into()))
    );
}

async fn target_is(hub: &Hub, wanted: f64) -> bool {
    for _ in 0..100 {
        if hub
            .state(&PointId::from("fake:heater/target"))
            .and_then(|s| s.value.as_f64())
            .is_some_and(|t| (t - wanted).abs() < 1e-9)
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

/// Below the comfort setting by a degree, heat to the comfort setting.
fn heat_to_comfort() -> serde_json::Value {
    serde_json::json!({
        "nodes": [
            { "id": "t", "type": "manual" },
            { "id": "c", "type": "if", "rules": [{
                "kind": "state", "point": "fake:heater/temperature", "op": "lt",
                "value": { "from": "fake:settings/comfort", "add": -1 }
            }] },
            { "id": "s", "type": "set", "point": "fake:heater/target",
              "value": { "from": "fake:settings/comfort" } }
        ],
        "edges": [{ "from": "t", "to": "c" }, { "from": "c", "port": "yes", "to": "s" }]
    })
}

/// « Warmer, cooler »: one shift the household turns, added over a setting.
#[tokio::test]
async fn a_shift_is_added_over_the_setting() {
    let (hub, autos, _c) = setup().await;
    let graph = serde_json::json!({
        "nodes": [
            { "id": "t", "type": "manual" },
            { "id": "s", "type": "set", "point": "fake:heater/target",
              "value": { "from": "fake:settings/comfort", "add": 0.5,
                         "plus": "fake:settings/shift" } }
        ],
        "edges": [{ "from": "t", "to": "s" }]
    });
    let a = approved(&autos, graph).await;
    let check = autos.check(&a.graph);
    assert!(check.ok(), "{:?}", check.problems);
    assert!(check.summary.contains("+ « Shift »"), "{}", check.summary);
    let run = |autos: Automations, a: Automation| async move {
        autos
            .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
            .await
            .unwrap();
    };
    run(autos.clone(), a.clone()).await;
    assert!(target_is(&hub, 22.0).await, "no shift: the setting + 0.5");
    hub.command(
        &PointId::from("fake:settings/shift"),
        Value::Float(-1.5),
        Origin::Api,
        None,
    )
    .await
    .unwrap();
    run(autos.clone(), a.clone()).await;
    assert!(target_is(&hub, 20.5).await, "cooler by 1.5");

    // A shift that is not a number is refused when checked.
    let words = serde_json::json!({
        "nodes": [
            { "id": "t", "type": "manual" },
            { "id": "s", "type": "set", "point": "fake:heater/target",
              "value": { "from": "fake:settings/comfort", "plus": "fake:settings/word" } }
        ],
        "edges": [{ "from": "t", "to": "s" }]
    });
    let bad: Graph = serde_json::from_value(words).unwrap();
    assert!(!autos.check(&bad).ok());
}

#[tokio::test]
async fn a_value_read_from_a_setting_follows_it() {
    let (hub, autos, _c) = setup().await;
    let a = approved(&autos, heat_to_comfort()).await;
    let check = autos.check(&a.graph);
    assert!(check.ok(), "{:?}", check.problems);
    assert!(
        check.summary.contains("« Comfort » de settings − 1"),
        "{}",
        check.summary
    );

    let dry = autos.run_now(&a.id, true, None, HUMAN).await.unwrap();
    let said = dry.steps.iter().find(|s| s.node == "s").unwrap();
    assert_eq!(said.detail.as_deref(), Some("→ 21,5 (Comfort)"));

    autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    assert!(
        target_is(&hub, 21.5).await,
        "the setting, read when it runs"
    );

    // The household turns the setting up: same automation, new value.
    hub.command(
        &PointId::from("fake:settings/comfort"),
        Value::Float(22.0),
        Origin::Api,
        None,
    )
    .await
    .unwrap();
    autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    assert!(target_is(&hub, 22.0).await);

    // Warm enough (19 is not below 18 − 1): the rule reads the setting too.
    hub.command(
        &PointId::from("fake:settings/comfort"),
        Value::Float(18.0),
        Origin::Api,
        None,
    )
    .await
    .unwrap();
    let run = autos.run_now(&a.id, true, None, HUMAN).await.unwrap();
    assert!(run.steps.iter().all(|s| s.node != "s"), "{:?}", run.steps);
}

#[tokio::test]
async fn a_setting_without_value_fails_the_step() {
    let (hub, autos, _c) = setup().await;
    let a = approved(
        &autos,
        serde_json::json!({
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": "fake:heater/target",
                  "value": { "from": "fake:settings/empty" } }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }),
    )
    .await;
    let run = autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    let mut status = run.status;
    for _ in 0..100 {
        if status != RunStatus::Running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        status = autos.runs(Some(&a.id), 1)[0].status;
    }
    assert_eq!(status, RunStatus::Failed, "never a guessed value");
    assert_eq!(
        hub.state(&PointId::from("fake:heater/target"))
            .map(|s| s.value),
        Some(Value::Float(18.0))
    );
}

/// A thermostat setting on its own gateway: read at start when `sample` is
/// given, otherwise only declared (its value is then the one restored from
/// the cache) until `later` is notified.
#[derive(Debug)]
struct Thermostat {
    sample: Option<f64>,
    later: Option<(Arc<tokio::sync::Notify>, f64)>,
}

impl Driver for Thermostat {
    fn kind(&self) -> &'static str {
        "thermostat-test"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("setting");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "setting".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![PointSpec {
                    key: "comfort".into(),
                    label: "Comfort".into(),
                    kind: Kind::Numeric {
                        min: Some(5.0),
                        max: Some(30.0),
                        step: Some(0.5),
                    },
                    access: Access {
                        read: true,
                        write: true,
                    },
                    unit: None,
                    semantic: Semantic::Other,
                }],
            });
            // The gateway answers: the device is there, its setting not read yet.
            ctx.set_availability(&id, true);
            if let Some(sample) = self.sample {
                ctx.set_state(&id, "comfort", Value::Float(sample));
            }
            ctx.ready();
            if let Some((fresh, sample)) = &self.later {
                fresh.notified().await;
                ctx.set_state(&id, "comfort", Value::Float(*sample));
            }
            ctx.cancelled().await;
            Ok(())
        })
    }
}

/// After a restart, the value of the source restored from the cache is not
/// a reading: the step fails until the device gives a fresh one.
#[tokio::test]
async fn a_value_restored_from_the_cache_is_not_read_before_a_fresh_sample() {
    let dir = std::env::temp_dir().join(format!("moli-autos-restored-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let options = || HubOptions {
        state_path: Some(dir.join("state.json")),
        ..HubOptions::default()
    };
    let source = PointId::from("thermostat:setting/comfort");
    let wait_for = |hub: Hub, wanted: Option<f64>| {
        let source = source.clone();
        async move {
            for _ in 0..200 {
                if hub.current_state(&source).and_then(|s| s.value.as_f64()) == wanted
                    && hub
                        .device(&"thermostat:setting".into())
                        .is_some_and(|view| view.online == Some(true))
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the thermostat never reached {wanted:?}");
        }
    };

    // Before the restart: read, then kept in the cache.
    let (hub, _autos, cancel) = setup_with_options(options()).await;
    let thermostat = spawn_driver(
        &hub,
        "thermostat".into(),
        Arc::new(Thermostat {
            sample: Some(23.0),
            later: None,
        }),
        cancel.clone(),
    );
    wait_for(hub.clone(), Some(23.0)).await;
    hub.persist_state().await.unwrap();
    cancel.cancel();
    thermostat.await.unwrap();

    // Moli starts again; the thermostat answers but has not been read yet.
    let fresh = Arc::new(tokio::sync::Notify::new());
    let (hub, autos, cancel) = setup_with_options(options()).await;
    let thermostat = spawn_driver(
        &hub,
        "thermostat".into(),
        Arc::new(Thermostat {
            sample: None,
            later: Some((fresh.clone(), 22.5)),
        }),
        cancel.clone(),
    );
    wait_for(hub.clone(), None).await;
    assert_eq!(
        hub.state(&source).map(|s| s.value),
        Some(Value::Float(23.0)),
        "the restored value is there"
    );
    let a = approved(
        &autos,
        serde_json::json!({
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": "fake:heater/target",
                  "value": { "from": "thermostat:setting/comfort" } }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }),
    )
    .await;
    let run = autos.run_now(&a.id, true, None, HUMAN).await.unwrap();
    let step = run.steps.iter().find(|s| s.node == "s").unwrap();
    assert_eq!(step.status, StepStatus::Failed, "{:?}", step.detail);
    assert!(
        step.detail
            .as_deref()
            .is_some_and(|d| d.contains("thermostat:setting/comfort") && d.contains("relu")),
        "{:?}",
        step.detail
    );

    // A fresh sample: now it is read.
    fresh.notify_one();
    wait_for(hub.clone(), Some(22.5)).await;
    let run = autos.run_now(&a.id, true, None, HUMAN).await.unwrap();
    let step = run.steps.iter().find(|s| s.node == "s").unwrap();
    assert_ne!(step.status, StepStatus::Failed, "{:?}", step.detail);
    assert_eq!(step.detail.as_deref(), Some("→ 22,5 (Comfort)"));
    cancel.cancel();
    thermostat.await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_checker_reads_references_too() {
    let (_hub, autos, _c) = setup().await;
    let problems = |value: serde_json::Value| {
        let graph = serde_json::from_value::<Graph>(serde_json::json!({
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": "fake:heater/target", "value": value }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }))
        .unwrap();
        autos.check(&graph).problems.len()
    };
    assert_eq!(
        problems(serde_json::json!({ "from": "fake:settings/comfort" })),
        0
    );
    assert_eq!(
        problems(serde_json::json!({ "from": "fake:settings/comfort", "add": 0.5 })),
        0
    );
    assert_eq!(
        problems(serde_json::json!({ "from": "fake:nowhere/comfort" })),
        1,
        "unknown device"
    );
    assert_eq!(
        problems(serde_json::json!({ "from": "fake:settings/word" })),
        1,
        "text into a number"
    );
    assert_eq!(
        problems(serde_json::json!({ "from": "fake:settings/comfort", "plus": 1 })),
        1,
        "malformed"
    );
    assert_eq!(
        problems(serde_json::json!({ "from": "fake:settings/comfort", "add": "1" })),
        1,
        "malformed add"
    );
    let into = |point: &str, value: serde_json::Value| {
        let graph = serde_json::from_value::<Graph>(serde_json::json!({
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": point, "value": value }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }))
        .unwrap();
        autos.check(&graph).problems.len()
    };
    assert_eq!(
        into(
            "fake:lamp/on",
            serde_json::json!({ "from": "fake:settings/comfort" })
        ),
        1,
        "a number into a switch"
    );
    assert_eq!(
        into(
            "fake:lock/code",
            serde_json::json!({ "from": "fake:settings/word" })
        ),
        1,
        "whoever writes the setting would choose what the lock gets"
    );
    assert_eq!(
        into("fake:lock/code", serde_json::json!("1234")),
        0,
        "a fixed value stays allowed"
    );
}

#[tokio::test]
async fn a_source_that_stopped_answering_is_not_trusted() {
    let (hub, autos, _c) = setup().await;
    let a = approved(
        &autos,
        serde_json::json!({
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": "fake:heater/target",
                  "value": { "from": "fake:away/value" } }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }),
    )
    .await;
    let run = autos.run_now(&a.id, true, None, HUMAN).await.unwrap();
    let step = run.steps.iter().find(|s| s.node == "s").unwrap();
    assert_eq!(step.status, StepStatus::Failed, "{:?}", step.detail);
    assert_eq!(
        hub.state(&PointId::from("fake:heater/target"))
            .map(|s| s.value),
        Some(Value::Float(18.0))
    );
}

/// A phone of the Moli app: write-only `push` and `push_alert` points.
#[derive(Debug)]
struct Phone;

impl Driver for Phone {
    fn kind(&self) -> &'static str {
        "phone-test"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            ctx.upsert_device(Device {
                id: ctx.device_id("mine"),
                instance: ctx.instance().clone(),
                native_name: "mine".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: ["push", "push_alert"]
                    .map(|key| PointSpec {
                        key: key.into(),
                        label: "Notification".into(),
                        kind: Kind::Text,
                        access: Access {
                            read: false,
                            write: true,
                        },
                        unit: None,
                        semantic: Semantic::Other,
                    })
                    .into(),
            });
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

/// A notify step for the phone, run by flipping the switch: what the house
/// was shown (its notices) while the run lasted.
async fn notify_the_phone(hub: &Hub, autos: &Automations, open_app: bool) -> Vec<String> {
    let graph = serde_json::json!({
        "nodes": [
            { "id": "t", "type": "when_state", "point": "fake:switch/on", "to": true },
            { "id": "n", "type": "notify", "title": "Alarme", "message": "Alarme armée", "channels": ["telephone"], "open_app": open_app },
            { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
        ],
        "edges": [{ "from": "t", "to": "n" }, { "from": "n", "to": "s" }]
    });
    let mut events = hub.subscribe();
    let a = autos.save(automation(graph), HUMAN).await.unwrap();
    autos.approve(&a.id, &a.fingerprint(), HUMAN).await.unwrap();
    flip_switch(hub, true).await;
    // The lamp, after the notify step: the run went past it.
    let lamp = PointId::from("fake:lamp/on");
    for _ in 0..200 {
        if hub.state(&lamp).map(|s| s.value) == Some(Value::Bool(true)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(hub.state(&lamp).map(|s| s.value), Some(Value::Bool(true)));
    let mut shown = Vec::new();
    while let Ok(e) = events.try_recv() {
        if let Event::Notice { notice } = e {
            shown.push(notice.message);
        }
    }
    shown
}

#[tokio::test]
async fn a_message_for_the_phone_is_not_also_shown_in_the_house() {
    let (hub, autos, cancel) = setup().await;
    spawn_driver(
        &hub,
        InstanceId::from("phone"),
        Arc::new(Phone),
        cancel.clone(),
    );
    for _ in 0..200 {
        if autos.abilities().phone {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(autos.abilities().phone, "the fake phone is paired");
    let shown = notify_the_phone(&hub, &autos, false).await;
    assert_eq!(
        hub.state(&PointId::from("phone:mine/push"))
            .map(|s| s.value),
        Some(Value::Text("Alarme\nAlarme armée".into())),
        "the phone got it"
    );
    assert!(
        shown.is_empty(),
        "no Telegram bot, but the phone got it: not shown twice ({shown:?})"
    );
}

#[tokio::test]
async fn without_any_phone_a_message_for_the_phone_is_shown_in_the_house() {
    let (hub, autos, _c) = setup().await;
    assert!(!autos.abilities().phone);
    let shown = notify_the_phone(&hub, &autos, false).await;
    assert_eq!(shown, vec!["Alarme armée".to_owned()], "never lost");
}

#[tokio::test]
async fn a_message_that_opens_the_app_goes_as_an_alert() {
    let (hub, autos, cancel) = setup().await;
    spawn_driver(
        &hub,
        InstanceId::from("phone"),
        Arc::new(Phone),
        cancel.clone(),
    );
    for _ in 0..200 {
        if autos.abilities().phone {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let shown = notify_the_phone(&hub, &autos, true).await;
    assert_eq!(
        hub.state(&PointId::from("phone:mine/push_alert"))
            .map(|s| s.value),
        Some(Value::Text("Alarme\nAlarme armée".into())),
        "the phone got it as an alert"
    );
    assert_eq!(
        hub.state(&PointId::from("phone:mine/push"))
            .map(|s| s.value),
        None,
        "not twice"
    );
    assert!(shown.is_empty(), "{shown:?}");
}

/// The house, its automations kept in `dir`, with or without a rule that
/// wants the code each time for switching the lamp on.
async fn house_in(dir: &std::path::Path, rule: bool) -> (Hub, Automations, CancellationToken) {
    let mut options = HubOptions::default();
    if rule {
        options.guard.code_each_time = vec![moli_runtime::guard::CodeEachTime {
            point: "fake:lamp/on".into(),
            values: vec!["true".into()],
        }];
    }
    let hub = Hub::new(options).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Fake),
        cancel.clone(),
    );
    for _ in 0..200 {
        if hub.current_state(&PointId::from("fake:lamp/on")).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (autos, _task) = Automations::start(&hub, Config::default(), Some(dir), cancel.clone())
        .await
        .unwrap();
    (hub, autos, cancel)
}

/// Approved before the house wrote a rule wanting the code for one of its
/// orders: it still runs (the known limit), and is named at start until a
/// person approves it again with the code. What is saved never says the
/// code was typed.
#[tokio::test]
async fn an_automation_approved_before_the_rule_is_named_at_start() {
    let dir = std::env::temp_dir().join(format!("moli-autos-code-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let (_hub, autos, cancel) = house_in(&dir, false).await;
    let a = approved(&autos, switch_lights_lamp()).await;
    assert!(a.is_live() && !a.approved_with_code);
    assert!(autos.approved_before_the_code().is_empty(), "no rule yet");
    cancel.cancel();
    tokio::time::sleep(Duration::from_millis(50)).await;

    // The rule is written, Moli starts again: named.
    let (_hub, autos, cancel) = house_in(&dir, true).await;
    assert_eq!(autos.approved_before_the_code(), vec!["Test".to_owned()]);
    // A save claiming the code was typed changes nothing.
    let mut claimed = autos.get(&a.id).unwrap();
    claimed.approved_with_code = true;
    autos.save(claimed, AGENT).await.unwrap();
    assert_eq!(autos.approved_before_the_code(), vec!["Test".to_owned()]);
    // Approved again, with the code: no longer named.
    let current = autos.get(&a.id).unwrap();
    autos
        .approve_with_code(&a.id, &current.fingerprint(), HUMAN, true)
        .await
        .unwrap();
    assert!(autos.approved_before_the_code().is_empty());
    cancel.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A camera that gives an image (or fails to), and a phone that says what it
/// received: its `push` point holds the text, then the size of the image.
#[derive(Debug)]
struct CameraAndPhone {
    broken: bool,
    room: &'static str,
}

#[derive(Debug)]
struct Lens {
    broken: bool,
}

impl moli_runtime::media::SnapshotSource for Lens {
    fn snapshot(&self) -> BoxFuture<'_, anyhow::Result<moli_runtime::media::Image>> {
        Box::pin(async move {
            anyhow::ensure!(!self.broken, "camera asleep");
            Ok(moli_runtime::media::Image {
                content_type: "image/jpeg".into(),
                bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            })
        })
    }
}

impl Driver for CameraAndPhone {
    fn kind(&self) -> &'static str {
        "camera-phone-test"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let camera = ctx.device_id("porte");
            ctx.upsert_device(Device {
                id: camera.clone(),
                instance: ctx.instance().clone(),
                native_name: "Porte".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: Some(self.room.into()),
                members: Vec::new(),
                points: Vec::new(),
            });
            ctx.provide_snapshots(
                &camera,
                Arc::new(Lens {
                    broken: self.broken,
                }) as Arc<dyn moli_runtime::media::SnapshotSource>,
            );
            ctx.upsert_device(Device {
                id: ctx.device_id("mine"),
                instance: ctx.instance().clone(),
                native_name: "mine".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: ["push", "push_alert"]
                    .map(|key| PointSpec {
                        key: key.into(),
                        label: "Notification".into(),
                        kind: Kind::Text,
                        access: Access {
                            read: false,
                            write: true,
                        },
                        unit: None,
                        semantic: Semantic::Other,
                    })
                    .into(),
            });
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                let Value::Text(text) = &cmd.value else {
                    cmd.reply(Err("text".into()));
                    continue;
                };
                let got = match &cmd.attachment {
                    Some(image) => format!("{text} [{} {}]", image.content_type, image.bytes.len()),
                    None => text.to_string(),
                };
                ctx.set_state(&cmd.device.id, &cmd.key, Value::Text(got.into()));
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

fn with_the_door(image: &str) -> serde_json::Value {
    serde_json::json!({
        "nodes": [
            { "id": "t", "type": "when_state", "point": "fake:switch/on", "to": true },
            { "id": "n", "type": "notify", "title": "Porte", "message": "On sonne", "channels": ["telephone"], "image": image },
            { "id": "s", "type": "set", "point": "fake:lamp/on", "value": true }
        ],
        "edges": [{ "from": "t", "to": "n" }, { "from": "n", "to": "s" }]
    })
}

/// The run of `id` once it went past the message (the lamp after it is on).
async fn after_the_message(hub: &Hub, autos: &Automations, id: &str) -> moli_automation::Run {
    let lamp = PointId::from("fake:lamp/on");
    for _ in 0..300 {
        if hub.state(&lamp).map(|s| s.value) == Some(Value::Bool(true)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        hub.state(&lamp).map(|s| s.value),
        Some(Value::Bool(true)),
        "the run went on"
    );
    autos.runs(Some(id), 1).remove(0)
}

async fn with_camera(broken: bool) -> (Hub, Automations, CancellationToken) {
    camera_in("Chambre", broken, &["maison:porte"]).await
}

/// The door camera in `room` ("Chambre" is protected), the cameras a person
/// listed in `[guard] notify_images`.
async fn camera_in(
    room: &'static str,
    broken: bool,
    listed: &[&str],
) -> (Hub, Automations, CancellationToken) {
    let (hub, autos, cancel) = setup_with_options(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_rooms: vec!["Chambre".into()],
            protect_unassigned: false,
            notify_images: listed.iter().map(|c| (*c).to_owned()).collect(),
            ..Default::default()
        },
        ..Default::default()
    })
    .await;
    spawn_driver(
        &hub,
        InstanceId::from("maison"),
        Arc::new(CameraAndPhone { broken, room }),
        cancel.clone(),
    );
    for _ in 0..200 {
        if autos.abilities().phone {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    (hub, autos, cancel)
}

#[tokio::test]
async fn a_message_carries_its_cameras_image_and_says_so_before_approval() {
    let (hub, autos, _c) = with_camera(false).await;
    let a = autos
        .save(automation(with_the_door("maison:porte")), HUMAN)
        .await
        .unwrap();
    let check = autos.check(&a.graph);
    assert!(check.ok(), "{:?}", check.problems);
    assert!(
        check.summary.contains("avec l'image de Porte"),
        "{}",
        check.summary
    );
    assert_eq!(
        check.protected,
        vec!["Chambre".to_owned()],
        "the image leaves a protected room: an adult approves knowing it"
    );
    let a = autos.approve(&a.id, &a.fingerprint(), HUMAN).await.unwrap();
    autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    after_the_message(&hub, &autos, &a.id).await;
    assert_eq!(
        hub.state(&PointId::from("maison:mine/push"))
            .map(|s| s.value),
        Some(Value::Text("Porte\nOn sonne [image/jpeg 4]".into()))
    );
    let journaled = serde_json::to_string(&hub.journal(50)).unwrap();
    assert!(!journaled.contains("image/jpeg"), "never journaled");
}

#[tokio::test]
async fn a_camera_that_does_not_answer_never_keeps_the_text_from_leaving() {
    let (hub, autos, _c) = with_camera(true).await;
    let a = approved(&autos, with_the_door("maison:porte")).await;
    autos
        .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
        .await
        .unwrap();
    let run = after_the_message(&hub, &autos, &a.id).await;
    assert_eq!(
        hub.state(&PointId::from("maison:mine/push"))
            .map(|s| s.value),
        Some(Value::Text("Porte\nOn sonne".into())),
        "the text, without the image"
    );
    let step = run.steps.iter().find(|s| s.node == "n").unwrap();
    assert_eq!(step.status, StepStatus::Done);
    assert!(
        step.detail
            .as_deref()
            .unwrap()
            .contains("sans l'image de maison:porte"),
        "{:?}",
        step.detail
    );
}

/// A protected room's camera that no person listed by hand: refused at the
/// check, so nobody approves it, not even an admin key.
#[tokio::test]
async fn a_protected_camera_nobody_listed_never_goes_with_a_message() {
    let (_hub, autos, _c) = camera_in("Chambre", false, &[]).await;
    let a = autos
        .save(automation(with_the_door("maison:porte")), HUMAN)
        .await
        .unwrap();
    let check = autos.check(&a.graph);
    assert!(!check.ok());
    assert!(
        check
            .problems
            .iter()
            .any(|p| p.message.contains("notify_images") && p.message.contains("Chambre")),
        "{:?}",
        check.problems
    );
    let admin = Actor {
        human: false,
        admin: true,
        author: Author::Agent,
    };
    assert!(autos.approve(&a.id, &a.fingerprint(), admin).await.is_err());
    assert!(autos.approve(&a.id, &a.fingerprint(), HUMAN).await.is_err());
}

/// Approved while the camera was in an open room, then moved into a
/// protected one: the room is read again as the message leaves, the text
/// goes alone.
#[tokio::test]
async fn a_camera_moved_into_a_protected_room_gives_no_more_images() {
    let (hub, autos, _c) = camera_in("Entrée", false, &[]).await;
    let a = approved(&autos, with_the_door("maison:porte")).await;
    hub.set_label(
        &moli_core::DeviceId::from("maison:porte"),
        moli_runtime::LabelPatch {
            name: None,
            room: Some("Chambre".into()),
        },
        Origin::Ui,
        None,
    )
    .await
    .unwrap();
    // A person can no longer run it by hand (the check refuses it now); its
    // trigger still fires.
    assert!(
        autos
            .run_now(&a.id, false, Some(&a.fingerprint()), HUMAN)
            .await
            .is_err()
    );
    flip_switch(&hub, true).await;
    let run = after_the_message(&hub, &autos, &a.id).await;
    assert_eq!(
        hub.state(&PointId::from("maison:mine/push"))
            .map(|s| s.value),
        Some(Value::Text("Porte\nOn sonne".into())),
        "the text, without the image"
    );
    let step = run.steps.iter().find(|s| s.node == "n").unwrap();
    assert!(
        step.detail.as_deref().unwrap().contains("notify_images"),
        "{:?}",
        step.detail
    );
}

#[tokio::test]
async fn only_a_device_that_gives_images_goes_with_a_message() {
    let (_hub, autos, _c) = with_camera(false).await;
    for (image, said) in [
        ("maison:mine", "ne donne pas d'image"),
        ("nulle:part", "Appareil introuvable"),
    ] {
        let check = autos.check(&serde_json::from_value::<Graph>(with_the_door(image)).unwrap());
        assert!(!check.ok(), "{image}");
        assert!(
            check.problems.iter().any(|p| p.message.contains(said)),
            "{image}: {:?}",
            check.problems
        );
    }
}
