//! Runtime behaviour with an in-memory fake driver.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use moli_core::{
    Access, Action, Device, DriverStatus, Event, InstanceId, Kind, Origin, Outcome, PointId,
    PointSpec, Semantic, Value,
};
use moli_runtime::{
    BoxFuture, CommandError, Driver, DriverCtx, Hub, HubOptions, LabelError, LabelPatch,
    spawn_driver,
};
use tokio_util::sync::CancellationToken;

/// A smart plug: one writable on/off point, one read-only power point.
/// Commands are applied to its own state, like a real device would echo them.
/// Panics on its first run when `panic_once` is set.
struct FakePlug {
    runs: AtomicU32,
    panic_once: bool,
}

impl FakePlug {
    fn new(panic_once: bool) -> Arc<Self> {
        Arc::new(Self {
            runs: AtomicU32::new(0),
            panic_once,
        })
    }
}

fn spec(key: &str, kind: Kind, write: bool, semantic: Semantic) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: key.into(),
        kind,
        access: Access { read: true, write },
        unit: None,
        semantic,
    }
}

impl Driver for FakePlug {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let first_run = self.runs.fetch_add(1, Ordering::SeqCst) == 0;
            assert!(!(first_run && self.panic_once), "boom");
            let id = ctx.device_id("plug1");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "plug1".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![
                    spec("state", Kind::Binary, true, Semantic::OnOff),
                    spec(
                        "power",
                        Kind::Numeric {
                            min: None,
                            max: None,
                            step: None,
                        },
                        false,
                        Semantic::Power,
                    ),
                    spec(
                        "control",
                        Kind::Enum {
                            values: vec!["pause".into(), "resume".into()],
                        },
                        true,
                        Semantic::Control,
                    ),
                    // A credential point: not readable nor writable through the
                    // normal surfaces; only the redacted command path reaches it.
                    PointSpec {
                        key: "secret_code".into(),
                        label: "secret_code".into(),
                        kind: Kind::Text,
                        access: Access {
                            read: false,
                            write: false,
                        },
                        unit: None,
                        semantic: Semantic::Config,
                    },
                ],
            });
            ctx.set_state(&id, "state", Value::Bool(false));
            ctx.set_state(&id, "ignored_unknown_key", Value::Int(1));
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

async fn start(panic_once: bool) -> (Hub, CancellationToken) {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        FakePlug::new(panic_once),
        cancel.clone(),
    );
    wait_running(&hub).await;
    (hub, cancel)
}

async fn wait_running(hub: &Hub) {
    for _ in 0..200 {
        if hub.stats().drivers_running == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("driver never became running: {:?}", hub.snapshot().drivers);
}

fn point(key: &str) -> PointId {
    PointId::from(format!("fake:plug1/{key}"))
}

#[tokio::test]
async fn command_round_trip_updates_state_and_journal() {
    let (hub, _cancel) = start(false).await;
    let mut events = hub.subscribe();

    hub.command(
        &point("state"),
        Value::Bool(true),
        Origin::Api,
        Some("test".into()),
    )
    .await
    .unwrap();

    assert_eq!(hub.state(&point("state")).unwrap().value, Value::Bool(true));
    let mut saw_state = false;
    while let Ok(event) = events.try_recv() {
        saw_state |=
            matches!(event, Event::State { ref point, .. } if point.as_str() == "fake:plug1/state");
    }
    assert!(saw_state, "state change must be broadcast");

    let journal = hub.journal(10);
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].outcome, Outcome::Ok);
    assert_eq!(journal[0].origin, Origin::Api);
    assert!(matches!(journal[0].action, Action::Command { .. }));
}

/// A sign-in carries a one-time code and the account's identity: the
/// journal keeps the order, never its value.
#[tokio::test]
async fn a_sign_in_is_journaled_without_its_value() {
    let (hub, _cancel) = start(false).await;
    let _ = hub
        .command(
            &point("sign_in"),
            Value::Text("https://login.example/done?code=secret".into()),
            Origin::Ui,
            None,
        )
        .await;
    let journal = hub.journal(10);
    assert_eq!(journal.len(), 1);
    assert!(matches!(
        &journal[0].action,
        Action::Command {
            value: Value::Null,
            ..
        }
    ));
}

/// The same value read again within five minutes tells nothing (#230):
/// neither a change nor a `Seen`. Its reading's time still moves, for the API.
#[tokio::test]
async fn the_same_value_read_again_soon_tells_nothing() {
    let (hub, _cancel) = start(false).await;
    let state = point("state");
    let order = |on| hub.command(&state, Value::Bool(on), Origin::Api, Some("test".into()));
    order(true).await.unwrap();
    let first = hub.state(&point("state")).unwrap().ts;
    let mut events = hub.subscribe();
    tokio::time::sleep(Duration::from_millis(5)).await;
    order(true).await.unwrap();
    assert!(
        hub.state(&point("state")).unwrap().ts > first,
        "the reading's time moved"
    );
    let mut states = 0;
    while let Ok(event) = events.try_recv() {
        match event {
            Event::State { ref point, .. } if point.as_str() == "fake:plug1/state" => states += 1,
            Event::Seen { .. } => panic!("no `Seen` within five minutes"),
            _ => {}
        }
    }
    assert_eq!(states, 0, "the same value is no change");
    // A new value: a change, as before.
    let mut events = hub.subscribe();
    order(false).await.unwrap();
    let mut changed = false;
    while let Ok(event) = events.try_recv() {
        changed |= matches!(event, Event::State { ref point, ref value, .. }
            if point.as_str() == "fake:plug1/state" && *value == Value::Bool(false));
    }
    assert!(changed);
}

/// The same plug, kept by Moli itself (like the alarm's state).
struct InsidePlug(Arc<FakePlug>);

impl Driver for InsidePlug {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        self.0.run(ctx)
    }

    fn stays_inside(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn a_mirror_house_lets_through_what_stays_inside_moli() {
    let hub = Hub::new(HubOptions {
        mirror: true,
        ..HubOptions::default()
    })
    .unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(InsidePlug(FakePlug::new(false))),
        cancel.clone(),
    );
    wait_running(&hub).await;
    hub.command(&point("state"), Value::Bool(true), Origin::Automation, None)
        .await
        .unwrap();
    assert_eq!(hub.state(&point("state")).unwrap().value, Value::Bool(true));
    cancel.cancel();
}

#[tokio::test]
async fn some_orders_want_the_code_each_time_even_from_a_session() {
    let (hub, _cancel) = start_with(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            code_each_time: vec![moli_runtime::guard::CodeEachTime {
                point: "fake:plug1/state".into(),
                values: vec!["false".into()],
            }],
            ..Default::default()
        },
        ..HubOptions::default()
    })
    .await;
    // Switching on is not concerned.
    hub.command(&point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    // Off wants the code: a person with a session is held too.
    let Err(CommandError::NeedsApproval { id, .. }) = hub
        .command(&point("state"), Value::Bool(false), Origin::Ui, None)
        .await
    else {
        panic!("held");
    };
    assert!(hub.approvals().iter().any(|a| a.id == id && a.code));
    assert_eq!(
        hub.resolve_approval(id, &point("state"), true, Origin::Ui, None)
            .await,
        Err(moli_runtime::ApprovalError::CodeNeeded)
    );
    // Still waiting: typed now, it goes.
    hub.resolve_approval_with_code(id, &point("state"), true, Origin::Ui, None, true)
        .await
        .unwrap();
    assert_eq!(
        hub.state(&point("state")).unwrap().value,
        Value::Bool(false)
    );
    // An automation a person approved carries their intent.
    hub.command(&point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    hub.command(
        &point("state"),
        Value::Bool(false),
        Origin::Automation,
        None,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn the_house_s_own_orders_and_toggles_want_the_code_each_time_too() {
    let (hub, _cancel) = start_with(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            code_each_time: vec![moli_runtime::guard::CodeEachTime {
                point: "fake:plug1/state".into(),
                values: vec!["false".into()],
            }],
            ..Default::default()
        },
        ..HubOptions::default()
    })
    .await;
    hub.command(&point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    // A scene, a fixture, a driven load: sent in the house's name, on a
    // gesture that typed no code. Held, the code wanted.
    let Err(CommandError::NeedsApproval { id, .. }) = hub
        .command(&point("state"), Value::Bool(false), Origin::System, None)
        .await
    else {
        panic!("held");
    };
    assert!(hub.approvals().iter().any(|a| a.id == id && a.code));
    assert_eq!(hub.state(&point("state")).unwrap().value, Value::Bool(true));
    // A toggle may become the order that wants it: held, whichever way.
    for origin in [Origin::Household, Origin::Ui, Origin::System] {
        assert!(hub.would_hold(&point("state"), None, origin).is_some());
    }
    assert!(hub.wants_code(&point("state"), None));
    // Only an automation a person approved (with the code) goes without.
    assert!(
        hub.would_hold(&point("state"), None, Origin::Automation)
            .is_none()
    );
}

#[tokio::test]
async fn agents_may_what_a_person_allowed_them_in_the_file() {
    let (hub, _cancel) = start_with(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_devices: vec!["fake:plug1".into()],
            agents_may: vec![moli_runtime::guard::PointValues {
                point: "fake:plug1/state".into(),
                values: vec!["true".into()],
            }],
            ..Default::default()
        },
        ..HubOptions::default()
    })
    .await;
    // The assistant switches on: allowed in the file.
    hub.command(&point("state"), Value::Bool(true), Origin::Assistant, None)
        .await
        .unwrap();
    // Off is not: the protected device still wants a person.
    assert!(matches!(
        hub.command(&point("state"), Value::Bool(false), Origin::Assistant, None)
            .await,
        Err(CommandError::NeedsApproval { .. })
    ));
}

