//! Rate limits on what writes, per caller (`Caller::key`).
//!
//! A misbehaving agent, script or device on the network must not flood the
//! house with orders, the journal with entries or the dashboard with
//! approval cards. Reads are free; writes get a budget per ten seconds. The
//! dashboard's own budget is larger (a slider sends many values).

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::caller::Caller;

const WINDOW: Duration = Duration::from_secs(10);
/// Callers tracked at most: past it, stale windows are forgotten, then the
/// oldest ones (many new callers in one burst).
const MAX_TRACKED: usize = 1_024;

/// Per (caller, class): when the current window started, what was spent.
type Windows = HashMap<(String, &'static str), (Instant, u32)>;

#[derive(Debug, Default)]
pub(crate) struct Limits {
    windows: Mutex<Windows>,
}

/// What a request spends, and how much of it a caller may spend per window.
fn budget(method: &Method, path: &str, from_dashboard: bool) -> Option<(&'static str, u32)> {
    let writes = *method == Method::POST || *method == Method::PUT || *method == Method::DELETE;
    // The connector's authorization page: each opening keeps a code in
    // memory, and its own poll comes every 3 s.
    if *method == Method::GET && path == "/oauth/authorize" {
        return Some(("oauth_authorize", 10));
    }
    if !writes {
        return None;
    }
    if path == "/api/integrations/airzone" || path.starts_with("/api/integrations/airzone/") {
        return Some(("airzone_setup", 6));
    }
    // Each probe asks a device of the network; each addition starts a driver.
    if path == "/api/integrations/devices" || path.starts_with("/api/integrations/devices/") {
        return Some(("device_setup", 6));
    }
    if path == "/api/command" || path.starts_with("/api/labels/") {
        return Some(if from_dashboard {
            ("dashboard", 100)
        } else {
            ("command", 30)
        });
    }
    // A person's decisions: approvals, and what Moli proposed, learned or should undo.
    if path.starts_with("/api/approvals/")
        || (path.starts_with("/api/devices/") && path.ends_with("/visibility"))
        || path.starts_with("/api/assistant/proposals/")
        || path.starts_with("/api/assistant/turns/")
        || path.starts_with("/api/assistant/rules/")
    {
        return Some(("decide", 30));
    }
    if path.starts_with("/mcp") || path == crate::connector::MCP_PATH {
        return Some(("mcp", 120));
    }
    // A client's registration, a token: the assistants' servers, a few a minute.
    if path.starts_with("/oauth/") {
        return Some(("oauth", 30));
    }
    // A code typed in the dashboard, then the house's code.
    if path == "/api/connectors/claim" {
        return Some(("connector_claim", 10));
    }
    if path == "/api/session" || path == "/api/session/pin" || path == "/api/session/setup" {
        return Some(("session", 10));
    }
    // Vehicle routes enforce their budgets after checking the token,
    // including Torque GET uploads (which write too).
    if path.starts_with("/api/phones/") || path == "/api/mobile/register" {
        return Some(("phone", 20));
    }
    if path.starts_with("/api/assistant") || path.starts_with("/api/plan/images") {
        return Some(("heavy", 20));
    }
    // A computer's agent reports every 5 s; a launch is a person's.
    if path.starts_with("/api/machines/") {
        return Some(("agent", 30));
    }
    // Pages of a document, sent one after the other.
    if path.starts_with("/api/devices/") && path.ends_with("/print") {
        return Some(("print", 40));
    }
    None
}

impl Limits {
    /// Whether `caller` already spent all of `class` in this window (nothing
    /// spent by asking).
    pub(crate) fn spent(&self, key: &str, class: &'static str, max: u32) -> bool {
        let windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        windows
            .get(&(key.to_owned(), class))
            .is_some_and(|(start, used)| start.elapsed() < WINDOW && *used >= max)
    }

    /// Whether `caller` may spend one more unit of `class` (capacity `max`).
    pub(crate) fn allow(&self, key: &str, class: &'static str, max: u32) -> bool {
        let now = Instant::now();
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        let id = (key.to_owned(), class);
        if windows.len() >= MAX_TRACKED && !windows.contains_key(&id) {
            windows.retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
            evict_oldest(&mut windows, MAX_TRACKED, |(start, _)| *start);
        }
        let slot = windows.entry(id).or_insert((now, 0));
        if now.duration_since(slot.0) >= WINDOW {
            *slot = (now, 0);
        }
        if slot.1 >= max {
            return false;
        }
        slot.1 += 1;
        true
    }
}

/// Keeps a map of counters below `max` entries: still full once the stale
/// ones are gone (many newcomers in one burst), the oldest by `age` go, down
/// to three quarters of it, so that each newcomer does not sort it again.
pub(crate) fn evict_oldest<K: Clone + Eq + Hash, V>(
    map: &mut HashMap<K, V>,
    max: usize,
    age: impl Fn(&V) -> Instant,
) {
    if map.len() < max {
        return;
    }
    let mut by_age: Vec<(Instant, K)> = map.iter().map(|(k, v)| (age(v), k.clone())).collect();
    by_age.sort_unstable_by_key(|(at, _)| *at);
    let excess = map.len() - max / 4 * 3;
    for (_, key) in by_age.into_iter().take(excess) {
        map.remove(&key);
    }
}

/// Middleware, after `caller::identify`.
pub(crate) async fn check(
    State(limits): State<Arc<Limits>>,
    request: Request,
    next: Next,
) -> Response {
    // The dashboard's larger budget is for the household only (a header
    // alone is not enough).
    let from_dashboard = request
        .headers()
        .get("x-moli-origin")
        .is_some_and(|v| v.as_bytes() == b"ui")
        && request
            .extensions()
            .get::<Caller>()
            .is_some_and(Caller::is_household);
    if let (Some((class, max)), Some(caller)) = (
        budget(request.method(), request.uri().path(), from_dashboard),
        request.extensions().get::<Caller>(),
    ) && !limits.allow(&caller.key, class, max)
    {
        tracing::warn!(client = caller.key, class, "rate limit reached");
        return (
            StatusCode::TOO_MANY_REQUESTS,
            axum::Json(json!({ "error": moli_i18n::tr!("serveur.limite.trop_de_demandes") })),
        )
            .into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn airzone_network_actions_share_one_budget_including_existing_instances() {
        for (method, path) in [
            (Method::POST, "/api/integrations/airzone"),
            (Method::POST, "/api/integrations/airzone/probe"),
            (Method::POST, "/api/integrations/airzone/discover"),
            (Method::POST, "/api/integrations/airzone/existing/probe"),
            (Method::PUT, "/api/integrations/airzone/existing"),
            (Method::POST, "/api/integrations/airzone/existing/withdraw"),
            (Method::POST, "/api/integrations/airzone/existing/mode"),
        ] {
            for dashboard in [false, true] {
                assert_eq!(
                    budget(&method, path, dashboard),
                    Some(("airzone_setup", 6)),
                    "{path}"
                );
            }
        }
        assert_eq!(
            budget(&Method::GET, "/api/integrations/airzone", true),
            None
        );
        assert_eq!(
            budget(&Method::PUT, "/api/integrations/airzone-unrelated", true),
            None
        );
    }

    #[test]
    fn writes_have_a_budget_per_caller() {
        let limits = Limits::default();
        for _ in 0..30 {
            assert!(limits.allow("192.168.0.30", "command", 30));
        }
        assert!(!limits.allow("192.168.0.30", "command", 30), "31st refused");
        assert!(
            limits.allow("192.168.0.20", "command", 30),
            "another caller is not affected"
        );
        assert!(
            limits.allow("192.168.0.30", "mcp", 120),
            "another class neither"
        );
    }

    #[test]
    fn a_burst_of_callers_stays_bounded() {
        let limits = Limits::default();
        // Many addresses within one window (an IPv6 network has plenty).
        for i in 0..MAX_TRACKED * 3 {
            assert!(limits.allow(&format!("fd00::{i:x}"), "command", 30));
        }
        let windows = limits.windows.lock().unwrap();
        assert!(windows.len() <= MAX_TRACKED, "{} tracked", windows.len());
        let last = format!("fd00::{:x}", MAX_TRACKED * 3 - 1);
        assert!(windows.contains_key(&(last, "command")), "the newest stays");
    }

    #[test]
    fn only_writes_are_counted() {
        assert_eq!(budget(&Method::GET, "/api/devices", false), None);
        assert_eq!(
            budget(&Method::GET, "/oauth/authorize", false),
            Some(("oauth_authorize", 10))
        );
        assert_eq!(
            budget(&Method::POST, "/api/command", false),
            Some(("command", 30))
        );
        assert_eq!(
            budget(&Method::POST, "/api/command", true),
            Some(("dashboard", 100))
        );
        assert_eq!(
            budget(&Method::PUT, "/api/labels/x", false),
            Some(("command", 30))
        );
        assert_eq!(
            budget(&Method::PUT, "/api/devices/fake:lamp/visibility", true),
            Some(("decide", 30))
        );
        assert_eq!(budget(&Method::POST, "/mcp", false), Some(("mcp", 120)));
        assert_eq!(
            budget(&Method::POST, "/api/assistant", false),
            Some(("heavy", 20))
        );
        assert_eq!(
            budget(&Method::POST, "/api/session", true),
            Some(("session", 10))
        );
        assert_eq!(budget(&Method::POST, "/api/automations/x/run", false), None);
        // Deciding on what Moli proposed is a decision, like an approval.
        for path in [
            "/api/assistant/proposals/3",
            "/api/assistant/turns/3/correct",
            "/api/assistant/rules/3",
        ] {
            assert_eq!(
                budget(&Method::POST, path, true),
                Some(("decide", 30)),
                "{path}"
            );
        }
        assert_eq!(budget(&Method::GET, "/api/assistant/rules", true), None);
    }
}
