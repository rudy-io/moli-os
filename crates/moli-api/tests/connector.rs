//! End-to-end: the remote connector in direct mode. An assistant registers,
//! opens the authorization page, a person types its code at home with the
//! house's code, the assistant trades the one-time code for tokens and
//! reaches the tools of the grant's scope, never more.

use std::sync::Arc;
use std::time::Duration;

use moli_core::{Access, Device, InstanceId, Kind, PointSpec, Semantic, Value};
use moli_runtime::{BoxFuture, Driver, DriverCtx, Hub, HubOptions, spawn_driver};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const URL: &str = "https://maison.example/connector/mcp";
const RETURN: &str = "https://claude.ai/api/mcp/auth_callback";
const PIN: &str = "482915";
/// RFC 7636, appendix B.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
/// What a request relayed from the Internet carries: a stranger's.
const STRANGER: &str = "X-Forwarded-For: 203.0.113.9\r\n";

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
                ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

/// A device that says where it is: a phone (`phones`, the people's), or
/// anything else that moves (a car).
struct Tracker(&'static str);

impl Driver for Tracker {
    fn kind(&self) -> &'static str {
        self.0
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            let id = ctx.device_id("t");
            let point = |key: &str, kind: Kind| PointSpec {
                key: key.into(),
                label: key.into(),
                kind,
                access: Access {
                    read: true,
                    write: false,
                },
                unit: None,
                semantic: Semantic::Other,
            };
            ctx.upsert_device(Device {
                id: id.clone(),
                instance: ctx.instance().clone(),
                native_name: "t".into(),
                manufacturer: None,
                model: None,
                description: None,
                native_room: None,
                members: Vec::new(),
                points: vec![
                    point(
                        "battery",
                        Kind::Numeric {
                            min: None,
                            max: None,
                            step: None,
                        },
                    ),
                    point(
                        "latitude",
                        Kind::Numeric {
                            min: None,
                            max: None,
                            step: None,
                        },
                    ),
                ],
            });
            ctx.set_state(&id, "battery", Value::Int(80));
            ctx.set_state(&id, "latitude", Value::Float(42.698_765));
            ctx.ready();
            while ctx.next_command().await.is_some() {}
            Ok(())
        })
    }
}

struct House {
    addr: String,
    hub: Hub,
    dir: std::path::PathBuf,
}

impl Drop for House {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn house(name: &str, connector: bool) -> House {
    let dir = std::env::temp_dir().join(format!("moli-connector-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // With its secrets, as at home: the people's passwords and the grants.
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
    // Where a person is (whereabouts.rs names these `personnes:<id>`).
    spawn_driver(
        &hub,
        InstanceId::from("personnes"),
        Arc::new(Lamp),
        CancellationToken::new(),
    );
    spawn_driver(
        &hub,
        InstanceId::from("telephones"),
        Arc::new(Tracker("phones")),
        CancellationToken::new(),
    );
    spawn_driver(
        &hub,
        InstanceId::from("voiture"),
        Arc::new(Tracker("car")),
        CancellationToken::new(),
    );
    for _ in 0..200 {
        if hub.stats().drivers_running == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let options = moli_api::Options {
        ui_pin: Some(moli_api::UiPin::new(PIN)),
        home_path: Some(dir.join("home.json")),
        connector: connector.then(|| moli_api::ConnectorOptions {
            url: URL.into(),
            max_days: 365,
            ..moli_api::ConnectorOptions::default()
        }),
        ..moli_api::Options::default()
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = moli_api::router(hub.clone(), CancellationToken::new(), &options);
    let app = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    House { addr, hub, dir }
}

struct Answer {
    status: u16,
    headers: String,
    body: String,
}

impl Answer {
    fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }

    fn header(&self, name: &str) -> Option<String> {
        self.headers.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.trim().to_owned())
        })
    }
}

/// Minimal HTTP/1.1 client; `extra`: header lines, each ending with CRLF.
async fn http(addr: &str, method: &str, path: &str, kind: &str, body: &str, extra: &str) -> Answer {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\
         Content-Type: {kind}\r\nAccept: application/json, text/event-stream\r\n\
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
        let mut out = String::new();
        let mut rest = body;
        while let Some((size, tail)) = rest.split_once("\r\n") {
            let size = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
            if size == 0 {
                break;
            }
            out.push_str(&tail[..size]);
            rest = &tail[size + 2..];
        }
        out
    } else {
        body.to_owned()
    };
    Answer {
        status,
        headers: headers.to_owned(),
        body,
    }
}