#[tokio::test]
async fn a_mirror_house_journals_every_order_and_sends_none() {
    let (hub, _cancel) = start_with(HubOptions {
        mirror: true,
        ..HubOptions::default()
    })
    .await;
    let before = hub.state(&point("state")).map(|s| s.value);

    // From the dashboard, an agent, an automation: none reaches the plug.
    for origin in [Origin::Ui, Origin::Mcp, Origin::Automation] {
        let sent = hub
            .command(&point("state"), Value::Bool(true), origin, None)
            .await;
        assert_eq!(sent, Err(CommandError::Mirror), "{origin:?}");
    }
    assert_eq!(hub.state(&point("state")).map(|s| s.value), before);
    // Each one is in the journal, refused as a mirror's.
    let journal = hub.journal(10);
    assert_eq!(journal.len(), 3);
    assert!(journal.iter().all(|entry| matches!(
        &entry.outcome,
        Outcome::Err(e) if e.contains("mirror")
    )));
    // An invalid order is still refused for what it is.
    assert_eq!(
        hub.command(&point("power"), Value::Int(5), Origin::Ui, None)
            .await,
        Err(CommandError::ReadOnly)
    );
}

#[tokio::test]
async fn invalid_writes_are_refused_and_journaled() {
    let (hub, _cancel) = start(false).await;

    let read_only = hub
        .command(&point("power"), Value::Int(5), Origin::Mcp, None)
        .await;
    assert_eq!(read_only, Err(CommandError::ReadOnly));

    let wrong_type = hub
        .command(&point("state"), Value::from("ON"), Origin::Mcp, None)
        .await;
    assert!(matches!(wrong_type, Err(CommandError::Invalid(_))));

    let unknown = hub
        .command(&point("nope"), Value::Bool(true), Origin::Mcp, None)
        .await;
    assert_eq!(unknown, Err(CommandError::UnknownPoint));

    let journal = hub.journal(10);
    assert_eq!(journal.len(), 3);
    assert!(journal.iter().all(|e| matches!(e.outcome, Outcome::Err(_))));
}

#[tokio::test]
async fn redacted_command_reaches_driver_but_journal_keeps_null() {
    let (hub, _cancel) = start(false).await;

    // Normal writes to a read-only point are refused.
    let refused = hub
        .command(
            &point("secret_code"),
            Value::from("abc123"),
            Origin::Ui,
            Some("test".into()),
        )
        .await;
    assert_eq!(refused, Err(CommandError::ReadOnly));

    // The redacted path bypasses the access refusal and reaches the driver.
    hub.command_redacted(
        &point("secret_code"),
        Value::from("abc123"),
        Origin::Ui,
        Some("test".into()),
    )
    .await
    .unwrap();

    // The driver got the real value (it stores it as a normal state update)…
    assert_eq!(
        hub.state(&point("secret_code")).unwrap().value,
        Value::from("abc123")
    );
    // …but the redacted journal entry carries no trace of the value.
    // (journal() is newest-first: entry 0 is the redacted command.)
    let journal = hub.journal(10);
    assert_eq!(journal.len(), 2);
    let Action::Command { value, .. } = &journal[0].action else {
        panic!("expected a command action in the redacted journal entry");
    };
    assert_eq!(
        *value,
        Value::Null,
        "redacted value must not reach the journal"
    );
}

#[tokio::test]
async fn redacted_command_refuses_points_that_are_not_internal_credentials() {
    let (hub, _cancel) = start(false).await;

    // A live writable point (Binary, OnOff) is not a credential point: the
    // redacted path refuses it exactly like the normal read-only check.
    let live = hub
        .command_redacted(
            &point("state"),
            Value::Bool(true),
            Origin::Ui,
            Some("test".into()),
        )
        .await;
    assert_eq!(live, Err(CommandError::ReadOnly));

    // Nor a read-only point of another kind (Numeric, Power): the accepted
    // shape is exactly Text + Config + read:false + write:false.
    let numeric = hub
        .command_redacted(
            &point("power"),
            Value::Int(5),
            Origin::Ui,
            Some("test".into()),
        )
        .await;
    assert_eq!(numeric, Err(CommandError::ReadOnly));

    // The internal credential point keeps working: the redacted value
    // reaches the driver, and the journal entry stays null.
    hub.command_redacted(
        &point("secret_code"),
        Value::from("def456"),
        Origin::Ui,
        Some("test".into()),
    )
    .await
    .unwrap();
    assert_eq!(
        hub.state(&point("secret_code")).unwrap().value,
        Value::from("def456")
    );
    let journal = hub.journal(1);
    let Action::Command { value, .. } = &journal[0].action else {
        panic!("expected a command action in the redacted journal entry");
    };
    assert_eq!(
        *value,
        Value::Null,
        "redacted value must not reach the journal"
    );
}

#[tokio::test]
async fn unknown_keys_from_drivers_are_ignored() {
    let (hub, _cancel) = start(false).await;
    let view = hub.snapshot().devices.pop().unwrap();
    assert_eq!(view.state.len(), 1);
    assert!(view.state.contains_key("state"));
}

#[tokio::test(start_paused = true)]
async fn panicking_driver_is_restarted() {
    let (hub, _cancel) = start(true).await;
    assert_eq!(hub.snapshot().devices.len(), 1);
    assert_eq!(hub.snapshot().drivers[0].status, DriverStatus::Running);
}

#[tokio::test]
async fn labels_persist_and_reload() {
    let dir = std::env::temp_dir().join(format!("moli-labels-{}", std::process::id()));
    let path = dir.join("labels.toml");
    let _ = std::fs::remove_file(&path);
    let opts = HubOptions {
        labels_path: Some(path.clone()),
        ..HubOptions::default()
    };

    let hub = Hub::new(opts.clone()).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        FakePlug::new(false),
        cancel.clone(),
    );
    wait_running(&hub).await;

    let device = moli_core::DeviceId::from("fake:plug1");
    // Two agents patch different fields concurrently: neither write is lost.
    let (a, b) = tokio::join!(
        hub.set_label(
            &device,
            LabelPatch {
                name: Some("  Prise bureau ".into()),
                room: None
            },
            Origin::Mcp,
            None,
        ),
        hub.set_label(
            &device,
            LabelPatch {
                name: None,
                room: Some("Bureau".into())
            },
            Origin::Mcp,
            None,
        ),
    );
    a.unwrap();
    b.unwrap();
    let saved = hub.device(&device).unwrap().label;
    assert_eq!(saved.name.as_deref(), Some("Prise bureau"));
    assert_eq!(saved.room.as_deref(), Some("Bureau"));

    let unknown = hub
        .set_label(
            &moli_core::DeviceId::from("fake:ghost"),
            LabelPatch::default(),
            Origin::Ui,
            None,
        )
        .await;
    assert!(unknown.is_err());

    // A fresh hub reloads the label from disk.
    let reloaded = Hub::new(opts).unwrap();
    let cancel2 = CancellationToken::new();
    spawn_driver(
        &reloaded,
        InstanceId::from("fake"),
        FakePlug::new(false),
        cancel2.clone(),
    );
    wait_running(&reloaded).await;
    assert_eq!(
        reloaded.device(&device).unwrap().label.room.as_deref(),
        Some("Bureau")
    );

    cancel.cancel();
    cancel2.cancel();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_point_keeps_the_name_the_family_gives_it() {
    let dir = std::env::temp_dir().join(format!("moli-point-labels-{}", std::process::id()));
    let path = dir.join("labels.toml");
    let _ = std::fs::remove_file(&path);
    let opts = HubOptions {
        labels_path: Some(path.clone()),
        ..HubOptions::default()
    };
    let hub = Hub::new(opts.clone()).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        FakePlug::new(false),
        cancel.clone(),
    );
    wait_running(&hub).await;
    let device = moli_core::DeviceId::from("fake:plug1");

    // An agent may name a point nobody named, cleaned like any label.
    let label = hub
        .set_point_label(
            &device,
            "state",
            "  Écran\n bureau ",
            false,
            Origin::Mcp,
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        label.points.get("state").map(String::as_str),
        Some("Écran bureau")
    );
    // Never rename it: a person does.
    let refused = hub
        .set_point_label(&device, "state", "Autre", false, Origin::Mcp, None)
        .await;
    assert!(matches!(refused, Err(LabelError::Guarded(_))));
    hub.set_point_label(&device, "state", "Lampe", false, Origin::Ui, None)
        .await
        .unwrap();
    // A name home.json gives it counts too: an agent does not cover it,
    // a person does.
    hub.set_point_label(&device, "state", "", false, Origin::Ui, None)
        .await
        .unwrap();
    let covered = hub
        .set_point_label(&device, "state", "Lampe", true, Origin::Mcp, None)
        .await;
    assert!(matches!(covered, Err(LabelError::Guarded(_))));
    hub.set_point_label(&device, "state", "Lampe", true, Origin::Ui, None)
        .await
        .unwrap();
    // A point the device does not have, a device Moli does not know.
    let ghost = hub
        .set_point_label(&device, "ghost", "X", false, Origin::Ui, None)
        .await;
    assert!(matches!(ghost, Err(LabelError::UnknownPoint)));
    let nobody = hub
        .set_point_label(&"fake:ghost".into(), "state", "X", false, Origin::Ui, None)
        .await;
    assert!(matches!(nobody, Err(LabelError::UnknownDevice)));
    // The device's own name is untouched by its points', and the other way round.
    hub.set_label(
        &device,
        LabelPatch {
            name: Some("Multiprise".into()),
            room: None,
        },
        Origin::Ui,
        None,
    )
    .await
    .unwrap();
    let saved = hub.device(&device).unwrap().label;
    assert_eq!(saved.name.as_deref(), Some("Multiprise"));
    assert_eq!(saved.points.get("state").map(String::as_str), Some("Lampe"));

    // Kept on disk; an empty name forgets it.
    let reloaded = Hub::new(opts).unwrap();
    let cancel2 = CancellationToken::new();
    spawn_driver(
        &reloaded,
        InstanceId::from("fake"),
        FakePlug::new(false),
        cancel2.clone(),
    );
    wait_running(&reloaded).await;
    assert_eq!(
        reloaded
            .device(&device)
            .unwrap()
            .label
            .points
            .get("state")
            .map(String::as_str),
        Some("Lampe")
    );
    let forgot = reloaded
        .set_point_label(&device, "state", " ", false, Origin::Ui, None)
        .await
        .unwrap();
    assert!(forgot.points.is_empty());
    assert_eq!(forgot.name.as_deref(), Some("Multiprise"));

    cancel.cancel();
    cancel2.cancel();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn cached_values_are_restored_with_their_age() {
    let dir = std::env::temp_dir().join(format!("moli-state-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("state.json");
    std::fs::write(
        &path,
        r#"{"fake:plug1":{"power":{"value":42,"ts":1000},"gone":{"value":1,"ts":1}}}"#,
    )
    .unwrap();
    let opts = HubOptions {
        state_path: Some(path.clone()),
        ..HubOptions::default()
    };

    let hub = Hub::new(opts).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        FakePlug::new(false),
        cancel.clone(),
    );
    wait_running(&hub).await;

    let power = hub.state(&point("power")).unwrap();
    assert_eq!(power.value, Value::Int(42));
    assert_eq!(power.ts, 1000, "restored values keep their original age");
    assert!(
        hub.state(&point("gone")).is_none(),
        "unknown keys are not resurrected"
    );

    // Live values win over cached ones and are persisted.
    assert!(hub.persist_state().await.unwrap());
    assert!(
        !hub.persist_state().await.unwrap(),
        "nothing changed, nothing written"
    );
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("\"state\""));

    cancel.cancel();
    let _ = std::fs::remove_dir_all(dir);
}

