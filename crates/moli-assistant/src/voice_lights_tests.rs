//! `[guard] voice_lights`: a light switched by a physical voice satellite
//! during quiet hours, and everything the setting leaves to the guard.
use super::*;
use moli_core::{Access, Device, Kind, PointSpec, Semantic};
use moli_runtime::guard::{Dashboard, GuardPolicy, QuietHours};
use moli_runtime::{BoxFuture, Driver, DriverCtx, Hub, HubOptions};

struct Devices;

fn point(key: &str, semantic: Semantic) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: key.into(),
        kind: Kind::Binary,
        access: Access {
            read: true,
            write: true,
        },
        unit: None,
        semantic,
    }
}

impl Driver for Devices {
    fn kind(&self) -> &'static str {
        "fake"
    }
    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            // (name, room, a light?, members)
            for (name, room, light, members) in [
                ("lamp", "Living room", true, vec![]),
                ("plug", "Living room", false, vec![]),
                ("group", "Living room", true, vec!["lamp"]),
                ("fixture", "Living room", true, vec!["group"]),
                ("night", "Bedroom", true, vec![]),
            ] {
                let id = ctx.device_id(name);
                let mut points = vec![
                    point("on", Semantic::OnOff),
                    point("config", Semantic::Config),
                ];
                if light {
                    points.push(point("brightness", Semantic::Brightness));
                }
                ctx.upsert_device(Device {
                    id: id.clone(),
                    instance: ctx.instance().clone(),
                    native_name: name.into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: Some(room.into()),
                    members: members.into_iter().map(|id| ctx.device_id(id)).collect(),
                    points,
                });
                ctx.set_state(&id, "on", Value::Bool(true));
                ctx.set_state(&id, "config", Value::Bool(true));
            }
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

fn order(target: &str) -> String {
    json!({"choices":[{"message":{"role":"assistant", "content":null,
    "tool_calls":[{"id":"one", "type":"function", "function":{
        "name":"set", "arguments":json!({"point":target,"value":false}).to_string()
    }}]}}]})
    .to_string()
}

const HELD: &str = "Approval required.";

async fn assistant(target: &str, guard: GuardPolicy) -> Assistant {
    let fallback = json!({"choices":[{"message":{"role":"assistant", "content":HELD}}]});
    assistant_with_answers(vec![order(target), fallback.to_string()], guard).await
}

async fn assistant_with_answers(answers: Vec<String>, guard: GuardPolicy) -> Assistant {
    let (url, _) = crate::llm::tests::fake_provider(answers).await;
    let hub = Hub::new(HubOptions {
        guard,
        ..HubOptions::default()
    })
    .unwrap();
    moli_runtime::spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Devices),
        tokio_util::sync::CancellationToken::new(),
    );
    for _ in 0..200 {
        if hub.stats().drivers_running == 1 && hub.state(&PointId::from("fake:night/on")).is_some()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Assistant::new(
        hub,
        None,
        None,
        None,
        serde_json::from_value(json!({"base_url":url})).unwrap(),
    )
    .unwrap()
}

/// Quiet hours all day, over the whole home, and the setting on.
fn guard() -> GuardPolicy {
    GuardPolicy {
        quiet_hours: Some(QuietHours::parse("00:00", "00:00", "UTC", vec![]).unwrap()),
        voice_lights: true,
        ..GuardPolicy::default()
    }
}

fn turn(asker: Option<&str>) -> Turn {
    let mut turn: Turn = serde_json::from_value(json!({
        "surface": "satellite", "spoken": true,
        "messages": [{"role": "user", "content": "Éteins la lumière."}]
    }))
    .unwrap();
    turn.asker = asker.map(str::to_owned);
    turn
}

/// What a satellite hears, as the satellite asks it.
async fn speak(moli: &Assistant) -> Reply {
    moli.turn(turn(Some("satellite:esphome:aabbccddeeff")))
        .await
        .unwrap()
}

fn is_on(moli: &Assistant, point: &str) -> bool {
    moli.0.hub.state(&PointId::from(point)).unwrap().value == Value::Bool(true)
}

#[tokio::test]
async fn a_satellite_switches_a_light_in_quiet_hours_and_says_a_short_word() {
    for target in ["fake:lamp/on", "fake:group/on", "fake:fixture/on"] {
        let moli = assistant(target, guard()).await;
        let reply = speak(&moli).await;
        assert!(!is_on(&moli, target), "{target}");
        assert_eq!(reply.actions[0].status, "done", "{target}");
        // No second model call: the device's name, not the fallback.
        assert_eq!(
            reply.reply,
            moli_i18n::tr!(
                "assistant.reply.done_for",
                devices = reply.actions[0].device
            ),
            "{target}"
        );
        let journal = moli.0.hub.journal(1);
        assert_eq!(journal[0].origin, Origin::Assistant);
        assert_eq!(journal[0].actor.as_deref(), Some("Moli (voix)"));
    }
}

