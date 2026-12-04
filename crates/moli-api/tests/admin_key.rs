//! The owner's administration agent: an admin key on `/mcp` lets it approve
//! automations and held orders, never what wants the house's code.

use std::sync::Arc;
use std::time::Duration;

use moli_core::{Access, Device, InstanceId, Kind, PointSpec, Semantic, Value};
use moli_runtime::{BoxFuture, Driver, DriverCtx, Hub, HubOptions, MasterKey, spawn_driver};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

/// A switch named `.0`, in the source system's room `.1`: a lamp, a gate,
/// the alarm…
struct Lamp(&'static str, Option<&'static str>);

impl Driver for Lamp {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id(self.0);
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: self.0.into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: self.1.map(Into::into),
                members: Vec::new(),
                points: vec![PointSpec {
                    key: "state".into(),
                    label: "State".into(),
                    kind: Kind::Binary,
                    access: Access {
                        read: true,
                        write: true,
                    },
                    unit: None,
                    semantic: Semantic::OnOff,
                }],
            });
            ctx.set_state(&id, "state", Value::Bool(false));
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

const LAMP: &str = "fake:lamp/state";
const KEY: &str = "moli_admin_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct House {
    addr: String,
    hub: Hub,
    autos: moli_automation::Automations,
    vault: std::path::PathBuf,
    master: MasterKey,
    dir: std::path::PathBuf,
}