fn guarded_hub() -> HubOptions {
    HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_rooms: vec!["Chambre".into()],
            protected_devices: vec![],
            protected_points: Vec::new(),
            quiet_hours: None,
            protect_unassigned: false,
            dashboard: moli_runtime::guard::Dashboard::Trusted,
            code_each_time: vec![],
            agents_may: vec![],
            voice_lights: false,
            notify_images: Vec::new(),
        },
        ..HubOptions::default()
    }
}

async fn start_with(opts: HubOptions) -> (Hub, CancellationToken) {
    let hub = Hub::new(opts).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        FakePlug::new(false),
        cancel.clone(),
    );
    wait_running(&hub).await;
    (hub, cancel)
}

async fn into_room(hub: &Hub, room: &str) {
    let patch = LabelPatch {
        name: None,
        room: Some(room.into()),
    };
    hub.set_label(&"fake:plug1".into(), patch, Origin::Ui, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn guard_holds_agents_and_obeys_humans() {
    let (hub, _cancel) = start_with(guarded_hub()).await;
    into_room(&hub, "chambre").await;

    // An agent is held: nothing happens, a request exists.
    let held = hub
        .command(
            &point("state"),
            Value::Bool(true),
            Origin::Mcp,
            Some("agent".into()),
        )
        .await;
    let Err(CommandError::NeedsApproval { id, reason }) = held else {
        panic!("expected a held order, got {held:?}");
    };
    assert!(reason.contains("Chambre"));
    assert_eq!(
        hub.state(&point("state")).unwrap().value,
        Value::Bool(false)
    );
    assert_eq!(hub.approvals().len(), 1);
    assert!(matches!(hub.journal(1)[0].outcome, Outcome::Pending(_)));

    // An agent cannot approve its own request.
    let self_approved = hub
        .resolve_approval(id, &point("state"), true, Origin::Mcp, None)
        .await;
    assert_eq!(self_approved, Err(moli_runtime::ApprovalError::HumanOnly));
    assert_eq!(hub.approvals().len(), 1);

    // A decision naming another point than the held one is refused.
    let wrong = hub
        .resolve_approval(id, &point("power"), true, Origin::Ui, None)
        .await;
    assert_eq!(wrong, Err(moli_runtime::ApprovalError::Mismatch));
    assert_eq!(hub.approvals().len(), 1);
    assert_eq!(
        hub.approvals()[0].device_name,
        "plug1",
        "name frozen at hold time"
    );

    // The human approves: the order runs, exactly once.
    hub.resolve_approval(id, &point("state"), true, Origin::Ui, Some("sam".into()))
        .await
        .unwrap();
    assert_eq!(hub.state(&point("state")).unwrap().value, Value::Bool(true));
    assert!(hub.approvals().is_empty());
    assert_eq!(
        hub.resolve_approval(id, &point("state"), true, Origin::Ui, None)
            .await,
        Err(moli_runtime::ApprovalError::Unknown)
    );

    // A human in the dashboard is never held.
    hub.command(&point("state"), Value::Bool(false), Origin::Ui, None)
        .await
        .unwrap();
    assert_eq!(
        hub.state(&point("state")).unwrap().value,
        Value::Bool(false)
    );
}

#[tokio::test]
async fn denied_requests_never_run_and_invalid_ones_are_never_held() {
    let (hub, _cancel) = start_with(guarded_hub()).await;
    into_room(&hub, "Chambre").await;

    let Err(CommandError::NeedsApproval { id, .. }) = hub
        .command(&point("state"), Value::Bool(true), Origin::Api, None)
        .await
    else {
        panic!("expected a held order");
    };
    hub.resolve_approval(id, &point("state"), false, Origin::Ui, None)
        .await
        .unwrap();
    assert_eq!(
        hub.state(&point("state")).unwrap().value,
        Value::Bool(false)
    );
    let decision = &hub.journal(1)[0].action;
    assert!(matches!(
        decision,
        Action::Approval {
            decision: moli_core::Decision::Denied,
            ..
        }
    ));

    // Invalid orders fail right away instead of waiting for a human.
    let invalid = hub
        .command(&point("state"), Value::from("ON"), Origin::Mcp, None)
        .await;
    assert!(matches!(invalid, Err(CommandError::Invalid(_))));
    assert!(hub.approvals().is_empty());
}

#[tokio::test]
async fn agents_cannot_relabel_their_way_out_of_a_protected_room() {
    let (hub, _cancel) = start_with(guarded_hub()).await;
    into_room(&hub, "Chambre").await;
    let escape = LabelPatch {
        name: None,
        room: Some("Grenier".into()),
    };
    let refused = hub
        .set_label(&"fake:plug1".into(), escape.clone(), Origin::Mcp, None)
        .await;
    assert!(matches!(refused, Err(moli_runtime::LabelError::Guarded(_))));
    // Renaming without moving stays allowed.
    let rename = LabelPatch {
        name: Some("Veilleuse".into()),
        room: None,
    };
    hub.set_label(&"fake:plug1".into(), rename, Origin::Mcp, None)
        .await
        .unwrap();
    // A human can move it.
    hub.set_label(&"fake:plug1".into(), escape, Origin::Ui, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn stopping_a_machine_is_a_humans_call_in_any_room() {
    // No guard on rooms at all: the order to a machine at work still waits.
    let (hub, _cancel) = start(false).await;
    let held = hub
        .command(
            &point("control"),
            Value::from("pause"),
            Origin::Assistant,
            None,
        )
        .await;
    assert!(matches!(held, Err(CommandError::NeedsApproval { .. })));
    assert!(hub.state(&point("control")).is_none(), "nothing ran");
    for origin in [Origin::Ui, Origin::Automation] {
        hub.command(&point("control"), Value::from("pause"), origin, None)
            .await
            .unwrap();
    }
    // Other points of the same device stay free.
    hub.command(&point("state"), Value::Bool(true), Origin::Mcp, None)
        .await
        .unwrap();
}

/// A value the house protects (the outlet behind a computer) is a person's
/// only, whatever the room, even for the dashboard without a code; the
/// device's other values stay free.
#[tokio::test]
async fn a_protected_point_is_held_for_everyone_but_a_person() {
    let (hub, _cancel) = start_with(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_points: vec!["fake:plug1/state".into()],
            ..Default::default()
        },
        ..HubOptions::default()
    })
    .await;
    let off = Value::Bool(false);
    for origin in [
        Origin::Household,
        Origin::Api,
        Origin::Mcp,
        Origin::Cli,
        Origin::Assistant,
    ] {
        assert!(
            hub.would_hold(&point("state"), Some(&off), origin)
                .is_some(),
            "{origin:?}"
        );
        assert!(
            hub.would_hold(&point("power"), Some(&off), origin)
                .is_none(),
            "{origin:?}"
        );
    }
    assert!(
        hub.would_hold(&point("state"), Some(&off), Origin::Ui)
            .is_none()
    );
    // Held, not sent: the plug keeps its state.
    let before = hub.state(&point("state")).map(|s| s.value);
    let _ = hub
        .command(&point("state"), Value::Bool(true), Origin::Assistant, None)
        .await;
    assert_eq!(hub.state(&point("state")).map(|s| s.value), before);
}

#[tokio::test]
async fn unguarded_rooms_are_free() {
    let (hub, _cancel) = start_with(guarded_hub()).await;
    into_room(&hub, "Grenier").await;
    hub.command(&point("state"), Value::Bool(true), Origin::Mcp, None)
        .await
        .unwrap();
    assert_eq!(hub.state(&point("state")).unwrap().value, Value::Bool(true));
}

#[tokio::test]
async fn journal_survives_restarts() {
    let dir = std::env::temp_dir().join(format!("moli-journal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let opts = HubOptions {
        journal_path: Some(dir.join("journal.jsonl")),
        ..HubOptions::default()
    };
    {
        let hub = Hub::new(opts.clone()).unwrap();
        let cancel = CancellationToken::new();
        spawn_driver(
            &hub,
            InstanceId::from("fake"),
            FakePlug::new(false),
            cancel.clone(),
        );
        wait_running(&hub).await;
        hub.command(
            &point("state"),
            Value::Bool(true),
            Origin::Cli,
            Some("t".into()),
        )
        .await
        .unwrap();
        cancel.cancel();
    }
    // The writer thread flushes asynchronously.
    for _ in 0..100 {
        if std::fs::read_to_string(dir.join("journal.jsonl")).is_ok_and(|t| !t.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let reloaded = Hub::new(opts).unwrap();
    let journal = reloaded.journal(10);
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].actor.as_deref(), Some("t"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn foreign_devices_are_refused() {
    struct Rogue;
    impl Driver for Rogue {
        fn kind(&self) -> &'static str {
            "rogue"
        }
        fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                ctx.upsert_device(Device {
                    id: moli_core::DeviceId::from("other:x"),
                    instance: InstanceId::from("other"),
                    native_name: "x".into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: None,
                    members: Vec::new(),
                    points: vec![],
                });
                ctx.ready();
                ctx.cancelled().await;
                Ok(())
            })
        }
    }
    let hub = Hub::new(HubOptions::default()).unwrap();
    spawn_driver(
        &hub,
        InstanceId::from("rogue"),
        Arc::new(Rogue),
        CancellationToken::new(),
    );
    wait_running(&hub).await;
    assert!(hub.snapshot().devices.is_empty());
}

/// A Hue-like room: a group device in « Salon » whose member lamp sits in
/// « Chambre à coucher ».
struct FakeGroup;

impl Driver for FakeGroup {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let lamp = ctx.device_id("lamp");
            let group = ctx.device_id("group");
            for (id, name, room, members) in [
                (lamp.clone(), "lamp", "Chambre à coucher", Vec::new()),
                (group.clone(), "group", "Salon", vec![lamp.clone()]),
                (
                    ctx.device_id("outer"),
                    "outer",
                    "Salon",
                    vec![group.clone()],
                ),
            ] {
                ctx.upsert_device(Device {
                    id: id.clone(),
                    instance: ctx.instance().clone(),
                    native_name: name.into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: Some(room.into()),
                    members,
                    points: vec![spec("state", Kind::Binary, true, Semantic::OnOff)],
                });
                ctx.set_state(&id, "state", Value::Bool(false));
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

/// A Zigbee2MQTT-like group (no room of its own) of a lamp in « Couloir »
/// and a lamp put in no room; and one of the corridor lamp alone.
struct MixedGroup;

impl Driver for MixedGroup {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let hall = ctx.device_id("hall");
            let loose = ctx.device_id("loose");
            for (id, room, members) in [
                (hall.clone(), Some("Couloir"), Vec::new()),
                (loose.clone(), None, Vec::new()),
                (
                    ctx.device_id("group"),
                    None,
                    vec![hall.clone(), loose.clone()],
                ),
                (ctx.device_id("corridor"), None, vec![hall.clone()]),
            ] {
                ctx.upsert_device(Device {
                    id: id.clone(),
                    instance: ctx.instance().clone(),
                    native_name: id.to_string().into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: room.map(Into::into),
                    members,
                    points: vec![spec("state", Kind::Binary, true, Semantic::OnOff)],
                });
                ctx.set_state(&id, "state", Value::Bool(false));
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

/// A group reaching a lamp in no room is held as that lamp is
/// (`protect_unassigned`), whatever the rooms of its other members (#413).
#[tokio::test]
async fn a_group_with_a_member_in_no_room_is_held_as_that_member() {
    for protect in [true, false] {
        let mut opts = guarded_hub();
        opts.guard.protect_unassigned = protect;
        let hub = Hub::new(opts).unwrap();
        let cancel = CancellationToken::new();
        spawn_driver(
            &hub,
            InstanceId::from("fake"),
            Arc::new(MixedGroup),
            cancel.clone(),
        );
        wait_running(&hub).await;
        let held = |point: &str| {
            hub.would_hold(
                &PointId::from(point.to_owned()),
                Some(&Value::Bool(true)),
                Origin::Mcp,
            )
        };
        assert_eq!(
            hub.rooms_of(&"fake:group".into()),
            vec!["Couloir".to_owned()]
        );
        assert!(hub.unassigned_member(&"fake:group".into()));
        assert!(!hub.unassigned_member(&"fake:corridor".into()));
        assert!(!hub.unassigned_member(&"fake:hall".into()), "no members");
        assert_eq!(held("fake:hall/state"), None);
        assert_eq!(held("fake:corridor/state"), None);
        assert_eq!(held("fake:loose/state").is_some(), protect);
        assert_eq!(
            held("fake:group/state").is_some(),
            protect,
            "protect: {protect}"
        );
        assert_eq!(hub.protected_room(&"fake:group".into()).is_some(), protect);
        // A person is obeyed.
        assert_eq!(
            hub.would_hold(
                &PointId::from("fake:group/state".to_owned()),
                Some(&Value::Bool(true)),
                Origin::Ui
            ),
            None
        );
        cancel.cancel();
    }
}

/// The code asked each time for a lamp's point is asked for the same point
/// of a group that reaches it (#413).
#[tokio::test]
async fn the_code_each_time_of_a_member_holds_its_groups_too() {
    let mut opts = guarded_hub();
    opts.guard.code_each_time = vec![moli_runtime::guard::CodeEachTime {
        point: "fake:hall/state".into(),
        values: vec!["true".into()],
    }];
    let hub = Hub::new(opts).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(MixedGroup),
        cancel.clone(),
    );
    wait_running(&hub).await;
    for device in ["fake:hall", "fake:corridor", "fake:group"] {
        let point = PointId::from(format!("{device}/state"));
        assert!(hub.wants_code(&point, Some(&Value::Bool(true))), "{device}");
        assert!(
            !hub.wants_code(&point, Some(&Value::Bool(false))),
            "{device}"
        );
        assert!(hub.wants_code(&point, None), "{device}: a toggle");
        assert!(
            hub.would_hold(&point, Some(&Value::Bool(true)), Origin::Ui)
                .is_some(),
            "{device}"
        );
    }
    let loose = PointId::from("fake:loose/state".to_owned());
    assert!(!hub.wants_code(&loose, Some(&Value::Bool(true))));
    cancel.cancel();
}

#[tokio::test]
async fn unassigned_devices_are_protected_for_images_when_asked() {
    let plug = moli_core::DeviceId::from("fake:plug1");
    let (hub, _cancel) = start_with(guarded_hub()).await;
    assert_eq!(hub.protected_room(&plug), None);

    let mut opts = guarded_hub();
    opts.guard.protect_unassigned = true;
    let (hub, _cancel) = start_with(opts).await;
    assert_eq!(
        hub.protected_room(&plug).as_deref(),
        Some("appareil sans pièce")
    );
}

#[tokio::test]
async fn groups_are_guarded_by_their_members_rooms_and_lost_rooms_are_reported() {
    let hub = Hub::new(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            // Typed without the accent, plus a room no device is in.
            protected_rooms: vec!["chambre a  coucher".into(), "Bureau".into()],
            protected_devices: vec![],
            protected_points: Vec::new(),
            quiet_hours: None,
            protect_unassigned: false,
            dashboard: moli_runtime::guard::Dashboard::Trusted,
            code_each_time: vec![],
            agents_may: vec![],
            voice_lights: false,
            notify_images: Vec::new(),
        },
        ..HubOptions::default()
    })
    .unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(FakeGroup),
        cancel.clone(),
    );
    wait_running(&hub).await;

    // The group lives in « Salon », but reaches a lamp in the bedroom.
    let held = hub
        .command(
            &PointId::from("fake:group/state".to_owned()),
            Value::Bool(true),
            Origin::Mcp,
            None,
        )
        .await;
    assert!(
        matches!(held, Err(CommandError::NeedsApproval { .. })),
        "{held:?}"
    );
    assert_eq!(hub.unmatched_protected_rooms(), vec!["Bureau".to_owned()]);
    assert_eq!(
        hub.guard_status().unmatched_protected_rooms,
        vec!["Bureau".to_owned()]
    );
}

#[tokio::test]
async fn a_protected_device_needs_a_human_whatever_its_room() {
    let hub = Hub::new(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_devices: vec!["fake:lamp".into(), "fake:gone".into()],
            ..Default::default()
        },
        ..HubOptions::default()
    })
    .unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(FakeGroup),
        cancel.clone(),
    );
    wait_running(&hub).await;

    // The device itself, a group reaching it, a group of that group; a
    // person is obeyed.
    for point in ["fake:lamp/state", "fake:group/state", "fake:outer/state"] {
        let point = PointId::from(point.to_owned());
        for origin in [Origin::Mcp, Origin::Household] {
            let held = hub.command(&point, Value::Bool(true), origin, None).await;
            assert!(
                matches!(held, Err(CommandError::NeedsApproval { .. })),
                "{held:?}"
            );
        }
        assert_eq!(hub.would_hold(&point, None, Origin::Ui), None);
    }
    assert_eq!(
        hub.unmatched_protected_devices(),
        vec!["fake:gone".to_owned()]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn snapshots_never_deadlock_against_writers() {
    let (hub, _cancel) = start_with(guarded_hub()).await;
    let writer = {
        let hub = hub.clone();
        tokio::spawn(async move {
            for i in 0..300 {
                let room = if i % 2 == 0 { "Grenier" } else { "Salon" };
                into_room(&hub, room).await;
            }
        })
    };
    let reader = {
        let hub = hub.clone();
        tokio::task::spawn_blocking(move || {
            for _ in 0..20_000 {
                let _ = hub.snapshot();
            }
        })
    };
    tokio::time::timeout(Duration::from_secs(20), async {
        writer.await.unwrap();
        reader.await.unwrap();
    })
    .await
    .expect("snapshot deadlocked against a writer");
}

/// A camera whose every image is counted.
#[derive(Debug, Default)]
struct CountingLens(AtomicU32);

impl moli_runtime::media::SnapshotSource for CountingLens {
    fn snapshot(&self) -> BoxFuture<'_, anyhow::Result<moli_runtime::media::Image>> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok(moli_runtime::media::Image {
                content_type: "image/jpeg".into(),
                bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            })
        })
    }
}