async fn json_to(addr: &str, method: &str, path: &str, body: &Json, extra: &str) -> Answer {
    http(
        addr,
        method,
        path,
        "application/json",
        &body.to_string(),
        extra,
    )
    .await
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn enc(v: &str) -> String {
    v.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The text between `start` and the next `end`.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let from = text
        .find(start)
        .unwrap_or_else(|| panic!("{start:?} in {text}"))
        + start.len();
    let to = text[from..].find(end).unwrap() + from;
    &text[from..to]
}

/// The cookie a request answer sets, `name=value`.
fn cookie(answer: &Answer, name: &str) -> String {
    answer
        .headers
        .lines()
        .filter_map(|l| {
            l.strip_prefix("set-cookie: ")
                .or_else(|| l.strip_prefix("Set-Cookie: "))
        })
        .find(|c| c.starts_with(&format!("{name}=")))
        .unwrap_or_else(|| panic!("{name} in {}", answer.headers))
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

/// A person of the house (`role`), added by `by` (else by the house's
/// code), signed in under their name at home with a session opened by the
/// house's code: the headers to send.
async fn person_named(
    addr: &str,
    by: Option<&str>,
    name: &str,
    role: &str,
    password: &str,
) -> String {
    let answer = json_to(addr, "POST", "/api/session", &json!({ "pin": PIN }), "").await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    let pin = format!("Cookie: {}\r\n", cookie(&answer, "moli_session"));
    let admin = by.unwrap_or(&pin);
    let added = json_to(
        addr,
        "POST",
        "/api/people",
        &json!({ "name": name, "role": role }),
        admin,
    )
    .await;
    assert_eq!(added.status, 201, "{}", added.body);
    let id = added.json()["id"].as_str().unwrap().to_owned();
    let invited = json_to(
        addr,
        "POST",
        &format!("/api/people/{id}/invite"),
        &json!({}),
        admin,
    )
    .await;
    assert_eq!(invited.status, 200, "{}", invited.body);
    let code = invited.json()["code"].as_str().unwrap().to_owned();
    let signed = json_to(
        addr,
        "POST",
        "/api/invitation",
        &json!({ "code": code, "password": password }),
        "",
    )
    .await;
    assert_eq!(signed.status, 200, "{}", signed.body);
    format!(
        "Cookie: {}; {}\r\n",
        cookie(&answer, "moli_session"),
        cookie(&signed, "moli_person")
    )
}

/// An owner's session, opened with the house's code from this machine.
async fn person(addr: &str) -> String {
    person_named(addr, None, "Sam", "owner", "une valise bleue").await
}

/// An assistant's registration: its client id.
async fn register(addr: &str) -> String {
    let answer = json_to(
        addr,
        "POST",
        "/oauth/register",
        &json!({ "client_name": "Claude", "redirect_uris": [RETURN], "token_endpoint_auth_method": "none" }),
        STRANGER,
    )
    .await;
    assert_eq!(answer.status, 201, "{}", answer.body);
    answer.json()["client_id"].as_str().unwrap().to_owned()
}

/// The authorization page: the code to type, the page's own poll.
async fn authorize(addr: &str, client: &str, scope: &str) -> (String, String) {
    let path = format!(
        "/oauth/authorize?response_type=code&client_id={client}&redirect_uri={}&code_challenge={CHALLENGE}&code_challenge_method=S256&state=xyz&scope={}&resource={}",
        enc(RETURN),
        enc(scope),
        enc(URL)
    );
    let page = http(addr, "GET", &path, "text/plain", "", STRANGER).await;
    assert_eq!(page.status, 200, "{}", page.body);
    let code = between(&page.body, "class=\"code\">", "<").to_owned();
    let poll = between(&page.body, "url=", "\"").replace("&amp;", "&");
    (code, poll)
}

/// The page, polled once the grant is given: the one-time code it sends
/// the assistant back with.
async fn returned(addr: &str, poll: &str) -> String {
    let back = http(addr, "GET", poll, "text/plain", "", STRANGER).await;
    assert!(
        matches!(back.status, 302 | 303 | 307),
        "{} {}",
        back.status,
        back.body
    );
    let to = back.header("location").unwrap();
    assert!(to.starts_with(&format!("{RETURN}?code=")), "{to}");
    assert!(to.contains("&iss=https%3A%2F%2Fmaison.example"), "{to}");
    assert!(to.ends_with("&state=xyz"), "{to}");
    between(&to, "code=", "&").to_owned()
}

async fn token(addr: &str, pairs: &[(&str, &str)]) -> Answer {
    http(
        addr,
        "POST",
        "/oauth/token",
        "application/x-www-form-urlencoded",
        &form(pairs),
        STRANGER,
    )
    .await
}

/// The whole flow for a grant of `scope`: (access, refresh, client id).
async fn granted(addr: &str, session: &str, scope: &str) -> (String, String, String) {
    let client = register(addr).await;
    let (code, poll) = authorize(addr, &client, scope).await;
    let given = json_to(
        addr,
        "POST",
        "/api/connectors/claim",
        &json!({ "code": code, "days": 90, "pin": PIN }),
        session,
    )
    .await;
    assert_eq!(given.status, 201, "{}", given.body);
    let one_time = returned(addr, &poll).await;
    let tokens = token(
        addr,
        &[
            ("grant_type", "authorization_code"),
            ("code", &one_time),
            ("redirect_uri", RETURN),
            ("client_id", &client),
            ("code_verifier", VERIFIER),
            ("resource", URL),
        ],
    )
    .await;
    assert_eq!(tokens.status, 200, "{}", tokens.body);
    let tokens = tokens.json();
    (
        tokens["access_token"].as_str().unwrap().to_owned(),
        tokens["refresh_token"].as_str().unwrap().to_owned(),
        client,
    )
}

async fn mcp(addr: &str, token: &str, method: &str, params: &Json) -> Answer {
    json_to(
        addr,
        "POST",
        "/connector/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        &format!("{STRANGER}Authorization: Bearer {token}\r\n"),
    )
    .await
}

async fn tools(addr: &str, token: &str) -> Vec<String> {
    let answer = mcp(addr, token, "tools/list", &json!({})).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    answer.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn without_its_section_the_connector_does_not_exist() {
    let house = house("off", false).await;
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server",
        "/oauth/authorize",
    ] {
        let answer = http(&house.addr, "GET", path, "text/plain", "", STRANGER).await;
        assert_eq!(answer.status, 404, "{path}");
    }
    let answer = json_to(&house.addr, "POST", "/oauth/register", &json!({}), STRANGER).await;
    assert_eq!(answer.status, 404);
    let answer = mcp(&house.addr, "moli_ca_x", "tools/list", &json!({})).await;
    assert_eq!(answer.status, 404);
    let answer = http(&house.addr, "GET", "/api/connectors", "text/plain", "", "").await;
    assert_eq!(answer.json()["enabled"], json!(false));
}

#[tokio::test]
async fn the_assistant_reads_the_metadata_and_registers_on_the_closed_list() {
    let house = house("flow", true).await;
    let addr = house.addr.as_str();

    // What the assistant reads first.
    let meta = http(
        addr,
        "GET",
        "/.well-known/oauth-protected-resource/connector/mcp",
        "text/plain",
        "",
        STRANGER,
    )
    .await;
    assert_eq!(meta.json()["resource"], json!(URL));
    assert_eq!(
        meta.json()["authorization_servers"],
        json!(["https://maison.example"])
    );
    let meta = http(
        addr,
        "GET",
        "/.well-known/oauth-authorization-server",
        "text/plain",
        "",
        STRANGER,
    )
    .await;
    assert_eq!(
        meta.json()["code_challenge_methods_supported"],
        json!(["S256"])
    );
    assert_eq!(
        meta.json()["authorization_endpoint"],
        json!("https://maison.example/oauth/authorize")
    );
    let refused = mcp(addr, "moli_ca_nothing", "tools/list", &json!({})).await;
    assert_eq!(refused.status, 401);
    let challenge = refused.header("www-authenticate").unwrap();
    assert!(challenge.contains("resource_metadata=\"https://maison.example/.well-known/oauth-protected-resource/connector/mcp\""), "{challenge}");

    // A return address off the list is refused at registration.
    let evil = json_to(
        addr,
        "POST",
        "/oauth/register",
        &json!({ "redirect_uris": ["https://evil.example/cb"] }),
        STRANGER,
    )
    .await;
    assert_eq!(evil.status, 400, "{}", evil.body);
    assert_eq!(evil.json()["error"], json!("invalid_redirect_uri"));

    let client = register(addr).await;
    // No PKCE, no authorization.
    let plain = format!(
        "/oauth/authorize?response_type=code&client_id={client}&redirect_uri={}&code_challenge=abc&code_challenge_method=plain",
        enc(RETURN)
    );
    assert_eq!(
        http(addr, "GET", &plain, "text/plain", "", STRANGER)
            .await
            .status,
        400
    );
}

#[tokio::test]
async fn a_person_types_the_code_and_may_only_lower_the_scope() {
    let house = house("claim", true).await;
    let addr = house.addr.as_str();
    let client = register(addr).await;
    let (code, poll) = authorize(addr, &client, "piloter offline_access").await;
    assert_eq!(code.len(), 9, "{code}");
    // Not yet given: the page keeps showing the code.
    let waiting = http(addr, "GET", &poll, "text/plain", "", STRANGER).await;
    assert_eq!(waiting.status, 200);
    assert!(waiting.body.contains(&code));

    // The code is typed in the dashboard: a person only.
    let ask = json!({ "code": code.to_lowercase() });
    let nobody = json_to(addr, "POST", "/api/connectors/claim", &ask, "").await;
    assert_eq!(nobody.status, 403, "{}", nobody.body);
    let session = person(addr).await;
    let preview = json_to(addr, "POST", "/api/connectors/claim", &ask, &session).await;
    assert_eq!(preview.status, 200, "{}", preview.body);
    assert_eq!(preview.json()["client"], json!("Claude"));
    assert_eq!(preview.json()["redirect_host"], json!("claude.ai"));
    assert_eq!(preview.json()["scope"], json!("piloter"));
    let wider = json_to(
        addr,
        "POST",
        "/api/connectors/claim",
        &json!({ "code": code, "scope": "configurer", "pin": PIN }),
        &session,
    )
    .await;
    assert!(matches!(wider.status, 400 | 403), "{}", wider.body);
    let wrong = json_to(
        addr,
        "POST",
        "/api/connectors/claim",
        &json!({ "code": code, "pin": "000000" }),
        &session,
    )
    .await;
    assert_eq!(wrong.status, 401, "{}", wrong.body);
    let given = json_to(
        addr,
        "POST",
        "/api/connectors/claim",
        &json!({ "code": code, "days": 90, "pin": PIN }),
        &session,
    )
    .await;
    assert_eq!(given.status, 201, "{}", given.body);
    assert_eq!(given.json()["scope"], json!("piloter"));
    // A code is typed once.
    let again = json_to(
        addr,
        "POST",
        "/api/connectors/claim",
        &json!({ "code": code, "pin": PIN }),
        &session,
    )
    .await;
    assert_eq!(again.status, 404, "{}", again.body);

    let one_time = returned(addr, &poll).await;
    let trade = |verifier: &'static str, code: String, client: String| async move {
        token(
            addr,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", RETURN),
                ("client_id", &client),
                ("code_verifier", verifier),
            ],
        )
        .await
    };
    let tokens = trade(VERIFIER, one_time.clone(), client.clone()).await;
    assert_eq!(tokens.status, 200, "{}", tokens.body);
    assert_eq!(tokens.header("cache-control").as_deref(), Some("no-store"));
    let tokens = tokens.json();
    assert_eq!(tokens["scope"], json!("piloter"));
    assert_eq!(tokens["expires_in"], json!(3600));
    // The one-time code is used.
    let second = trade(VERIFIER, one_time, client.clone()).await;
    assert_eq!(second.status, 400);
    assert_eq!(second.json()["error"], json!("invalid_grant"));
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_grant_reaches_the_tools_of_its_scope_and_a_replayed_refresh_revokes_it() {
    let house = house("tools", true).await;
    let addr = house.addr.as_str();
    let session = person(addr).await;
    let (access, refresh, client) = granted(addr, &session, "piloter").await;
    // The tools of `piloter`, nothing a person decides, nothing that stays home.
    let names = tools(addr, &access).await;
    for open in [
        "list_devices",
        "list_rooms",
        "send_command",
        "apply_ambiance",
    ] {
        assert!(names.iter().any(|n| n == open), "{open}: {names:?}");
    }
    for closed in [
        "set_label",
        "rename_room",
        "save_card",
        "delete_card",
        "propose_calendar_event",
        "approve_automation",
        "decide_request",
        "camera_snapshot",
        "history_sql",
    ] {
        assert!(!names.iter().any(|n| n == closed), "{closed}: {names:?}");
    }
    let called = mcp(
        addr,
        &access,
        "tools/call",
        &json!({ "name": "set_label", "arguments": { "device_id": "fake:lamp", "name": "x" } }),
    )
    .await;
    assert!(
        called.body.contains("error") || called.body.contains("isError"),
        "{}",
        called.body
    );
    let called = mcp(addr, &access, "tools/call", &json!({ "name": "send_command", "arguments": { "point": "fake:lamp/state", "value": true, "actor": "claude" } })).await;
    assert_eq!(called.status, 200, "{}", called.body);
    assert_eq!(
        house.hub.state(&"fake:lamp/state".into()).unwrap().value,
        Value::Bool(true)
    );
    // The household's own MCP stays the household's.
    let home = json_to(
        addr,
        "POST",
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        &format!("{STRANGER}Authorization: Bearer {access}\r\n"),
    )
    .await;
    assert_eq!(home.status, 403, "{}", home.body);

    // Listed in the dashboard.
    let list = http(addr, "GET", "/api/connectors", "text/plain", "", "")
        .await
        .json();
    assert_eq!(list["grants"][0]["client"], json!("Claude"));
    assert_eq!(list["grants"][0]["scope"], json!("piloter"));
    assert!(list["grants"][0]["last_used"].is_number(), "{list}");
    assert!(
        !list.to_string().contains("moli_c"),
        "no token is ever shown: {list}"
    );

    // A refresh token rotates. The one just traded, back at once (two
    // requests together, a retry): refused, the grant kept.
    let refresh_with = |t: String| {
        let client = client.clone();
        async move {
            token(
                addr,
                &[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", &t),
                    ("client_id", &client),
                ],
            )
            .await
        }
    };
    let rotated = refresh_with(refresh.clone()).await;
    assert_eq!(rotated.status, 200, "{}", rotated.body);
    let second = rotated.json()["refresh_token"].as_str().unwrap().to_owned();
    let again = refresh_with(refresh.clone()).await;
    assert_eq!(
        again.json()["error"],
        json!("invalid_grant"),
        "{}",
        again.body
    );
    let rotated = refresh_with(second).await;
    assert_eq!(rotated.status, 200, "{}", rotated.body);
    let fresh = rotated.json()["access_token"].as_str().unwrap().to_owned();
    assert_eq!(tools(addr, &fresh).await.len(), names.len());
    // An older one: a theft, the grant goes.
    let replay = refresh_with(refresh).await;
    assert_eq!(replay.status, 400);
    assert_eq!(
        mcp(addr, &fresh, "tools/list", &json!({})).await.status,
        401
    );
    let list = http(addr, "GET", "/api/connectors", "text/plain", "", "")
        .await
        .json();
    assert_eq!(list["grants"], json!([]));
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_grant_is_revoked_and_the_remote_access_switched_off_from_the_dashboard() {
    let house = house("revoke", true).await;
    let addr = house.addr.as_str();
    let session = person(addr).await;

    let (reader, _, _) = granted(addr, &session, "lire").await;
    let names = tools(addr, &reader).await;
    assert!(names.iter().any(|n| n == "list_devices"));
    assert!(!names.iter().any(|n| n == "send_command"), "{names:?}");
    // `configurer` is an owner's.
    let (writer, _, _) = granted(addr, &session, "configurer").await;
    assert!(
        tools(addr, &writer)
            .await
            .iter()
            .any(|n| n == "rename_room")
    );

    // Revoked: refused at the next request.
    let list = http(addr, "GET", "/api/connectors", "text/plain", "", "")
        .await
        .json();
    let id = list["grants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["scope"] == "lire")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let gone = http(
        addr,
        "DELETE",
        &format!("/api/connectors/{id}"),
        "text/plain",
        "",
        &session,
    )
    .await;
    assert_eq!(gone.status, 204, "{}", gone.body);
    assert_eq!(
        mcp(addr, &reader, "tools/list", &json!({})).await.status,
        401
    );
    assert_eq!(
        mcp(addr, &writer, "tools/list", &json!({})).await.status,
        200
    );

    // Switched off by anyone of the household: every grant refused, no new one.
    let off = json_to(
        addr,
        "PUT",
        "/api/connectors/suspended",
        &json!({ "suspended": true }),
        "",
    )
    .await;
    assert_eq!(off.status, 200, "{}", off.body);
    // 503, not 401: the assistant keeps its tokens for when it comes back.
    assert_eq!(
        mcp(addr, &writer, "tools/list", &json!({})).await.status,
        503
    );
    let client = register(addr).await;
    let path = format!(
        "/oauth/authorize?response_type=code&client_id={client}&redirect_uri={}&code_challenge={CHALLENGE}&code_challenge_method=S256",
        enc(RETURN)
    );
    // Sent back to the assistant with the refusal (RFC 6749 § 4.1.2.1).
    assert_eq!(
        http(addr, "GET", &path, "text/plain", "", STRANGER)
            .await
            .status,
        303
    );
    // Back on: a person, with the house's code.
    let on = json_to(
        addr,
        "PUT",
        "/api/connectors/suspended",
        &json!({ "suspended": false }),
        "",
    )
    .await;
    assert_eq!(on.status, 403, "{}", on.body);
    let on = json_to(
        addr,
        "PUT",
        "/api/connectors/suspended",
        &json!({ "suspended": false, "pin": PIN }),
        &session,
    )
    .await;
    assert_eq!(on.status, 200, "{}", on.body);
    assert_eq!(
        mcp(addr, &writer, "tools/list", &json!({})).await.status,
        200
    );

    // The journal tells who gave, used, removed and switched off; never a token.
    let journal = house.hub.journal(100);
    let events: Vec<_> = journal
        .iter()
        .filter_map(|e| match &e.action {
            moli_core::Action::Connector { event, .. } => Some(*event),
            _ => None,
        })
        .collect();
    for event in [
        moli_core::ConnectorEvent::Granted,
        moli_core::ConnectorEvent::FirstUse,
        moli_core::ConnectorEvent::Revoked,
        moli_core::ConnectorEvent::Suspended,
        moli_core::ConnectorEvent::Resumed,
    ] {
        assert!(events.contains(&event), "{event:?}: {events:?}");
    }
    let text = serde_json::to_string(&journal).unwrap();
    assert!(!text.contains("moli_c"), "no token in the journal");

    // Everything revoked at once.
    let all = http(addr, "DELETE", "/api/connectors", "text/plain", "", "").await;
    assert_eq!(all.json()["revoked"], json!(1));
    assert_eq!(
        mcp(addr, &writer, "tools/list", &json!({})).await.status,
        401
    );
}

/// The attack battery (C4): what a stranger, a rogue client or a stolen
/// token tries on the flow, each refused.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn attacks_on_the_flow_are_refused() {
    let house = house("attacks", true).await;
    let addr = house.addr.as_str();
    let session = person(addr).await;
    let authorize_path = |client: &str, redirect: &str, extra: &str| {
        format!(
            "/oauth/authorize?response_type=code&client_id={client}&redirect_uri={}&code_challenge={CHALLENGE}&code_challenge_method=S256{extra}",
            enc(redirect)
        )
    };
    let get =
        |path: String| async move { http(addr, "GET", &path, "text/plain", "", STRANGER).await };

    // A client named by a URL (CIMD, here a private address): unknown.
    let page = get(authorize_path(
        "https://192.168.1.x/client.json",
        RETURN,
        "",
    ))
    .await;
    assert_eq!(page.status, 400, "{}", page.body);
    // Another return address than the one registered, or no PKCE at all.
    let client = register(addr).await;
    assert_eq!(
        get(authorize_path(&client, "https://claude.ai/elsewhere", ""))
            .await
            .status,
        400
    );
    let bare = format!(
        "/oauth/authorize?response_type=code&client_id={client}&redirect_uri={}",
        enc(RETURN)
    );
    assert_eq!(get(bare).await.status, 400);
    // A token for another server (`resource`).
    let other = get(authorize_path(
        &client,
        RETURN,
        "&resource=https%3A%2F%2Fevil.example%2Fmcp",
    ))
    .await;
    assert_eq!(other.status, 400, "{}", other.body);
    // A name that would be HTML stays text on the page.
    let rogue = json_to(
        addr,
        "POST",
        "/oauth/register",
        &json!({ "client_name": "<script>alert(1)</script>", "redirect_uris": [RETURN] }),
        STRANGER,
    )
    .await;
    let rogue = rogue.json()["client_id"].as_str().unwrap().to_owned();
    let page = get(authorize_path(&rogue, RETURN, "&state=%22%3E%3Cb%3E")).await;
    assert_eq!(page.status, 200, "{}", page.body);
    assert!(!page.body.contains("<script>"), "{}", page.body);
    // A client asking for a secret is told it is a public one, with none.
    let secret = json_to(
        addr,
        "POST",
        "/oauth/register",
        &json!({ "redirect_uris": [RETURN], "token_endpoint_auth_method": "client_secret_basic" }),
        STRANGER,
    )
    .await;
    assert_eq!(secret.status, 201, "{}", secret.body);
    assert_eq!(secret.json()["token_endpoint_auth_method"], json!("none"));
    assert!(
        secret.json().get("client_secret").is_none(),
        "{}",
        secret.body
    );
    // `javascript:`, a user in the authority, plain HTTP elsewhere than the loopback.
    for uri in [
        "javascript:alert(1)",
        "https://claude.ai@example.com/cb",
        "http://claude.ai/api/mcp/auth_callback",
        "https://claude.ai.example.com/cb",
    ] {
        let answer = json_to(
            addr,
            "POST",
            "/oauth/register",
            &json!({ "redirect_uris": [uri] }),
            STRANGER,
        )
        .await;
        assert_eq!(answer.status, 400, "{uri}: {}", answer.body);
    }

    // The one-time code: bound to its client, its return address and its verifier.
    let (code, poll) = authorize(addr, &client, "lire").await;
    let given = json_to(
        addr,
        "POST",
        "/api/connectors/claim",
        &json!({ "code": code, "pin": PIN, "days": 30 }),
        &session,
    )
    .await;
    assert_eq!(given.status, 201, "{}", given.body);
    let one_time = returned(addr, &poll).await;
    let thief = register(addr).await;
    let stolen = token(
        addr,
        &[
            ("grant_type", "authorization_code"),
            ("code", &one_time),
            ("redirect_uri", RETURN),
            ("client_id", &thief),
            ("code_verifier", VERIFIER),
        ],
    )
    .await;
    assert_eq!(
        stolen.json()["error"],
        json!("invalid_grant"),
        "{}",
        stolen.body
    );
    // Refused once, the code is gone, even for its own client.
    let late = token(
        addr,
        &[
            ("grant_type", "authorization_code"),
            ("code", &one_time),
            ("redirect_uri", RETURN),
            ("client_id", &client),
            ("code_verifier", VERIFIER),
        ],
    )
    .await;
    assert_eq!(
        late.json()["error"],
        json!("invalid_grant"),
        "{}",
        late.body
    );

    // A fresh grant; its tokens used where they do not belong.
    let (access, refresh, client) = granted(addr, &session, "lire").await;
    let swapped = token(
        addr,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &access),
            ("client_id", &client),
        ],
    )
    .await;
    assert_eq!(swapped.json()["error"], json!("invalid_grant"));
    assert_eq!(
        mcp(addr, &refresh, "tools/list", &json!({})).await.status,
        401
    );
    let other_client = token(
        addr,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &thief),
        ],
    )
    .await;
    assert_eq!(other_client.json()["error"], json!("invalid_grant"));
    // Not in the address, not by a person's cookie, not from home without it.
    let in_query = json_to(
        addr,
        "POST",
        &format!("/connector/mcp?access_token={access}"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        "",
    )
    .await;
    assert!(matches!(in_query.status, 401 | 404), "{}", in_query.body);
    let cookie = json_to(
        addr,
        "POST",
        "/connector/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        &session,
    )
    .await;
    assert_eq!(cookie.status, 401, "{}", cookie.body);
    // Still good after all that.
    assert_eq!(
        mcp(addr, &access, "tools/list", &json!({})).await.status,
        200
    );
}

