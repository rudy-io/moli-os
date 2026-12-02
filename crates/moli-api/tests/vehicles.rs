//! The vehicle token grants only its configured readings and orders, with
//! independent budgets even when vehicles and strangers share a network.
use std::sync::Arc;
use std::time::Duration;

use moli_core::{Access, Device, InstanceId, Kind, PointSpec, Semantic, Value};
use moli_runtime::{BoxFuture, Driver, DriverCtx, Hub, HubOptions, spawn_driver};
use ring::digest::{SHA256, digest};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const FIRST: &str = "first-test-car-token-0123456789";
const SECOND: &str = "second-test-car-token-0123456789";

struct Lamps;
impl Driver for Lamps {
    fn kind(&self) -> &'static str {
        "fake"
    }
    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move {
            for room in ["office", "bedroom"] {
                let id = ctx.device_id(room);
                ctx.upsert_device(Device {
                    id: id.clone(),
                    instance: ctx.instance().clone(),
                    native_name: room.into(),
                    manufacturer: None,
                    model: None,
                    description: None,
                    native_room: Some(room.into()),
                    members: vec![],
                    points: vec![PointSpec {
                        key: "on".into(),
                        label: "On".into(),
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
            while let Some(cmd) = ctx.next_command().await {
                ctx.set_state(&cmd.device.id, &cmd.key, cmd.value.clone());
                cmd.reply(Ok(()));
            }
            Ok(())
        })
    }
}

struct Server {
    addr: String,
    hub: Hub,
    stop: CancellationToken,
    dir: std::path::PathBuf,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn hash(text: &str) -> String {
    use std::fmt::Write as _;
    digest(&SHA256, text.as_bytes())
        .as_ref()
        .iter()
        .fold(String::new(), |mut s, b| {
            write!(&mut s, "{b:02x}").unwrap();
            s
        })
}

async fn server(name: &str, pin: bool) -> Server {
    let dir = std::env::temp_dir().join(format!("moli-car-http-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = serde_json::from_value(json!({"vehicle": [
        {"id":"first","name":"First","token_sha256":hash(FIRST),
         "share":[{"id":"office","point":"fake:office/on"}],
         "action":[{"id":"light","name":"Light","point":"fake:office/on","value":true},
                   {"id":"protected","name":"Protected","point":"fake:bedroom/on","value":true}]},
        {"id":"second","name":"Second","token_sha256":hash(SECOND)}
    ]}))
    .unwrap();
    let (gate, vehicles) = moli_vehicles::open(config, &dir).unwrap();
    let hub = Hub::new(HubOptions {
        guard: moli_runtime::guard::GuardPolicy {
            protected_rooms: vec!["bedroom".into()],
            dashboard: if pin {
                moli_runtime::guard::Dashboard::Pin
            } else {
                moli_runtime::guard::Dashboard::Trusted
            },
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let stop = CancellationToken::new();
    spawn_driver(
        &hub,
        InstanceId::from("fake"),
        Arc::new(Lamps),
        stop.clone(),
    );
    spawn_driver(
        &hub,
        InstanceId::from("vehicles"),
        Arc::new(vehicles),
        stop.clone(),
    );
    for _ in 0..200 {
        if hub.stats().drivers_running == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(hub.stats().drivers_running, 2);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = moli_api::router(
        hub.clone(),
        stop.clone(),
        &moli_api::Options {
            vehicles: Some(gate),
            ..Default::default()
        },
    )
    .into_make_service_with_connect_info::<std::net::SocketAddr>();
    let stopped = stop.clone();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(stopped.cancelled_owned())
            .await
            .unwrap();
    });
    Server {
        addr,
        hub,
        stop,
        dir,
    }
}

async fn request(s: &Server, method: &str, path: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(&s.addr).await.unwrap();
    // Same outside caller for valid and invalid tokens: even the same IP
    // must not let invalid credentials consume an authenticated budget.
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\nX-Forwarded-For: 203.0.113.9\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        s.addr
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = vec![];
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let status = text[9..12].parse().unwrap();
    (status, text.split_once("\r\n\r\n").unwrap().1.to_owned())
}

#[tokio::test]
async fn invalid_tokens_cannot_exhaust_a_real_cars_action_budget() {
    let s = server("auth-budget", false).await;
    for _ in 0..25 {
        request(&s, "POST", "/api/car/not-a-token/action/light").await;
    }
    assert_eq!(
        request(&s, "POST", &format!("/api/car/{FIRST}/action/light"))
            .await
            .0,
        200
    );
    assert_eq!(
        s.hub.state(&"fake:office/on".into()).unwrap().value,
        Value::Bool(true)
    );
}

#[tokio::test]
async fn get_and_post_uploads_share_one_authenticated_budget_per_car() {
    let s = server("upload-budget", false).await;
    for i in 0..60 {
        let method = if i % 2 == 0 { "GET" } else { "POST" };
        assert_eq!(
            request(&s, method, &format!("/api/torque/{FIRST}")).await.0,
            200
        );
    }
    assert_eq!(
        request(&s, "GET", &format!("/api/torque/{FIRST}")).await.0,
        429
    );
    assert_eq!(
        request(&s, "POST", &format!("/api/torque/{FIRST}")).await.0,
        429
    );
    assert_eq!(
        request(&s, "GET", &format!("/api/torque/{SECOND}")).await.0,
        200
    );
}

#[tokio::test]
async fn the_car_sees_only_its_shares_and_cannot_bypass_the_room_guard() {
    let s = server("guard", false).await;
    assert_eq!(request(&s, "GET", "/api/car/wrong/dashboard").await.0, 404);
    assert_eq!(request(&s, "GET", "/api/devices").await.0, 403);
    assert_eq!(request(&s, "GET", "/api/vehicles").await.0, 403);
    let (status, body) = request(&s, "GET", &format!("/api/car/{FIRST}/dashboard")).await;
    assert_eq!(status, 200);
    let body: Json = serde_json::from_str(&body).unwrap();
    assert_eq!(body["shared"], json!({"office":false}));
    assert_eq!(body["actions"].as_array().unwrap().len(), 2);
    let (_, second) = request(&s, "GET", &format!("/api/car/{SECOND}/dashboard")).await;
    let second: Json = serde_json::from_str(&second).unwrap();
    assert_eq!(second["shared"], json!({}));
    assert_eq!(second["actions"], json!([]));
    assert_eq!(
        request(&s, "POST", &format!("/api/car/{SECOND}/action/light"))
            .await
            .0,
        404
    );
    let (status, body) = request(&s, "POST", &format!("/api/car/{FIRST}/action/protected")).await;
    assert_eq!(status, 202);
    assert_eq!(serde_json::from_str::<Json>(&body).unwrap()["ok"], false);
    assert_eq!(
        s.hub.state(&"fake:bedroom/on".into()).unwrap().value,
        Value::Bool(false)
    );
}

#[tokio::test]
async fn polling_does_not_refresh_a_stale_zero_speed() {
    let s = server("stale-speed", false).await;
    let at = moli_core::now_ms() - 60_000;
    assert_eq!(
        request(&s, "GET", &format!("/api/torque/{FIRST}?time={at}&kd=0"))
            .await
            .0,
        200
    );
    for _ in 0..200 {
        if s.hub.state(&"vehicles:first/speed".into()).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    for _ in 0..2 {
        let (status, body) = request(&s, "GET", &format!("/api/car/{FIRST}/dashboard")).await;
        assert_eq!(status, 200);
        let body: Json = serde_json::from_str(&body).unwrap();
        assert_eq!(body["car"]["speed"], 0.0);
        assert_eq!(body["car_meta"]["speed"]["ts"], at);
        assert_eq!(body["car_meta"]["speed"]["online"], true);
        assert!(body["at"].as_u64().unwrap() - at >= 60_000);
    }
}

#[tokio::test]
async fn the_car_obeys_the_pin_everywhere_policy() {
    let s = server("pin", true).await;
    assert_eq!(
        request(&s, "POST", &format!("/api/car/{FIRST}/action/light"))
            .await
            .0,
        202
    );
    assert_eq!(
        s.hub.state(&"fake:office/on".into()).unwrap().value,
        Value::Bool(false)
    );
}