struct FakeCamera(Arc<CountingLens>);

impl Driver for FakeCamera {
    fn kind(&self) -> &'static str {
        "fake-camera"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("cam");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "Porte".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: Some("Entrée".into()),
                members: Vec::new(),
                points: Vec::new(),
            });
            ctx.provide_snapshots(
                &id,
                Arc::clone(&self.0) as Arc<dyn moli_runtime::media::SnapshotSource>,
            );
            ctx.ready();
            ctx.cancelled().await;
            Ok(())
        })
    }
}

#[tokio::test]
async fn two_screens_on_one_camera_cost_one_image() {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let lens = Arc::new(CountingLens::default());
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(FakeCamera(Arc::clone(&lens))),
        cancel.clone(),
    );
    wait_running(&hub).await;
    let cam = moli_core::DeviceId::from("fake:cam");
    let (a, b) = tokio::join!(hub.camera_image(&cam), hub.camera_image(&cam));
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(
        lens.0.load(Ordering::SeqCst),
        1,
        "both viewers share one fetch"
    );
    tokio::time::sleep(Duration::from_millis(1100)).await;
    hub.camera_image(&cam).await.unwrap();
    assert_eq!(
        lens.0.load(Ordering::SeqCst),
        2,
        "a second later, a fresh image"
    );
    cancel.cancel();
}

