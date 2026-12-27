//! End-to-end: a real HTTP server over a hub with a fake driver.

use std::sync::Arc;
use std::time::Duration;

use moli_core::{Access, Device, DeviceId, InstanceId, Kind, PointId, PointSpec, Semantic, Value};
use moli_runtime::{BoxFuture, Driver, DriverCtx, Hub, HubOptions, spawn_driver};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

struct Lamp;

impl Driver for Lamp {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("lamp");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "lamp".into(),
                manufacturer: None,
                model: Some("L1".into()),
                description: None,
                native_room: None,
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

/// A stand-in Tesla driver: it publishes the account device with its internal
/// credential points (text, config, neither readable nor writable) and
/// answers the redacted sign-in / sign-out commands, without touching Tesla.
struct TeslaFake;

impl Driver for TeslaFake {
    fn kind(&self) -> &'static str {
        "tesla"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("account");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "account".into(),
                manufacturer: Some("Tesla".into()),
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![
                    PointSpec {
                        key: "status".into(),
                        label: "Status".into(),
                        kind: Kind::Text,
                        access: Access {
                            read: true,
                            write: false,
                        },
                        unit: None,
                        semantic: Semantic::Config,
                    },
                    internal_point("sign_in_url"),
                    internal_point("sign_in"),
                    internal_point("sign_out"),
                ],
            });
            ctx.set_availability(&id, true);
            ctx.set_state(&id, "status", Value::Text("sign_in".into()));
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

/// The internal credential-point shape the redacted path accepts: text,
/// config, neither readable nor writable through the normal surfaces.
fn internal_point(key: &str) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: key.into(),
        kind: Kind::Text,
        access: Access {
            read: false,
            write: false,
        },
        unit: None,
        semantic: Semantic::Config,
    }
}

async fn server() -> (String, Hub) {
    let hub = lamp_hub().await;
    let addr = serve(&hub, &moli_api::Options::default()).await;
    (addr, hub)
}

/// A hub with the fake lamp running.
async fn lamp_hub() -> Hub {
    let hub = Hub::new(HubOptions::default()).unwrap();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Lamp),
        CancellationToken::new(),
    );
    for _ in 0..200 {
        if hub.stats().drivers_running == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    hub
}

/// The lamp hub plus a fake tesla-kind driver (instance `t1`) publishing the
/// account device: the redacted sign-in / sign-out commands have a live
/// target, so the tests can prove the value reaches the driver while the
/// journal stays null.
async fn tesla_hub() -> Hub {
    let hub = lamp_hub().await;
    spawn_driver(
        &hub,
        InstanceId::from("t1"),
        Arc::new(TeslaFake),
        CancellationToken::new(),
    );
    let status = PointId::new(&DeviceId::new(&InstanceId::from("t1"), "account"), "status");
    for _ in 0..400 {
        if hub.state(&status).is_some() {
            return hub;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    hub
}

/// The API over `hub`, listening; its address.
async fn serve(hub: &Hub, options: &moli_api::Options) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = moli_api::router(hub.clone(), CancellationToken::new(), options);
    let app = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

/// Minimal HTTP/1.1 client: enough for tests, no extra dependency.
async fn request(addr: &str, method: &str, path: &str, body: Option<&Json>) -> (u16, String) {
    request_with(addr, method, path, body, "").await
}

/// `extra`: more header lines, each ending with a CRLF.
async fn request_with(
    addr: &str,
    method: &str,
    path: &str,
    body: Option<&Json>,
    extra: &str,
) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let body = body.map(ToString::to_string).unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
         {extra}Content-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let raw = String::from_utf8_lossy(&raw).to_string();
    let status = raw[9..12].parse().unwrap();
    let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
    let body = if headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        dechunk(body)
    } else {
        body.to_owned()
    };
    (status, body)
}

fn dechunk(mut body: &str) -> String {
    let mut out = String::new();
    while let Some((size, rest)) = body.split_once("\r\n") {
        let size = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        out.push_str(&rest[..size]);
        body = &rest[size + 2..];
    }
    out
}

#[tokio::test]
async fn rest_command_round_trip() {
    let (addr, hub) = server().await;

    let (status, body) = request(&addr, "GET", "/api/devices", None).await;
    assert_eq!(status, 200);
    let snapshot: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(snapshot["devices"][0]["id"], "fake:lamp");
    assert_eq!(snapshot["devices"][0]["state"]["state"]["value"], false);

    let (status, _) = request(
        &addr,
        "POST",
        "/api/command",
        Some(&json!({"point": "fake:lamp/state", "value": true})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        hub.state(&"fake:lamp/state".into()).unwrap().value,
        Value::Bool(true)
    );

    let (status, body) = request(
        &addr,
        "POST",
        "/api/command",
        Some(&json!({"point": "fake:lamp/state", "value": "ON"})),
    )
    .await;
    assert_eq!(status, 422, "{body}");

    let (status, body) = request(&addr, "GET", "/api/health", None).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["stats"]["devices"],
        1
    );
}

