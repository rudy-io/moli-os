//! End-to-end: the history of configuration changes, over MCP and REST. An
//! agent changes a name and drafts an automation; the history says who, why,
//! in which session, with a restore point taken before; then it is undone.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use moli_automation::Automations;
use moli_core::{Access, Device, InstanceId, Kind, Origin, PointSpec, Semantic, Value};
use moli_runtime::changes::ChangesOptions;
use moli_runtime::{BoxFuture, Driver, DriverCtx, Hub, HubOptions, LabelPatch, spawn_driver};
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
                model: None,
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
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

struct House {
    addr: String,
    hub: Hub,
    autos: Automations,
    dir: PathBuf,
}

/// A house with a data folder (labels, automations, history), the fake lamp
/// named « Lampe » by a person, and the API listening.
async fn house(name: &str) -> House {
    let dir = std::env::temp_dir().join(format!("moli-changes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("labels.toml"),
        "[\"fake:lamp\"]\nname = \"Lampe\"\n",
    )
    .unwrap();
    let hub = Hub::new(HubOptions {
        labels_path: Some(dir.join("labels.toml")),
        changes: Some(ChangesOptions {
            data_dir: dir.clone(),
            config_files: vec!["labels.toml".into(), "automations.json".into()],
        }),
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
    let (autos, _engine) = Automations::start(
        &hub,
        moli_automation::Config::default(),
        Some(dir.as_path()),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let options = moli_api::Options {
        automations: Some(autos.clone()),
        ui_pin: Some(moli_api::UiPin::new("482915")),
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
        dir,
    }
}

async fn request(
    addr: &str,
    method: &str,
    path: &str,
    body: Option<&Json>,
    extra: &str,
) -> (u16, String, String) {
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
    (status, headers.to_owned(), body)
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

/// Calls an MCP tool; its answer (parsed) and whether it is an error.
async fn tool(addr: &str, name: &str, arguments: &Json) -> (Json, bool) {
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": name, "arguments": arguments}});
    let (status, _, body) = request(addr, "POST", "/mcp", Some(&call), "").await;
    assert_eq!(status, 200, "{body}");
    let reply: Json = serde_json::from_str(&body).unwrap_or_else(|_| panic!("{body}"));
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    let value = serde_json::from_str(text).unwrap_or_else(|_| Json::String(text.to_owned()));
    (value, result["isError"] == true)
}

async fn pin_session(addr: &str) -> String {
    let (status, headers, body) = request(
        addr,
        "POST",
        "/api/session",
        Some(&json!({"pin": "482915"})),
        "",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let cookie = headers
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.eq_ignore_ascii_case("set-cookie") && v.trim().starts_with("moli_session="))
                .then(|| v.trim().split(';').next().unwrap_or_default().to_owned())
        })
        .unwrap();
    format!("Cookie: {cookie}\r\nx-moli-origin: ui\r\n")
}

fn label_of(hub: &Hub) -> Json {
    hub.label_json(&"fake:lamp".into())
}

fn points_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("restore-points"))
        .map(|e| e.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn draft() -> Json {
    json!({
        "name": "Lampe du soir",
        "graph": {
            "nodes": [
                { "id": "t", "type": "manual" },
                { "id": "s", "type": "set", "point": "fake:lamp/state", "value": true }
            ],
            "edges": [{ "from": "t", "to": "s" }]
        }
    })
}

#[tokio::test]
async fn an_agents_session_over_mcp_is_recorded_then_undone() {
    let h = house("session").await;

    // The agent's first write: a restore point is taken before it.
    let (said, error) = tool(
        &h.addr,
        "set_label",
        &json!({"device_id": "fake:lamp", "room": "Salon", "actor": "Claude", "reason": "ranger le salon"}),
    )
    .await;
    assert!(!error, "{said}");
    let points = points_in(&h.dir);
    assert_eq!(points.len(), 1, "one restore point for the session");
    let saved = std::fs::read_to_string(points[0].join("labels.toml")).unwrap();
    assert!(
        saved.contains("Lampe") && !saved.contains("Salon"),
        "{saved}"
    );
    let manifest: Json =
        serde_json::from_str(&std::fs::read_to_string(points[0].join("manifest.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["config_only"], true);

    let (said, error) = tool(
        &h.addr,
        "save_automation_draft",
        &json!({"automation": draft(), "actor": "Claude", "reason": "allumer le soir"}),
    )
    .await;
    assert!(!error, "{said}");
    let automation = said["id"].as_str().unwrap().to_owned();
    assert!(h.autos.get(&automation).is_some());
    assert_eq!(
        points_in(&h.dir).len(),
        1,
        "the same session, no second point"
    );

    // The history, as an agent reads it.
    let (listed, error) = tool(&h.addr, "list_changes", &json!({})).await;
    assert!(!error, "{listed}");
    let changes = listed["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2, "{listed}");
    let (newest, oldest) = (&changes[0], &changes[1]);
    assert_eq!(
        newest["target"],
        json!({"kind": "automation", "id": automation})
    );
    assert_eq!(newest["before"], Json::Null);
    assert_eq!(newest["actor"], "Claude");
    assert_eq!(newest["origin"], "mcp");
    assert_eq!(newest["reason"], "allumer le soir");
    assert_eq!(
        oldest["target"],
        json!({"kind": "label", "device": "fake:lamp"})
    );
    assert_eq!(oldest["before"], json!({"name": "Lampe"}));
    assert_eq!(oldest["after"], json!({"name": "Lampe", "room": "Salon"}));
    assert_eq!(oldest["reason"], "ranger le salon");
    let session = oldest["session"].as_str().unwrap().to_owned();
    assert_eq!(newest["session"], session.as_str(), "one session for both");
    assert_eq!(listed["sessions"][0]["id"], session.as_str());
    assert_eq!(listed["sessions"][0]["open"], 2);
    assert_eq!(listed["points"][0]["session"], session.as_str());

    // « Annule tout ce que tu as fait. »
    let (said, error) = tool(
        &h.addr,
        "undo_session",
        &json!({"session": session, "actor": "Claude", "reason": "l'utilisateur annule"}),
    )
    .await;
    assert!(!error, "{said}");
    assert_eq!(said["undone"].as_array().unwrap().len(), 2, "{said}");
    assert_eq!(label_of(&h.hub), json!({"name": "Lampe"}));
    assert!(h.autos.get(&automation).is_none(), "the draft is gone");
    let labels = std::fs::read_to_string(h.dir.join("labels.toml")).unwrap();
    assert!(!labels.contains("Salon"), "{labels}");

    // Undone, and said so; undoing again changes nothing.
    let (listed, _) = tool(&h.addr, "list_changes", &json!({"limit": 10})).await;
    let first_id = listed["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["reason"] == "ranger le salon")
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let (said, error) = tool(&h.addr, "undo_change", &json!({"id": first_id})).await;
    assert!(error, "already undone: {said}");
}

#[tokio::test]
async fn an_agent_undoes_one_change_but_never_a_persons_nor_one_changed_since() {
    let h = house("one").await;
    let (said, error) = tool(
        &h.addr,
        "set_label",
        &json!({"device_id": "fake:lamp", "room": "Bureau", "actor": "Claude"}),
    )
    .await;
    assert!(!error, "{said}");
    let id = h.hub.changes().list(1, None)[0].id;

    // A person changes it after the agent: the agent's change stays.
    h.hub
        .set_label(
            &"fake:lamp".into(),
            LabelPatch {
                name: None,
                room: Some("Cuisine".into()),
            },
            Origin::Ui,
            Some("tableau de bord".into()),
        )
        .await
        .unwrap();
    let (said, error) = tool(&h.addr, "undo_change", &json!({"id": id})).await;
    assert!(error, "{said}");
    assert_eq!(label_of(&h.hub)["room"], "Cuisine");

    // The person's change is a person's to take back.
    let person = h.hub.changes().list(1, None)[0].id;
    let (said, error) = tool(&h.addr, "undo_change", &json!({"id": person})).await;
    assert!(error, "{said}");
    assert_eq!(label_of(&h.hub)["room"], "Cuisine");

    // A person may, from the dashboard.
    let human = pin_session(&h.addr).await;
    let (status, _, body) = request(
        &h.addr,
        "POST",
        &format!("/api/changes/{person}/undo"),
        None,
        &human,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(label_of(&h.hub)["room"], "Bureau");

    // Now the agent's own change is as it left it: it may take it back.
    let (said, error) = tool(
        &h.addr,
        "undo_change",
        &json!({"id": id, "actor": "Claude"}),
    )
    .await;
    assert!(!error, "{said}");
    assert_eq!(label_of(&h.hub), json!({"name": "Lampe"}));
}

#[tokio::test]
async fn a_person_goes_back_to_a_restore_point_over_rest() {
    let h = house("point").await;
    for room in ["Salon", "Bureau"] {
        let (said, error) = tool(
            &h.addr,
            "set_label",
            &json!({"device_id": "fake:lamp", "room": room, "actor": "Claude"}),
        )
        .await;
        assert!(!error, "{said}");
    }
    let (said, error) = tool(
        &h.addr,
        "save_automation_draft",
        &json!({"automation": draft(), "actor": "Claude"}),
    )
    .await;
    assert!(!error, "{said}");
    let (status, _, body) = request(&h.addr, "GET", "/api/changes", None, "").await;
    assert_eq!(status, 200, "{body}");
    let listed: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(listed["changes"].as_array().unwrap().len(), 3);
    // The session's point: the one taken before its first write.
    let points = listed["points"].as_array().unwrap();
    assert_eq!(points.len(), 1, "one session, one point: {listed}");
    let point = points[0]["id"].as_str().unwrap().to_owned();

    // Not without a person.
    let path = format!("/api/changes/points/{point}/restore");
    let (status, _, _) = request(&h.addr, "POST", &path, None, "x-moli-origin: ui\r\n").await;
    assert_eq!(status, 403);
    assert_eq!(label_of(&h.hub)["room"], "Bureau");

    let human = pin_session(&h.addr).await;
    let (status, _, body) = request(&h.addr, "POST", &path, None, &human).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(label_of(&h.hub), json!({"name": "Lampe"}));
    assert!(h.autos.list().is_empty(), "the draft came after the point");
    let (_, _, body) = request(&h.addr, "GET", "/api/changes", None, "").await;
    let listed: Json = serde_json::from_str(&body).unwrap();
    assert!(
        listed["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["origin"] == "mcp")
            .all(|c| !c["undone_by"].is_null()),
        "{listed}"
    );
}

#[tokio::test]
async fn the_read_only_mcp_lists_changes_but_cannot_undo() {
    let h = house("readonly").await;
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}});
    let (_, _, body) = request(&h.addr, "POST", "/mcp/readonly", Some(&call), "").await;
    let listed: Json = serde_json::from_str(&body).unwrap_or_else(|_| panic!("{body}"));
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"list_changes"), "{names:?}");
    assert!(
        !names.contains(&"undo_change") && !names.contains(&"undo_session"),
        "{names:?}"
    );
}