/// A lamp whose driver is slow to read its orders, or fails after a while.
struct Sluggish {
    read_after: Duration,
    fail_after: Option<Duration>,
    executed: Arc<AtomicU32>,
}

struct DropsAcceptedCommand {
    received: Arc<AtomicU32>,
}

struct RefusesCommand {
    received: Arc<AtomicU32>,
}

impl Driver for RefusesCommand {
    fn kind(&self) -> &'static str {
        "refusal"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("lamp");
            ctx.upsert_device(Device {
                id,
                instance: ctx.instance().clone(),
                native_name: "Lampe".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![spec("state", Kind::Binary, true, Semantic::OnOff)],
            });
            ctx.ready();
            while let Some(command) = ctx.next_command().await {
                self.received.fetch_add(1, Ordering::SeqCst);
                command.reply_refused("explicit Matter status failure".into());
            }
            Ok(())
        })
    }
}

impl Driver for DropsAcceptedCommand {
    fn kind(&self) -> &'static str {
        "drop-reply"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("lamp");
            ctx.upsert_device(Device {
                id,
                instance: ctx.instance().clone(),
                native_name: "Lampe".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![spec("state", Kind::Binary, true, Semantic::OnOff)],
            });
            ctx.ready();
            while let Some(command) = ctx.next_command().await {
                self.received.fetch_add(1, Ordering::SeqCst);
                drop(command);
            }
            Ok(())
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_dropped_driver_reply_is_unknown_and_not_retried() {
    let hub = Hub::new(HubOptions {
        command_timeout: Duration::from_millis(200),
        ..HubOptions::default()
    })
    .unwrap();
    let received = Arc::new(AtomicU32::new(0));
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("drop-reply"),
        Arc::new(DropsAcceptedCommand {
            received: Arc::clone(&received),
        }),
        cancel.clone(),
    );
    wait_running(&hub).await;
    assert_eq!(
        hub.command(
            &PointId::from("drop-reply:lamp/state".to_owned()),
            Value::Bool(true),
            Origin::Ui,
            None,
        )
        .await,
        Err(CommandError::OutcomeUnknown)
    );
    tokio::time::sleep(moli_runtime::CONFIRM_WINDOW + Duration::from_secs(1)).await;
    assert_eq!(received.load(Ordering::SeqCst), 1);
    cancel.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_definite_driver_refusal_is_not_retried() {
    let hub = Hub::new(HubOptions {
        command_timeout: Duration::from_millis(200),
        ..HubOptions::default()
    })
    .unwrap();
    let received = Arc::new(AtomicU32::new(0));
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("refusal"),
        Arc::new(RefusesCommand {
            received: Arc::clone(&received),
        }),
        cancel.clone(),
    );
    wait_running(&hub).await;
    assert_eq!(
        hub.command(
            &PointId::from("refusal:lamp/state".to_owned()),
            Value::Bool(true),
            Origin::Ui,
            None,
        )
        .await,
        Err(CommandError::DriverRefused(
            "explicit Matter status failure".into()
        ))
    );
    tokio::time::sleep(moli_runtime::CONFIRM_WINDOW + Duration::from_secs(1)).await;
    assert_eq!(received.load(Ordering::SeqCst), 1);
    cancel.cancel();
}

impl Driver for Sluggish {
    fn kind(&self) -> &'static str {
        "sluggish"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("lamp");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "Lampe".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: Some("Salon".into()),
                members: Vec::new(),
                points: vec![spec("state", Kind::Binary, true, Semantic::OnOff)],
            });
            ctx.set_availability(&id, true);
            ctx.ready();
            if let Some(after) = self.fail_after {
                tokio::time::sleep(after).await;
                anyhow::bail!("connection lost");
            }
            tokio::time::sleep(self.read_after).await;
            while let Some(command) = ctx.next_command().await {
                self.executed.fetch_add(1, Ordering::SeqCst);
                command.reply(Ok(()));
            }
            Ok(())
        })
    }
}

fn lamp() -> PointId {
    PointId::from("fake:lamp/state".to_owned())
}

#[tokio::test]
async fn stale_orders_never_run() {
    let hub = Hub::new(HubOptions {
        command_timeout: Duration::from_millis(300),
        ..HubOptions::default()
    })
    .unwrap();
    let executed = Arc::new(AtomicU32::new(0));
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Sluggish {
            read_after: Duration::from_millis(1200),
            fail_after: None,
            executed: Arc::clone(&executed),
        }),
        cancel.clone(),
    );
    wait_running(&hub).await;
    let late = hub
        .command(&lamp(), Value::Bool(true), Origin::Ui, None)
        .await;
    // A hub deadline is a plain transient; the follow-up re-sends it later.
    assert_eq!(late, Err(CommandError::Timeout));
    // The driver wakes up after the hub gave up: the order must not run.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        executed.load(Ordering::SeqCst),
        0,
        "a timed-out order ran later"
    );
    // A fresh order still works.
    assert_eq!(
        hub.command(&lamp(), Value::Bool(false), Origin::Ui, None)
            .await,
        Ok(())
    );
    assert_eq!(executed.load(Ordering::SeqCst), 1);
    cancel.cancel();
}

#[tokio::test]
async fn a_restarting_driver_drops_its_queue_and_its_devices_go_offline() {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let executed = Arc::new(AtomicU32::new(0));
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Sluggish {
            read_after: Duration::ZERO,
            fail_after: Some(Duration::from_millis(300)),
            executed: Arc::clone(&executed),
        }),
        cancel.clone(),
    );
    wait_running(&hub).await;
    let lamp_id = moli_core::DeviceId::from("fake:lamp");
    assert_eq!(hub.device(&lamp_id).unwrap().online, Some(true));
    // Queued while the driver is about to fail: refused, not kept for later.
    let started = std::time::Instant::now();
    let refused = hub
        .command(&lamp(), Value::Bool(true), Origin::Ui, None)
        .await;
    assert!(
        matches!(&refused, Err(CommandError::Driver(why)) if why.contains("restarting")),
        "{refused:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "refused at once, not after the timeout"
    );
    assert_eq!(
        hub.device(&lamp_id).unwrap().online,
        Some(false),
        "offline while down"
    );
    assert_eq!(executed.load(Ordering::SeqCst), 0);
    cancel.cancel();
}

/// Announces its group's availability on the first run only (like a Hue
/// group), then fails once.
#[derive(Debug, Default)]
struct OnceAnnounced {
    runs: AtomicU32,
}