impl Drop for House {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A house whose lamp has no room (agents' orders are held), and whose
/// lamp switched off wants the code each time; `claude-code`'s admin key
/// filed the way the CLI does it (straight in the vault file).
async fn house(name: &str, demo: bool) -> House {
    house_with(name, demo, limits(false)).await
}

/// The house's `[mcp.admin]`: the alarm's room is a person's.
fn limits(openings: bool) -> moli_runtime::AdminLimits {
    moli_runtime::AdminLimits {
        openings,
        person_only_rooms: vec!["Sécurité".into()],
    }
}

const ALARM: &str = "alarm:alarme/state";
const BEDSIDE: &str = "bed:chevet/state";
const TOWER: &str = "tower:tour/state";

async fn house_with(name: &str, demo: bool, admin: moli_runtime::AdminLimits) -> House {
    let dir = std::env::temp_dir().join(format!("moli-admin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let vault = dir.join("secrets.enc");
    let master = MasterKey::generate().unwrap();
    let hub = Hub::new(HubOptions {
        secrets: Some((vault.clone(), master.clone())),
        guard: moli_runtime::guard::GuardPolicy {
            protect_unassigned: true,
            protected_rooms: vec!["Sécurité".into(), "Chambre".into()],
            protected_points: vec![TOWER.into()],
            code_each_time: vec![moli_runtime::guard::CodeEachTime {
                point: LAMP.into(),
                values: vec!["false".into()],
            }],
            ..moli_runtime::guard::GuardPolicy::default()
        },
        ..HubOptions::default()
    })
    .unwrap();
    for (instance, name, room) in [
        ("fake", "lamp", None),
        ("gate", "portail", None),
        ("lock", "serrure", None),
        ("garage", "porte-de-garage", None),
        ("alarm", "alarme", Some("Sécurité")),
        ("bed", "chevet", Some("Chambre")),
        ("tower", "tour", None),
    ] {
        spawn_driver(
            &hub,
            InstanceId::from(instance),
            Arc::new(Lamp(name, room)),
            CancellationToken::new(),
        );
    }
    for _ in 0..200 {
        if hub.stats().drivers_running == 7 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (autos, _engine) = moli_automation::Automations::start(
        &hub,
        moli_automation::Config::default(),
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    // After the hub opened its vault: as the CLI beside a running moli-os.
    moli_runtime::set_secret(
        &vault,
        &master,
        &format!(
            "{}/{}claude-code",
            moli_runtime::CORE_NAMESPACE,
            moli_api::admin_key::PREFIX
        ),
        &moli_api::admin_key::fingerprint(KEY),
    )
    .await
    .unwrap();
    let options = moli_api::Options {
        automations: Some(autos.clone()),
        demo,
        mcp_admin: admin,
        ..moli_api::Options::default()
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = moli_api::router(hub.clone(), CancellationToken::new(), &options)
        .into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    House {
        addr,
        hub,
        autos,
        vault,
        master,
        dir,
    }
}

/// One MCP tool call, with `key` as the bearer if any: (status, body).
async fn call(addr: &str, key: Option<&str>, tool: &str, arguments: Json) -> (u16, String) {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments }
    })
    .to_string();
    let auth = key.map_or_else(String::new, |k| format!("Authorization: Bearer {k}\r\n"));
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
         {auth}Content-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let raw = String::from_utf8_lossy(&raw).to_string();
    let status = raw[9..12].parse().unwrap();
    (status, raw)
}

fn draft(name: &str, value: bool) -> Json {
    json!({ "automation": {
        "name": name,
        "graph": {
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": LAMP, "value": value }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }
    }})
}

fn routine(name: &str, step: &Json) -> Json {
    json!({ "automation": {
        "name": name,
        "graph": {
            "nodes": [{ "id": "t", "type": "manual" }, step],
            "edges": [{ "from": "t", "to": "s" }]
        }
    }})
}

/// A text field of the tool's answer (`"field":"…"` inside its text).
fn field(body: &str, name: &str) -> String {
    let marker = format!("\\\"{name}\\\":\\\"");
    let start = body.find(&marker).expect(body) + marker.len();
    body[start..].split('\\').next().unwrap().to_owned()
}

/// The id the draft got.
fn draft_id(body: &str) -> String {
    field(body, "id")
}

async fn held(hub: &Hub, value: bool, addr: &str) -> u64 {
    held_on(hub, LAMP, value, addr).await
}

async fn held_on(hub: &Hub, point: &str, value: bool, addr: &str) -> u64 {
    let (status, body) = call(
        addr,
        None,
        "send_command",
        json!({ "point": point, "value": value, "actor": "assistant" }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("awaiting_human_approval"), "{body}");
    hub.approvals().last().unwrap().id
}

async fn lamp_is(hub: &Hub, on: bool) -> bool {
    for _ in 0..200 {
        if hub.state(&LAMP.into()).unwrap().value == Value::Bool(on) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    false
}

#[tokio::test]
async fn without_a_key_an_agent_drafts_and_a_person_approves() {
    let h = house("none", false).await;
    let (status, body) = call(&h.addr, None, "save_automation_draft", draft("Soir", true)).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("a person must approve it"), "{body}");
    let id = draft_id(&body);
    let fingerprint = field(&body, "fingerprint");
    let (_, body) = call(
        &h.addr,
        None,
        "approve_automation",
        json!({ "id": id, "fingerprint": fingerprint }),
    )
    .await;
    assert!(
        body.contains("needs a person in the Moli OS dashboard"),
        "{body}"
    );
    assert!(!h.autos.get(&id).unwrap().is_live());
    let request = held(&h.hub, true, &h.addr).await;
    let (_, body) = call(
        &h.addr,
        None,
        "decide_request",
        json!({ "id": request, "approve": true }),
    )
    .await;
    assert!(body.contains("needs a person"), "{body}");
    assert!(h.hub.approvals().iter().any(|r| r.id == request));
}

#[tokio::test]
async fn a_wrong_key_is_refused_and_counted() {
    let h = house("wrong", false).await;
    let wrong = "moli_admin_ffff";
    for _ in 0..5 {
        let (status, _) = call(&h.addr, Some(wrong), "list_automations", json!({})).await;
        assert_eq!(status, 401);
    }
    // Too many wrong ones: refused without a check, even the right key.
    let (status, _) = call(&h.addr, Some(KEY), "list_automations", json!({})).await;
    assert_eq!(status, 429);
}

#[tokio::test]
async fn the_admin_agent_approves_and_the_house_hears_it() {
    let h = house("approve", false).await;
    let (status, body) = call(
        &h.addr,
        Some(KEY),
        "save_automation_draft",
        draft("Soir", true),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("call approve_automation"), "{body}");
    let id = draft_id(&body);
    // Saving never approves.
    assert!(!h.autos.get(&id).unwrap().is_live());
    let fingerprint = field(&body, "fingerprint");
    // The version seen is required, and must be the current one.
    let (_, refused) = call(
        &h.addr,
        Some(KEY),
        "approve_automation",
        json!({ "id": id }),
    )
    .await;
    assert!(refused.contains("fingerprint"), "{refused}");
    let (_, stale) = call(
        &h.addr,
        Some(KEY),
        "approve_automation",
        json!({ "id": id, "fingerprint": "0000" }),
    )
    .await;
    assert!(stale.contains("changed since you looked at it"), "{stale}");
    assert!(!h.autos.get(&id).unwrap().is_live());
    let mut notices = h.hub.subscribe();
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "approve_automation",
        json!({ "id": id, "fingerprint": fingerprint }),
    )
    .await;
    assert!(body.contains("\\\"live\\\":true"), "{body}");
    assert!(h.autos.get(&id).unwrap().is_live());
    assert!(
        h.hub
            .journal(10)
            .iter()
            .any(|e| e.actor.as_deref() == Some("claude-code (admin)")),
        "{:?}",
        h.hub.journal(10)
    );
    let mut told = false;
    while let Ok(event) = notices.try_recv() {
        if let moli_core::Event::Notice { notice } = event {
            told |= notice
                .title
                .unwrap_or_default()
                .contains("claude-code (admin)");
        }
    }
    assert!(told, "the house is told");
}

#[tokio::test]
async fn what_wants_the_code_stays_a_persons() {
    let h = house("code", false).await;
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "save_automation_draft",
        draft("Nuit", false),
    )
    .await;
    let id = draft_id(&body);
    let fingerprint = h.autos.get(&id).unwrap().fingerprint();
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "approve_automation",
        json!({ "id": id, "fingerprint": fingerprint }),
    )
    .await;
    assert!(body.contains("house's code"), "{body}");
    assert!(!h.autos.get(&id).unwrap().is_live());

    // A held order: switched on by the admin agent.
    let on = held(&h.hub, true, &h.addr).await;
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "decide_request",
        json!({ "id": on, "approve": true }),
    )
    .await;
    assert!(body.contains("\\\"approved\\\":true"), "{body}");
    assert!(lamp_is(&h.hub, true).await);
    // Off wants the code each time: not the admin agent's to approve, but
    // it may drop it.
    let off = held(&h.hub, false, &h.addr).await;
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "decide_request",
        json!({ "id": off, "approve": true }),
    )
    .await;
    assert!(body.contains("house's code"), "{body}");
    assert!(h.hub.approvals().iter().any(|r| r.id == off));
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "decide_request",
        json!({ "id": off, "approve": false }),
    )
    .await;
    assert!(body.contains("\\\"approved\\\":false"), "{body}");
    assert!(h.hub.approvals().is_empty());
    assert!(lamp_is(&h.hub, true).await);
}