#[tokio::test]
async fn an_approved_routine_runs_from_the_household_dashboard_without_a_code() {
    use moli_automation::{Actor, Author, Automation, Automations};
    let hub = lamp_hub().await;
    let (autos, _engine) = Automations::start(
        &hub,
        moli_automation::Config::default(),
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let person = Actor {
        human: true,
        admin: false,
        author: Author::Human,
    };
    let routine: Automation = serde_json::from_value(json!({
        "id": "soir", "name": "Soir", "enabled": false,
        "graph": {
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": "fake:lamp/state", "value": true }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }
    }))
    .unwrap();
    let routine = autos.save(routine, person).await.unwrap();
    let fingerprint = routine.fingerprint();
    let options = moli_api::Options {
        automations: Some(autos.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let body = json!({ "fingerprint": fingerprint });

    // Not approved yet: even the dashboard cannot run it.
    let ui = "X-Moli-Origin: ui\r\n";
    let (status, _) =
        request_with(&addr, "POST", "/api/automations/soir/run", Some(&body), ui).await;
    assert_eq!(status, 422);

    autos.approve("soir", &fingerprint, person).await.unwrap();
    // Without the dashboard's mark (an agent): a person is needed.
    let (status, _) = request(&addr, "POST", "/api/automations/soir/run", Some(&body)).await;
    assert_eq!(status, 403);
    assert_eq!(
        hub.state(&"fake:lamp/state".into()).unwrap().value,
        Value::Bool(false)
    );
    // From the household's dashboard: a direct order, no code.
    let (status, body) =
        request_with(&addr, "POST", "/api/automations/soir/run", Some(&body), ui).await;
    assert_eq!(status, 200, "{body}");
    for _ in 0..200 {
        if hub.state(&"fake:lamp/state".into()).unwrap().value == Value::Bool(true) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the routine did not switch the lamp on");
}

#[tokio::test]
async fn labels_via_rest() {
    let (addr, _hub) = server().await;
    let (status, body) = request(
        &addr,
        "PUT",
        "/api/labels/fake:lamp",
        Some(&json!({"name": "Lampe", "room": "Salon"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (_, body) = request(&addr, "GET", "/api/devices/fake:lamp", None).await;
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["label"]["room"],
        "Salon"
    );
}

#[tokio::test]
async fn the_system_map_names_the_house_time_zone() {
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        timezone: Some("Indian/Reunion".into()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let (status, body) = request(&addr, "GET", "/api/system", None).await;
    assert_eq!(status, 200, "{body}");
    let system: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(system["timezone"], "Indian/Reunion");
}

#[tokio::test]
async fn foreign_host_is_rejected_everywhere() {
    let (addr, _hub) = server().await;
    for path in ["/api/devices", "/mcp", "/"] {
        let mut stream = tokio::net::TcpStream::connect(&addr).await.unwrap();
        let head =
            format!("GET {path} HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).await.unwrap();
        assert!(raw.starts_with("HTTP/1.1 403"), "{path}: {raw}");
    }
}

#[tokio::test]
async fn history_over_rest_and_mcp() {
    let dir = std::env::temp_dir().join(format!("moli-api-history-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Arc::new(moli_history::Store::open(&dir.join("h.db")).unwrap());
    let now = moli_core::now_ms();
    store
        .insert(
            &[
                ("fake:lamp/state".into(), Value::Bool(false), now - 60_000),
                ("fake:lamp/state".into(), Value::Bool(true), now - 30_000),
            ],
            false,
        )
        .unwrap();
    let hub = Hub::new(HubOptions::default()).unwrap();
    let options = moli_api::Options {
        history: Some(moli_history::History::from_store(store)),
        ..moli_api::Options::default()
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = moli_api::router(hub, CancellationToken::new(), &options)
        .into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let (status, body) = request(
        &addr,
        "GET",
        "/api/history?point=fake:lamp/state&hours=1",
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let series: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(series["total"], 2);
    assert_eq!(series["raw"][1][1], true);

    let call = rpc(
        1,
        "tools/call",
        &json!({"name": "history_sql", "arguments": {"sql": "SELECT COUNT(*) AS n FROM history WHERE num = 1"}}),
    );
    let (status, body) = request(&addr, "POST", "/mcp", Some(&call)).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains(r#"\"rows\":[[1]]"#), "{body}");

    let write = rpc(
        2,
        "tools/call",
        &json!({"name": "history_sql", "arguments": {"sql": "DELETE FROM samples"}}),
    );
    let (_, body) = request(&addr, "POST", "/mcp", Some(&write)).await;
    assert!(body.contains("read-only"), "{body}");
    let _ = std::fs::remove_dir_all(dir);
}

fn rpc(id: u64, method: &str, params: &Json) -> Json {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

#[tokio::test]
async fn mcp_tools_drive_the_home() {
    let (addr, hub) = server().await;

    let init = rpc(
        1,
        "initialize",
        &json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}),
    );
    let (status, body) = request(&addr, "POST", "/mcp", Some(&init)).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("moli-os"), "{body}");

    let (status, body) = request(
        &addr,
        "POST",
        "/mcp",
        Some(&rpc(2, "tools/list", &json!({}))),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    for tool in [
        "system_status",
        "list_devices",
        "get_device",
        "send_command",
        "set_label",
        "get_journal",
    ] {
        assert!(body.contains(tool), "missing tool {tool}: {body}");
    }

    let call = rpc(
        3,
        "tools/call",
        &json!({"name": "send_command", "arguments": {"point": "fake:lamp/state", "value": true, "actor": "test-agent"}}),
    );
    let (status, body) = request(&addr, "POST", "/mcp", Some(&call)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        hub.state(&"fake:lamp/state".into()).unwrap().value,
        Value::Bool(true)
    );
    let journal = hub.journal(1);
    assert_eq!(journal[0].actor.as_deref(), Some("test-agent"));
}

#[tokio::test]
async fn mcp_reads_a_device_by_device_id_or_device() {
    // Devices without a room are protected, as in a real home that asks so.
    let hub = Hub::new(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protect_unassigned: true,
            ..moli_runtime::guard::GuardPolicy::default()
        },
        ..HubOptions::default()
    })
    .unwrap();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Lamp),
        CancellationToken::new(),
    );
    for _ in 0..200 {
        if hub.stats().drivers_running == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let addr = serve(&hub, &moli_api::Options::default()).await;
    let call = |id: u64, name: &str, arguments: Json| {
        rpc(
            id,
            "tools/call",
            &json!({ "name": name, "arguments": arguments }),
        )
    };

    // The schema says `device_id`; the old `device` still reads (#161).
    let (_, tools) = request(
        &addr,
        "POST",
        "/mcp",
        Some(&rpc(1, "tools/list", &json!({}))),
    )
    .await;
    assert!(tools.contains("device_id"), "{tools}");
    for (id, arguments) in [
        (2, json!({ "device_id": "fake:lamp" })),
        (3, json!({ "device": "fake:lamp" })),
    ] {
        let (status, body) = request(
            &addr,
            "POST",
            "/mcp",
            Some(&call(id, "get_device", arguments)),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert!(body.contains(r#"\"id\":\"fake:lamp\""#), "{body}");
    }

    // An unknown camera is unknown, not « protected »; a known one in a
    // protected place (here: no room) is still refused.
    let (_, body) = request(
        &addr,
        "POST",
        "/mcp",
        Some(&call(
            4,
            "camera_snapshot",
            json!({ "device_id": "fake:nope" }),
        )),
    )
    .await;
    assert!(body.contains("unknown device"), "{body}");
    let (_, body) = request(
        &addr,
        "POST",
        "/mcp",
        Some(&call(
            5,
            "camera_snapshot",
            json!({ "device_id": "fake:lamp" }),
        )),
    )
    .await;
    assert!(body.contains("protected room"), "{body}");
}

#[tokio::test]
async fn speaking_without_an_assistant_says_so() {
    let (addr, _hub) = server().await;
    let (status, body) = request(
        &addr,
        "POST",
        "/api/assistant/speak",
        Some(&json!({ "text": "Bonsoir" })),
    )
    .await;
    assert_eq!(status, 503, "{body}");
    let (status, body) = request(&addr, "GET", "/api/assistant", None).await;
    assert_eq!(status, 200);
    assert!(body.contains("\"speak\":false"), "{body}");
}
#[tokio::test]
async fn deciding_a_proposal_without_an_assistant_says_so() {
    let (addr, _hub) = server().await;
    let (status, body) = request(
        &addr,
        "POST",
        "/api/assistant/proposals/1",
        Some(&json!({ "approve": true })),
    )
    .await;
    assert_eq!(status, 503, "{body}");
}

/// « Pas ça »: the corrections are a person's. Without the code, a script, an agent or the bare
/// dashboard is refused; with it, an unknown turn or rule is simply gone.
#[tokio::test]
async fn only_a_person_corrects_the_assistant_and_manages_what_it_learned() {
    let hub = lamp_hub().await;
    let moli = moli_assistant::Assistant::new(
        hub.clone(),
        None,
        None,
        None,
        moli_assistant::Config::default(),
    )
    .unwrap();
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        assistant: Some(moli),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let ui = "x-moli-origin: ui\r\n";
    let correct = json!({ "choice": { "tool": "now", "arguments": {} }, "remember": true });
    let approve = json!({ "approve": true });
    for (method, path, body) in [
        ("POST", "/api/assistant/proposals/7", Some(&approve)),
        ("POST", "/api/assistant/turns/7/undo", None),
        ("POST", "/api/assistant/turns/7/correct", Some(&correct)),
        (
            "PUT",
            "/api/assistant/rules/3",
            Some(&json!({ "enabled": false })),
        ),
        ("DELETE", "/api/assistant/rules/3", None),
        // What Moli learned says who taught it: a person's to read too.
        ("GET", "/api/assistant/rules", None),
    ] {
        let (status, text) = request_with(&addr, method, path, body, ui).await;
        assert_eq!(status, 403, "{method} {path}: {text}");
    }
    // The dashboard of a person: the code's session, and the header that says it speaks for the screen.
    let pin = format!("{}{ui}", pin_session(&addr, "482915").await);
    // Another site, even with the person's session, is refused before anything runs.
    let foreign = format!("{pin}sec-fetch-site: cross-site\r\n");
    for (method, path, body) in [
        ("POST", "/api/assistant/proposals/7", Some(&approve)),
        ("POST", "/api/assistant/turns/7/correct", Some(&correct)),
    ] {
        let (status, text) = request_with(&addr, method, path, body, &foreign).await;
        assert_eq!(status, 403, "{method} {path}: {text}");
        assert!(text.contains("cross-site"), "{text}");
    }
    for (method, path, body) in [
        ("POST", "/api/assistant/proposals/7", Some(&approve)),
        ("POST", "/api/assistant/turns/7/undo", None),
        ("POST", "/api/assistant/turns/7/correct", Some(&correct)),
        (
            "PUT",
            "/api/assistant/rules/3",
            Some(&json!({ "enabled": false })),
        ),
        ("DELETE", "/api/assistant/rules/3", None),
    ] {
        let (status, text) = request_with(&addr, method, path, body, &pin).await;
        assert_eq!(status, 410, "{method} {path}: {text}");
    }
    let (status, text) =
        request_with(&addr, "GET", "/api/assistant/turns/7/choices", None, &pin).await;
    assert_eq!(status, 410, "{text}");
    let (status, text) = request_with(&addr, "GET", "/api/assistant/rules", None, &pin).await;
    assert_eq!(status, 200, "{text}");
    assert_eq!(text.trim(), "[]");
}

#[tokio::test]
async fn correcting_without_an_assistant_says_so() {
    let (addr, _hub) = server().await;
    for (method, path) in [
        ("POST", "/api/assistant/turns/1/undo"),
        ("GET", "/api/assistant/rules"),
    ] {
        let (status, body) = request(&addr, method, path, None).await;
        assert_eq!(status, 503, "{method} {path}: {body}");
    }
}

#[tokio::test]
async fn only_a_person_gives_the_assistant_a_key() {
    let (addr, _hub) = server().await;
    let (status, body) = request(
        &addr,
        "PUT",
        "/api/assistant/key",
        Some(&json!({ "api_key": "sk-proj-abcdefghijklmnopqrstuvwxyz" })),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    let (status, _) = request(&addr, "GET", "/api/assistant/settings", None).await;
    assert_eq!(status, 503);
}

/// The response's `Set-Cookie` value for `name`, and the body.
async fn request_cookie(
    addr: &str,
    method: &str,
    path: &str,
    body: &Json,
    extra: &str,
    name: &str,
) -> (u16, Option<String>, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let body = body.to_string();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\
         Content-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let raw = String::from_utf8_lossy(&raw).to_string();
    let status = raw[9..12].parse().unwrap();
    let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
    let cookie = headers.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.eq_ignore_ascii_case("set-cookie") && v.trim().starts_with(&format!("{name}=")))
            .then(|| v.trim().split(';').next().unwrap_or_default().to_owned())
    });
    (status, cookie, body.to_owned())
}

/// A human session opened with the house's code from this machine: the
/// header line that carries it.
async fn pin_session(addr: &str, pin: &str) -> String {
    let (status, cookie, body) = request_cookie(
        addr,
        "POST",
        "/api/session",
        &json!({ "pin": pin }),
        "",
        "moli_session",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    format!("Cookie: {}\r\n", cookie.unwrap())
}

async fn visibility_house(name: &str) -> (String, Hub, std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("moli-visibility-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("home.json");
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(path.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let human = format!(
        "{}X-Moli-Origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    (addr, hub, path, human)
}

#[tokio::test]
async fn visibility_is_persisted_reversible_and_announced_without_removing_the_device() {
    let (addr, hub, path, human) = visibility_house("roundtrip").await;
    std::fs::write(
        &path,
        r#"{"hidden":["other:device"],"rooms":[{"name":"Salon"}],"future":{"keep":true}}"#,
    )
    .unwrap();
    let mut events = hub.subscribe();
    let (status, mut dashboard) = live(&addr, "/api/events", "").await;
    assert_eq!(status, 200);
    assert_eq!(dashboard.next().await.0, "snapshot");
    for (hidden, expected) in [
        (true, json!(["other:device", "fake:lamp"])),
        (true, json!(["other:device", "fake:lamp"])),
        (false, json!(["other:device"])),
        (false, json!(["other:device"])),
    ] {
        let (status, body) = request_with(
            &addr,
            "PUT",
            "/api/devices/fake%3Alamp/visibility",
            Some(&json!({"hidden": hidden})),
            &human,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            serde_json::from_str::<Json>(&body).unwrap(),
            json!({"hidden": hidden})
        );
        let saved: Json = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved,
            json!({"hidden": expected, "rooms":[{"name":"Salon"}], "future":{"keep":true}})
        );
        let entry = serde_json::to_value(&hub.journal(1)[0]).unwrap();
        assert_eq!(
            entry["action"],
            json!({"kind":"visibility", "device":"fake:lamp", "hidden":hidden})
        );
        assert_eq!(entry["origin"], "ui");
        assert_eq!(entry["outcome"]["result"], "ok");
        let mut notified = false;
        while let Ok(event) = events.try_recv() {
            notified |= serde_json::to_value(event).unwrap()["type"] == "layout_changed";
        }
        assert!(
            notified,
            "other dashboards must reload their layout after a successful save"
        );
        assert_eq!(dashboard.next().await.1["type"], "journal");
        assert_eq!(
            dashboard.next().await,
            ("event".into(), json!({"type":"layout_changed"}))
        );
        assert!(hub.device(&"fake:lamp".into()).is_some());
        assert_eq!(
            hub.state(&"fake:lamp/state".into()).unwrap().value,
            Value::Bool(false)
        );
    }
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn visibility_requires_a_human_dashboard_and_rejects_invalid_input() {
    let (addr, hub, path, human) = visibility_house("validation").await;
    let body = json!({"hidden":true});
    for headers in [
        "",
        "X-Moli-Origin: ui\r\n",
        human.split("X-Moli-Origin").next().unwrap(),
    ] {
        let (status, _) = request_with(
            &addr,
            "PUT",
            "/api/devices/fake:lamp/visibility",
            Some(&body),
            headers,
        )
        .await;
        assert_eq!(status, 403, "a cookie and the UI origin are both needed");
    }
    for malformed in [
        json!({}),
        json!({"hidden":null}),
        json!({"hidden":"true"}),
        json!({"hidden":true,"extra":false}),
    ] {
        let (status, _) = request_with(
            &addr,
            "PUT",
            "/api/devices/fake:lamp/visibility",
            Some(&malformed),
            &human,
        )
        .await;
        assert_eq!(status, 422);
    }
    let (status, _) = request_with(
        &addr,
        "PUT",
        "/api/devices/missing:lamp/visibility",
        Some(&body),
        &human,
    )
    .await;
    assert_eq!(status, 404);
    for id in ["x".repeat(257), "fake%00lamp".into()] {
        let (status, _) = request_with(
            &addr,
            "PUT",
            &format!("/api/devices/{id}/visibility"),
            Some(&body),
            &human,
        )
        .await;
        assert_eq!(status, 422);
    }
    let (status, _) = request_with(
        &addr,
        "PUT",
        "/api/devices/fake:lamp/visibility",
        Some(&json!({"hidden":true,"extra":"x".repeat(2048)})),
        &human,
    )
    .await;
    assert_eq!(status, 413);
    assert!(!path.exists(), "refused requests never write the layout");
    assert!(hub.device(&"fake:lamp".into()).is_some());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn visibility_preserves_invalid_layouts_and_does_not_announce_failed_writes() {
    let (addr, hub, path, human) = visibility_house("broken-file").await;
    for original in ["{broken", r#"{"hidden":{}}"#, "[]"] {
        std::fs::write(&path, original).unwrap();
        let mut events = hub.subscribe();
        let (status, _) = request_with(
            &addr,
            "PUT",
            "/api/devices/fake:lamp/visibility",
            Some(&json!({"hidden":true})),
            &human,
        )
        .await;
        assert_eq!(status, 500);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        while let Ok(event) = events.try_recv() {
            assert_ne!(
                serde_json::to_value(event).unwrap()["type"],
                "layout_changed"
            );
        }
        let entry = serde_json::to_value(&hub.journal(1)[0]).unwrap();
        assert_eq!(entry["action"]["kind"], "visibility");
        assert_eq!(entry["outcome"]["result"], "err");
    }
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn visibility_is_not_a_guests_setting_even_with_the_house_code() {
    let house = guest_house("visibility-guest", |_| {}).await;
    let (status, session, _) = request_cookie(
        &house.addr,
        "POST",
        "/api/session",
        &json!({"pin":"482915"}),
        &house.guest,
        "moli_session",
    )
    .await;
    assert_eq!(status, 200);
    let guest = house
        .guest
        .replace("Cookie: ", &format!("Cookie: {}; ", session.unwrap()));
    let (status, body) = request_with(&house.addr, "GET", "/api/session", None, &guest).await;
    assert_eq!(status, 200);
    assert_eq!(serde_json::from_str::<Json>(&body).unwrap()["human"], true);
    let (status, _) = request_with(
        &house.addr,
        "PUT",
        "/api/devices/fake:lamp/visibility",
        Some(&json!({"hidden":true})),
        &guest,
    )
    .await;
    assert_eq!(status, 403);
    assert!(!house.dir.join("home.json").exists());
    std::fs::remove_dir_all(house.dir).unwrap();
}

#[tokio::test]
async fn visibility_needs_a_persistent_layout_location() {
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let human = format!(
        "{}X-Moli-Origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let (status, _) = request_with(
        &addr,
        "PUT",
        "/api/devices/fake:lamp/visibility",
        Some(&json!({"hidden":true})),
        &human,
    )
    .await;
    assert_eq!(status, 503);
    assert!(hub.device(&"fake:lamp".into()).is_some());
}

/// What the satellites heard: switched on and listened to by a person only,
/// never by any device of the house.
#[tokio::test]
async fn only_a_person_records_and_hears_the_satellites() {
    let dir = std::env::temp_dir().join(format!("moli-http-recordings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let hub = lamp_hub().await;
    let moli = moli_assistant::Assistant::new(
        hub.clone(),
        None,
        None,
        None,
        moli_assistant::Config::default(),
    )
    .unwrap();
    moli.open_recordings(dir.join("recordings"));
    let name = format!("{}-7.wav", moli_core::now_ms());
    std::fs::write(dir.join("recordings").join(&name), b"RIFF....WAVE").unwrap();
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        assistant: Some(moli.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let heard = format!("/api/assistant/recordings/{name}");
    let on = json!({ "days": 7 });
    let ui = "x-moli-origin: ui\r\n";

    // The household's dashboard without the code: nothing heard, nothing on.
    let (status, body) = request_with(&addr, "GET", &heard, None, ui).await;
    assert_eq!(status, 403, "{body}");
    let (status, body) =
        request_with(&addr, "PUT", "/api/assistant/recording", Some(&on), ui).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(moli.recording_until(), None);

    // A person (the code): both.
    let pin = pin_session(&addr, "482915").await;
    let (status, body) = request_with(&addr, "GET", &heard, None, &pin).await;
    assert_eq!(status, 200);
    assert!(body.starts_with("RIFF"));
    let (status, body) =
        request_with(&addr, "PUT", "/api/assistant/recording", Some(&on), &pin).await;
    assert_eq!(status, 200, "{body}");
    assert!(moli.recording_until().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A phone, as the phones driver describes one: where it is, and a point
/// to notify it.
struct Phone;

impl Driver for Phone {
    fn kind(&self) -> &'static str {
        "phones"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("p1");
            let spec = |key: &str, kind: Kind, write: bool| PointSpec {
                key: key.into(),
                label: key.into(),
                kind,
                access: Access {
                    read: !write,
                    write,
                },
                unit: None,
                semantic: Semantic::Other,
            };
            let number = Kind::Numeric {
                min: None,
                max: None,
                step: None,
            };
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "phone".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![
                    spec("latitude", number, false),
                    spec("push", Kind::Text, true),
                ],
            });
            ctx.set_state(&id, "latitude", Value::Float(48.85));
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

/// A house with a code and a store: a lamp in the guest room
/// (`fake:lamp`), one in the living room (`salon:lamp`), a phone labelled in
/// the guest room too (`tel:p1`, whose whereabouts are nobody else's), and a
/// guest of the guest room signed in from the Internet.
struct GuestHouse {
    addr: String,
    hub: Hub,
    dir: std::path::PathBuf,
    /// The owner's session (the house's code, from this machine).
    pin: String,
    /// The guest's headers: from the Internet, its session.
    guest: String,
    drivers: Vec<(CancellationToken, tokio::task::JoinHandle<()>)>,
}

const GUEST_ROOM: &str = "Chambre d'amis";

async fn guest_house(name: &str, more: impl FnOnce(&mut moli_api::Options)) -> GuestHouse {
    use moli_runtime::LabelPatch;
    let dir = std::env::temp_dir().join(format!("moli-http-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let hub = Hub::new(HubOptions {
        secrets: Some((
            dir.join("secrets.enc"),
            moli_runtime::MasterKey::generate().unwrap(),
        )),
        ..HubOptions::default()
    })
    .unwrap();
    let drivers: [(&str, Arc<dyn Driver>); 3] = [
        ("fake", Arc::new(Lamp)),
        ("salon", Arc::new(Lamp)),
        ("tel", Arc::new(Phone)),
    ];
    let mut running = Vec::new();
    for (instance, driver) in drivers {
        let cancel = CancellationToken::new();
        let task = spawn_driver(&hub, InstanceId::from(instance), driver, cancel.clone());
        running.push((cancel, task));
    }
    for _ in 0..200 {
        if hub.stats().drivers_running == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    for (device, room) in [
        ("fake:lamp", GUEST_ROOM),
        ("salon:lamp", "Salon"),
        ("tel:p1", GUEST_ROOM),
    ] {
        let room = LabelPatch {
            name: None,
            room: Some(room.into()),
        };
        hub.set_label(&device.into(), room, moli_core::Origin::Ui, None)
            .await
            .unwrap();
    }
    let mut options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(dir.join("home.json")),
        ..moli_api::Options::default()
    };
    more(&mut options);
    let addr = serve(&hub, &options).await;
    // The house's code proves the owner while nobody is one.
    let pin = pin_session(&addr, "482915").await;
    let invited = json!({ "name": "Invité", "role": "guest", "rooms": [GUEST_ROOM] });
    let (status, body) = request_with(&addr, "POST", "/api/people", Some(&invited), &pin).await;
    assert_eq!(status, 201, "{body}");
    let (status, body) = request_with(&addr, "POST", "/api/people/invite/invite", None, &pin).await;
    assert_eq!(status, 200, "{body}");
    let code = serde_json::from_str::<Json>(&body).unwrap()["code"].clone();
    let outside = "X-Forwarded-For: 203.0.113.9\r\n";
    let (status, cookie, body) = request_cookie(
        &addr,
        "POST",
        "/api/invitation",
        &json!({ "code": code, "password": "une valise bleue" }),
        outside,
        "moli_person",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let guest = format!(
        "{outside}Cookie: {}\r\nx-moli-origin: ui\r\n",
        cookie.unwrap()
    );
    GuestHouse {
        addr,
        hub,
        dir,
        pin,
        guest,
        drivers: running,
    }
}

/// The ids of a snapshot's devices, sorted.
fn device_ids(snapshot: &Json) -> Vec<String> {
    let mut ids: Vec<String> = snapshot["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

/// A guest reads what is in its rooms, commands it, and nothing else of the
/// house: not the other rooms, not anyone's whereabouts, not the house's
/// settings, its energy, its journal or its assistant.
#[tokio::test]
async fn a_guest_reads_and_commands_its_rooms_only() {
    let store_dir = std::env::temp_dir().join(format!("moli-http-guest-h-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store_dir);
    let store = Arc::new(moli_history::Store::open(&store_dir.join("h.db")).unwrap());
    let now = moli_core::now_ms();
    store
        .insert(
            &[
                ("fake:lamp/state".into(), Value::Bool(true), now - 60_000),
                ("salon:lamp/state".into(), Value::Bool(true), now - 60_000),
                ("tel:p1/latitude".into(), Value::Float(48.85), now - 60_000),
            ],
            false,
        )
        .unwrap();
    let house = guest_house("guest-reads", |options| {
        options.history = Some(moli_history::History::from_store(store));
    })
    .await;
    let (addr, guest) = (&house.addr, &house.guest);
    let zone = json!([{ "id": "travail", "name": "Travail", "latitude": 48.0, "longitude": 2.0, "radius": 200.0 }]);
    let (status, body) = request_with(addr, "PUT", "/api/zones", Some(&zone), &house.pin).await;
    assert_eq!(status, 200, "{body}");
    let member = json!({ "name": "Sam", "role": "member" });
    let (status, body) = request_with(addr, "POST", "/api/people", Some(&member), &house.pin).await;
    assert_eq!(status, 201, "{body}");

    // The household sees the house; the guest, its room's lamp only.
    let (_, body) = request(addr, "GET", "/api/devices", None).await;
    assert_eq!(
        device_ids(&serde_json::from_str(&body).unwrap()),
        ["fake:lamp", "salon:lamp", "tel:p1"]
    );
    let (status, body) = request_with(addr, "GET", "/api/devices", None, guest).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        device_ids(&serde_json::from_str(&body).unwrap()),
        ["fake:lamp"]
    );
    for (path, expected) in [
        ("/api/devices/fake:lamp", 200),
        ("/api/devices/salon:lamp", 403),
        ("/api/devices/tel:p1", 403),
        ("/api/history?point=fake:lamp/state", 200),
        ("/api/history?point=salon:lamp/state", 403),
        ("/api/history?point=tel:p1/latitude", 403),
        ("/api/history?point=tel:p1", 403),
    ] {
        let (status, body) = request_with(addr, "GET", path, None, guest).await;
        assert_eq!(status, expected, "{path}: {body}");
    }

    // Itself among the people, and no place.
    let (status, body) = request_with(addr, "GET", "/api/people", None, guest).await;
    assert_eq!(status, 200, "{body}");
    let people: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(people["people"].as_array().unwrap().len(), 1, "{body}");
    assert_eq!(people["people"][0]["id"], "invite");
    assert_eq!(people["zones"], json!([]));

    // Nothing of the house's settings, energy, journal or assistant.
    for path in [
        "/api/journal",
        "/api/assistant",
        "/api/assistant/exchanges",
        "/api/machines/machines:pc",
        "/api/energy",
        "/api/energy/series?step=day",
        "/api/bench",
        "/api/system",
        "/api/automations",
        "/api/mobile/phones",
        "/api/devices/fake:lamp/snapshot",
    ] {
        let (status, body) = request_with(addr, "GET", path, None, guest).await;
        assert_eq!(status, 403, "{path}: {body}");
    }
    let (status, _) = request_with(addr, "PUT", "/api/zones", Some(&zone), guest).await;
    assert_eq!(status, 403);
    // Its dashboard still opens: the session, the layout, the plan, the sky.
    for path in ["/api/session", "/api/health", "/api/home", "/api/plan"] {
        let (status, body) = request_with(addr, "GET", path, None, guest).await;
        assert_eq!(status, 200, "{path}: {body}");
    }
    // (Not built here, or no position: not refused all the same.)
    for path in ["/", "/api/weather/forecast"] {
        let (status, body) = request_with(addr, "GET", path, None, guest).await;
        assert_ne!(status, 403, "{path}: {body}");
    }

    // It commands its room, nothing else.
    for (point, value, expected) in [
        ("fake:lamp/state", json!(true), 200),
        ("salon:lamp/state", json!(true), 403),
        ("tel:p1/push", json!("Bonjour"), 403),
    ] {
        let order = json!({ "point": point, "value": value });
        let (status, body) = request_with(addr, "POST", "/api/command", Some(&order), guest).await;
        assert_eq!(status, expected, "{point}: {body}");
    }
    assert_eq!(
        house.hub.state(&"salon:lamp/state".into()).unwrap().value,
        Value::Bool(false)
    );
    let _ = std::fs::remove_dir_all(&house.dir);
    let _ = std::fs::remove_dir_all(&store_dir);
}

/// Groups (`grp:`): one of the guest room's lamp and a lamp in no room,
/// and one of the guest room's lamp alone.
struct GuestGroups;

impl Driver for GuestGroups {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let loose = ctx.device_id("loose");
            let lamp = moli_core::DeviceId::from("fake:lamp");
            for (id, members) in [
                (loose.clone(), Vec::new()),
                (ctx.device_id("mixed"), vec![lamp.clone(), loose.clone()]),
                (ctx.device_id("room"), vec![lamp.clone()]),
            ] {
                ctx.upsert_device(Device {
                    id: id.clone(),
                    instance: ctx.instance().clone(),
                    native_name: id.to_string().into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: None,
                    members,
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

/// A guest commands a group of its room's lamps, never one that also
/// reaches a lamp in no room (#413).
#[tokio::test]
async fn a_guest_never_reaches_beyond_its_rooms_through_a_group() {
    let house = guest_house("guest-groups", |_| {}).await;
    let cancel = CancellationToken::new();
    let _task = spawn_driver(
        &house.hub,
        InstanceId::from("grp"),
        Arc::new(GuestGroups),
        cancel.clone(),
    );
    for _ in 0..200 {
        if house.hub.stats().drivers_running == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (addr, guest) = (&house.addr, &house.guest);
    let (status, body) = request_with(addr, "GET", "/api/devices", None, guest).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        device_ids(&serde_json::from_str(&body).unwrap()),
        ["fake:lamp", "grp:room"]
    );
    for (point, expected) in [("grp:room/state", 200), ("grp:mixed/state", 403)] {
        let order = json!({ "point": point, "value": true });
        let (status, body) = request_with(addr, "POST", "/api/command", Some(&order), guest).await;
        assert_eq!(status, expected, "{point}: {body}");
    }
    assert_eq!(
        house.hub.state(&"grp:loose/state".into()).unwrap().value,
        Value::Bool(false)
    );
    cancel.cancel();
    let _ = std::fs::remove_dir_all(&house.dir);
}

/// The house's own cards (home.json `cards`, #343): served bounded, and to
/// a guest without what it does not see, never naming it.
#[tokio::test]
async fn a_guest_sees_a_house_card_without_what_it_cannot_see() {
    let house = guest_house("guest-cards", |_| {}).await;
    let card = json!({ "cards": [{
        "id": "entree", "title": "Entrée", "icon": "gate",
        "rows": [
            [{ "point": "fake:lamp/state", "name": "Lampe invité" },
             { "point": "salon:lamp/state", "name": "Lampe du salon" }],
            [{ "device": "parti:1", "name": "Disparu" }]
        ]
    }]});
    std::fs::write(house.dir.join("home.json"), card.to_string()).unwrap();
    let (status, body) = request_with(&house.addr, "GET", "/api/home", None, &house.guest).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Lampe invité"), "{body}");
    assert!(
        !body.contains("Lampe du salon"),
        "a room the guest has not: not named"
    );
    assert!(
        !body.contains("Disparu"),
        "lost or hidden: the guest cannot tell"
    );
    let (status, body) = request_with(&house.addr, "GET", "/api/home", None, &house.pin).await;
    assert_eq!(status, 200, "{body}");
    let home: Json = serde_json::from_str(&body).unwrap();
    let rows = &home["cards"][0]["rows"];
    assert_eq!(
        rows[0].as_array().unwrap().len(),
        2,
        "the house sees it all"
    );
    assert_eq!(rows[1][0]["missing"], true, "a lost device: unavailable");
    for (cancel, _) in &house.drivers {
        cancel.cancel();
    }
    let _ = std::fs::remove_dir_all(&house.dir);
}

/// A live stream kept open: the connection, and what was read of it.
struct Live {
    stream: tokio::net::TcpStream,
    read: Vec<u8>,
}

/// Opens a live stream; its status and the stream.
async fn live(addr: &str, path: &str, extra: &str) -> (u16, Live) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head =
        format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\n{extra}\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut live = Live {
        stream,
        read: Vec::new(),
    };
    let end = loop {
        if let Some(end) = live.read.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
        live.more().await;
    };
    let status = String::from_utf8_lossy(&live.read[9..12]).parse().unwrap();
    live.read.drain(..end + 4);
    (status, live)
}

impl Live {
    async fn more(&mut self) {
        let mut chunk = vec![0u8; 16 * 1024];
        let n = tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut chunk))
            .await
            .expect("nothing came within 5 s")
            .unwrap();
        assert!(n > 0, "the stream ended");
        self.read.extend_from_slice(&chunk[..n]);
    }

    /// Reads on until `text` came.
    async fn until(&mut self, text: &str) {
        while !String::from_utf8_lossy(&self.read).contains(text) {
            self.more().await;
        }
    }

    /// The next event: its name and its data (pings, which carry nothing,
    /// are skipped).
    async fn next(&mut self) -> (String, Json) {
        loop {
            let text = match std::str::from_utf8(&self.read) {
                Ok(text) => text,
                Err(e) => std::str::from_utf8(&self.read[..e.valid_up_to()]).unwrap(),
            };
            if let Some(start) = text.find("event: ping\n")
                && text.find("event: ") == Some(start)
                && let Some(end) = text[start..].find("\n\n")
            {
                self.read.drain(..start + end + 2);
                continue;
            }
            if let Some(start) = text.find("event: ") {
                let rest = &text[start + 7..];
                if let Some((name, rest)) = rest.split_once('\n')
                    && let Some(data) = rest.strip_prefix("data: ")
                    && let Some(end) = data.find('\n')
                {
                    let event = (name.to_owned(), serde_json::from_str(&data[..end]).unwrap());
                    let used = text.len() - data.len() + end + 1;
                    self.read.drain(..used);
                    return event;
                }
            }
            self.more().await;
        }
    }
}

#[tokio::test]
async fn mascot_appearance_is_persisted_and_sent_after_the_snapshot() {
    const PATH: &str = "/api/assistant/mascot";
    let dir = std::env::temp_dir().join(format!("moli-mascot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prefs_file = dir.join("assistant.json");
    std::fs::write(
        &prefs_file,
        br#"{"voice":"nova","style":"doux","pace":"normal"}"#,
    )
    .unwrap();
    let hub = Hub::new(HubOptions::default()).unwrap();
    let assistant = mascot_assistant(&hub);
    assistant.load_voice_prefs(prefs_file.clone());
    let addr = serve(
        &hub,
        &moli_api::Options {
            assistant: Some(assistant.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let (status, body) = request(&addr, "GET", PATH, None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap(),
        json!({"outfit":"classic","accent":"amber"})
    );
    let patch = json!({"outfit":"christmas"});
    let (_, mut household) = live(&addr, "/api/events", "").await;
    assert_eq!(household.next().await.0, "snapshot");
    assert_eq!(
        household.next().await,
        (
            "event".into(),
            json!({"type":"mascot_appearance","outfit":"classic","accent":"amber"})
        )
    );
    let (status, body) = request(&addr, "PUT", PATH, Some(&patch)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        household.next().await,
        (
            "event".into(),
            json!({"type":"mascot_appearance","outfit":"christmas","accent":"amber"})
        )
    );
    assistant
        .set_voice_prefs(Some("sage"), None, None)
        .await
        .unwrap();
    let stored: Json = serde_json::from_slice(&std::fs::read(&prefs_file).unwrap()).unwrap();
    assert_eq!(stored["voice"], "sage");
    assert_eq!(stored["style"], "doux");
    assert_eq!(stored["pace"], "normal");
    let restarted = mascot_assistant(&hub);
    restarted.load_voice_prefs(prefs_file);
    assert_eq!(restarted.settings()["voice"], "sage");
    let restarted_addr = serve(
        &hub,
        &moli_api::Options {
            assistant: Some(restarted),
            ..moli_api::Options::default()
        },
    )
    .await;
    let (_, mut household) = live(&restarted_addr, "/api/events", "").await;
    assert_eq!(household.next().await.0, "snapshot");
    assert_eq!(
        household.next().await,
        (
            "event".into(),
            json!({"type":"mascot_appearance","outfit":"christmas","accent":"amber"})
        )
    );
    for patch in [
        json!({"outfit":"summer"}),
        json!({"color":"rose"}),
        json!({"accent":null}),
        json!(["classic", "amber"]),
    ] {
        let (status, body) = request(&addr, "PUT", PATH, Some(&patch)).await;
        assert_eq!(status, 422, "{patch}: {body}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn mascot_assistant(hub: &Hub) -> moli_assistant::Assistant {
    moli_assistant::Assistant::new(
        hub.clone(),
        None,
        None,
        None,
        serde_json::from_value(json!({})).unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn mascot_actions_are_validated_throttled_and_never_replayed() {
    let hub = Hub::new(HubOptions::default()).unwrap();
    let assistant = mascot_assistant(&hub);
    let addr = serve(
        &hub,
        &moli_api::Options {
            assistant: Some(assistant),
            ..moli_api::Options::default()
        },
    )
    .await;
    let (_, mut stream) = live(&addr, "/api/events", "").await;
    assert_eq!(stream.next().await.0, "snapshot");
    assert_eq!(stream.next().await.1["type"], "mascot_appearance");
    let path = "/api/assistant/mascot/action";
    for patch in [
        json!({"action":"fly"}),
        json!({"action":"wave", "url":"https://example.com"}),
        json!(["wave"]),
    ] {
        assert_eq!(request(&addr, "POST", path, Some(&patch)).await.0, 422);
    }
    let action = json!({"action":"flip"});
    let mut raw = hub.subscribe();
    assert_eq!(request(&addr, "POST", path, Some(&action)).await.0, 204);
    let (kind, event) = stream.next().await;
    assert_eq!(kind, "event");
    assert_eq!(event["type"], "mascot_action");
    assert_eq!(event["action"], "flip");
    assert!(!event["id"].as_str().unwrap().is_empty());
    assert!(event["ts"].as_u64().unwrap().abs_diff(moli_core::now_ms()) < 5_000);
    assert_eq!(event.as_object().unwrap().len(), 4);
    assert_eq!(request(&addr, "POST", path, Some(&action)).await.0, 429);
    assert_eq!(
        serde_json::to_value(raw.try_recv().unwrap()).unwrap(),
        event
    );
    assert!(raw.try_recv().is_err());
    drop(stream);
    let (_, mut stream) = live(&addr, "/api/events", "Last-Event-ID: previous\r\n").await;
    let (kind, snapshot) = stream.next().await;
    assert_eq!(kind, "snapshot");
    assert!(snapshot.get("mascot_action").is_none());
    assert_eq!(stream.next().await.1["type"], "mascot_appearance");
    hub.mascot_appearance_changed(moli_core::MascotAppearance::default());
    assert_eq!(stream.next().await.1["type"], "mascot_appearance");
}

#[tokio::test]
async fn guests_cannot_access_the_mascot() {
    const PATH: &str = "/api/assistant/mascot";
    let house = guest_house("mascot-guest", |_| {}).await;
    for (method, path, body) in [
        ("GET", PATH, None),
        ("PUT", PATH, Some(json!({"accent":"mint"}))),
        (
            "POST",
            "/api/assistant/mascot/action",
            Some(json!({"action":"flip"})),
        ),
    ] {
        assert_eq!(
            request_with(&house.addr, method, path, body.as_ref(), &house.guest)
                .await
                .0,
            403
        );
    }
    let (status, mut guest) = live(&house.addr, "/api/events", &house.guest).await;
    assert_eq!(status, 200);
    assert_eq!(guest.next().await.0, "snapshot");
    house
        .hub
        .mascot_appearance_changed(moli_core::MascotAppearance::default());
    house
        .hub
        .mascot_action("opaque".into(), moli_core::MascotAction::Wave);
    house
        .hub
        .command(
            &"fake:lamp/state".into(),
            Value::Bool(true),
            moli_core::Origin::Ui,
            None,
        )
        .await
        .unwrap();
    assert_eq!(guest.next().await.1["type"], "state");
    let _ = std::fs::remove_dir_all(&house.dir);
}

/// The live stream pings right after its snapshot: a page learns at once
/// that this hub pings, and may then take its silence for a dead link.
#[tokio::test]
async fn the_live_stream_pings_after_its_snapshot() {
    let (addr, _hub) = server().await;
    let (status, mut live) = live(&addr, "/api/events", "").await;
    assert_eq!(status, 200);
    live.until("event: ping\n").await;
    let text = String::from_utf8_lossy(&live.read);
    let snapshot = text.find("event: snapshot\n").expect("a snapshot first");
    assert!(snapshot < text.find("event: ping\n").unwrap());
}

/// The live stream of a guest: its rooms' devices and changes, never the
/// house's journal; a device moved into its room comes with a new snapshot.
#[tokio::test]
async fn a_guest_follows_its_rooms_only_live() {
    use moli_core::Origin;
    let house = guest_house("guest-live", |_| {}).await;
    let (status, mut guest) = live(&house.addr, "/api/events", &house.guest).await;
    assert_eq!(status, 200);
    let (name, snapshot) = guest.next().await;
    assert_eq!(name, "snapshot");
    assert_eq!(device_ids(&snapshot), ["fake:lamp"]);
    let (_, mut household) = live(&house.addr, "/api/events", "").await;
    assert_eq!(household.next().await.0, "snapshot");

    // The living room, then the guest room, twice: each order journaled.
    for (point, on) in [
        ("salon:lamp/state", true),
        ("fake:lamp/state", true),
        ("fake:lamp/state", false),
    ] {
        house
            .hub
            .command(&point.into(), Value::Bool(on), Origin::Ui, None)
            .await
            .unwrap();
    }
    let (_, first) = household.next().await;
    assert_eq!(first["point"], "salon:lamp/state", "{first}");
    for on in [true, false] {
        let (name, event) = guest.next().await;
        assert_eq!(name, "event");
        assert_eq!(
            (&event["type"], &event["point"], &event["value"]),
            (&json!("state"), &json!("fake:lamp/state"), &json!(on)),
            "{event}"
        );
    }

    // The living room's lamp moved into the guest room: now the guest's.
    let room = moli_runtime::LabelPatch {
        name: None,
        room: Some(GUEST_ROOM.into()),
    };
    house
        .hub
        .set_label(&"salon:lamp".into(), room, Origin::Ui, None)
        .await
        .unwrap();
    let (name, snapshot) = guest.next().await;
    assert_eq!(name, "snapshot");
    assert_eq!(device_ids(&snapshot), ["fake:lamp", "salon:lamp"]);
    let _ = std::fs::remove_dir_all(&house.dir);
}

#[tokio::test]
async fn restored_cached_devices_are_scoped_to_the_guests_rooms_over_sse() {
    struct DormantLamp;
    impl Driver for DormantLamp {
        fn kind(&self) -> &'static str {
            "fake"
        }
        fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                ctx.cancelled().await;
                Ok(())
            })
        }
    }
    let mut house = guest_house("restored-guest", |_| {}).await;
    for (cancel, task) in house.drivers.drain(..) {
        cancel.cancel();
        task.await.unwrap();
    }
    let (status, mut guest) = live(&house.addr, "/api/events", &house.guest).await;
    assert_eq!(status, 200);
    assert_eq!(device_ids(&guest.next().await.1), ["fake:lamp"]);
    let cancel = CancellationToken::new();
    let outside = spawn_driver(
        &house.hub,
        "salon".into(),
        Arc::new(DormantLamp),
        cancel.child_token(),
    );
    let visible = spawn_driver(
        &house.hub,
        "fake".into(),
        Arc::new(DormantLamp),
        cancel.child_token(),
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let (_, event) = guest.next().await;
            assert!(
                !event.to_string().contains("salon:lamp"),
                "private cached device leaked: {event}"
            );
            if event["type"] == "device_restored" {
                assert_eq!(event["device"]["id"], "fake:lamp");
                assert_eq!(event["label"]["room"], GUEST_ROOM);
                assert_eq!(event["states"]["state"]["value"], false);
                assert_eq!(event["device"]["points"][0]["access"]["write"], false);
                break;
            }
        }
    })
    .await
    .unwrap();
    cancel.cancel();
    outside.await.unwrap();
    visible.await.unwrap();
    std::fs::remove_dir_all(house.dir).unwrap();
}

/// A phone is paired without the code (a device of the home network is the
/// household's): the house hears of each one, and from where.
#[tokio::test]
async fn pairing_a_phone_tells_the_house() {
    let phones_dir = std::env::temp_dir().join(format!("moli-http-pairing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&phones_dir);
    std::fs::create_dir_all(&phones_dir).unwrap();
    let config = moli_phones::Config {
        home_wifi: Vec::new(),
        home: None,
        radius: 150.0,
    };
    let (gateway, _driver) = moli_phones::open(config, &phones_dir).unwrap();
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        phones: Some(gateway),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let mut events = hub.subscribe();

    // The name as the pairer typed it; the house reads it as it is kept.
    let pairing = json!({ "name": " Téléphone\n  du   salon ", "platform": "android" });
    let (status, body) = request(&addr, "POST", "/api/mobile/register", Some(&pairing)).await;
    assert_eq!(status, 200, "{body}");
    let paired: Json = serde_json::from_str(&body).unwrap();
    let id = paired["id"].as_str().unwrap();
    let heard = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match events.recv().await {
                Ok(moli_core::Event::Notice { notice })
                    if notice.message.contains("Téléphone du salon") =>
                {
                    return Some(notice.message);
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                _ => {}
            }
        }
    })
    .await
    .ok()
    .flatten()
    .expect("the house hears of the phone");
    assert!(heard.contains(id), "{heard}");
    assert!(heard.contains("127.0.0.1"), "who paired it: {heard}");
    let _ = std::fs::remove_dir_all(&phones_dir);
}

/// A phone hears every notice of the house: a guest pairs none, removing
/// someone forgets theirs, and the phone of someone no longer of the house
/// (a guest whose stay is over) reports nothing and is told nothing.
#[tokio::test]
async fn a_phone_follows_its_person() {
    use moli_runtime::CommandError;
    let phones_dir = std::env::temp_dir().join(format!("moli-http-phones-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&phones_dir);
    std::fs::create_dir_all(&phones_dir).unwrap();
    let config = moli_phones::Config {
        home_wifi: Vec::new(),
        home: None,
        radius: 150.0,
    };
    let (gateway, driver) = moli_phones::open(config, &phones_dir).unwrap();
    let gate = gateway.clone();
    let house = guest_house("phones", move |options| options.phones = Some(gate)).await;
    spawn_driver(
        &house.hub,
        InstanceId::from("telephones"),
        Arc::new(driver),
        CancellationToken::new(),
    );
    let addr = &house.addr;

    // A guest pairs no phone.
    let pairing = json!({ "name": "Mon téléphone", "platform": "ios" });
    let (status, body) = request_with(
        addr,
        "POST",
        "/api/mobile/register",
        Some(&pairing),
        &house.guest,
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert!(gateway.list().is_empty());

    // Sam's phone, and the phone of a guest whose stay is over.
    for person in [
        json!({ "name": "Sam", "role": "member" }),
        json!({ "name": "Passage", "role": "guest", "expires": 1 }),
    ] {
        let (status, body) =
            request_with(addr, "POST", "/api/people", Some(&person), &house.pin).await;
        assert_eq!(status, 201, "{body}");
    }
    let sam = gateway
        .register("Téléphone de Sam", "ios", "", None, Some("sam"))
        .unwrap();
    let past = gateway
        .register("Téléphone de passage", "ios", "", None, Some("passage"))
        .unwrap();
    let report = |phone: &moli_phones::Paired| {
        (
            format!("/api/phones/{}/report", phone.id),
            format!("Authorization: Bearer {}\r\n", phone.token),
        )
    };
    let (path, bearer) = report(&sam);
    let (status, body) = request_with(addr, "POST", &path, Some(&json!({})), &bearer).await;
    assert_eq!(status, 200, "{body}");

    // The stay is over: its phone reports nothing, and is told nothing.
    let (path, bearer) = report(&past);
    let battery = json!({ "battery": 50 });
    let (status, body) = request_with(addr, "POST", &path, Some(&battery), &bearer).await;
    assert_eq!(status, 403, "{body}");
    let device = moli_core::DeviceId::from(format!("telephones:{}", past.id));
    for _ in 0..200 {
        if house.hub.device(&device).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let push = moli_core::PointId::from(format!("{device}/push"));
    let told = house
        .hub
        .command(
            &push,
            Value::Text("Bonsoir".into()),
            moli_core::Origin::Automation,
            None,
        )
        .await;
    assert_eq!(
        told,
        Err(CommandError::Driver(moli_i18n::tr(
            "pilotes.phones.hors_maison"
        )))
    );

    // Sam leaves the house: Sam's phone is forgotten, its token dead.
    let (status, body) = request_with(addr, "DELETE", "/api/people/sam", None, &house.pin).await;
    assert_eq!(status, 200, "{body}");
    assert!(
        gateway
            .list()
            .iter()
            .all(|p| p.person.as_deref() != Some("sam"))
    );
    let (path, bearer) = report(&sam);
    let (status, body) = request_with(addr, "POST", &path, Some(&json!({})), &bearer).await;
    assert_eq!(status, 401, "{body}");
    let _ = std::fs::remove_dir_all(&house.dir);
    let _ = std::fs::remove_dir_all(&phones_dir);
}

/// Live streams are counted: a caller holds a few at most, and a stream
/// that ends gives its seat back.
#[tokio::test]
async fn live_streams_are_counted() {
    let (addr, hub) = server().await;
    let mut open = Vec::new();
    for _ in 0..8 {
        let (status, live) = live(&addr, "/api/events", "").await;
        assert_eq!(status, 200);
        open.push(live);
    }
    let (status, mut refused) = live(&addr, "/api/events", "").await;
    assert_eq!(status, 503);
    refused
        .until(&moli_i18n::tr("serveur.limite.trop_de_flux"))
        .await;
    // One closed: noticed at the house's next word, its seat is back.
    drop(open.pop());
    for on in (0..100).map(|i| i % 2 == 0) {
        hub.command(
            &"fake:lamp/state".into(),
            Value::Bool(on),
            moli_core::Origin::Ui,
            None,
        )
        .await
        .unwrap();
        if live(&addr, "/api/events", "").await.0 == 200 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the seat of a closed stream never came back");
}

/// Without Cloudflare Access, an owner who has only an e-mail cannot sign in:
/// the house's code keeps managing the people (and can invite that owner).
#[tokio::test]
async fn an_owner_e_mail_without_access_leaves_the_people_to_the_code() {
    let dir = std::env::temp_dir().join(format!("moli-http-owner-mail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hub = Hub::new(HubOptions {
        secrets: Some((
            dir.join("secrets.enc"),
            moli_runtime::MasterKey::generate().unwrap(),
        )),
        ..HubOptions::default()
    })
    .unwrap();
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(dir.join("home.json")),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let pin = pin_session(&addr, "482915").await;
    let (status, body) = request_with(
        &addr,
        "POST",
        "/api/people",
        Some(&json!({ "name": "Alex", "role": "owner", "emails": ["alex@example.org"] })),
        &pin,
    )
    .await;
    assert_eq!(status, 201, "{body}");
    // Alex cannot sign in yet: the code still manages the people.
    let (status, body) = request_with(
        &addr,
        "POST",
        "/api/people",
        Some(&json!({ "name": "Sam", "role": "member" })),
        &pin,
    )
    .await;
    assert_eq!(status, 201, "{body}");
    let (status, body) = request_with(&addr, "POST", "/api/people/alex/invite", None, &pin).await;
    assert_eq!(status, 200, "the code invites the owner: {body}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Élodie, from the Internet: nothing until she is invited, then the house.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn an_invited_person_reaches_the_house_from_the_internet() {
    let dir = std::env::temp_dir().join(format!("moli-http-people-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hub = Hub::new(HubOptions {
        secrets: Some((
            dir.join("secrets.enc"),
            moli_runtime::MasterKey::generate().unwrap(),
        )),
        ..HubOptions::default()
    })
    .unwrap();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Lamp),
        CancellationToken::new(),
    );
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(dir.join("home.json")),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    // From the Internet (a relayed request is never the home network).
    let outside = "X-Forwarded-For: 203.0.113.9\r\n";

    let (status, _) = request_with(&addr, "GET", "/api/devices", None, outside).await;
    assert_eq!(status, 403, "a stranger reads nothing");
    let (status, page) = request_with(&addr, "GET", "/api/session", None, outside).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Json>(&page).unwrap()["login_required"],
        true
    );
    let (status, _) = request_with(
        &addr,
        "POST",
        "/api/session",
        Some(&json!({ "pin": "482915" })),
        outside,
    )
    .await;
    assert_eq!(status, 403, "the house's code only from the house");

    // At home, the owner (proved by the code: nobody yet) invites Élodie.
    let (status, pin, _) = request_cookie(
        &addr,
        "POST",
        "/api/session",
        &json!({ "pin": "482915" }),
        "",
        "moli_session",
    )
    .await;
    assert_eq!(status, 200);
    let pin = format!("Cookie: {}\r\n", pin.unwrap());
    let (status, body) = request_with(
        &addr,
        "POST",
        "/api/people",
        Some(&json!({ "name": "Élodie", "role": "member" })),
        &pin,
    )
    .await;
    assert_eq!(status, 201, "{body}");
    let (status, body) = request_with(&addr, "POST", "/api/people/elodie/invite", None, &pin).await;
    assert_eq!(status, 200, "{body}");
    let code = serde_json::from_str::<Json>(&body).unwrap()["code"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(dir.join("people.json").exists());
    assert!(
        !std::fs::read_to_string(dir.join("people.json"))
            .unwrap()
            .contains(&code)
    );

    // Élodie, from the Internet, with the code.
    let (status, cookie, body) = request_cookie(
        &addr,
        "POST",
        "/api/invitation",
        &json!({ "code": code, "password": "le jardin fleuri" }),
        outside,
        "moli_person",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let me = format!("{outside}Cookie: {}\r\n", cookie.unwrap());
    let (status, _) = request_with(&addr, "GET", "/api/devices", None, &me).await;
    assert_eq!(status, 200, "signed in: the house");
    let (_, session) = request_with(&addr, "GET", "/api/session", None, &me).await;
    let session: Json = serde_json::from_str(&session).unwrap();
    assert_eq!(session["person"]["id"], "elodie");
    assert_eq!(session["owner"], false);
    // No owner in this house yet: its Atelier stays open to everyone.
    assert_eq!(session["atelier"], true);
    let (status, _) = request_with(
        &addr,
        "POST",
        "/api/people",
        Some(&json!({ "name": "X", "role": "owner" })),
        &me,
    )
    .await;
    assert_eq!(status, 403, "a member manages nobody");
    let (status, _) = request_with(
        &addr,
        "POST",
        "/api/command",
        Some(&json!({ "point": "fake:lamp/state", "value": true })),
        &format!("{me}x-moli-origin: ui\r\n"),
    )
    .await;
    assert_eq!(status, 200, "and commands it");
    let journal = hub.journal(10);
    assert!(
        journal
            .iter()
            .any(|e| e.actor.as_deref() == Some("tableau de bord (Élodie)")),
        "{journal:?}"
    );
    // Her password works the next time; a wrong one does not.
    let (status, _, _) = request_cookie(
        &addr,
        "POST",
        "/api/session",
        &json!({ "login": "elodie", "password": "le jardin fleuri" }),
        outside,
        "moli_person",
    )
    .await;
    assert_eq!(status, 200);
    let (status, _, _) = request_cookie(
        &addr,
        "POST",
        "/api/session",
        &json!({ "login": "elodie", "password": "le jardin fané" }),
        outside,
        "moli_person",
    )
    .await;
    assert_eq!(status, 401);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A lamp that dims: something for an ambiance to set.
struct Dimmer;

impl Driver for Dimmer {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("dimmer");
            let point = |key: &str, kind: Kind, semantic: Semantic| PointSpec {
                key: key.into(),
                label: key.into(),
                kind,
                access: Access {
                    read: true,
                    write: true,
                },
                unit: None,
                semantic,
            };
            let level = Kind::Numeric {
                min: Some(0.0),
                max: Some(100.0),
                step: None,
            };
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "dimmer".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![
                    point("on", Kind::Binary, Semantic::OnOff),
                    point("brightness", level, Semantic::Brightness),
                ],
            });
            ctx.set_state(&id, "on", Value::Bool(false));
            ctx.ready();
            while let Some(cmd) = ctx.next_command().await {
                ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

/// Under the code everywhere (`dashboard = "pin"`), a lamp and a dimmer,
/// and Sam, a member who signed in from the Internet: the address, the hub
/// and her cookie.
async fn pin_house_with_sam(dir: &std::path::Path) -> (String, Hub, String) {
    let hub = Hub::new(HubOptions {
        secrets: Some((
            dir.join("secrets.enc"),
            moli_runtime::MasterKey::generate().unwrap(),
        )),
        guard: moli_runtime::guard::GuardPolicy {
            dashboard: moli_runtime::guard::Dashboard::Pin,
            ..moli_runtime::guard::GuardPolicy::default()
        },
        ..HubOptions::default()
    })
    .unwrap();
    for (instance, driver) in [
        ("fake", Arc::new(Lamp) as Arc<dyn Driver>),
        ("dim", Arc::new(Dimmer)),
    ] {
        spawn_driver(
            &hub,
            InstanceId::from(instance),
            driver,
            CancellationToken::new(),
        );
    }
    for _ in 0..200 {
        if hub.stats().drivers_running == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(dir.join("home.json")),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let pin = pin_session(&addr, "482915").await;
    let sam = json!({ "name": "Sam", "role": "member" });
    let (status, body) = request_with(&addr, "POST", "/api/people", Some(&sam), &pin).await;
    assert_eq!(status, 201, "{body}");
    let (status, body) = request_with(&addr, "POST", "/api/people/sam/invite", None, &pin).await;
    assert_eq!(status, 200, "{body}");
    let code = serde_json::from_str::<Json>(&body).unwrap()["code"].clone();
    let (status, cookie, body) = request_cookie(
        &addr,
        "POST",
        "/api/invitation",
        &json!({ "code": code, "password": "une valise bleue" }),
        "X-Forwarded-For: 203.0.113.9\r\n",
        "moli_person",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    (addr, hub, cookie.unwrap())
}

/// This machine and Sam ask for the same thing: two requests, each replaced
/// by its own caller's newer one only. Sam is Sam wherever she asks from
/// (this machine, then the Internet), and this machine is not Sam when she
/// asks from it. Over REST, ambiances and MCP: the caller is who the house
/// recognized, never the `actor` declared.
#[tokio::test]
async fn a_held_order_is_replaced_by_its_own_callers_only() {
    let dir = std::env::temp_dir().join(format!("moli-http-held-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (addr, hub, cookie) = pin_house_with_sam(&dir).await;
    // This machine; Sam on this machine (its address, but she is Sam); Sam away.
    let here = format!("Cookie: {cookie}\r\n");
    let away = format!("X-Forwarded-For: 203.0.113.9\r\n{here}");
    let callers = [("", true), (here.as_str(), true), (away.as_str(), false)];
    let pending = |origin: moli_core::Origin, point: &str| -> Vec<u64> {
        hub.approvals()
            .iter()
            .filter(|r| r.origin == origin && r.point.as_str() == point)
            .map(|r| r.id)
            .collect()
    };
    let newest =
        |origin: moli_core::Origin, point: &str| -> u64 { *pending(origin, point).last().unwrap() };
    let (api, mcp) = (moli_core::Origin::Api, moli_core::Origin::Mcp);

    let order =
        |value: bool| json!({ "point": "fake:lamp/state", "value": value, "actor": "same-agent" });
    let mut ids = Vec::new();
    for (who, value) in callers {
        let (status, body) =
            request_with(&addr, "POST", "/api/command", Some(&order(value)), who).await;
        assert_eq!(status, 202, "{body}");
        ids.push(newest(api, "fake:lamp/state"));
    }
    assert_eq!(
        pending(api, "fake:lamp/state"),
        [ids[0], ids[2]],
        "this machine's request stays; Sam's newer one replaced hers"
    );

    let look = json!({ "lights": ["dim:dimmer"], "ambiance": "lecture", "actor": "same-agent" });
    let mut ids = Vec::new();
    for (who, _) in callers {
        let (status, body) = request_with(&addr, "POST", "/api/ambiance", Some(&look), who).await;
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("\"held\":[{"), "{body}");
        ids.push(newest(api, "dim:dimmer/on"));
    }
    assert_eq!(pending(api, "dim:dimmer/on"), [ids[0], ids[2]]);

    let call = |value: bool| {
        rpc(
            1,
            "tools/call",
            &json!({"name": "send_command", "arguments": {"point": "fake:lamp/state", "value": value, "actor": "same-agent"}}),
        )
    };
    let mut ids = Vec::new();
    for (who, value) in callers {
        let (status, body) = request_with(&addr, "POST", "/mcp", Some(&call(value)), who).await;
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("awaiting_human_approval"), "{body}");
        ids.push(newest(mcp, "fake:lamp/state"));
    }
    assert_eq!(pending(mcp, "fake:lamp/state"), [ids[0], ids[2]]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn driver_warning_reaches_rest_and_sse_without_changing_running_status() {
    struct WarningDriver(Arc<tokio::sync::Notify>);
    impl Driver for WarningDriver {
        fn kind(&self) -> &'static str {
            "fake"
        }
        fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                ctx.ready();
                ctx.warn("Connection uses HTTP; prefer pinned HTTPS.");
                self.0.notified().await;
                ctx.clear_warning();
                ctx.cancelled().await;
                Ok(())
            })
        }
    }
    let hub = Hub::new(HubOptions::default()).unwrap();
    let clear = Arc::new(tokio::sync::Notify::new());
    let cancel = CancellationToken::new();
    let supervisor = spawn_driver(
        &hub,
        "bridge".into(),
        Arc::new(WarningDriver(clear.clone())),
        cancel.clone(),
    );
    for _ in 0..200 {
        if hub.snapshot().drivers[0].warning.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let expected = hub.snapshot().drivers[0]
        .warning
        .clone()
        .expect("driver warning");
    let addr = serve(&hub, &moli_api::Options::default()).await;
    for path in ["/api/devices", "/api/health", "/api/system"] {
        let (status, body) = request(&addr, "GET", path, None).await;
        assert_eq!(status, 200, "{body}");
        let data: Json = serde_json::from_str(&body).unwrap();
        assert_eq!(data["drivers"][0]["warning"], expected, "{path}");
        assert_eq!(data["drivers"][0]["status"]["state"], "running", "{path}");
    }
    let (status, mut events) = live(&addr, "/api/events", "").await;
    assert_eq!(status, 200);
    let (name, snapshot) = events.next().await;
    assert_eq!(name, "snapshot");
    assert_eq!(snapshot["drivers"][0]["warning"], expected);
    clear.notify_one();
    let (_, event) = events.next().await;
    assert_eq!(event["type"], "driver_status");
    assert_eq!(event["instance"], "bridge");
    assert_eq!(event["status"]["state"], "running");
    assert!(event["warning"].is_null());
    let (_, body) = request(&addr, "GET", "/api/system", None).await;
    assert!(serde_json::from_str::<Json>(&body).unwrap()["drivers"][0]["warning"].is_null());
    cancel.cancel();
    supervisor.await.unwrap();
}

#[tokio::test]
async fn airzone_onboarding_requires_a_human_before_any_probe() {
    let (addr, _) = server().await;
    for path in [
        "/api/integrations/airzone/probe",
        "/api/integrations/airzone",
    ] {
        let (status, _) = request_with(
            &addr,
            "POST",
            path,
            Some(&json!({"instance":"airzone-new","host":"127.0.0.1","port":3000})),
            "x-moli-origin: ui\r\n",
        )
        .await;
        assert_eq!(status, 403, "unauthenticated caller reached {path}");
    }
}

#[tokio::test]
async fn airzone_lifecycle_endpoints_never_expose_connections_or_accept_an_unauthenticated_change()
{
    let (addr, _) = server().await;
    for (method, path, body) in [
        ("GET", "/api/integrations/airzone", None),
        (
            "POST",
            "/api/integrations/airzone/existing/probe",
            Some(json!({"instance":"existing","host":"127.0.0.1","port":3000})),
        ),
        (
            "PUT",
            "/api/integrations/airzone/existing",
            Some(
                json!({"instance":"existing","host":"127.0.0.1","port":3000,"expected_mac":"aabbccddeeff"}),
            ),
        ),
        (
            "POST",
            "/api/integrations/airzone/existing/withdraw",
            Some(json!({})),
        ),
        (
            "POST",
            "/api/integrations/airzone/existing/mode",
            Some(json!({"read_only":false,"expected_read_only":true,"pin":"482915"})),
        ),
    ] {
        let (status, _) =
            request_with(&addr, method, path, body.as_ref(), "x-moli-origin: ui\r\n").await;
        assert_eq!(
            status, 403,
            "unauthenticated caller reached {method} {path}"
        );
    }
}

#[derive(Debug, Default)]
struct CountedAirzoneSetup(std::sync::atomic::AtomicUsize);

#[tokio::test]
async fn airzone_discovery_requires_authentication_before_searching_the_lan() {
    let (addr, _) = server().await;
    let (status, _) = request_with(
        &addr,
        "POST",
        "/api/integrations/airzone/discover",
        Some(&json!({})),
        "x-moli-origin: ui\r\n",
    )
    .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn airzone_discovery_explicitly_reports_an_unavailable_backend() {
    let hub = lamp_hub().await;
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let (status, body) = request_with(
        &addr,
        "POST",
        "/api/integrations/airzone/discover",
        Some(&json!({})),
        &human,
    )
    .await;
    assert_eq!(status, 503);
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["error"],
        "unavailable"
    );
}

#[tokio::test]
async fn airzone_discovery_refuses_browser_selected_targets_and_oversized_input() {
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let route = "/api/integrations/airzone/discover";
    for body in [
        json!({"network":"10.0.0.0/8"}),
        json!({"host":"127.0.0.1"}),
        json!({"read_only":false}),
    ] {
        assert_eq!(
            request_with(&addr, "POST", route, Some(&body), &human)
                .await
                .0,
            422
        );
    }
    assert_eq!(
        request_with(
            &addr,
            "POST",
            route,
            Some(&json!({"padding":"x".repeat(2048)})),
            &human
        )
        .await
        .0,
        413
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    let (status, body) = request_with(&addr, "POST", route, Some(&json!({})), &human).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap(),
        json!({"gateways":[],"scanned":0,"target_count":0,"incomplete":true})
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 1);
}

impl moli_api::airzone_setup::AirzoneSetup for CountedAirzoneSetup {
    fn set_mode(
        &self,
        instance: String,
        request: moli_api::airzone_setup::GatewayModeRequest,
        _actor: String,
    ) -> BoxFuture<
        '_,
        Result<moli_api::airzone_setup::GatewayModeChanged, moli_api::airzone_setup::SetupError>,
    > {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async move {
            if instance == "conflict" {
                return Err(moli_api::airzone_setup::SetupError::new("mode_conflict"));
            }
            Ok(moli_api::airzone_setup::GatewayModeChanged {
                instance,
                stored: true,
                read_only: request.read_only,
                running: true,
            })
        })
    }
    fn discover(
        &self,
    ) -> BoxFuture<
        '_,
        Result<moli_api::airzone_setup::GatewayDiscovery, moli_api::airzone_setup::SetupError>,
    > {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async {
            Ok(moli_api::airzone_setup::GatewayDiscovery {
                gateways: vec![],
                scanned: 0,
                target_count: 0,
                incomplete: true,
            })
        })
    }
    fn list(
        &self,
    ) -> BoxFuture<
        '_,
        Result<moli_api::airzone_setup::GatewayList, moli_api::airzone_setup::SetupError>,
    > {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async { Ok(moli_api::airzone_setup::GatewayList { gateways: vec![] }) })
    }
    fn probe_update(
        &self,
        _instance: String,
        request: moli_api::airzone_setup::GatewayRequest,
    ) -> BoxFuture<
        '_,
        Result<moli_api::airzone_setup::GatewayPreview, moli_api::airzone_setup::SetupError>,
    > {
        self.probe(request)
    }
    fn update(
        &self,
        _instance: String,
        request: moli_api::airzone_setup::GatewayRequest,
        actor: String,
    ) -> BoxFuture<
        '_,
        Result<moli_api::airzone_setup::GatewayInstalled, moli_api::airzone_setup::SetupError>,
    > {
        self.install(request, actor)
    }
    fn withdraw(
        &self,
        instance: String,
        _actor: String,
    ) -> BoxFuture<
        '_,
        Result<moli_api::airzone_setup::GatewayWithdrawn, moli_api::airzone_setup::SetupError>,
    > {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async move {
            Ok(moli_api::airzone_setup::GatewayWithdrawn {
                instance,
                stored: true,
                enabled: false,
                read_only: true,
            })
        })
    }
    fn probe(
        &self,
        request: moli_api::airzone_setup::GatewayRequest,
    ) -> BoxFuture<
        '_,
        Result<moli_api::airzone_setup::GatewayPreview, moli_api::airzone_setup::SetupError>,
    > {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async move {
            Ok(moli_api::airzone_setup::GatewayPreview {
                instance: request.instance,
                mac: "aabbccddeeff".into(),
                gateway_type: Some("ws_az".into()),
                api_version: None,
                firmware: Some("4.21".into()),
                systems: 1,
                zones: 1,
                incomplete: false,
                read_only: true,
            })
        })
    }
    fn install(
        &self,
        request: moli_api::airzone_setup::GatewayRequest,
        _actor: String,
    ) -> BoxFuture<
        '_,
        Result<moli_api::airzone_setup::GatewayInstalled, moli_api::airzone_setup::SetupError>,
    > {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async move {
            Ok(moli_api::airzone_setup::GatewayInstalled {
                instance: request.instance,
                stored: true,
                read_only: true,
                already_installed: false,
            })
        })
    }
}

#[tokio::test]
async fn airzone_routes_bind_authentication_bounded_typed_input_and_rate_budget() {
    use std::sync::atomic::Ordering;
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let body = json!({"instance":"airzone-new","host":"127.0.0.1","port":3000,"expected_mac":"aabbccddeeff"});
    let probe = "/api/integrations/airzone/probe";
    let install = "/api/integrations/airzone";
    assert_eq!(
        request_with(&addr, "POST", probe, Some(&body), "x-moli-origin: ui\r\n")
            .await
            .0,
        403
    );
    let pin = pin_session(&addr, "482915").await;
    assert_eq!(
        request_with(&addr, "POST", probe, Some(&body), &pin)
            .await
            .0,
        403
    );
    let human = format!("{pin}x-moli-origin: ui\r\n");
    let mut invalid = body.clone();
    invalid["unexpected_option"] = json!(false);
    assert_eq!(
        request_with(&addr, "POST", install, Some(&invalid), &human)
            .await
            .0,
        422
    );
    invalid = body.clone();
    invalid["host"] = json!("a".repeat(3000));
    assert_eq!(
        request_with(&addr, "POST", probe, Some(&invalid), &human)
            .await
            .0,
        413
    );
    assert_eq!(
        setup.0.load(Ordering::Relaxed),
        0,
        "refused requests must never reach the network service"
    );
    let (status, reply) = request_with(&addr, "POST", probe, Some(&body), &human).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(
        serde_json::from_str::<Json>(&reply).unwrap()["read_only"],
        true
    );
    let (status, reply) = request_with(&addr, "POST", install, Some(&body), &human).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(
        serde_json::from_str::<Json>(&reply).unwrap()["stored"],
        true
    );
    assert_eq!(
        request_with(&addr, "POST", probe, Some(&body), &human)
            .await
            .0,
        429
    );
    assert_eq!(setup.0.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn airzone_existing_gateways_share_the_installation_rate_budget() {
    use std::sync::atomic::Ordering;
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let body = json!({"instance":"existing","host":"192.168.77.2","port":3000,"expected_mac":"aabbccddeeff"});
    let routes = [
        ("POST", "/api/integrations/airzone/probe"),
        ("POST", "/api/integrations/airzone/existing/probe"),
        ("PUT", "/api/integrations/airzone/existing"),
    ];
    for (method, path) in routes.into_iter().cycle().take(6) {
        assert_eq!(
            request_with(&addr, method, path, Some(&body), &human)
                .await
                .0,
            200
        );
    }
    for (method, path) in routes {
        assert_eq!(
            request_with(&addr, method, path, Some(&body), &human)
                .await
                .0,
            429
        );
    }
    assert_eq!(
        setup.0.load(Ordering::Relaxed),
        6,
        "limited requests never reach a gateway"
    );
    assert_eq!(
        request_with(&addr, "GET", "/api/integrations/airzone", None, &human)
            .await
            .0,
        200
    );
}

#[tokio::test]
async fn airzone_lifecycle_routes_require_ui_origin_and_reject_untyped_or_mismatched_changes() {
    for (method, path, body) in [
        (
            "POST",
            "/api/integrations/airzone/discover",
            Some(json!({})),
        ),
        ("GET", "/api/integrations/airzone", None),
        (
            "POST",
            "/api/integrations/airzone/existing/probe",
            Some(json!({"instance":"existing","host":"127.0.0.1","port":3000})),
        ),
        (
            "PUT",
            "/api/integrations/airzone/existing",
            Some(
                json!({"instance":"existing","host":"127.0.0.1","port":3000,"expected_mac":"aabbccddeeff"}),
            ),
        ),
        (
            "POST",
            "/api/integrations/airzone/existing/withdraw",
            Some(json!({})),
        ),
        (
            "POST",
            "/api/integrations/airzone/existing/mode",
            Some(json!({"read_only":false,"expected_read_only":true,"pin":"482915"})),
        ),
    ] {
        let hub = lamp_hub().await;
        let setup = Arc::new(CountedAirzoneSetup::default());
        let addr = serve(
            &hub,
            &moli_api::Options {
                ui_pin: Some(moli_api::UiPin::new("482915")),
                airzone_setup: Some(setup.clone()),
                ..moli_api::Options::default()
            },
        )
        .await;
        let pin = pin_session(&addr, "482915").await;
        assert_eq!(
            request_with(&addr, method, path, body.as_ref(), &pin)
                .await
                .0,
            403
        );
        let human = format!("{pin}x-moli-origin: ui\r\n");
        if let Some(body) = &body {
            let mut invalid = body.clone();
            invalid["unexpected_option"] = json!(false);
            assert_eq!(
                request_with(&addr, method, path, Some(&invalid), &human)
                    .await
                    .0,
                422
            );
        }
        assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);
        let (status, response) = request_with(&addr, method, path, body.as_ref(), &human).await;
        assert_eq!(status, 200, "{method} {path}: {response}");
        assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let (status, response) = request_with(
        &addr,
        "PUT",
        "/api/integrations/airzone/existing",
        Some(&json!({"instance":"different","host":"127.0.0.1","port":3000})),
        &human,
    )
    .await;
    assert_eq!(status, 422);
    assert_eq!(
        serde_json::from_str::<Json>(&response).unwrap()["error"],
        "instance_mismatch"
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[tokio::test]
async fn airzone_onboarding_is_never_available_to_a_guest_even_with_the_house_code() {
    let setup = Arc::new(CountedAirzoneSetup::default());
    let service = setup.clone();
    let house = guest_house("airzone-guest", move |options| {
        options.airzone_setup = Some(service);
    })
    .await;
    let (status, session, _) = request_cookie(
        &house.addr,
        "POST",
        "/api/session",
        &json!({"pin":"482915"}),
        &house.guest,
        "moli_session",
    )
    .await;
    assert_eq!(status, 200);
    let guest = house
        .guest
        .replace("Cookie: ", &format!("Cookie: {}; ", session.unwrap()));
    for (method, path) in [
        ("POST", "/api/integrations/airzone/discover"),
        ("POST", "/api/integrations/airzone/probe"),
        ("POST", "/api/integrations/airzone"),
        ("GET", "/api/integrations/airzone"),
        ("POST", "/api/integrations/airzone/existing/probe"),
        ("PUT", "/api/integrations/airzone/existing"),
        ("POST", "/api/integrations/airzone/existing/withdraw"),
        ("POST", "/api/integrations/airzone/existing/mode"),
    ] {
        assert_eq!(
            request_with(
                &house.addr,
                method,
                path,
                Some(&json!({"instance":"airzone-new","host":"127.0.0.1","port":3000})),
                &guest
            )
            .await
            .0,
            403
        );
    }
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    std::fs::remove_dir_all(house.dir).unwrap();
}

/// The house's price of a kWh: changed by a person (the code), never typed
/// in cents, counted from now on, and journaled with what it was.
#[tokio::test]
async fn only_a_person_changes_the_price_of_a_kwh_and_it_is_journaled() {
    let dir = std::env::temp_dir().join(format!("moli-http-price-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let hub = lamp_hub().await;
    let config: moli_energy::Config = serde_json::from_value(json!({
        "meter": [{ "id": "plug", "name": "Plug", "point": "fake:lamp/power", "role": "appliance", "integrate": true }]
    }))
    .unwrap();
    let (energy, _task) = moli_energy::Energy::start(
        &hub,
        &dir.join("energy.db"),
        config,
        CancellationToken::new(),
    )
    .unwrap();
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        energy: Some(energy.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let ui = "x-moli-origin: ui\r\n";
    let price = |p: f64| json!({ "price": p });

    // The household's dashboard without the code: refused.
    let (status, body) =
        request_with(&addr, "PUT", "/api/energy/price", Some(&price(0.2319)), ui).await;
    assert_eq!(status, 403, "{body}");
    assert!(energy.house_prices().is_empty());

    // A person: a price in cents is refused, a price per kWh is kept.
    let pin = pin_session(&addr, "482915").await;
    let (status, body) =
        request_with(&addr, "PUT", "/api/energy/price", Some(&price(23.19)), &pin).await;
    assert_eq!(status, 422, "{body}");
    let (status, body) = request_with(
        &addr,
        "PUT",
        "/api/energy/price",
        Some(&price(0.2287)),
        &pin,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    // Price periods are keyed by milliseconds; this assertion needs two
    // distinct periods rather than two replacements of the same instant.
    let first_since = energy.house_prices()[0].since;
    tokio::time::timeout(Duration::from_secs(1), async {
        while moli_core::now_ms() <= first_since {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("clock did not advance to a new price period");
    let (status, body) = request_with(
        &addr,
        "PUT",
        "/api/energy/price",
        Some(&price(0.2319)),
        &pin,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let answer: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(answer["before"], json!(0.2287));

    let (_, body) = request(&addr, "GET", "/api/energy", None).await;
    let summary: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(summary["house_price"], json!(0.2319));
    assert_eq!(summary["price_now"], json!(0.2319));
    assert_eq!(summary["house_prices"].as_array().map(Vec::len), Some(2));

    let changes: Vec<(Json, Json)> = hub
        .journal(50)
        .iter()
        .filter_map(|e| match &e.action {
            moli_core::Action::Setting { name, from, to } if name == "energy.price" => {
                assert_eq!(e.origin, moli_core::Origin::Ui);
                Some((json!(from), json!(to)))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        changes,
        vec![(json!(0.2287), json!(0.2319)), (Json::Null, json!(0.2287))],
        "newest first"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The house's list of prices, edited at once (a past price, one corrected,
/// one removed): by a person only, never in cents, kept in order, journaled.
#[tokio::test]
async fn only_a_person_edits_the_list_of_prices_and_it_is_kept_in_order() {
    let dir = std::env::temp_dir().join(format!("moli-http-prices-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let hub = lamp_hub().await;
    let config: moli_energy::Config = serde_json::from_value(json!({
        "meter": [{ "id": "plug", "name": "Plug", "point": "fake:lamp/power", "role": "appliance", "integrate": true }]
    }))
    .unwrap();
    let (energy, _task) = moli_energy::Energy::start(
        &hub,
        &dir.join("energy.db"),
        config,
        CancellationToken::new(),
    )
    .unwrap();
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        energy: Some(energy.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let ui = "x-moli-origin: ui\r\n";
    // 1 Aug 2023 and 1 Feb 2024, given newest first.
    let list = json!({ "prices": [
        { "since": 1_706_742_000_000_u64, "price": 0.2516 },
        { "since": 1_690_840_800_000_u64, "price": 0.2276 },
    ] });

    let (status, body) = request_with(&addr, "PUT", "/api/energy/prices", Some(&list), ui).await;
    assert_eq!(status, 403, "{body}");
    assert!(energy.house_prices().is_empty());

    let pin = pin_session(&addr, "482915").await;
    let cents = json!({ "prices": [{ "since": 1_690_840_800_000_u64, "price": 22.76 }] });
    let (status, body) = request_with(&addr, "PUT", "/api/energy/prices", Some(&cents), &pin).await;
    assert_eq!(status, 422, "{body}");
    let twice = json!({ "prices": [
        { "since": 1_690_840_800_000_u64, "price": 0.2276 },
        { "since": 1_690_840_800_000_u64, "price": 0.2516 },
    ] });
    let (status, body) = request_with(&addr, "PUT", "/api/energy/prices", Some(&twice), &pin).await;
    assert_eq!(status, 422, "{body}");

    let (status, body) = request_with(&addr, "PUT", "/api/energy/prices", Some(&list), &pin).await;
    assert_eq!(status, 200, "{body}");
    let answer: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(
        answer["prices"],
        json!([
            { "since": 1_690_840_800_000_u64, "price": 0.2276 },
            { "since": 1_706_742_000_000_u64, "price": 0.2516 },
        ]),
        "oldest first"
    );
    let (_, body) = request(&addr, "GET", "/api/energy", None).await;
    let summary: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(summary["house_price"], json!(0.2516));

    // An empty list would take every cost away: refused, nothing changes.
    let (status, body) = request_with(
        &addr,
        "PUT",
        "/api/energy/prices",
        Some(&json!({ "prices": [] })),
        &pin,
    )
    .await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(energy.house_prices().len(), 2);
    // A field the list does not have: refused.
    let odd = json!({ "prices": [{ "since": 1_690_840_800_000_u64, "price": 0.2276, "tva": 20 }] });
    let (status, body) = request_with(&addr, "PUT", "/api/energy/prices", Some(&odd), &pin).await;
    assert_eq!(status, 422, "{body}");

    // One price taken out: the journal keeps the list as it was.
    let one = json!({ "prices": [{ "since": 1_690_840_800_000_u64, "price": 0.2276 }] });
    let (status, body) = request_with(&addr, "PUT", "/api/energy/prices", Some(&one), &pin).await;
    assert_eq!(status, 200, "{body}");
    let edits: Vec<(Option<moli_core::Value>, moli_core::Value)> = hub
        .journal(50)
        .iter()
        .filter_map(|e| match &e.action {
            moli_core::Action::Setting { name, from, to } if name == "energy.prices" => {
                Some((from.clone(), to.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(edits.len(), 2);
    let text = |v: &moli_core::Value| match v {
        moli_core::Value::Text(t) => serde_json::from_str::<Json>(t).unwrap(),
        other => panic!("{other:?}"),
    };
    let removal = edits
        .iter()
        .find(|(_, to)| text(to).as_array().unwrap().len() == 1)
        .unwrap();
    assert_eq!(
        text(removal.0.as_ref().unwrap()).as_array().unwrap().len(),
        2,
        "the list before"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn live_dashboards_learn_a_new_drivers_kind_before_its_devices() {
    let (addr, hub) = server().await;
    let (_, mut first) = live(&addr, "/api/events", "").await;
    let (_, mut second) = live(&addr, "/api/events", "").await;
    first.next().await;
    second.next().await;
    let cancel = CancellationToken::new();
    let task = spawn_driver(&hub, "new-driver".into(), Arc::new(Lamp), cancel.clone());
    for stream in [&mut first, &mut second] {
        let (_, event) = stream.next().await;
        assert_eq!(event["type"], "driver_registered");
        assert_eq!(event["instance"], "new-driver");
        assert_eq!(event["kind"], "fake");
        assert_eq!(event["integration"], "fake");
    }
    cancel.cancel();
    task.await.unwrap();
}

#[tokio::test]
async fn airzone_mode_changes_require_exact_booleans_and_bound_the_request() {
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let route = "/api/integrations/airzone/existing/mode";
    for body in [
        json!({}),
        json!({"read_only":false}),
        json!({"read_only":"false","expected_read_only":true}),
        json!({"read_only":false,"expected_read_only":null}),
    ] {
        assert_eq!(
            request_with(&addr, "POST", route, Some(&body), &human)
                .await
                .0,
            422
        );
    }
    assert_eq!(
        request_with(
            &addr,
            "POST",
            route,
            Some(&json!({"read_only":false,"expected_read_only":true,"padding":"x".repeat(2048)})),
            &human
        )
        .await
        .0,
        413
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    let (status, body) = request_with(
        &addr,
        "POST",
        route,
        Some(&json!({"read_only":false,"expected_read_only":true,"pin":"482915"})),
        &human,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap(),
        json!({"instance":"existing","stored":true,"read_only":false,"running":true})
    );
    assert_eq!(
        request_with(
            &addr,
            "POST",
            route,
            Some(&json!({"read_only":true,"expected_read_only":false})),
            &human
        )
        .await
        .0,
        429
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[tokio::test]
async fn airzone_mode_revocation_and_stale_mode_errors_are_explicit() {
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let body = json!({"read_only":true,"expected_read_only":false});
    let (status, result) = request_with(
        &addr,
        "POST",
        "/api/integrations/airzone/existing/mode",
        Some(&body),
        &human,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Json>(&result).unwrap()["read_only"],
        true
    );
    let (status, result) = request_with(
        &addr,
        "POST",
        "/api/integrations/airzone/conflict/mode",
        Some(&body),
        &human,
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(
        serde_json::from_str::<Json>(&result).unwrap()["error"],
        "mode_conflict"
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 2);
}

/// A camera with live video only: it answers an offer with an echo of it.
struct LiveCam;

#[derive(Debug)]
struct Echo;

impl moli_runtime::media::LiveSource for Echo {
    fn answer(
        &self,
        offer: String,
        viewer: Option<std::net::IpAddr>,
    ) -> BoxFuture<'_, anyhow::Result<String>> {
        // The viewer's address (this test's client, on this machine) comes along.
        let to = viewer.map_or_else(|| "nobody".to_owned(), |ip| ip.to_string());
        Box::pin(async move {
            Ok(format!(
                "{}a=viewer:{to}\r\n",
                offer.replace("offer", "answer")
            ))
        })
    }
}

impl Driver for LiveCam {
    fn kind(&self) -> &'static str {
        "livecam"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("printer");
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "printer".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: Vec::new(),
            });
            ctx.provide_live(&id, Arc::new(Echo));
            ctx.ready();
            while ctx.next_command().await.is_some() {}
            Ok(())
        })
    }
}

/// Live video: the browser's offer reaches the device, its answer comes
/// back; a device without live video, or something else than an offer, is
/// refused.
#[tokio::test]
async fn a_live_offer_reaches_the_device_and_its_answer_comes_back() {
    let hub = lamp_hub().await;
    spawn_driver(
        &hub,
        InstanceId::from("cam"),
        Arc::new(LiveCam),
        CancellationToken::new(),
    );
    for _ in 0..200 {
        if hub.stats().drivers_running == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let addr = serve(&hub, &moli_api::Options::default()).await;
    let offer = json!({ "sdp": "v=0\r\ns=offer\r\n" });

    let (_, body) = request(&addr, "GET", "/api/devices/cam:printer", None).await;
    let view: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(view["live"], json!(true), "{body}");

    let (status, body) =
        request(&addr, "POST", "/api/devices/cam:printer/live", Some(&offer)).await;
    assert_eq!(status, 200, "{body}");
    let answer: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(
        answer["sdp"],
        json!("v=0\r\ns=answer\r\na=viewer:127.0.0.1\r\n")
    );

    let (status, body) = request(&addr, "POST", "/api/devices/fake:lamp/live", Some(&offer)).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = request(
        &addr,
        "POST",
        "/api/devices/cam:printer/live",
        Some(&json!({ "sdp": "hello" })),
    )
    .await;
    assert_eq!(status, 400, "{body}");
}

#[tokio::test]
async fn airzone_control_requires_a_fresh_code_in_the_request_not_only_a_session() {
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let session = pin_session(&addr, "482915").await;
    let human = format!("{session}x-moli-origin: ui\r\n");
    let route = "/api/integrations/airzone/existing/mode";
    for (body, status) in [
        (json!({"read_only":false,"expected_read_only":true}), 403),
        (
            json!({"read_only":false,"expected_read_only":true,"pin":"000000"}),
            401,
        ),
    ] {
        assert_eq!(
            request_with(&addr, "POST", route, Some(&body), &human)
                .await
                .0,
            status
        );
        assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    }
    let enabling = json!({"read_only":false,"expected_read_only":true,"pin":"482915"});
    assert_eq!(
        request_with(&addr, "POST", route, Some(&enabling), &session)
            .await
            .0,
        403
    );
    let (status, body) = request_with(&addr, "POST", route, Some(&enabling), &human).await;
    assert_eq!(status, 200, "{body}");
    assert!(!body.contains("482915"));
    assert_eq!(
        request_with(
            &addr,
            "POST",
            route,
            Some(&json!({"read_only":true,"expected_read_only":false})),
            &human
        )
        .await
        .0,
        200
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[tokio::test]
async fn airzone_control_denies_non_owners_even_with_the_code_but_allows_revocation() {
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            access: Some(serde_json::from_value(json!({"team":"example", "aud":"test-audience", "owners":["owner@example.org"]})).unwrap()),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let route = "/api/integrations/airzone/existing/mode";
    assert_eq!(
        request_with(
            &addr,
            "POST",
            route,
            Some(&json!({"read_only":false,"expected_read_only":true,"pin":"482915"})),
            &human
        )
        .await
        .0,
        403
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(
        request_with(
            &addr,
            "POST",
            route,
            Some(&json!({"read_only":true,"expected_read_only":false})),
            &human
        )
        .await
        .0,
        200
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[tokio::test]
async fn airzone_fresh_code_attempts_share_the_session_lockout() {
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedAirzoneSetup::default());
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            airzone_setup: Some(setup.clone()),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let route = "/api/integrations/airzone/existing/mode";
    for _ in 0..5 {
        assert_eq!(
            request_with(
                &addr,
                "POST",
                route,
                Some(&json!({"read_only":false,"expected_read_only":true,"pin":"000000"})),
                &human
            )
            .await
            .0,
            401
        );
    }
    assert_eq!(
        request_with(
            &addr,
            "POST",
            "/api/session",
            Some(&json!({"pin":"482915"})),
            ""
        )
        .await
        .0,
        429
    );
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);
}

// ---- garde-fous du MCP (D103 à D105) ----------------------------------------------

/// The tools that only read (scope `lire`), and those that write, without
/// the pantry's (absent from a house without `[pantry]`).
const MCP_READS: [&str; 19] = [
    "system_status",
    "list_devices",
    "get_device",
    "camera_snapshot",
    "get_journal",
    "history",
    "energy",
    "list_automations",
    "get_automation",
    "test_automation",
    "history_sql",
    "list_rooms",
    "list_ambiances",
    "list_people",
    "list_catalogue",
    "check_profile",
    "list_changes",
    "list_cards",
    "list_calendar_events",
];
const MCP_WRITES: [&str; 12] = [
    "send_command",
    "apply_ambiance",
    "set_label",
    "rename_room",
    "save_automation_draft",
    "approve_automation",
    "decide_request",
    "undo_change",
    "undo_session",
    "save_card",
    "delete_card",
    "propose_calendar_event",
];

/// `tools/list` on `path`: each tool's name and annotations.
async fn mcp_tools(addr: &str, path: &str) -> Vec<(String, Json)> {
    let (status, body) = request(addr, "POST", path, Some(&rpc(1, "tools/list", &json!({})))).await;
    assert_eq!(status, 200, "{body}");
    let body: Json = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
    body["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools: {body}"))
        .iter()
        .map(|t| {
            (
                t["name"].as_str().unwrap().to_owned(),
                t["annotations"].clone(),
            )
        })
        .collect()
}

/// D103: a tool switched off in `[mcp] disabled_tools` is neither listed nor
/// callable; with nothing switched off, the same tool is there.
#[tokio::test]
async fn mcp_tool_switched_off_by_the_house_is_gone() {
    let hub = lamp_hub().await;
    let open = serve(&hub, &moli_api::Options::default()).await;
    let names: Vec<String> = mcp_tools(&open, "/mcp")
        .await
        .into_iter()
        .map(|t| t.0)
        .collect();
    assert!(names.iter().any(|n| n == "camera_snapshot"), "{names:?}");
    assert!(names.iter().any(|n| n == "send_command"), "{names:?}");

    let closed = serve(
        &hub,
        &moli_api::Options {
            mcp_disabled_tools: vec!["camera_snapshot".into(), "send_command".into()],
            ..moli_api::Options::default()
        },
    )
    .await;
    let names: Vec<String> = mcp_tools(&closed, "/mcp")
        .await
        .into_iter()
        .map(|t| t.0)
        .collect();
    assert!(!names.iter().any(|n| n == "camera_snapshot"), "{names:?}");
    assert!(!names.iter().any(|n| n == "send_command"), "{names:?}");
    assert!(names.iter().any(|n| n == "list_devices"), "{names:?}");
    // Switched off on the read-only route too.
    let names: Vec<String> = mcp_tools(&closed, "/mcp/readonly")
        .await
        .into_iter()
        .map(|t| t.0)
        .collect();
    assert!(!names.iter().any(|n| n == "camera_snapshot"), "{names:?}");

    // Called anyway: refused, and the lamp did not move.
    let call = rpc(
        2,
        "tools/call",
        &json!({"name": "send_command", "arguments": {"point": "fake:lamp/state", "value": true, "actor": "test-agent"}}),
    );
    let (_, body) = request(&closed, "POST", "/mcp", Some(&call)).await;
    assert!(body.contains("tool not found"), "{body}");
    assert_ne!(
        hub.state(&"fake:lamp/state".into()).map(|s| s.value),
        Some(Value::Bool(true))
    );
    assert!(hub.journal(10).is_empty(), "{:?}", hub.journal(10));
}

/// D104: `/mcp/readonly` lists the reads only and refuses a write on the
/// server's side; the same write on `/mcp` goes through.
#[tokio::test]
async fn mcp_readonly_route_refuses_every_write() {
    let (addr, hub) = server().await;
    let names: Vec<String> = mcp_tools(&addr, "/mcp/readonly")
        .await
        .into_iter()
        .map(|t| t.0)
        .collect();
    for read in MCP_READS {
        assert!(names.iter().any(|n| n == read), "missing {read}: {names:?}");
    }
    for write in MCP_WRITES {
        assert!(
            !names.iter().any(|n| n == write),
            "{write} offered: {names:?}"
        );
    }
    assert_eq!(names.len(), MCP_READS.len(), "{names:?}");

    let call = |id: u64, name: &str, arguments: Json| {
        rpc(
            id,
            "tools/call",
            &json!({ "name": name, "arguments": arguments }),
        )
    };
    for (id, name, arguments) in [
        (
            2,
            "send_command",
            json!({"point": "fake:lamp/state", "value": true, "actor": "test-agent"}),
        ),
        (
            3,
            "set_label",
            json!({"device_id": "fake:lamp", "name": "Renommée", "actor": "test-agent"}),
        ),
        (
            4,
            "save_automation_draft",
            json!({"automation": {}, "actor": "test-agent"}),
        ),
        (7, "approve_automation", json!({"id": "soir"})),
        (8, "decide_request", json!({"id": 1, "approve": true})),
    ] {
        let (_, body) = request(
            &addr,
            "POST",
            "/mcp/readonly",
            Some(&call(id, name, arguments)),
        )
        .await;
        assert!(body.contains("tool not found"), "{name}: {body}");
    }
    assert_ne!(
        hub.state(&"fake:lamp/state".into()).map(|s| s.value),
        Some(Value::Bool(true))
    );
    assert!(hub.journal(10).is_empty(), "{:?}", hub.journal(10));

    // A read goes through there.
    let (_, body) = request(
        &addr,
        "POST",
        "/mcp/readonly",
        Some(&call(5, "get_device", json!({"device_id": "fake:lamp"}))),
    )
    .await;
    assert!(
        body.contains("fake:lamp") && !body.contains("\"error\""),
        "{body}"
    );

    // The same order on /mcp: done.
    let (status, body) = request(
        &addr,
        "POST",
        "/mcp",
        Some(&call(
            6,
            "send_command",
            json!({"point": "fake:lamp/state", "value": true, "actor": "test-agent"}),
        )),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        hub.state(&"fake:lamp/state".into()).unwrap().value,
        Value::Bool(true)
    );
}

/// D105: each tool says what it does to the client, tool by tool.
#[tokio::test]
async fn mcp_tools_carry_their_annotations() {
    let (addr, _hub) = server().await;
    let tools = mcp_tools(&addr, "/mcp").await;
    assert_eq!(tools.len(), MCP_READS.len() + MCP_WRITES.len(), "{tools:?}");
    for (name, a) in &tools {
        let read_only = a["readOnlyHint"].as_bool();
        if MCP_READS.contains(&name.as_str()) {
            assert_eq!(read_only, Some(true), "{name}: {a}");
        } else {
            assert_ne!(read_only, Some(true), "{name} is a write: {a}");
        }
    }
    let of = |name: &str| tools.iter().find(|t| t.0 == name).unwrap().1.clone();
    assert_eq!(of("set_label")["destructiveHint"], json!(false));
    assert_eq!(of("save_automation_draft")["destructiveHint"], json!(false));
    assert_eq!(of("send_command")["openWorldHint"], json!(true));
}

/// Counts what reached the backend: a refused caller must reach nothing.
#[derive(Debug, Default)]
struct CountedDeviceSetup(std::sync::atomic::AtomicUsize);

impl moli_api::device_setup::DeviceSetup for CountedDeviceSetup {
    fn probe(
        &self,
        _request: moli_api::device_setup::DeviceProbe,
    ) -> BoxFuture<
        '_,
        Result<moli_api::device_setup::DevicePreview, moli_api::device_setup::SetupError>,
    > {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async {
            Ok(moli_api::device_setup::DevicePreview {
                status: "silent",
                ..Default::default()
            })
        })
    }
    fn install(
        &self,
        _request: moli_api::device_setup::DeviceInstall,
        _actor: String,
    ) -> BoxFuture<
        '_,
        Result<moli_api::device_setup::DeviceInstalled, moli_api::device_setup::SetupError>,
    > {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(async { Err(moli_api::device_setup::SetupError::new("silent")) })
    }
}

#[tokio::test]
async fn only_a_person_adds_a_device_never_an_agent_nor_the_tablet_without_its_code() {
    let hub = lamp_hub().await;
    let setup = Arc::new(CountedDeviceSetup::default());
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        device_setup: Some(setup.clone()),
        ..moli_api::Options::default()
    };
    let probe = json!({"host":"192.168.50.40"});
    let install = json!({"host":"192.168.50.40","identity":"abc","name":"Lampe"});
    let routes = [
        ("/api/integrations/devices/probe", &probe),
        ("/api/integrations/devices", &install),
    ];
    let addr = serve(&hub, &options).await;
    for (who, headers) in [
        // An agent through the API (`Api`), and one that says it is MCP.
        ("agent", ""),
        ("mcp", "x-moli-origin: mcp\r\n"),
        // The household's dashboard without the code (`Household`).
        ("tablet", "x-moli-origin: ui\r\n"),
    ] {
        for (route, body) in routes {
            let (status, body) = request_with(&addr, "POST", route, Some(body), headers).await;
            assert_eq!(status, 403, "{who} reached {route}: {body}");
        }
    }
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 0);

    // A person with the house's code reaches the backend. Another server:
    // the refusals above spent these routes' budget (six per 10 s).
    let addr = serve(&hub, &options).await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    // The fake backend: nobody answers the probe (200, `silent`), nor the addition (502).
    for ((route, body), expected) in routes.into_iter().zip([200, 502]) {
        let (status, body) = request_with(&addr, "POST", route, Some(body), &human).await;
        assert_eq!(status, expected, "{route}: {body}");
        assert!(body.contains("silent"), "{route}: {body}");
    }
    assert_eq!(setup.0.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn the_household_reads_the_calendars_ahead_and_a_guest_does_not() {
    let data =
        std::env::temp_dir().join(format!("moli-http-calendar-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(data.join("calendars")).unwrap();
    std::fs::write(
        data.join("calendars/conges.ics"),
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Congés\r\n\
         DTSTART;VALUE=DATE:20990302\r\nDTEND;VALUE=DATE:20990307\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    let declared = |id: &str, quiet: bool| moli_calendar::CalendarConfig {
        id: id.into(),
        name: id.into(),
        file: Some(format!("calendars/{id}.ics")),
        quiet,
        online: false,
        color: None,
        person: None,
    };
    let mut online = declared("famille", false);
    online.online = true;
    online.file = None;
    let config = moli_calendar::Config {
        timezone: "Europe/Paris".into(),
        alsace_moselle: false,
        calendars: vec![declared("conges", false), declared("absent", true), online],
        school_holidays_quiet: false,
    };
    let calendar = Arc::new(moli_calendar::Calendar::new(config, &data).unwrap());
    let house = guest_house("calendars", |options| {
        options.calendars = vec![(InstanceId::from("calendrier"), calendar)];
    })
    .await;

    let (status, body) = request(&house.addr, "GET", "/api/calendars", None).await;
    assert_eq!(status, 200, "{body}");
    let ahead: Json = serde_json::from_str(&body).unwrap();
    assert!(ahead["today"].is_string() && ahead["until"].is_string());
    let calendars = ahead["calendars"].as_array().unwrap();
    assert_eq!(calendars.len(), 3);
    assert_eq!(calendars[0]["instance"], "calendrier");
    assert_eq!(calendars[0]["id"], "conges");
    assert_eq!(calendars[0]["read"], true);
    // 2099: beyond the twelve months, so not listed.
    assert_eq!(calendars[0]["events"], json!([]));
    assert_eq!(calendars[1]["read"], false);
    assert_eq!(calendars[1]["quiet"], true);
    assert!(calendars[1]["problem"].is_string());
    // Some public holiday always falls within twelve months.
    assert!(!ahead["holidays"].as_array().unwrap().is_empty());

    let (status, _) = request_with(&house.addr, "GET", "/api/calendars", None, &house.guest).await;
    assert_eq!(status, 403, "a guest does not read the house's calendars");

    // The calendar page: the days asked for, at their hours.
    let (status, body) = request(
        &house.addr,
        "GET",
        "/api/agenda?from=2099-03-01&days=7",
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let agenda: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (agenda["from"].as_str(), agenda["to"].as_str()),
        (Some("2099-03-01"), Some("2099-03-08"))
    );
    let events = agenda["events"].as_array().unwrap();
    assert_eq!(events.len(), 1, "{body}");
    assert_eq!(events[0]["name"], "Congés");
    assert_eq!(events[0]["calendar"], "conges");
    assert_eq!(events[0]["all_day"], true);
    assert_eq!(
        (events[0]["start"].as_str(), events[0]["end"].as_str()),
        (Some("2099-03-02"), Some("2099-03-07"))
    );
    assert_eq!(
        agenda["calendars"][2]["address"], false,
        "no address given yet"
    );
    let (status, _) = request(&house.addr, "GET", "/api/agenda?from=demain", None).await;
    assert_eq!(status, 400);
    let (status, _) = request_with(&house.addr, "GET", "/api/agenda", None, &house.guest).await;
    assert_eq!(status, 403, "a guest does not read the agenda");

    // Its address: only a person gives it, only for an online calendar, and it is never sent back.
    let address = json!({ "instance": "calendrier", "id": "famille", "url": "webcal://calendar.example.org/private-1234/basic.ics" });
    let (status, _) = request(&house.addr, "PUT", "/api/calendars/online", Some(&address)).await;
    assert_eq!(status, 403, "an agent does not give an address");
    let human = format!(
        "{}x-moli-origin: ui
",
        pin_session(&house.addr, "482915").await
    );
    let (status, body) = request_with(
        &house.addr,
        "PUT",
        "/api/calendars/online",
        Some(&address),
        &human,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let wrong = json!({ "instance": "calendrier", "id": "conges", "url": "https://calendar.example.org/a.ics" });
    let (status, _) = request_with(
        &house.addr,
        "PUT",
        "/api/calendars/online",
        Some(&wrong),
        &human,
    )
    .await;
    assert_eq!(status, 404, "a calendar read from a file has no address");
    let bad =
        json!({ "instance": "calendrier", "id": "famille", "url": "calendrier de la famille" });
    let (status, _) = request_with(
        &house.addr,
        "PUT",
        "/api/calendars/online",
        Some(&bad),
        &human,
    )
    .await;
    assert_eq!(status, 422);
    let (status, body) = request(&house.addr, "GET", "/api/agenda?from=2099-03-01", None).await;
    assert_eq!(status, 200);
    assert!(
        !body.contains("private-1234"),
        "the address is never sent back"
    );
    let agenda: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(agenda["calendars"][2]["address"], true);
    let _ = std::fs::remove_dir_all(&data);
}

#[tokio::test]
async fn a_brick_is_switched_by_a_person_for_the_whole_house() {
    let (addr, hub, path, human) = visibility_house("bricks").await;
    std::fs::write(&path, r#"{"rooms":[{"name":"Salon"}]}"#).unwrap();
    for headers in ["", "X-Moli-Origin: ui\r\n"] {
        let (status, _) = request_with(
            &addr,
            "PUT",
            "/api/bricks/plan",
            Some(&json!({"on": false})),
            headers,
        )
        .await;
        assert_eq!(status, 403, "a person on the dashboard only");
    }
    let mut events = hub.subscribe();
    let (status, body) = request_with(
        &addr,
        "PUT",
        "/api/bricks/plan",
        Some(&json!({"on": false})),
        &human,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let saved: Json = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        saved,
        json!({"rooms":[{"name":"Salon"}], "bricks":{"off":["plan"]}})
    );
    let mut notified = false;
    while let Ok(event) = events.try_recv() {
        notified |= serde_json::to_value(event).unwrap()["type"] == "layout_changed";
    }
    assert!(notified, "the other screens reload the layout");
    let (status, body) = request_with(&addr, "GET", "/api/home", None, &human).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["bricks"],
        json!({"off":["plan"]})
    );
    let (status, _) = request_with(
        &addr,
        "PUT",
        "/api/bricks/plan",
        Some(&json!({"on": true})),
        &human,
    )
    .await;
    assert_eq!(status, 200);
    let saved: Json = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["bricks"], json!({"off":[]}));
    for (id, change) in [
        ("Plan", json!({"on": true})),
        ("a%20b", json!({"on": true})),
        ("plan", json!({"on": "yes"})),
        ("plan", json!({"on": true, "extra": 1})),
    ] {
        let (status, _) = request_with(
            &addr,
            "PUT",
            &format!("/api/bricks/{id}"),
            Some(&change),
            &human,
        )
        .await;
        assert_eq!(status, 422, "{id} {change}");
    }
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[allow(clippy::too_many_lines)] // one block per gate, PIN and redaction assertion
#[tokio::test]
async fn tesla_setup_requires_owner_and_a_fresh_code_in_the_request_not_only_a_session() {
    let hub = tesla_hub().await;
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            ..moli_api::Options::default()
        },
    )
    .await;
    let base = "/api/integrations/tesla/t1";

    // No session: the gate refuses even a declared UI origin, on all three
    // routes.
    assert_eq!(
        request_with(&addr, "GET", base, None, "x-moli-origin: ui\r\n")
            .await
            .0,
        403
    );
    assert_eq!(
        request_with(
            &addr,
            "POST",
            &format!("{base}/sign-in"),
            Some(&json!({"code":"abc","pin":"482915"})),
            "x-moli-origin: ui\r\n"
        )
        .await
        .0,
        403
    );
    assert_eq!(
        request_with(
            &addr,
            "POST",
            &format!("{base}/sign-out"),
            Some(&json!({"pin":"482915"})),
            "x-moli-origin: ui\r\n"
        )
        .await
        .0,
        403
    );

    let session = pin_session(&addr, "482915").await;
    let human = format!("{session}x-moli-origin: ui\r\n");

    // Owner session, read-only: the tesla driver is running, so the status
    // route answers 200 with the account's status point (waiting for a
    // sign-in) and the (empty) sign-in URL.
    let (status, body) = request_with(&addr, "GET", base, None, &human).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["status"],
        "sign_in"
    );

    // A non-tesla instance (the lamp driver's): the status route has no
    // account device to read, and the two write routes must refuse at the
    // kind gate — before any PIN budget is spent — because the redacted
    // command may only ever reach a tesla-kind driver.
    let (status, body) =
        request_with(&addr, "GET", "/api/integrations/tesla/fake", None, &human).await;
    assert_eq!(status, 503, "{body}");
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["error"],
        "driver_not_running"
    );
    for (path, payload) in [
        (
            "/api/integrations/tesla/fake/sign-in",
            json!({"code":"abc","pin":"482915"}),
        ),
        (
            "/api/integrations/tesla/fake/sign-out",
            json!({"pin":"482915"}),
        ),
    ] {
        let (status, body) = request_with(&addr, "POST", path, Some(&payload), &human).await;
        assert_eq!(status, 503, "{path}: {body}");
        assert_eq!(
            serde_json::from_str::<Json>(&body).unwrap()["error"],
            "driver_not_running",
            "{path}: the kind gate must fire before any PIN budget is spent"
        );
    }

    // Write without a fresh PIN in the body: refused before touching the
    // driver.
    let (status, body) = request_with(
        &addr,
        "POST",
        &format!("{base}/sign-in"),
        Some(&json!({"code":"abc"})),
        &human,
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["error"],
        "pin_required"
    );

    // Wrong PIN: 401.
    let (status, body) = request_with(
        &addr,
        "POST",
        &format!("{base}/sign-in"),
        Some(&json!({"code":"abc","pin":"000000"})),
        &human,
    )
    .await;
    assert_eq!(status, 401, "{body}");
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["error"],
        "invalid_pin"
    );

    // Empty code: 422.
    let (status, body) = request_with(
        &addr,
        "POST",
        &format!("{base}/sign-in"),
        Some(&json!({"code":"   ","pin":"482915"})),
        &human,
    )
    .await;
    assert_eq!(status, 422, "{body}");

    // Owner + fresh PIN: the pasted address reaches the driver redacted —
    // the 200 proves the command completed on the live driver, the driver
    // echo proves the real value arrived, and the journal entry must carry
    // a null value, never the pasted code.
    let pasted = "https://auth.tesla.com/authorize?code=SECRET-PASTED-CODE&state=xyz";
    let (status, body) = request_with(
        &addr,
        "POST",
        &format!("{base}/sign-in"),
        Some(&json!({"code": pasted, "pin": "482915"})),
        &human,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(
        !body.contains("SECRET-PASTED-CODE"),
        "the pasted code must never leak in the response: {body}"
    );
    // The driver really received the address: the fake driver echoes the
    // command value into the state of the `sign_in` point.
    let account = DeviceId::new(&InstanceId::from("t1"), "account");
    let sign_in_point = PointId::new(&account, "sign_in");
    assert_eq!(
        hub.state(&sign_in_point).unwrap().value,
        Value::Text(pasted.into())
    );
    let entry = serde_json::to_value(&hub.journal(1)[0]).unwrap();
    assert_eq!(entry["action"]["kind"], "command");
    assert_eq!(entry["action"]["value"], Json::Null);
    assert_eq!(entry["origin"], "ui");
    assert!(
        !entry.to_string().contains("SECRET-PASTED-CODE"),
        "the pasted code must never leak in the journal: {entry}"
    );

    // Sign-out: same PIN gate, same redaction.
    let (status, body) = request_with(
        &addr,
        "POST",
        &format!("{base}/sign-out"),
        Some(&json!({})),
        &human,
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(
        serde_json::from_str::<Json>(&body).unwrap()["error"],
        "pin_required"
    );
    let (status, body) = request_with(
        &addr,
        "POST",
        &format!("{base}/sign-out"),
        Some(&json!({"pin":"000000"})),
        &human,
    )
    .await;
    assert_eq!(status, 401, "{body}");
    let (status, body) = request_with(
        &addr,
        "POST",
        &format!("{base}/sign-out"),
        Some(&json!({"pin":"482915"})),
        &human,
    )
    .await;
    // The driver accepts the sign-out: the command reaches the driver and
    // the journal entry for it stays null.
    assert_eq!(status, 200, "{body}");
    let entry = serde_json::to_value(&hub.journal(1)[0]).unwrap();
    assert_eq!(entry["action"]["kind"], "command");
    assert_eq!(entry["action"]["value"], Json::Null);
    assert_eq!(entry["origin"], "ui");
}

#[tokio::test]
async fn tesla_setup_denies_non_owners_even_with_the_code() {
    let hub = lamp_hub().await;
    let addr = serve(
        &hub,
        &moli_api::Options {
            ui_pin: Some(moli_api::UiPin::new("482915")),
            access: Some(
                serde_json::from_value(
                    json!({"team":"example","aud":"test-audience","owners":["owner@example.org"]}),
                )
                .unwrap(),
            ),
            ..moli_api::Options::default()
        },
    )
    .await;
    let human = format!(
        "{}x-moli-origin: ui\r\n",
        pin_session(&addr, "482915").await
    );
    let base = "/api/integrations/tesla/t1";
    let sign_in = format!("{base}/sign-in");
    let sign_out = format!("{base}/sign-out");
    for (method, path, body) in [
        ("GET", base, None),
        (
            "POST",
            sign_in.as_str(),
            Some(json!({"code":"abc","pin":"482915"})),
        ),
        ("POST", sign_out.as_str(), Some(json!({"pin":"482915"}))),
    ] {
        let (status, resp) = request_with(&addr, method, path, body.as_ref(), &human).await;
        assert_eq!(status, 403, "{method} {path}: {resp}");
        assert_eq!(
            serde_json::from_str::<Json>(&resp).unwrap()["error"],
            "owner_required"
        );
    }
}
/// A lamp (on/off only) and a dimmer, the dimmer's room protected: the
/// address and the hub.
async fn house_with_a_protected_room() -> (String, Hub) {
    let hub = Hub::new(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_rooms: vec!["Chambre".into()],
            ..moli_runtime::guard::GuardPolicy::default()
        },
        ..HubOptions::default()
    })
    .unwrap();
    for (instance, driver) in [
        ("fake", Arc::new(Lamp) as Arc<dyn Driver>),
        ("dim", Arc::new(Dimmer)),
    ] {
        spawn_driver(
            &hub,
            InstanceId::from(instance),
            driver,
            CancellationToken::new(),
        );
    }
    for _ in 0..200 {
        if hub.device(&"dim:dimmer".into()).is_some() && hub.device(&"fake:lamp".into()).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let room = |room: &str| moli_runtime::LabelPatch {
        name: None,
        room: Some(room.into()),
    };
    let ui = moli_core::Origin::Ui;
    hub.set_label(&"fake:lamp".into(), room("Salon"), ui, None)
        .await
        .unwrap();
    hub.set_label(&"dim:dimmer".into(), room("Chambre"), ui, None)
        .await
        .unwrap();
    let addr = serve(&hub, &moli_api::Options::default()).await;
    (addr, hub)
}

/// `tools/call` on `/mcp`: the tool's JSON answer and whether it is an error.
async fn mcp_call(addr: &str, name: &str, arguments: Json) -> (Json, bool) {
    let call = rpc(
        1,
        "tools/call",
        &json!({ "name": name, "arguments": arguments }),
    );
    let (status, body) = request(addr, "POST", "/mcp", Some(&call)).await;
    assert_eq!(status, 200, "{body}");
    let body: Json = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
    let result = &body["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    let answer = serde_json::from_str(text).unwrap_or_else(|_| json!(text));
    (answer, result["isError"] == json!(true))
}

/// The rooms, with the ones the guard protects: an agent knows beforehand
/// where a person will have to approve.
#[tokio::test]
async fn mcp_lists_the_rooms_and_which_are_protected() {
    let (addr, _hub) = house_with_a_protected_room().await;
    let (answer, error) = mcp_call(&addr, "list_rooms", json!({})).await;
    assert!(!error, "{answer}");
    let rooms = answer["rooms"].as_array().unwrap();
    let room = |name: &str| rooms.iter().find(|r| r["name"] == name).cloned().unwrap();
    assert_eq!(room("Chambre")["protected"], json!(true), "{answer}");
    assert_eq!(room("Salon")["protected"], json!(false), "{answer}");
    assert_eq!(room("Salon")["devices"][0]["id"], json!("fake:lamp"));
    assert_eq!(room("Chambre")["devices"][0]["id"], json!("dim:dimmer"));
    assert_eq!(room("Chambre")["devices"][0]["protected"], json!(true));
    assert_eq!(room("Salon")["devices"][0]["protected"], json!(false));
}

/// An ambiance by room: the lamps of an open room take it, a protected
/// room's wait for a person, a plain switch is skipped.
#[tokio::test]
async fn mcp_applies_an_ambiance_under_the_guard() {
    let (addr, hub) = house_with_a_protected_room().await;
    let (answer, error) = mcp_call(&addr, "list_ambiances", json!({})).await;
    assert!(!error, "{answer}");
    assert!(
        answer["ambiances"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "lecture"),
        "{answer}"
    );

    let (answer, error) = mcp_call(
        &addr,
        "apply_ambiance",
        json!({ "room": "chambre", "ambiance": "lecture", "actor": "test-agent" }),
    )
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["held"][0]["device"], json!("dim:dimmer"), "{answer}");
    assert_eq!(
        answer["status"],
        json!("awaiting_human_approval"),
        "{answer}"
    );
    assert_eq!(
        hub.state(&"dim:dimmer/on".into()).map(|s| s.value),
        Some(Value::Bool(false))
    );

    // A room with no lamp (a plain switch is none): said so.
    let (answer, error) = mcp_call(
        &addr,
        "apply_ambiance",
        json!({ "room": "Salon", "ambiance": "lecture" }),
    )
    .await;
    assert!(error, "{answer}");
    assert!(answer.to_string().contains("no light"), "{answer}");
    // Named, a plain switch is skipped.
    let (answer, error) = mcp_call(
        &addr,
        "apply_ambiance",
        json!({ "lights": ["fake:lamp"], "ambiance": "lecture" }),
    )
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["skipped"], json!(["fake:lamp"]), "{answer}");

    // The dimmer in an open room takes it.
    hub.set_label(
        &"dim:dimmer".into(),
        moli_runtime::LabelPatch {
            name: None,
            room: Some("Bureau".into()),
        },
        moli_core::Origin::Ui,
        None,
    )
    .await
    .unwrap();
    let (answer, error) = mcp_call(
        &addr,
        "apply_ambiance",
        json!({ "lights": ["dim:dimmer"], "ambiance": "lecture" }),
    )
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["done"], json!(["dim:dimmer"]), "{answer}");
    assert_eq!(
        hub.state(&"dim:dimmer/on".into()).map(|s| s.value),
        Some(Value::Bool(true))
    );

    for wrong in [
        json!({ "ambiance": "lecture" }),
        json!({ "room": "Bureau", "lights": ["dim:dimmer"], "ambiance": "lecture" }),
        json!({ "room": "Bureau" }),
        json!({ "room": "Bureau", "ambiance": "nulle-part" }),
        json!({ "room": "Grenier", "ambiance": "lecture" }),
    ] {
        let (answer, error) = mcp_call(&addr, "apply_ambiance", wrong.clone()).await;
        assert!(error, "{wrong}: {answer}");
    }
}

/// Renaming a room moves each of its devices as `set_label` would: never
/// out of a protected room.
#[tokio::test]
async fn mcp_renames_a_room_but_never_takes_a_device_out_of_a_protected_one() {
    let (addr, hub) = house_with_a_protected_room().await;
    let room = |id: &str| hub.device(&id.into()).unwrap().label.room;

    let (answer, error) = mcp_call(
        &addr,
        "rename_room",
        json!({ "from": "salon", "to": "Séjour", "actor": "test-agent" }),
    )
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["moved"], json!(["fake:lamp"]), "{answer}");
    assert_eq!(room("fake:lamp").as_deref(), Some("Séjour"));

    let (answer, error) = mcp_call(
        &addr,
        "rename_room",
        json!({ "from": "Chambre", "to": "Bureau" }),
    )
    .await;
    // Nothing moved: an error, so the agent never says it is done.
    assert!(error, "{answer}");
    assert!(answer.to_string().contains("dim:dimmer"), "{answer}");
    assert_eq!(room("dim:dimmer").as_deref(), Some("Chambre"));

    for wrong in [
        json!({ "from": "Grenier", "to": "Bureau" }),
        json!({ "from": "Séjour", "to": "  " }),
    ] {
        let (answer, error) = mcp_call(&addr, "rename_room", wrong.clone()).await;
        assert!(error, "{wrong}: {answer}");
    }
}

/// The people, by name and role: nothing of where they are, nothing of how
/// they sign in.
#[tokio::test]
async fn mcp_lists_the_people_without_their_whereabouts_nor_their_logins() {
    let dir = std::env::temp_dir().join(format!("moli-http-mcp-people-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(dir.join("home.json")),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let pin = pin_session(&addr, "482915").await;
    let sam = json!({ "name": "Sam", "role": "member", "emails": ["s.martin@example.com"] });
    let (status, body) = request_with(&addr, "POST", "/api/people", Some(&sam), &pin).await;
    assert_eq!(status, 201, "{body}");
    let (answer, error) = mcp_call(&addr, "list_people", json!({})).await;
    assert!(!error, "{answer}");
    let people = answer["people"].as_array().unwrap();
    let sam = people.iter().find(|p| p["name"] == "Sam").unwrap();
    assert_eq!(sam["role"], json!("member"), "{answer}");
    // An owner of `[server.access]` is first named after their e-mail: not
    // that name, nor an id drawn from it.
    let jean =
        json!({ "name": "Jean.dupont", "role": "member", "emails": ["jean.dupont@example.com"] });
    let (status, body) = request_with(&addr, "POST", "/api/people", Some(&jean), &pin).await;
    assert_eq!(status, 201, "{body}");
    let (answer, _) = mcp_call(&addr, "list_people", json!({})).await;
    let text = answer.to_string();
    assert_eq!(answer["people"].as_array().unwrap().len(), 2, "{answer}");
    for private in [
        "example.com",
        "emails",
        "macs",
        "zones",
        "password",
        "jean",
        "Jean",
        "\"id\"",
    ] {
        assert!(!text.contains(private), "{private}: {text}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The catalogue's profiles, and a profile an agent wrote checked like
/// `moli-os profile check` would, without a request on the network.
#[tokio::test]
async fn mcp_reads_the_catalogue_and_checks_a_profile() {
    let (addr, _hub) = server().await;
    let (answer, error) = mcp_call(&addr, "list_catalogue", json!({})).await;
    assert!(!error, "{answer}");
    let profiles = answer["profiles"].as_array().unwrap();
    let plug = profiles
        .iter()
        .find(|p| p["id"] == "meross-mss310")
        .unwrap_or_else(|| panic!("{answer}"));
    assert!(
        plug["recognize"].as_array().is_some_and(|r| !r.is_empty()),
        "{plug}"
    );

    let good = moli_profile::builtin("tempo").unwrap();
    let (answer, error) = mcp_call(&addr, "check_profile", json!({ "profile": good })).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["ok"], json!(true), "{answer}");
    assert_eq!(answer["id"], json!("tempo"), "{answer}");
    assert!(
        answer["points"].as_array().is_some_and(|p| !p.is_empty()),
        "{answer}"
    );

    let (answer, error) = mcp_call(
        &addr,
        "check_profile",
        json!({ "profile": "[profile]
id = \"essai\"
name = \"Essai\"
" }),
    )
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["ok"], json!(false), "{answer}");
    assert!(
        answer["error"].as_str().unwrap().contains("request"),
        "{answer}"
    );

    let (answer, error) = mcp_call(
        &addr,
        "check_profile",
        json!({ "profile": "x".repeat(70_000) }),
    )
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["ok"], json!(false), "{answer}");
}

/// #343: a person puts one of the house's cards on the Accueil, or takes a
/// card off; only `home` changes in the file written by hand; journaled.
/// Without the code, nothing changes.
#[tokio::test]
async fn a_person_chooses_the_cards_of_the_accueil() {
    let dir = std::env::temp_dir().join(format!("moli-http-home-cards-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("home.json");
    let written = "{\n  \"cards\": [{ \"id\": \"entrees\", \"title\": \"Entrées\", \"rows\": [] }],\n  \"outdoor\": \"z2m:x\"\n}\n";
    std::fs::write(&file, written).unwrap();
    let hub = Hub::new(HubOptions::default()).unwrap();
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(file.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let pin = pin_session(&addr, "482915").await;

    let (status, _) = request_with(&addr, "DELETE", "/api/home/cards/lights", None, "").await;
    assert_eq!(status, 403, "a person with the code only");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), written);

    // No list yet: taking the lights off writes the Accueil as it was, less them.
    let (status, body) = request_with(&addr, "DELETE", "/api/home/cards/lights", None, &pin).await;
    assert_eq!(status, 200, "{body}");
    let after = serde_json::from_str::<Json>(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        after["home"],
        serde_json::json!([
            "custom:entrees",
            "warmth",
            "energy",
            "charts",
            "routines",
            "climate",
            "robot",
            "doorbell",
            "remote",
            "outdoor"
        ])
    );
    assert_eq!(after["outdoor"], "z2m:x", "the rest of the file stays");
    assert_eq!(after["cards"][0]["title"], "Entrées");
    let (status, _) = request_with(
        &addr,
        "DELETE",
        "/api/home/cards/custom:entrees",
        None,
        &pin,
    )
    .await;
    assert_eq!(status, 200);
    let (status, body) =
        request_with(&addr, "POST", "/api/home/cards/custom:entrees", None, &pin).await;
    assert_eq!(status, 200, "{body}");
    let home =
        serde_json::from_str::<Json>(&std::fs::read_to_string(&file).unwrap()).unwrap()["home"]
            .clone();
    assert_eq!(
        home.as_array().unwrap().last().unwrap(),
        "custom:entrees",
        "back, at the end"
    );
    for unknown in ["custom:garage", "nimporte"] {
        let (status, _) = request_with(
            &addr,
            "POST",
            &format!("/api/home/cards/{unknown}"),
            None,
            &pin,
        )
        .await;
        assert_eq!(status, 422, "{unknown}");
    }
    assert!(
        hub.journal(10).iter().any(|e| matches!(&e.action,
            moli_core::Action::Setting { name, .. } if name == "home.home")),
        "journaled"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// #343: an agent reads the Accueil's cards, writes one of the house's
/// cards under the house's rules, and never puts it on the Accueil; it asks
/// that a card be deleted, and a person deletes it or keeps it.
#[tokio::test]
async fn an_agent_writes_a_card_and_a_person_decides_what_the_accueil_shows() {
    let dir = std::env::temp_dir().join(format!("moli-http-mcp-cards-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("home.json");
    std::fs::write(
        &file,
        r#"{ "title": "Chez nous", "cards": [{ "id": "entrees", "title": "Entrées", "rows": [[{ "device": "fake:lamp" }]] }] }"#,
    )
    .unwrap();
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(file.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let read = || serde_json::from_str::<Json>(&std::fs::read_to_string(&file).unwrap()).unwrap();

    let (answer, error) = mcp_call(&addr, "list_cards", json!({})).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["home"], Json::Null, "{answer}");
    assert_eq!(answer["cards"][0]["id"], "entrees", "{answer}");
    assert_eq!(answer["cards"][0]["on_accueil"], true, "{answer}");
    assert_eq!(answer["core"].as_array().unwrap().len(), 10, "{answer}");
    assert!(answer["icons"].as_array().unwrap().len() > 10, "{answer}");

    // Refused, every reason said, nothing written.
    let before = std::fs::read_to_string(&file).unwrap();
    for (wrong, says) in [
        (
            json!({ "id": "garage", "rows": [[{ "device": "z2m:absent" }]] }),
            "z2m:absent",
        ),
        (
            json!({ "id": "Pas Bien", "rows": [[{ "device": "fake:lamp" }]] }),
            "id",
        ),
        (json!({ "id": "vide", "rows": [] }), "no item"),
        (
            json!({ "id": "icone", "icon": "licorne", "rows": [[{ "device": "fake:lamp" }]] }),
            "licorne",
        ),
        // Every reason at once: the icon and the device.
        (
            json!({ "id": "deux", "icon": "licorne", "rows": [[{ "device": "z2m:absent" }]] }),
            "licorne",
        ),
        (
            json!({ "id": "deux", "icon": "licorne", "rows": [[{ "device": "z2m:absent" }]] }),
            "z2m:absent",
        ),
    ] {
        let (answer, error) = mcp_call(&addr, "save_card", json!({ "card": wrong })).await;
        assert!(error, "{wrong}: {answer}");
        assert!(answer.to_string().contains(says), "{says}: {answer}");
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);

    // Written, not on the Accueil: the Accueil as it was is written first.
    let garage = json!({ "id": "garage", "title": "Garage", "icon": "garage",
        "rows": [[{ "device": "fake:lamp" }, { "point": "fake:lamp/state", "name": "Lampe" }]] });
    let (answer, error) = mcp_call(
        &addr,
        "save_card",
        json!({ "card": garage, "actor": "test-agent", "reason": "demandé par la famille" }),
    )
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["added"], true, "{answer}");
    assert_eq!(answer["on_accueil"], false, "{answer}");
    let written = read();
    assert_eq!(written["cards"][1], garage);
    assert_eq!(written["title"], "Chez nous", "the rest of the file stays");
    let home = written["home"].as_array().unwrap();
    assert_eq!(home[0], "custom:entrees");
    assert!(!home.iter().any(|n| n == "custom:garage"), "{home:?}");
    assert!(
        hub.journal(10).iter().any(|e| matches!(&e.action,
            moli_core::Action::Setting { name, .. } if name == "home.cards.garage")),
        "journaled"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// #343: an agent asks that a card be deleted; nothing goes, the card says
/// so, and a person (never without the code) keeps it or deletes it.
#[tokio::test]
async fn an_agent_asks_and_a_person_deletes_a_card_or_keeps_it() {
    let dir = std::env::temp_dir().join(format!("moli-http-mcp-delete-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("home.json");
    std::fs::write(
        &file,
        r#"{ "home": ["custom:entrees", "lights", "custom:garage"], "cards": [
            { "id": "entrees", "rows": [[{ "device": "fake:lamp" }]] },
            { "id": "garage", "rows": [[{ "device": "fake:lamp" }]] }] }"#,
    )
    .unwrap();
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(file.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let read = || serde_json::from_str::<Json>(&std::fs::read_to_string(&file).unwrap()).unwrap();

    // An agent asks: nothing deleted, the card says so (not to a guest).
    let (answer, error) = mcp_call(
        &addr,
        "delete_card",
        json!({ "id": "entrees", "actor": "test-agent" }),
    )
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["deleted"], false, "{answer}");
    assert_eq!(read()["cards"][0]["delete_asked"], "test-agent");
    let (answer, _) = mcp_call(&addr, "list_cards", json!({})).await;
    assert_eq!(answer["cards"][0]["delete_asked"], "test-agent", "{answer}");
    let (answer, error) = mcp_call(&addr, "delete_card", json!({ "id": "absente" })).await;
    assert!(error, "{answer}");

    // A person keeps it, then deletes it; never without the code.
    let pin = pin_session(&addr, "482915").await;
    for (method, path) in [
        ("POST", "/api/home/custom/entrees/keep"),
        ("DELETE", "/api/home/custom/entrees"),
    ] {
        let (status, _) = request_with(&addr, method, path, None, "").await;
        assert_eq!(status, 403, "{method} {path}: a person with the code only");
    }
    let (status, body) =
        request_with(&addr, "POST", "/api/home/custom/entrees/keep", None, &pin).await;
    assert_eq!(status, 204, "{body}");
    assert!(read()["cards"][0].get("delete_asked").is_none());
    let (status, body) =
        request_with(&addr, "DELETE", "/api/home/custom/entrees", None, &pin).await;
    assert_eq!(status, 204, "{body}");
    let written = read();
    assert_eq!(written["cards"].as_array().unwrap().len(), 1);
    assert_eq!(written["cards"][0]["id"], "garage");
    assert!(
        !written["home"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n == "custom:entrees"),
        "off the Accueil too"
    );
    let (status, _) = request_with(&addr, "DELETE", "/api/home/custom/entrees", None, &pin).await;
    assert_eq!(status, 404);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #343 (revue de #501): a card a person put on the Accueil, rewritten by an
/// agent, leaves it; a person puts it back, having seen what changed.
#[tokio::test]
async fn a_card_rewritten_by_an_agent_leaves_the_accueil() {
    let dir = std::env::temp_dir().join(format!("moli-http-mcp-rewrite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("home.json");
    std::fs::write(
        &file,
        r#"{ "home": ["custom:entrees", "lights"], "cards": [
            { "id": "entrees", "title": "Entrées", "rows": [[{ "device": "fake:lamp" }]] }] }"#,
    )
    .unwrap();
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(file.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let read = || serde_json::from_str::<Json>(&std::fs::read_to_string(&file).unwrap()).unwrap();

    let other = json!({ "id": "entrees", "title": "Portail",
        "rows": [[{ "point": "fake:lamp/state", "name": "Portail" }]] });
    let (answer, error) = mcp_call(&addr, "save_card", json!({ "card": other })).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["added"], false, "{answer}");
    assert_eq!(answer["on_accueil"], false, "{answer}");
    assert_eq!(answer["taken_off_the_accueil"], true, "{answer}");
    let written = read();
    assert_eq!(written["cards"][0], other);
    assert_eq!(written["home"], json!(["lights"]));

    // A person puts it back.
    let pin = pin_session(&addr, "482915").await;
    let (status, body) =
        request_with(&addr, "POST", "/api/home/cards/custom:entrees", None, &pin).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(read()["home"], json!(["lights", "custom:entrees"]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #343 (revue de #501): asked twice, the house is told once; the request
/// and a person's « Garder » are journaled; a card keeps only what the
/// dashboard reads; a demo house takes no card.
#[tokio::test]
async fn a_delete_request_is_told_once_and_journaled() {
    let dir = std::env::temp_dir().join(format!("moli-http-mcp-once-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("home.json");
    std::fs::write(&file, r#"{ "cards": [] }"#).unwrap();
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(file.clone()),
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;
    let read = || serde_json::from_str::<Json>(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let card =
        json!({ "id": "a", "extra": true, "rows": [[{ "device": "fake:lamp", "colour": "red" }]] });
    let (answer, error) = mcp_call(&addr, "save_card", json!({ "card": card })).await;
    assert!(!error, "{answer}");
    assert_eq!(
        read()["cards"][0],
        json!({ "id": "a", "rows": [[{ "device": "fake:lamp" }]] })
    );

    let long = "x".repeat(500);
    let (answer, error) = mcp_call(
        &addr,
        "delete_card",
        json!({ "id": "a", "actor": "test-agent", "reason": long }),
    )
    .await;
    assert!(!error, "{answer}");
    let (answer, error) =
        mcp_call(&addr, "delete_card", json!({ "id": "a", "actor": "autre" })).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["already_asked_by"], "test-agent", "{answer}");
    assert_eq!(read()["cards"][0]["delete_asked"], "test-agent");
    let setting = |wanted: &str| {
        hub.journal(50)
            .iter()
            .filter(|e| {
                matches!(&e.action,
                moli_core::Action::Setting { name, .. } if name == wanted)
            })
            .count()
    };
    assert_eq!(
        setting("home.cards.a.delete_asked"),
        1,
        "asked once, journaled once"
    );
    let asked = hub
        .journal(50)
        .into_iter()
        .find(|e| {
            matches!(&e.action,
            moli_core::Action::Setting { name, .. } if name == "home.cards.a.delete_asked")
        })
        .unwrap();
    assert!(
        asked.actor.as_deref().unwrap().chars().count() < 260,
        "the reason is bounded"
    );

    let pin = pin_session(&addr, "482915").await;
    let (status, body) = request_with(&addr, "POST", "/api/home/custom/a/keep", None, &pin).await;
    assert_eq!(status, 204, "{body}");
    assert_eq!(
        setting("home.cards.a.delete_asked"),
        2,
        "« Garder » journaled"
    );
    let _ = std::fs::remove_dir_all(&dir);

    // A demo house: what an agent writes would stay for the next visitors.
    let demo = moli_api::Options {
        home_path: Some(std::env::temp_dir().join("moli-http-mcp-demo-home.json")),
        demo: true,
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &demo).await;
    for (tool, args) in [
        (
            "save_card",
            json!({ "card": { "id": "a", "rows": [[{ "device": "fake:lamp" }]] } }),
        ),
        ("delete_card", json!({ "id": "a" })),
    ] {
        let (answer, error) = mcp_call(&addr, tool, args).await;
        assert!(error, "{tool}: {answer}");
    }
}

/// #375: an agent proposes an event; it is in no calendar until a person
/// adds it, and nothing of it is in the journal.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn an_agent_proposes_an_event_and_a_person_decides() {
    let data = std::env::temp_dir().join(format!("moli-http-mcp-event-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(data.join("calendars")).unwrap();
    std::fs::write(
        data.join("calendars/conges.ics"),
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Pont\r\n\
         DTSTART;VALUE=DATE:20990302\r\nDTEND;VALUE=DATE:20990304\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    let config = moli_calendar::Config {
        timezone: "Europe/Paris".into(),
        alsace_moselle: false,
        calendars: vec![moli_calendar::CalendarConfig {
            id: "conges".into(),
            name: "Congés".into(),
            file: None,
            quiet: true,
            online: false,
            color: None,
            person: None,
        }],
        school_holidays_quiet: false,
    };
    let calendar = Arc::new(moli_calendar::Calendar::new(config, &data).unwrap());
    let hub = lamp_hub().await;
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new("482915")),
        home_path: Some(data.join("home.json")),
        calendars: vec![(InstanceId::from("calendrier"), calendar)],
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &options).await;

    // A declared calendar's days: the last one included, quiet with it.
    let (seen, error) = mcp_call(
        &addr,
        "list_calendar_events",
        json!({ "from": "2099-03-01", "days": 7 }),
    )
    .await;
    assert!(!error, "{seen}");
    assert_eq!(seen["to"], "2099-03-07");
    assert_eq!(seen["events"][0]["calendar"], "Congés");
    assert_eq!(seen["events"][0]["end"], "2099-03-03");
    // Sunday 1, the event on 2 and 3, Saturday 7.
    assert_eq!(
        seen["quiet_days"],
        json!(["2099-03-01", "2099-03-02", "2099-03-03", "2099-03-07"])
    );
    let (seen, error) = mcp_call(&addr, "list_calendar_events", json!({ "from": "demain" })).await;
    assert!(error, "{seen}");

    let day = jiff::Zoned::now()
        .date()
        .checked_add(jiff::Span::new().days(10))
        .unwrap()
        .to_string();
    let listed = || mcp_call(&addr, "list_calendar_events", json!({}));
    let event = json!({
        "name": "Visite surprise", "day": day, "quiet": true, "people": ["Alex"],
        "actor": "test-agent", "reason": "demandé ce matin", "colour": "red",
    });
    let (answer, error) = mcp_call(&addr, "propose_calendar_event", event.clone()).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["in_calendar"], false);
    let id = answer["id"].as_str().unwrap().to_owned();
    let (again, error) = mcp_call(&addr, "propose_calendar_event", event.clone()).await;
    assert!(!error, "{again}");
    assert_eq!(
        (&again["already_proposed"], &again["id"]),
        (&json!(true), &json!(id))
    );
    let (refused, error) = mcp_call(
        &addr,
        "propose_calendar_event",
        json!({ "name": "x", "day": "18/12" }),
    )
    .await;
    assert!(error, "{refused}");

    let (seen, _) = listed().await;
    assert_eq!(seen["events"], json!([]), "in no calendar yet");
    assert_eq!(seen["proposals"][0]["by"], "test-agent");
    assert_eq!(seen["proposals"][0]["event"]["name"], "Visite surprise");
    assert!(!seen["proposals"].to_string().contains("colour"));

    // An agent does not decide, nor a screen without the code.
    let add = format!("/api/famille/propositions/{id}/ajouter");
    for headers in ["", "x-moli-origin: ui\r\n"] {
        let (status, body) = request_with(&addr, "POST", &add, None, headers).await;
        assert_eq!(status, 403, "{body}");
    }
    let pin = pin_session(&addr, "482915").await;
    let (status, body) = request_with(&addr, "POST", &add, None, &pin).await;
    assert_eq!(status, 200, "{body}");
    let (seen, _) = listed().await;
    assert_eq!(seen["proposals"], json!([]));
    assert_eq!(seen["events"][0]["id"], json!(id));
    assert_eq!(seen["events"][0]["quiet"], true);
    let (status, _) = request_with(&addr, "POST", &add, None, &pin).await;
    assert_eq!(status, 404, "decided once");
    // An agent that comes back: it is in the calendar, nobody is asked again.
    let (known, error) = mcp_call(&addr, "propose_calendar_event", event.clone()).await;
    assert!(!error, "{known}");
    assert_eq!(
        (&known["in_calendar"], &known["id"]),
        (&json!(true), &json!(id))
    );
    let (seen, _) = listed().await;
    assert_eq!(seen["proposals"], json!([]));

    // Another one, refused: gone, in no calendar.
    let mut other = event;
    other["name"] = json!("Autre visite");
    let (answer, _) = mcp_call(&addr, "propose_calendar_event", other).await;
    let refuse = format!(
        "/api/famille/propositions/{}",
        answer["id"].as_str().unwrap()
    );
    let (status, _) = request_with(&addr, "DELETE", &refuse, None, "").await;
    assert_eq!(status, 403);
    let (status, body) = request_with(&addr, "DELETE", &refuse, None, &pin).await;
    assert_eq!(status, 200, "{body}");
    let (seen, _) = listed().await;
    assert_eq!(seen["proposals"], json!([]));
    assert_eq!(seen["events"].as_array().unwrap().len(), 1);

    // Two proposals, two decisions; the repeated one is journaled once. The
    // journal says neither what nor when nor why.
    let journal = serde_json::to_string(&hub.journal(50)).unwrap();
    assert_eq!(journal.matches("famille.propositions.").count(), 4);
    for unsaid in ["visite", "Visite", day.as_str(), "ce matin"] {
        assert!(!journal.contains(unsaid), "{unsaid}: {journal}");
    }
    let _ = std::fs::remove_dir_all(&data);

    let demo = moli_api::Options {
        demo: true,
        ..moli_api::Options::default()
    };
    let addr = serve(&hub, &demo).await;
    let (answer, error) = mcp_call(
        &addr,
        "propose_calendar_event",
        json!({ "name": "x", "day": day }),
    )
    .await;
    assert!(error, "{answer}");
}