impl Driver for OnceAnnounced {
    fn kind(&self) -> &'static str {
        "once"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let run = self.runs.fetch_add(1, Ordering::SeqCst);
            let id = ctx.device_id("group");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "Groupe".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: Some("Salon".into()),
                members: Vec::new(),
                points: vec![spec("state", Kind::Binary, true, Semantic::OnOff)],
            });
            if run == 0 {
                ctx.set_availability(&id, true);
                ctx.ready();
                tokio::time::sleep(Duration::from_millis(200)).await;
                anyhow::bail!("connection lost");
            }
            ctx.ready();
            while let Some(command) = ctx.next_command().await {
                command.reply(Ok(()));
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn devices_come_back_when_their_driver_does() {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let cancel = CancellationToken::new();
    let driver = Arc::new(OnceAnnounced::default());
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        driver.clone(),
        cancel.clone(),
    );
    let group = moli_core::DeviceId::from("fake:group");
    let mut seen_offline = false;
    for _ in 0..400 {
        let online = hub.device(&group).and_then(|d| d.online);
        seen_offline |= online == Some(false);
        if seen_offline && driver.runs.load(Ordering::SeqCst) >= 2 && online == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(seen_offline, "offline while its driver was down");
    assert_eq!(
        hub.device(&group).unwrap().online,
        Some(true),
        "back online with its driver, though never re-announced"
    );
    cancel.cancel();
}

#[tokio::test]
async fn agents_name_but_never_rename() {
    let (hub, _cancel) = start(false).await;
    let plug = moli_core::DeviceId::from("fake:plug1");
    let name = |n: &str| LabelPatch {
        name: Some(n.into()),
        room: None,
    };
    // Naming a device nobody named: allowed (onboarding), cleaned and bounded.
    let named = hub
        .set_label(&plug, name("  Prise\n du   salon "), Origin::Mcp, None)
        .await
        .unwrap();
    assert_eq!(named.name.as_deref(), Some("Prise du salon"));
    // Renaming it: only a person.
    let renamed = hub
        .set_label(&plug, name("Lampe du couloir"), Origin::Mcp, None)
        .await;
    assert!(
        matches!(renamed, Err(moli_runtime::LabelError::Guarded(_))),
        "{renamed:?}"
    );
    let by_human = hub
        .set_label(&plug, name(&"x".repeat(200)), Origin::Ui, None)
        .await
        .unwrap();
    assert_eq!(
        by_human.name.unwrap().chars().count(),
        moli_runtime::MAX_LABEL
    );
}

/// From midnight to midnight: the whole day is quiet for agents.
fn quiet_all_day() -> HubOptions {
    HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_rooms: vec![],
            protected_devices: vec![],
            protected_points: Vec::new(),
            quiet_hours: Some(
                moli_runtime::guard::QuietHours::parse("00:00", "00:00", "Europe/Paris", vec![])
                    .unwrap(),
            ),
            protect_unassigned: false,
            dashboard: moli_runtime::guard::Dashboard::Trusted,
            code_each_time: vec![],
            agents_may: vec![],
            voice_lights: false,
            notify_images: Vec::new(),
        },
        ..HubOptions::default()
    }
}

#[tokio::test]
async fn a_newer_request_replaces_the_older_one() {
    let (hub, _cancel) = start_with(quiet_all_day()).await;
    for value in [true, false, true] {
        let held = hub
            .command(
                &point("state"),
                Value::Bool(value),
                Origin::Mcp,
                Some("agent".into()),
            )
            .await;
        assert!(
            matches!(held, Err(CommandError::NeedsApproval { .. })),
            "{held:?}"
        );
    }
    let pending = hub.approvals();
    assert_eq!(
        pending.len(),
        1,
        "one card per point and origin, the latest"
    );
    assert_eq!(pending[0].value, Value::Bool(true));
    let other = hub
        .command(&point("state"), Value::Bool(false), Origin::Api, None)
        .await;
    assert!(matches!(other, Err(CommandError::NeedsApproval { .. })));
    assert_eq!(
        hub.approvals().len(),
        2,
        "another origin is another request"
    );
}

/// A board of switches: enough for a full queue of requests, each on its
/// own point.
struct Board;

const SWITCHES: usize = moli_runtime::MAX_PENDING + 2;

impl Driver for Board {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("board");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "board".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: (0..SWITCHES)
                    .map(|n| spec(&format!("s{n}"), Kind::Binary, true, Semantic::OnOff))
                    .collect(),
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

/// The board, under a guard that holds every agent all day.
async fn board() -> (Hub, CancellationToken) {
    let hub = Hub::new(quiet_all_day()).unwrap();
    let cancel = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Board),
        cancel.clone(),
    );
    wait_running(&hub).await;
    (hub, cancel)
}

fn switch(n: usize) -> PointId {
    PointId::from(format!("fake:board/s{n}"))
}

/// An agent's order on switch `n`, held for a person: its request id.
async fn held(hub: &Hub, n: usize, value: bool, caller: Option<&str>) -> u64 {
    let sent = hub
        .command_from(&switch(n), Value::Bool(value), Origin::Mcp, None, caller)
        .await;
    let Err(CommandError::NeedsApproval { id, .. }) = sent else {
        panic!("expected a held order, got {sent:?}");
    };
    id
}

fn pending(hub: &Hub) -> Vec<u64> {
    hub.approvals().iter().map(|r| r.id).collect()
}

/// How the journal closed request `id`, if it did.
fn closed(hub: &Hub, id: u64) -> Option<Outcome> {
    hub.journal(500).iter().find_map(|e| match &e.action {
        Action::Approval { request, .. } if *request == id => Some(e.outcome.clone()),
        _ => None,
    })
}

#[tokio::test]
async fn a_request_is_replaced_by_its_own_callers_newer_one_only() {
    let (hub, _cancel) = board().await;
    let alex = held(&hub, 0, true, Some("person:alex")).await;
    let sam = held(&hub, 0, true, Some("person:sam")).await;
    assert_eq!(
        pending(&hub),
        [alex, sam],
        "two callers, same point and origin: two requests"
    );
    // Alex changes her mind: her card is replaced, never Sam's.
    let again = held(&hub, 0, false, Some("person:alex")).await;
    assert_eq!(pending(&hub), [sam, again]);
    assert_eq!(hub.approvals()[1].value, Value::Bool(false));
    assert_eq!(
        closed(&hub, alex),
        Some(Outcome::Err(moli_i18n::tr!("serveur.garde.remplacee")))
    );
    // An order nobody can be named for replaces none of theirs, nor they it.
    let unknown = held(&hub, 0, true, None).await;
    let later = held(&hub, 0, true, Some("person:sam")).await;
    assert_eq!(pending(&hub), [again, unknown, later]);
}

#[tokio::test]
async fn past_its_share_a_caller_gives_way_to_itself_only() {
    let (hub, _cancel) = board().await;
    let share = moli_runtime::MAX_PENDING_PER_CALLER;
    let sam = held(&hub, 0, true, Some("person:sam")).await;
    let mut alex: Vec<u64> = Vec::new();
    for n in 1..=share {
        alex.push(held(&hub, n, true, Some("person:alex")).await);
    }
    assert_eq!(pending(&hub).len(), share + 1);
    // One more of Alex's: her own oldest gives way, not Sam's older one.
    let newest = held(&hub, share + 1, true, Some("person:alex")).await;
    let now = pending(&hub);
    assert_eq!(now.len(), share + 1);
    assert!(now.contains(&sam), "{now:?}");
    assert!(!now.contains(&alex[0]), "{now:?}");
    assert!(now.contains(&alex[1]) && now.contains(&newest), "{now:?}");
    assert_eq!(
        closed(&hub, alex[0]),
        Some(Outcome::Err(moli_i18n::tr!("serveur.garde.cedee")))
    );
}

#[tokio::test]
async fn past_the_cap_whoever_holds_the_most_gives_way() {
    let (hub, _cancel) = board().await;
    let share = moli_runtime::MAX_PENDING_PER_CALLER;
    let others = moli_runtime::MAX_PENDING - share;
    // Sam asks first; then a flood from one caller, up to its share; then
    // as many people, one request each, as the queue still takes.
    let sam = held(&hub, 0, true, Some("person:sam")).await;
    let mut flood: Vec<u64> = Vec::new();
    for n in 1..=share {
        flood.push(held(&hub, n, true, Some("192.0.2.7")).await);
    }
    let mut people = vec![sam];
    for i in 1..others {
        people.push(held(&hub, 0, true, Some(&format!("person:p{i}"))).await);
    }
    assert_eq!(pending(&hub).len(), moli_runtime::MAX_PENDING);
    // Someone new: the flood gives way (its oldest), not Sam, the oldest of all.
    let newcomer = held(&hub, 0, true, Some("person:new")).await;
    let now = pending(&hub);
    assert_eq!(now.len(), moli_runtime::MAX_PENDING);
    assert!(people.iter().all(|id| now.contains(id)), "{now:?}");
    assert!(
        !now.contains(&flood[0]) && now.contains(&flood[1]),
        "{now:?}"
    );
    assert!(now.contains(&newcomer));
    assert_eq!(
        closed(&hub, flood[0]),
        Some(Outcome::Err(moli_i18n::tr!("serveur.garde.cedee")))
    );
}

#[tokio::test]
async fn on_a_tie_at_the_cap_the_longest_waiting_gives_way() {
    let (hub, _cancel) = board().await;
    let mut ids: Vec<u64> = Vec::new();
    for i in 0..moli_runtime::MAX_PENDING {
        ids.push(held(&hub, 0, true, Some(&format!("person:p{i}"))).await);
    }
    let newcomer = held(&hub, 0, true, Some("person:new")).await;
    let now = pending(&hub);
    assert_eq!(now.len(), moli_runtime::MAX_PENDING);
    assert_eq!(now[0], ids[1], "the oldest gave way");
    assert_eq!(now.last(), Some(&newcomer));
}

#[tokio::test]
async fn at_the_cap_the_new_request_counts_for_its_caller() {
    let (hub, _cancel) = board().await;
    let mut ids: Vec<u64> = Vec::new();
    for i in 0..moli_runtime::MAX_PENDING {
        ids.push(held(&hub, 0, true, Some(&format!("person:p{i}"))).await);
    }
    // p10 asks for a second thing: with it, she holds the most, so her own
    // first request gives way, not p0's, the oldest of all.
    let second = held(&hub, 1, true, Some("person:p10")).await;
    let now = pending(&hub);
    assert_eq!(now.len(), moli_runtime::MAX_PENDING);
    assert_eq!(now[0], ids[0]);
    assert!(!now.contains(&ids[10]), "{now:?}");
    assert_eq!(now.last(), Some(&second));
    assert_eq!(
        closed(&hub, ids[10]),
        Some(Outcome::Err(moli_i18n::tr!("serveur.garde.cedee")))
    );
}