#[tokio::test]
async fn a_revoked_key_stops_at_once() {
    let h = house("revoked", false).await;
    let (status, _) = call(&h.addr, Some(KEY), "list_automations", json!({})).await;
    assert_eq!(status, 200);
    // Revoked by the CLI, beside the running house.
    let gone = moli_runtime::forget_secret(
        &h.vault,
        &h.master,
        &format!(
            "{}/{}claude-code",
            moli_runtime::CORE_NAMESPACE,
            moli_api::admin_key::PREFIX
        ),
    )
    .await
    .unwrap();
    assert!(gone);
    let (status, _) = call(&h.addr, Some(KEY), "list_automations", json!({})).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_demo_house_has_no_admin() {
    let h = house("demo", true).await;
    let request = held(&h.hub, true, &h.addr).await;
    let (status, body) = call(
        &h.addr,
        Some(KEY),
        "decide_request",
        json!({ "id": request, "approve": true }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("needs a person"), "{body}");
    assert!(h.hub.approvals().iter().any(|r| r.id == request));
}

/// A value read elsewhere when it runs may be the one that wants the code:
/// such an order wants it, from an admin key as from a person without it.
#[tokio::test]
async fn a_value_read_elsewhere_does_not_dodge_the_code() {
    use moli_automation::{Actor, Author};
    let h = house("from", false).await;
    let sly = json!({ "automation": {
        "name": "Copie",
        "graph": {
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": LAMP, "value": { "from": "gate:portail/state" } }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }
    }});
    // Saved by an agent without a key.
    let (_, body) = call(&h.addr, None, "save_automation_draft", sly).await;
    let id = draft_id(&body);
    let a = h.autos.get(&id).unwrap();
    assert!(h.autos.wants_code(&a.graph));
    assert!(!h.autos.check(&a.graph).ok(), "the checker refuses it too");
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "approve_automation",
        json!({ "id": id, "fingerprint": a.fingerprint() }),
    )
    .await;
    assert!(body.contains("house's code"), "{body}");
    let person = Actor {
        human: true,
        admin: false,
        author: Author::Human,
    };
    assert!(matches!(
        h.autos.approve(&id, &a.fingerprint(), person).await,
        Err(moli_automation::AutomationError::CodeNeeded)
    ));
    assert!(!h.autos.get(&id).unwrap().is_live());
}

/// Opening the way into the house is a person's, unless the house said so.
#[tokio::test]
async fn an_admin_key_opens_no_gate_unless_the_house_allows_it() {
    const GATE: &str = "gate:portail/state";
    let h = house("gate", false).await;
    let open = held_on(&h.hub, GATE, true, &h.addr).await;
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "decide_request",
        json!({ "id": open, "approve": true }),
    )
    .await;
    assert!(
        body.contains("opens a lock, a garage door or a gate"),
        "{body}"
    );
    assert!(h.hub.approvals().iter().any(|r| r.id == open));
    // Denying is always allowed.
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "decide_request",
        json!({ "id": open, "approve": false }),
    )
    .await;
    assert!(body.contains("\\\"approved\\\":false"), "{body}");
    drop(h);

    let h = house_with("gate-allowed", false, limits(true)).await;
    let open = held_on(&h.hub, GATE, true, &h.addr).await;
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "decide_request",
        json!({ "id": open, "approve": true }),
    )
    .await;
    assert!(body.contains("\\\"approved\\\":true"), "{body}");
}