/// A person removed takes their grants along, even if someone is added
/// again under the same name; the connector never sees where people are,
/// and the journal names the grant, not what the agent declares; the
/// remote access comes back on from home only.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn grants_go_with_their_person_and_the_connector_sees_no_whereabouts() {
    let house = house("person", true).await;
    let addr = house.addr.as_str();
    let sam = person(addr).await;
    let lou = person_named(addr, Some(&sam), "Lou", "member", "le jardin fleuri").await;
    let (access, refresh, client) = granted(addr, &lou, "piloter").await;
    let call = |name: &str, arguments: Json| {
        let access = access.clone();
        let body = json!({ "name": name, "arguments": arguments });
        async move { mcp(addr, &access, "tools/call", &body).await }
    };

    // Where the people are does not leave the house.
    let listed = call("list_devices", json!({})).await;
    assert_eq!(listed.status, 200, "{}", listed.body);
    assert!(listed.body.contains("fake:lamp"), "{}", listed.body);
    assert!(!listed.body.contains("personnes:"), "{}", listed.body);
    let one = call("get_device", json!({ "device_id": "personnes:lamp" })).await;
    assert!(one.body.contains("unknown device"), "{}", one.body);
    // Nor do the phones, by their driver, whatever their instance is called;
    // nor where anything else is.
    assert!(!listed.body.contains("telephones:"), "{}", listed.body);
    assert!(listed.body.contains("voiture:t"), "{}", listed.body);
    assert!(!listed.body.contains("latitude"), "{}", listed.body);
    let phone = call("get_device", json!({ "device_id": "telephones:t" })).await;
    assert!(phone.body.contains("unknown device"), "{}", phone.body);
    let car = call("get_device", json!({ "device_id": "voiture:t" })).await;
    assert!(car.body.contains("battery"), "{}", car.body);
    assert!(!car.body.contains("latitude"), "{}", car.body);
    for point in ["telephones:t/battery", "voiture:t/latitude"] {
        let past = call("history", json!({ "point": point })).await;
        assert!(!past.body.contains("42.69"), "{point}: {}", past.body);
        assert!(
            past.body.contains("isError\":true"),
            "{point}: {}",
            past.body
        );
    }
    // A dry run would read any point for real.
    assert!(
        !tools(addr, &access)
            .await
            .contains(&"test_automation".to_owned())
    );

    // The journal names the grant, not what the agent says.
    let order = call(
        "send_command",
        json!({ "point": "fake:lamp/state", "value": true, "actor": "Sam lui-même" }),
    )
    .await;
    assert_eq!(order.status, 200, "{}", order.body);
    let journal = house.hub.journal(50);
    let command = journal
        .iter()
        .find(|e| matches!(e.action, moli_core::Action::Command { .. }))
        .unwrap_or_else(|| panic!("{journal:?}"));
    assert_eq!(command.actor.as_deref(), Some("Claude (connecteur de Lou)"));

    // Max is made a guest: the grant goes (a guest is bounded to its
    // rooms), and does not come back with the role.
    let max = person_named(addr, Some(&sam), "Max", "member", "un parapluie vert").await;
    let (max_access, _, _) = granted(addr, &max, "lire").await;
    assert_eq!(
        mcp(addr, &max_access, "tools/list", &json!({}))
            .await
            .status,
        200
    );
    for role in ["guest", "member"] {
        let changed = json_to(
            addr,
            "PUT",
            "/api/people/max",
            &json!({ "name": "Max", "role": role }),
            &sam,
        )
        .await;
        assert_eq!(changed.status, 200, "{}", changed.body);
        assert_eq!(
            mcp(addr, &max_access, "tools/list", &json!({}))
                .await
                .status,
            401
        );
    }
    let listed = http(addr, "GET", "/api/connectors", "text/plain", "", &sam).await;
    assert_eq!(
        listed.json()["grants"].as_array().map(Vec::len),
        Some(1),
        "{}",
        listed.body
    );

    // Lou leaves: the grant goes; a new Lou does not get it back.
    let removed = http(addr, "DELETE", "/api/people/lou", "text/plain", "", &sam).await;
    assert!(matches!(removed.status, 200 | 204), "{}", removed.body);
    assert_eq!(
        mcp(addr, &access, "tools/list", &json!({})).await.status,
        401
    );
    let _again = person_named(addr, Some(&sam), "Lou", "member", "un autre jardin").await;
    assert_eq!(
        mcp(addr, &access, "tools/list", &json!({})).await.status,
        401
    );
    let refreshed = token(
        addr,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &client),
        ],
    )
    .await;
    assert_eq!(
        refreshed.json()["error"],
        json!("invalid_grant"),
        "{}",
        refreshed.body
    );

    // Switched off; back on with the house's code, but not from the Internet.
    let off = json_to(
        addr,
        "PUT",
        "/api/connectors/suspended",
        &json!({ "suspended": true }),
        &sam,
    )
    .await;
    assert_eq!(off.status, 200, "{}", off.body);
    let signed = json_to(
        addr,
        "POST",
        "/api/session",
        &json!({ "login": "sam", "password": "une valise bleue" }),
        STRANGER,
    )
    .await;
    assert_eq!(signed.status, 200, "{}", signed.body);
    let outside = format!("{STRANGER}Cookie: {}\r\n", cookie(&signed, "moli_person"));
    let on = json_to(
        addr,
        "PUT",
        "/api/connectors/suspended",
        &json!({ "suspended": false, "pin": PIN }),
        &outside,
    )
    .await;
    assert_eq!(on.status, 403, "{}", on.body);
    // Switched off, an assistant is sent back with the refusal.
    let fresh = register(addr).await;
    let path = format!(
        "/oauth/authorize?response_type=code&client_id={fresh}&redirect_uri={}&code_challenge={CHALLENGE}&code_challenge_method=S256&state=s1",
        enc(RETURN)
    );
    let back = http(addr, "GET", &path, "text/plain", "", STRANGER).await;
    let to = back.header("location").unwrap_or_default();
    assert!(
        to.starts_with(&format!("{RETURN}?error=access_denied")),
        "{} {to}",
        back.status
    );
    assert!(to.ends_with("&state=s1"), "{to}");
}