#[tokio::test]
async fn without_the_setting_quiet_hours_hold_a_satellite_s_light() {
    let moli = assistant(
        "fake:lamp/on",
        GuardPolicy {
            voice_lights: false,
            ..guard()
        },
    )
    .await;
    let reply = speak(&moli).await;
    assert_eq!(reply.actions[0].status, "held");
    assert_eq!(reply.reply, HELD);
    assert!(is_on(&moli, "fake:lamp/on"));
}

#[tokio::test]
async fn the_satellite_cannot_be_claimed_by_a_request() {
    let moli = assistant("fake:lamp/on", guard()).await;
    // `surface` and `spoken` from a request; `asker` is never read from one.
    let claimed: Turn = serde_json::from_value(json!({
        "surface": "satellite", "spoken": true, "asker": "satellite:esphome:aabbccddeeff",
        "messages": [{"role": "user", "content": "Éteins la lumière."}]
    }))
    .unwrap();
    assert!(claimed.asker.is_none());
    let reply = moli.turn(claimed).await.unwrap();
    assert_eq!(reply.actions[0].status, "held");
    // A person's own turn, spoken at the dashboard, is not a satellite's.
    let moli = assistant("fake:lamp/on", guard()).await;
    let reply = moli.turn(turn(Some("person:someone"))).await.unwrap();
    assert_eq!(reply.actions[0].status, "held");
    assert!(is_on(&moli, "fake:lamp/on"));
}

#[tokio::test]
async fn a_light_switched_does_not_hide_an_earlier_held_order() {
    let explanation = "The lamp is off. The plug still needs approval.";
    let moli = assistant_with_answers(
        vec![
            order("fake:plug/on"),
            order("fake:lamp/on"),
            json!({"choices":[{"message":{"content":explanation}}]}).to_string(),
        ],
        guard(),
    )
    .await;
    assert_eq!(speak(&moli).await.reply, explanation);
}

#[tokio::test]
async fn the_setting_keeps_every_other_protection() {
    for (target, policy) in [
        // Not a light.
        ("fake:plug/on", guard()),
        // A light, but not its on/off point.
        ("fake:lamp/config", guard()),
        // A protected room.
        (
            "fake:night/on",
            GuardPolicy {
                protected_rooms: vec!["Bedroom".into()],
                ..guard()
            },
        ),
        // A protected device, inside a group.
        (
            "fake:fixture/on",
            GuardPolicy {
                protected_devices: vec!["fake:lamp".into()],
                ..guard()
            },
        ),
        // Every order wants the code.
        (
            "fake:lamp/on",
            GuardPolicy {
                dashboard: Dashboard::Pin,
                ..guard()
            },
        ),
        // This very order wants the code each time.
        (
            "fake:lamp/on",
            GuardPolicy {
                code_each_time: vec![moli_runtime::guard::CodeEachTime {
                    point: "fake:lamp/on".into(),
                    values: vec![],
                }],
                ..guard()
            },
        ),
    ] {
        let moli = assistant(target, policy).await;
        let reply = speak(&moli).await;
        assert_eq!(reply.actions[0].status, "held", "{target}");
        assert_eq!(reply.reply, HELD, "{target}");
        assert!(is_on(&moli, target), "{target}");
    }
}

#[tokio::test]
async fn a_long_answer_after_a_read_is_kept() {
    let answer = "The lamp drew about sixty watts all evening, more than the others; it is off now, as asked.";
    let read = json!({"choices":[{"message":{"role":"assistant", "content":null,
    "tool_calls":[{"id":"read", "type":"function", "function":{
        "name":"get_device", "arguments":json!({"device":"fake:lamp"}).to_string()
    }}]}}]});
    let set = json!({"choices":[{"message":{"role":"assistant", "content":answer,
    "tool_calls":[{"id":"set", "type":"function", "function":{
        "name":"set", "arguments":json!({"point":"fake:lamp/on","value":false}).to_string()
    }}]}}]});
    let moli = assistant_with_answers(vec![read.to_string(), set.to_string()], guard()).await;
    let reply = speak(&moli).await;
    assert!(!is_on(&moli, "fake:lamp/on"));
    assert_eq!(reply.reply, answer);
}