/// An approved automation passes the guard: what opens the way into the
/// house is not the admin key's to approve either, unless the house said so.
#[tokio::test]
async fn an_admin_key_approves_no_automation_that_opens() {
    use moli_automation::{Actor, Author};
    let steps = [
        json!({ "id": "s", "type": "set", "point": "gate:portail/state", "value": true }),
        json!({ "id": "s", "type": "toggle", "point": "lock:serrure/state" }),
        json!({ "id": "s", "type": "set", "point": "garage:porte-de-garage/state", "value": true }),
        json!({ "id": "s", "type": "set", "point": "gate:portail/state", "value": { "from": LAMP } }),
    ];
    let h = house("opens", false).await;
    let mut ids = Vec::new();
    for (n, step) in steps.iter().enumerate() {
        // Saved by an agent without a key.
        let (_, body) = call(
            &h.addr,
            None,
            "save_automation_draft",
            routine(&format!("Ouvre {n}"), step),
        )
        .await;
        let id = draft_id(&body);
        let fingerprint = h.autos.get(&id).unwrap().fingerprint();
        let (_, body) = call(
            &h.addr,
            Some(KEY),
            "approve_automation",
            json!({ "id": id, "fingerprint": fingerprint }),
        )
        .await;
        assert!(
            body.contains("a lock, a garage door or a gate"),
            "{n}: {body}"
        );
        assert!(!h.autos.get(&id).unwrap().is_live(), "{n}");
        ids.push((id, fingerprint));
    }
    // A person still approves what opens (the checker permitting).
    let person = Actor {
        human: true,
        admin: false,
        author: Author::Human,
    };
    let (id, fingerprint) = &ids[0];
    h.autos.approve(id, fingerprint, person).await.unwrap();
    drop(h);

    let h = house_with("opens-allowed", false, limits(true)).await;
    let (_, body) = call(
        &h.addr,
        None,
        "save_automation_draft",
        routine("Ouvre", &steps[0]),
    )
    .await;
    let id = draft_id(&body);
    let fingerprint = h.autos.get(&id).unwrap().fingerprint();
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "approve_automation",
        json!({ "id": id, "fingerprint": fingerprint }),
    )
    .await;
    assert!(body.contains("\\\"live\\\":true"), "{body}");
}