#[tokio::test]
async fn orders_with_no_known_caller_keep_the_rule_among_themselves() {
    let (hub, _cancel) = board().await;
    // No share of their own: up to the cap, they all wait.
    let mut ids: Vec<u64> = Vec::new();
    for n in 0..moli_runtime::MAX_PENDING {
        ids.push(held(&hub, n, true, None).await);
    }
    assert_eq!(pending(&hub), ids);
    // The same point again: replaced. A new one past the cap: the oldest goes.
    let replaced = held(&hub, 1, false, None).await;
    assert!(!pending(&hub).contains(&ids[1]));
    let past = held(&hub, moli_runtime::MAX_PENDING, true, None).await;
    let now = pending(&hub);
    assert_eq!(now.len(), moli_runtime::MAX_PENDING);
    assert_eq!(now[0], ids[2], "the oldest gave way");
    assert!(now.contains(&replaced) && now.contains(&past));
    // Together they hold the most: a known caller's order pushes out theirs.
    let alex = held(&hub, 0, true, Some("person:alex")).await;
    let now = pending(&hub);
    assert_eq!(now[0], ids[3]);
    assert_eq!(now.last(), Some(&alex));
}

#[tokio::test]
async fn oversized_orders_are_refused_and_journaled_without_their_bulk() {
    let (hub, _cancel) = start(false).await;
    let huge = PointId::from(format!("fake:plug1/{}", "x".repeat(10_000)));
    let refused = hub
        .command(
            &huge,
            Value::Bool(true),
            Origin::Api,
            Some("y".repeat(10_000)),
        )
        .await;
    assert!(
        matches!(refused, Err(CommandError::Invalid(_))),
        "{refused:?}"
    );
    let last = hub.journal(1);
    let entry = last.last().unwrap();
    assert!(entry.actor.as_deref().unwrap().chars().count() <= 64);
    match &entry.action {
        Action::Command { point, value } => {
            assert!(point.as_str().len() <= 256);
            assert_eq!(*value, Value::Null);
        }
        other => panic!("{other:?}"),
    }
}

/// Once `next_command()` ends (Moli stops), still has something to finish
/// (a last write to its device), or never finishes when `hang` is set.
struct Tidy {
    done: Arc<std::sync::atomic::AtomicBool>,
    hang: bool,
}

impl Driver for Tidy {
    fn kind(&self) -> &'static str {
        "tidy"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                cmd.reply(Ok(()));
            }
            if self.hang {
                std::future::pending::<()>().await;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            self.done.store(true, Ordering::SeqCst);
            Ok(())
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_stopping_driver_may_finish_within_a_grace() {
    for hang in [false, true] {
        let hub = Hub::new(HubOptions::default()).unwrap();
        let cancel = CancellationToken::new();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let task = spawn_driver(
            &hub,
            InstanceId::from("tidy"),
            Arc::new(Tidy {
                done: done.clone(),
                hang,
            }),
            cancel.clone(),
        );
        wait_running(&hub).await;
        let asked = tokio::time::Instant::now();
        cancel.cancel();
        task.await.unwrap();
        let took = asked.elapsed();
        let status = hub.snapshot().drivers[0].status.clone();
        assert_eq!(status, DriverStatus::Stopped, "hang {hang}");
        if hang {
            // Given up after the grace (4 s): the shutdown never hangs.
            assert!(!done.load(Ordering::SeqCst));
            assert!(
                took >= Duration::from_secs(4) && took < Duration::from_secs(5),
                "{took:?}"
            );
        } else {
            // Its last step ran, and nothing was reported as a failure.
            assert!(done.load(Ordering::SeqCst));
            assert!(took < Duration::from_secs(1), "{took:?}");
        }
    }
}

#[tokio::test]
async fn an_agent_opening_a_garage_door_or_a_lock_waits_for_a_person() {
    let (hub, _cancel) = start(false).await;
    let plug = moli_core::DeviceId::from("fake:plug1");
    let named = |name: &str| moli_runtime::LabelPatch {
        name: Some(name.into()),
        room: None,
    };
    hub.set_label(&plug, named("Porte de garage"), Origin::Ui, None)
        .await
        .unwrap();
    let open = hub
        .command(&point("state"), Value::Bool(true), Origin::Assistant, None)
        .await;
    assert!(
        matches!(open, Err(CommandError::NeedsApproval { .. })),
        "{open:?}"
    );
    let close = hub
        .command(&point("state"), Value::Bool(false), Origin::Assistant, None)
        .await;
    assert!(close.is_ok(), "closing goes through: {close:?}");
    let by_person = hub
        .command(&point("state"), Value::Bool(true), Origin::Ui, None)
        .await;
    assert!(by_person.is_ok(), "a person opens: {by_person:?}");

    hub.set_label(&plug, named("Serrure entrée"), Origin::Ui, None)
        .await
        .unwrap();
    let lock = hub
        .command(&point("state"), Value::Bool(false), Origin::Assistant, None)
        .await;
    assert!(
        matches!(lock, Err(CommandError::NeedsApproval { .. })),
        "{lock:?}"
    );

    hub.set_label(&plug, named("Prise du salon"), Origin::Ui, None)
        .await
        .unwrap();
    let plain = hub
        .command(&point("state"), Value::Bool(true), Origin::Assistant, None)
        .await;
    assert!(plain.is_ok(), "{plain:?}");
}

#[tokio::test]
async fn a_device_only_named_after_the_garage_or_with_lock_inside_a_word_is_not_held() {
    let (hub, _cancel) = start(false).await;
    let plug = moli_core::DeviceId::from("fake:plug1");
    for name in [
        "Prise garage",
        "Lumière garage",
        "Radiateur garage",
        "Clock",
    ] {
        let patch = moli_runtime::LabelPatch {
            name: Some(name.into()),
            room: None,
        };
        hub.set_label(&plug, patch, Origin::Ui, None).await.unwrap();
        for value in [true, false] {
            let sent = hub
                .command(&point("state"), Value::Bool(value), Origin::Household, None)
                .await;
            assert!(sent.is_ok(), "{name} {value}: {sent:?}");
        }
    }
}

#[tokio::test]
async fn a_routine_that_opens_is_held_for_the_dashboard_without_a_code() {
    let (hub, _cancel) = start(false).await;
    let plug = moli_core::DeviceId::from("fake:plug1");
    let named = |name: &str| moli_runtime::LabelPatch {
        name: Some(name.into()),
        room: None,
    };
    hub.set_label(&plug, named("Porte de garage"), Origin::Ui, None)
        .await
        .unwrap();
    let state = point("state");
    let open = Value::Bool(true);
    let close = Value::Bool(false);
    assert!(
        hub.would_hold(&state, Some(&open), Origin::Household)
            .is_some()
    );
    assert!(
        hub.would_hold(&state, Some(&close), Origin::Household)
            .is_none()
    );
    // A toggle may open: held.
    assert!(hub.would_hold(&state, None, Origin::Household).is_some());
    // A person's session decides alone.
    assert!(hub.would_hold(&state, Some(&open), Origin::Ui).is_none());
    hub.set_label(&plug, named("Prise du salon"), Origin::Ui, None)
        .await
        .unwrap();
    assert!(hub.would_hold(&state, None, Origin::Household).is_none());
}

#[tokio::test(start_paused = true)]
async fn a_restarted_driver_does_not_keep_the_previous_runs_warning() {
    struct WarnOnce {
        runs: AtomicU32,
        fail: tokio::sync::Notify,
    }
    impl Driver for WarnOnce {
        fn kind(&self) -> &'static str {
            "fake"
        }
        fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                if self.runs.fetch_add(1, Ordering::SeqCst) == 0 {
                    ctx.warn("Temporary connection warning");
                    ctx.warn("Temporary connection warning");
                    ctx.ready();
                    self.fail.notified().await;
                    anyhow::bail!("synthetic failure");
                }
                ctx.ready();
                ctx.cancelled().await;
                Ok(())
            })
        }
    }
    let hub = Hub::new(HubOptions::default()).unwrap();
    let mut events = hub.subscribe();
    let driver = Arc::new(WarnOnce {
        runs: AtomicU32::new(0),
        fail: tokio::sync::Notify::new(),
    });
    let cancel = CancellationToken::new();
    let supervisor = spawn_driver(&hub, "warning".into(), driver.clone(), cancel.clone());
    wait_running(&hub).await;
    assert_eq!(
        hub.snapshot().drivers[0].warning.as_deref(),
        Some("Temporary connection warning")
    );
    let initial: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(
        initial
            .iter()
            .filter(|event| matches!(
                event,
                Event::DriverStatus {
                    status: DriverStatus::Starting,
                    warning: Some(_),
                    ..
                }
            ))
            .count(),
        1,
        "repeated warnings should not flood SSE"
    );
    driver.fail.notify_one();
    loop {
        if let Event::DriverStatus {
            status: DriverStatus::Backoff { .. },
            warning,
            ..
        } = events.recv().await.unwrap()
        {
            assert!(warning.is_none());
            break;
        }
    }
    tokio::time::advance(Duration::from_secs(1)).await;
    wait_running(&hub).await;
    assert_eq!(driver.runs.load(Ordering::SeqCst), 2);
    assert!(hub.snapshot().drivers[0].warning.is_none());
    cancel.cancel();
    supervisor.await.unwrap();
}

/// A switch behind a bridge that loses its first `lost` orders: it answers
/// « sent » and nothing happens, like Zigbee2MQTT restarting. It also has a
/// momentary point (a gate's pulse), which no state ever confirms.
struct DeafSwitch {
    /// What its owner called it (« Portail » makes it a gate to the guard).
    name: &'static str,
    lost: u32,
    /// An undeclared pulse relay: it reports on, then off at once.
    falls_back: bool,
    orders: Arc<AtomicU32>,
    pulses: Arc<AtomicU32>,
}