/// #343 (revue de #501): through the connector, a card never names what the
/// agent does not see (the people's whereabouts, a private point), and such
/// an item is refused in a card it writes.
#[tokio::test]
async fn the_connector_reads_and_writes_cards_without_the_whereabouts() {
    let house = house("cards", true).await;
    let addr = house.addr.as_str();
    std::fs::write(
        house.dir.join("home.json"),
        r#"{ "cards": [{ "id": "qui", "title": "Qui est là", "rows": [[
            { "device": "personnes:lamp", "name": "Sam" },
            { "point": "telephones:t/battery" },
            { "point": "voiture:t/latitude" },
            { "point": "fake:lamp/state", "state": "personnes:lamp/state" }]] }] }"#,
    )
    .unwrap();
    let session = person(addr).await;
    let (access, _, _) = granted(addr, &session, "configurer").await;
    let call = |name: &str, arguments: Json| {
        let access = access.clone();
        let body = json!({ "name": name, "arguments": arguments });
        async move { mcp(addr, &access, "tools/call", &body).await }
    };
    let listed = call("list_cards", json!({})).await;
    assert_eq!(listed.status, 200, "{}", listed.body);
    assert!(listed.body.contains("fake:lamp/state"), "{}", listed.body);
    for unseen in ["personnes:", "telephones:", "latitude", "Sam"] {
        assert!(!listed.body.contains(unseen), "{unseen}: {}", listed.body);
    }
    for item in [
        json!({ "device": "personnes:lamp" }),
        json!({ "point": "voiture:t/latitude" }),
        json!({ "point": "fake:lamp/state", "state": "telephones:t/battery" }),
    ] {
        let card = json!({ "id": "essai", "rows": [[item]] });
        let saved = call("save_card", json!({ "card": card })).await;
        assert!(
            saved.body.contains("isError\":true"),
            "{item}: {}",
            saved.body
        );
        assert!(
            saved.body.contains("not in the house"),
            "{item}: {}",
            saved.body
        );
    }
}