/// The alarm's room and the values the house keeps for a person are a
/// person's: the admin key accepts no held order there, approves no
/// automation that reaches them; it may still deny. Another protected room
/// stays the key's to decide.
#[tokio::test]
async fn what_the_house_keeps_for_a_person_stays_a_persons() {
    let h = house("person", false).await;
    for point in [ALARM, TOWER] {
        let request = held_on(&h.hub, point, true, &h.addr).await;
        let (_, body) = call(
            &h.addr,
            Some(KEY),
            "decide_request",
            json!({ "id": request, "approve": true }),
        )
        .await;
        assert!(body.contains("a room kept for people"), "{point}: {body}");
        assert!(h.hub.approvals().iter().any(|r| r.id == request), "{point}");
        let (_, body) = call(
            &h.addr,
            Some(KEY),
            "decide_request",
            json!({ "id": request, "approve": false }),
        )
        .await;
        assert!(body.contains("\\\"approved\\\":false"), "{point}: {body}");
    }
    let steps = [
        json!({ "id": "s", "type": "set", "point": ALARM, "value": false }),
        json!({ "id": "s", "type": "toggle", "point": ALARM }),
        json!({ "id": "s", "type": "set", "point": TOWER, "value": false }),
        json!({ "id": "s", "type": "set", "point": TOWER, "value": { "from": LAMP } }),
    ];
    for (n, step) in steps.iter().enumerate() {
        let (_, body) = call(
            &h.addr,
            None,
            "save_automation_draft",
            routine(&format!("Garde {n}"), step),
        )
        .await;
        let id = draft_id(&body);
        let fingerprint = h.autos.get(&id).unwrap().fingerprint();
        let (_, body) = call(
            &h.addr,
            Some(KEY),
            "approve_automation",
            json!({ "id": id, "fingerprint": fingerprint }),
        )
        .await;
        assert!(body.contains("a room kept for people"), "{n}: {body}");
        assert!(!h.autos.get(&id).unwrap().is_live(), "{n}");
    }

    // Another protected room: held for a person or the key, the key decides.
    let request = held_on(&h.hub, BEDSIDE, true, &h.addr).await;
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "decide_request",
        json!({ "id": request, "approve": true }),
    )
    .await;
    assert!(body.contains("\\\"approved\\\":true"), "{body}");
    let (_, body) = call(
        &h.addr,
        None,
        "save_automation_draft",
        routine(
            "Chevet",
            &json!({ "id": "s", "type": "set", "point": BEDSIDE, "value": false }),
        ),
    )
    .await;
    let id = draft_id(&body);
    let fingerprint = h.autos.get(&id).unwrap().fingerprint();
    let (_, body) = call(
        &h.addr,
        Some(KEY),
        "approve_automation",
        json!({ "id": id, "fingerprint": fingerprint }),
    )
    .await;
    assert!(body.contains("\\\"live\\\":true"), "{body}");
}