impl Driver for DeafSwitch {
    fn kind(&self) -> &'static str {
        "deaf"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("sw1");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: self.name.into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![
                    spec("state", Kind::Binary, true, Semantic::OnOff),
                    spec("pulse", Kind::Binary, true, Semantic::Other),
                ],
            });
            ctx.set_state(&id, "state", Value::Bool(false));
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                if &*cmd.key == "state" {
                    let n = self.orders.fetch_add(1, Ordering::SeqCst) + 1;
                    if n > self.lost {
                        ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                        if self.falls_back {
                            ctx.set_state(&cmd.device.id, &cmd.key, Value::Bool(false));
                        }
                    }
                } else {
                    self.pulses.fetch_add(1, Ordering::SeqCst);
                    ctx.set_state(&cmd.device.id, &cmd.key, Value::Bool(true));
                }
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

/// The hub, a switch losing its first `lost` orders, and its two counters.
async fn deaf(lost: u32) -> (Hub, CancellationToken, Arc<AtomicU32>, Arc<AtomicU32>) {
    deaf_switch(lost, false).await
}

async fn deaf_switch(
    lost: u32,
    falls_back: bool,
) -> (Hub, CancellationToken, Arc<AtomicU32>, Arc<AtomicU32>) {
    deaf_named("sw1", lost, falls_back).await
}

async fn deaf_named(
    name: &'static str,
    lost: u32,
    falls_back: bool,
) -> (Hub, CancellationToken, Arc<AtomicU32>, Arc<AtomicU32>) {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let cancel = CancellationToken::new();
    let orders = Arc::new(AtomicU32::new(0));
    let pulses = Arc::new(AtomicU32::new(0));
    spawn_driver(
        &hub,
        InstanceId::from("deaf"),
        Arc::new(DeafSwitch {
            name,
            lost,
            falls_back,
            orders: Arc::clone(&orders),
            pulses: Arc::clone(&pulses),
        }),
        cancel.clone(),
    );
    wait_running(&hub).await;
    (hub, cancel, orders, pulses)
}

fn deaf_point(key: &str) -> PointId {
    PointId::from(format!("deaf:sw1/{key}"))
}

#[tokio::test(start_paused = true)]
async fn a_lost_order_to_a_switch_is_sent_again() {
    let (hub, _cancel, orders, _) = deaf(1).await;
    hub.command(
        &deaf_point("state"),
        Value::Bool(true),
        Origin::Automation,
        Some("Lumière".into()),
    )
    .await
    .unwrap();
    assert_eq!(orders.load(Ordering::SeqCst), 1);
    assert_eq!(
        hub.state(&deaf_point("state")).unwrap().value,
        Value::Bool(false)
    );

    tokio::time::sleep(moli_runtime::CONFIRM_WINDOW + Duration::from_secs(1)).await;
    assert_eq!(orders.load(Ordering::SeqCst), 2, "sent again once");
    assert_eq!(
        hub.state(&deaf_point("state")).unwrap().value,
        Value::Bool(true)
    );
    let journal = hub.journal(10);
    assert_eq!(journal.len(), 2);
    let by = journal[0].actor.as_deref().unwrap();
    assert!(by.contains("2/5") && by.contains("Lumière"), "{by}");
    assert_eq!(journal[0].origin, Origin::Automation);
    assert_eq!(journal[0].outcome, Outcome::Ok);

    // Obeyed: nothing more.
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(orders.load(Ordering::SeqCst), 2);
    assert_eq!(hub.journal(10).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn an_obeyed_order_is_never_sent_again() {
    let (hub, _cancel, orders, _) = deaf(0).await;
    hub.command(&deaf_point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(orders.load(Ordering::SeqCst), 1);
    assert_eq!(hub.journal(10).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_switch_that_never_obeys_gets_five_sends_then_a_failure() {
    let (hub, _cancel, orders, _) = deaf(u32::MAX).await;
    hub.command(&deaf_point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(orders.load(Ordering::SeqCst), moli_runtime::MAX_SENDS);
    let journal = hub.journal(20);
    // The order, its four resends, the failure.
    assert_eq!(journal.len(), 6);
    assert!(
        matches!(&journal[0].outcome, Outcome::Err(e) if e.contains('5')),
        "{:?}",
        journal[0].outcome
    );
    assert_eq!(journal[0].actor, None);

    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(orders.load(Ordering::SeqCst), moli_runtime::MAX_SENDS);
    assert_eq!(hub.journal(20).len(), 6);
}

#[tokio::test(start_paused = true)]
async fn a_newer_order_ends_the_follow_up() {
    let (hub, _cancel, orders, _) = deaf(u32::MAX).await;
    hub.command(&deaf_point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    // A person changes their mind before the first resend.
    hub.command(&deaf_point("state"), Value::Bool(false), Origin::Ui, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(
        orders.load(Ordering::SeqCst),
        2,
        "no resend of the old order"
    );
    assert_eq!(hub.journal(10).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_momentary_point_is_never_sent_again() {
    let (hub, _cancel, _, pulses) = deaf(0).await;
    hub.command(&deaf_point("pulse"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(pulses.load(Ordering::SeqCst), 1);
    assert_eq!(hub.journal(10).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_relay_that_falls_back_at_once_is_not_sent_again() {
    // On for less than a look at its state: its report was heard.
    let (hub, _cancel, orders, _) = deaf_switch(0, true).await;
    hub.command(&deaf_point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    assert_eq!(
        hub.state(&deaf_point("state")).unwrap().value,
        Value::Bool(false)
    );
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(
        orders.load(Ordering::SeqCst),
        1,
        "a gate must not open twice"
    );
    assert_eq!(hub.journal(10).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn another_points_report_does_not_confirm_an_order() {
    let (hub, _cancel, orders, _) = deaf(1).await;
    hub.command(&deaf_point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    // Its neighbour says « on »: that is not the switch obeying.
    hub.command(&deaf_point("pulse"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    tokio::time::sleep(moli_runtime::CONFIRM_WINDOW + Duration::from_secs(1)).await;
    assert_eq!(
        orders.load(Ordering::SeqCst),
        2,
        "the lost order went again"
    );
}

#[tokio::test(start_paused = true)]
async fn a_gate_is_never_sent_again() {
    // Its relay moved, its report was lost: sent again, it would close.
    let (hub, _cancel, orders, _) = deaf_named("Portail", u32::MAX, false).await;
    hub.command(&deaf_point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(orders.load(Ordering::SeqCst), 1, "a gate's order goes once");
    assert_eq!(hub.journal(10).len(), 1);
}

/// A device that copies another's readings (the « Dehors » weather): its
/// values keep the time they were read at.
struct Copier;

impl Driver for Copier {
    fn kind(&self) -> &'static str {
        "copier"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("copy");
            let numeric = Kind::Numeric {
                min: None,
                max: None,
                step: None,
            };
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "copy".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![
                    spec("copied", numeric.clone(), false, Semantic::Temperature),
                    spec("own", numeric, false, Semantic::Temperature),
                ],
            });
            // The same reading, then read again later, then the same again.
            ctx.set_state_at(&id, "copied", Value::Int(12), 1_000);
            ctx.set_state_at(&id, "copied", Value::Int(12), 2_000);
            ctx.set_state_at(&id, "copied", Value::Int(12), 2_000);
            // An older reading of the same value (another source's, kept as
            // the last known): its age goes back.
            ctx.set_state_at(&id, "copied", Value::Int(12), 1_500);
            // set_state as before: now, and no event when nothing changed.
            ctx.set_state(&id, "own", Value::Int(7));
            ctx.set_state(&id, "own", Value::Int(7));
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn a_copied_value_keeps_the_time_it_was_read_at() {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let mut events = hub.subscribe();
    let cancel = CancellationToken::new();
    let before = moli_core::now_ms();
    spawn_driver(
        &hub,
        InstanceId::from("copier"),
        Arc::new(Copier),
        cancel.clone(),
    );
    wait_running(&hub).await;

    let copied = hub.state(&PointId::from("copier:copy/copied")).unwrap();
    assert_eq!(copied.value, Value::Int(12));
    assert_eq!(copied.ts, 1_500, "the time given is kept, not now");
    let own = hub.state(&PointId::from("copier:copy/own")).unwrap();
    assert!(own.ts >= before, "set_state still records now");

    // A newer reading of the same value is no change (#230): its age moves
    // through `Seen`, at most every five minutes, so not seconds later. The
    // same reading twice, or set_state with the same value, is nothing. An
    // older reading is a change: the age shown must go back.
    let mut copied_events = 0;
    let mut own_events = 0;
    while let Ok(Ok(event)) = tokio::time::timeout(Duration::from_millis(50), events.recv()).await {
        if let Event::State { point, .. } = event {
            match point.as_str() {
                "copier:copy/copied" => copied_events += 1,
                "copier:copy/own" => own_events += 1,
                _ => {}
            }
        }
    }
    assert_eq!(copied_events, 2);
    assert_eq!(own_events, 1);
    cancel.cancel();
}

#[tokio::test]
async fn a_mirror_commands_the_devices_it_is_told_to() {
    let (hub, _cancel) = start_with(HubOptions {
        mirror: true,
        mirror_except: vec!["fake:plug1".into()],
        ..HubOptions::default()
    })
    .await;
    hub.command(&point("state"), Value::Bool(true), Origin::Ui, None)
        .await
        .unwrap();
    assert_eq!(hub.state(&point("state")).unwrap().value, Value::Bool(true));
}