/// The house's events say when it is empty: a remote agent proposes one, but
/// reads neither the family's, nor what waits, nor the quiet days.
#[tokio::test]
async fn the_connector_proposes_an_event_but_reads_only_the_holidays() {
    let house = house("calendar", true).await;
    let addr = house.addr.as_str();
    let session = person(addr).await;
    let day = jiff::Zoned::now()
        .date()
        .checked_add(jiff::Span::new().days(5))
        .unwrap()
        .to_string();
    let added = json_to(
        addr,
        "POST",
        "/api/famille/evenements",
        &json!({ "name": "Partis au ski", "day": day, "quiet": true }),
        &session,
    )
    .await;
    assert_eq!(added.status, 200, "{}", added.body);
    let (access, _, _) = granted(addr, &session, "configurer").await;
    let call = |name: &str, arguments: Json| {
        let access = access.clone();
        let body = json!({ "name": name, "arguments": arguments });
        async move { mcp(addr, &access, "tools/call", &body).await }
    };
    let proposed = call(
        "propose_calendar_event",
        json!({ "name": "Dentiste", "day": day, "start": "10:00" }),
    )
    .await;
    assert!(proposed.body.contains("Calendrier"), "{}", proposed.body);
    // Proposed again, or in the calendar already: not said, the same answer.
    for known in [
        json!({ "name": "Dentiste", "day": day, "start": "10:00" }),
        json!({ "name": "Partis au ski", "day": day }),
    ] {
        let again = call("propose_calendar_event", known).await;
        assert_eq!(again.status, 200, "{}", again.body);
        assert_eq!(again.body, proposed.body);
        for unsaid in ["in_calendar", "already_proposed", "\\\"id\\\""] {
            assert!(!again.body.contains(unsaid), "{unsaid}: {}", again.body);
        }
    }
    let listed = call("list_calendar_events", json!({})).await;
    assert!(listed.body.contains("school_holidays"), "{}", listed.body);
    for unseen in ["ski", "Dentiste", "quiet", "proposals", "events\\\""] {
        assert!(!listed.body.contains(unseen), "{unseen}: {}", listed.body);
    }
    // Nor through the journal.
    let journal = call("get_journal", json!({ "limit": 50 })).await;
    assert!(
        journal.body.contains("famille.propositions."),
        "{}",
        journal.body
    );
    assert!(!journal.body.contains("Dentiste"), "{}", journal.body);
}
