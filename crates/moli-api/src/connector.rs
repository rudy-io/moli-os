//! The remote connector (direct mode): an assistant (Claude, ChatGPT…)
//! reaches the house's MCP from the Internet with an OAuth token of its own.
//!
//! Off until the house declares `[mcp.remote] url` in its file. Then the box
//! is its own authorization server (docs/superpowers/specs/
//! 2026-12-11-connecteur-distant-design.md, § 4):
//!
//! - the assistant registers (`/oauth/register`, DCR, return addresses on
//!   the closed list only) and opens `/oauth/authorize` (PKCE `S256`);
//! - that page asks for no password: it shows a short code, which a person
//!   types in the dashboard (Réglages › Connecteurs), lowers the scope if
//!   they wish, and confirms with the house's code. That makes a **grant**;
//! - the page then sends the assistant back with a one-time code (60 s),
//!   traded at `/oauth/token` for an access token (1 h) and a rotating
//!   refresh token; a refresh token that comes back once used revokes the
//!   grant (replay);
//! - `/connector/mcp` checks the token on every request and serves the tools
//!   of the grant's scope, the guard applying as for any agent.
//!
//! What is kept: the grants and the registered clients, in the hub's own
//! secrets, tokens by their SHA-256 only. The waiting authorizations and the
//! one-time codes live in memory.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::mcp::Scope;
use moli_core::{ConnectorEvent, Origin};
use moli_runtime::Hub;

/// Where the grants live in the hub's own secrets (`core/…`).
const STORE_KEY: &str = "connectors";
/// The path of the connector's MCP: outside `/mcp`, where an admin key
/// is never read.
pub const MCP_PATH: &str = "/connector/mcp";
/// A waiting authorization: its code is typed within this.
const PENDING_FOR: Duration = Duration::from_secs(10 * 60);
/// A one-time authorization code, traded within this.
const CODE_FOR: Duration = Duration::from_secs(60);
/// An access token.
pub(crate) const ACCESS_FOR_S: u64 = 3600;
/// A refresh token unused this long is dead.
const REFRESH_IDLE_MS: u64 = 30 * 24 * 3600 * 1000;
/// Waiting authorizations, in all and per caller (an IPv6 caller by its
/// /64).
const MAX_PENDING: usize = 5000;
const MAX_PENDING_PER_CALLER: usize = 5;
/// Waiting authorizations of one client: registering is free, so the
/// callers' cap alone does not hold.
const MAX_PENDING_PER_CLIENT: usize = 5;
/// A refresh token traded this long ago or less comes back: two requests
/// at once, or a retry after a lost answer, not a theft.
const REPLAY_GRACE_MS: u64 = 60_000;
/// Calls to the MCP per grant and per minute.
const CALLS_PER_MINUTE: u32 = 120;
/// Clients registered and not yet granted, in memory only.
const MAX_FRESH_CLIENTS: usize = 500;
/// Grants a house keeps.
const MAX_GRANTS: usize = 100;
/// The durations a person picks, in days.
pub(crate) const DAYS: [u32; 3] = [30, 90, 365];
/// Characters of a code a person types: no I, L, O, 0 nor 1.
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
/// The assistants' return addresses, closed by default (I1): Claude's,
/// ChatGPT's (`/connector_platform_oauth_redirect`, `/connector/oauth/…`);
/// the house adds its own in the file. The local loopback (Claude Code) is
/// always let through, in plain HTTP as the RFC 8252 asks.
const RETURN_HOSTS: [&str; 3] = ["claude.ai", "claude.com", "chatgpt.com"];

/// `[mcp.remote]`, as the executable read it.
#[derive(Clone, Debug, Default)]
pub struct ConnectorOptions {
    /// The connector's public address, e.g. `https://maison.example/connector/mcp`.
    pub url: String,
    /// The longest grant a person may give, in days (default 365).
    pub max_days: u32,
    /// More hosts an assistant may be sent back to (`claude.ai` and
    /// `chatgpt.com` always may).
    pub redirect_hosts: Vec<String>,
    /// `camera_snapshot` on the connector (off: images stay home).
    pub cameras: bool,
    /// `history_sql` on the connector (off: it reads all the history,
    /// without the rooms' filter).
    pub history_sql: bool,
}

impl ConnectorOptions {
    /// The URL must be `https://host[:port]/connector/mcp`.
    ///
    /// # Errors
    /// What is wrong with it, for the file's reader.
    pub fn check(&self) -> Result<(), String> {
        let issuer = issuer_of(&self.url).ok_or_else(|| {
            format!(
                "[mcp.remote] url: {:?} is not https://<host>{MCP_PATH}",
                self.url
            )
        })?;
        if issuer.contains('@') || issuer.contains('?') || issuer.contains('#') {
            return Err(format!("[mcp.remote] url: {:?}", self.url));
        }
        if !(1..=365).contains(&self.max_days) {
            return Err("[mcp.remote] max_days: 1 to 365".to_owned());
        }
        for host in &self.redirect_hosts {
            if host.is_empty() || host.contains(['/', ':', '@', ' ']) {
                return Err(format!(
                    "[mcp.remote] redirect_hosts: {host:?} is a host name"
                ));
            }
        }
        Ok(())
    }

    /// The host the assistants call the house by, for the host guard.
    #[must_use]
    pub fn host(&self) -> Option<String> {
        let issuer = issuer_of(&self.url)?;
        Some(issuer.trim_start_matches("https://").to_owned())
    }
}

/// `https://host[:port]` of `https://host[:port]/connector/mcp`.
fn issuer_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.strip_suffix(MCP_PATH)?;
    (!authority.is_empty() && !authority.contains('/'))
        .then(|| format!("https://{}", authority.to_ascii_lowercase()))
}

/// What a grant lets an assistant do: emboîtées, as a person reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Level {
    /// « Lire ».
    Lire,
    /// « Lire et piloter ».
    Piloter,
    /// « Lire, piloter et configurer ».
    Configurer,
}

impl Level {
    pub(crate) fn scope(self) -> Scope {
        match self {
            Self::Lire => Scope::Read,
            Self::Piloter => Scope::Control,
            Self::Configurer => Scope::Configure,
        }
    }

    /// Its place among [`Level::ALL`].
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Lire => 0,
            Self::Piloter => 1,
            Self::Configurer => 2,
        }
    }

    pub(crate) const ALL: [Self; 3] = [Self::Lire, Self::Piloter, Self::Configurer];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Lire => "lire",
            Self::Piloter => "piloter",
            Self::Configurer => "configurer",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "lire" => Some(Self::Lire),
            "piloter" => Some(Self::Piloter),
            "configurer" => Some(Self::Configurer),
            _ => None,
        }
    }

    /// An OAuth `scope` (space-separated): the highest asked for. None
    /// asked: the highest, the person chooses. `offline_access` is a
    /// refresh token's, always given.
    fn asked(scope: Option<&str>) -> Result<Self, String> {
        let mut highest = None;
        for word in scope.unwrap_or_default().split_ascii_whitespace() {
            if word == "offline_access" {
                continue;
            }
            let level = Self::parse(word).ok_or_else(|| format!("unknown scope {word:?}"))?;
            highest = highest.max(Some(level));
        }
        Ok(highest.unwrap_or(Self::Configurer))
    }
}

/// `scopes_supported`, as published.
pub(crate) const SCOPES: [&str; 4] = ["lire", "piloter", "configurer", "offline_access"];

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Client {
    id: String,
    name: String,
    redirect_uris: Vec<String>,
    created: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Token {
    hash: String,
    expires: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Grant {
    pub(crate) id: String,
    client_id: String,
    pub(crate) client_name: String,
    redirect_uri: String,
    pub(crate) level: Level,
    /// The person who gave it (their id), when the house knows them.
    pub(crate) person: Option<String>,
    /// When that person was added to the house: one removed then added
    /// again under the same name does not get it back.
    #[serde(default)]
    person_since: u64,
    /// Who gave it, as the dashboard says it.
    pub(crate) by: String,
    pub(crate) created: u64,
    pub(crate) expires: u64,
    #[serde(default)]
    pub(crate) last_used: Option<u64>,
    #[serde(default)]
    access: Vec<Token>,
    #[serde(default)]
    refresh: Option<Token>,
    /// Refresh tokens already traded: one coming back is a replay.
    #[serde(default)]
    spent: Vec<Spent>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Spent {
    hash: String,
    /// When it was traded (ms).
    at: u64,
}

impl Grant {
    /// The host the assistant is sent back to, as is (`claude.ai`).
    pub(crate) fn redirect_host(&self) -> String {
        host_of(&self.redirect_uri).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    grants: Vec<Grant>,
    #[serde(default)]
    clients: Vec<Client>,
    /// Every grant suspended (« couper l'accès distant »).
    #[serde(default)]
    suspended: bool,
}

/// An authorization waiting for a person to type its code.
#[derive(Debug)]
struct Pending {
    user_code: String,
    /// What the assistant's browser polls with (never shown elsewhere).
    request: String,
    caller: String,
    /// Where it was started from, for the person who types the code: the
    /// address, and its country when Cloudflare says it.
    from: String,
    country: Option<String>,
    client_id: String,
    client_name: String,
    redirect_uri: String,
    challenge: String,
    state: Option<String>,
    asked: Level,
    since: Instant,
    granted: Option<String>,
}

#[derive(Debug)]
struct Code {
    hash: String,
    grant: String,
    client_id: String,
    redirect_uri: String,
    challenge: String,
    since: Instant,
}

/// What `/oauth/authorize` answers.
pub(crate) enum Waiting {
    /// Show this code (`ABCD-EFGH`), and keep polling with `request`.
    Code {
        user_code: String,
        request: String,
        client: String,
        host: String,
    },
    /// Send the browser there.
    Done(String),
}

/// What the dashboard shows of a waiting authorization.
#[derive(Debug, Serialize)]
pub(crate) struct Asking {
    pub(crate) client: String,
    pub(crate) redirect_host: String,
    pub(crate) scope: Level,
    /// Seconds since the assistant's page was opened.
    pub(crate) age_s: u64,
    /// The address it was opened from (`?` when unknown) and its country.
    pub(crate) from: String,
    pub(crate) country: Option<String>,
    /// Same address (IPv6: same /64) as the person typing: most likely
    /// their own screen.
    pub(crate) same_place: bool,
}

/// An OAuth error: its code and a sentence.
#[derive(Debug)]
pub(crate) struct OAuthError(pub(crate) &'static str, pub(crate) String);

fn oauth(code: &'static str, why: impl Into<String>) -> OAuthError {
    OAuthError(code, why.into())
}

/// Tokens handed to an assistant.
#[derive(Debug, Serialize)]
pub(crate) struct Tokens {
    pub(crate) access_token: String,
    pub(crate) token_type: &'static str,
    pub(crate) expires_in: u64,
    pub(crate) refresh_token: String,
    pub(crate) scope: &'static str,
}

/// The connector's grants, clients and waiting authorizations.
pub(crate) struct Connectors {
    hub: Hub,
    people: Arc<crate::people::People>,
    pub(crate) options: ConnectorOptions,
    pub(crate) issuer: String,
    book: Mutex<Book>,
    /// Registered, not granted yet: never written.
    fresh: Mutex<Vec<Client>>,
    pending: Mutex<Vec<Pending>>,
    codes: Mutex<Vec<Code>>,
    /// Calls per grant this minute.
    calls: Mutex<std::collections::HashMap<String, (u64, u32)>>,
    /// The kept grants could not be read: nothing is written over them.
    broken: bool,
    /// A first use marked and not yet written.
    dirty: std::sync::atomic::AtomicBool,
    write: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for Connectors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connectors")
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    // No random source: tokens nobody can guess cannot be made; an empty
    // one matches nothing (every check refuses it).
    if SystemRandom::new().fill(&mut buf).is_err() {
        return String::new();
    }
    hex(&buf)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn fingerprint(secret: &str) -> String {
    hex(digest(&SHA256, secret.as_bytes()).as_ref())
}

/// Equal, in a time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// 8 characters a person types, from [`ALPHABET`].
fn user_code() -> Option<String> {
    let mut buf = [0u8; 8];
    SystemRandom::new().fill(&mut buf).ok()?;
    // 256 = 8 × 31 + 8: the 8 highest bytes would favour the first letters.
    if buf.iter().any(|b| *b >= 248) {
        return user_code();
    }
    Some(
        buf.iter()
            .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
            .collect(),
    )
}

/// Where a caller is, for counting and comparing: an IPv6 address by its
/// /64 (one line gets a whole /64), an IPv4 address as is, any other key
/// (`access:<e-mail>`) as is.
pub(crate) fn place(key: &str) -> String {
    let ip = key.parse::<std::net::IpAddr>().ok().or_else(|| {
        key.split_once(':')
            .and_then(|(_, rest)| rest.parse::<std::net::IpAddr>().ok())
    });
    match ip {
        Some(std::net::IpAddr::V6(v6)) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        Some(std::net::IpAddr::V4(v4)) => v4.to_string(),
        None => key.to_owned(),
    }
}

/// A code as typed (`abcd-efgh`, spaces) as kept (`ABCDEFGH`).
pub(crate) fn typed(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// `ABCD-EFGH`, as shown.
fn shown(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a}-{b}")
}

fn host_of(uri: &str) -> Option<String> {
    let rest = uri
        .strip_prefix("https://")
        .or_else(|| uri.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') || authority.is_empty() {
        return None;
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?.to_owned(),
        None => authority.split(':').next()?.to_owned(),
    };
    Some(host.to_ascii_lowercase())
}

/// The PKCE check: `BASE64URL(SHA256(verifier)) == challenge`.
fn pkce(verifier: &str, challenge: &str) -> bool {
    use base64::Engine as _;
    let ok_chars = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
    };
    if !(43..=128).contains(&verifier.len()) || !ok_chars(verifier) {
        return false;
    }
    let computed = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(digest(&SHA256, verifier.as_bytes()).as_ref());
    same(&computed, challenge)
}

/// `%`-encoding of a query value.
pub(crate) fn encode(value: &str) -> String {
    use std::fmt::Write as _;
    value.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

/// What an authorization request carries (`/oauth/authorize`).
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Authorize {
    pub(crate) response_type: Option<String>,
    pub(crate) client_id: Option<String>,
    pub(crate) redirect_uri: Option<String>,
    pub(crate) code_challenge: Option<String>,
    pub(crate) code_challenge_method: Option<String>,
    pub(crate) state: Option<String>,
    pub(crate) scope: Option<String>,
    pub(crate) resource: Option<String>,
    /// A waiting authorization, polled by the page itself.
    pub(crate) request: Option<String>,
}

impl Connectors {
    /// The house's connector; `options` checked already.
    pub(crate) fn open(
        hub: Hub,
        people: Arc<crate::people::People>,
        options: ConnectorOptions,
    ) -> Option<Self> {
        let issuer = issuer_of(&options.url)?;
        let mut broken = false;
        let book = hub
            .core_secret(STORE_KEY)
            .and_then(|json| match serde_json::from_str(&json) {
                Ok(book) => Some(book),
                Err(e) => {
                    // Kept as they are, for a person to look at: written
                    // over, every grant would be lost for good (I5).
                    tracing::error!(error = %e, "connector grants unreadable: remote access off, nothing written until fixed");
                    broken = true;
                    None
                }
            })
            .unwrap_or_else(|| Book {
                suspended: broken,
                ..Book::default()
            });
        Some(Self {
            hub,
            people,
            options,
            issuer,
            book: Mutex::new(book),
            fresh: Mutex::new(Vec::new()),
            pending: Mutex::new(Vec::new()),
            codes: Mutex::new(Vec::new()),
            calls: Mutex::new(std::collections::HashMap::new()),
            broken,
            dirty: std::sync::atomic::AtomicBool::new(false),
            write: tokio::sync::Mutex::new(()),
        })
    }

    async fn save(&self) {
        if self.broken {
            tracing::error!("connector grants unreadable: change not written");
            return;
        }
        let _guard = self.write.lock().await;
        let json = serde_json::to_string(&*lock(&self.book)).unwrap_or_default();
        if let Err(e) = self.hub.store_core_secret(STORE_KEY, &json).await {
            // A removal not written would come back at the next start.
            tracing::error!(error = %e, "connector grants not written: kept in memory only");
        }
    }

    /// Whether a grant may call once more this minute.
    pub(crate) fn allow(&self, grant: &str) -> bool {
        let minute = now_ms() / 60_000;
        let mut calls = lock(&self.calls);
        calls.retain(|_, (m, _)| *m == minute);
        let count = &mut calls.entry(grant.to_owned()).or_insert((minute, 0)).1;
        *count += 1;
        *count <= CALLS_PER_MINUTE
    }

    /// Whether `uri` is a return address an assistant may register.
    fn return_allowed(&self, uri: &str) -> bool {
        if uri.contains('#')
            || uri.len() > 512
            || uri.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return false;
        }
        let Some(host) = host_of(uri) else {
            return false;
        };
        if uri.starts_with("http://") {
            return matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1");
        }
        RETURN_HOSTS.contains(&host.as_str())
            || self
                .options
                .redirect_hosts
                .iter()
                .any(|h| h.eq_ignore_ascii_case(&host))
            || matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1")
    }

    /// Dynamic client registration (RFC 7591): a public client, its return
    /// addresses on the closed list.
    pub(crate) fn register(
        &self,
        name: Option<&str>,
        redirect_uris: &[String],
        auth_method: Option<&str>,
    ) -> Result<(String, String, Vec<String>), OAuthError> {
        // A public client only: another method asked is answered `none`
        // (RFC 7591 § 3.2.1 lets the server change it), no secret given.
        let _ = auth_method;
        if redirect_uris.is_empty() || redirect_uris.len() > 5 {
            return Err(oauth("invalid_redirect_uri", "1 to 5 redirect_uris"));
        }
        if let Some(bad) = redirect_uris.iter().find(|u| !self.return_allowed(u)) {
            return Err(oauth(
                "invalid_redirect_uri",
                format!(
                    "{bad} is not a return address this house allows ([mcp.remote] redirect_hosts)"
                ),
            ));
        }
        let name: String = name
            .unwrap_or("assistant")
            .chars()
            .filter(|c| !c.is_control() && !invisible(*c))
            .take(60)
            .collect();
        let client = Client {
            id: format!("mc_{}", random_hex(12)),
            name: if name.trim().is_empty() {
                "assistant".to_owned()
            } else {
                name
            },
            redirect_uris: redirect_uris.to_vec(),
            created: now_ms(),
        };
        {
            // In memory until a person grants it (a stranger's registration
            // writes nothing); the oldest makes room.
            let mut fresh = lock(&self.fresh);
            while fresh.len() >= MAX_FRESH_CLIENTS {
                fresh.remove(0);
            }
            fresh.push(client.clone());
        }
        tracing::info!(
            client = client.id,
            name = client.name,
            "connector client registered"
        );
        Ok((client.id, client.name, client.redirect_uris))
    }

    /// `/oauth/authorize`: a new authorization (a code to type), or the
    /// state of one the page polls.
    pub(crate) fn authorize(
        &self,
        ask: &Authorize,
        caller: &str,
        from: &str,
        country: Option<&str>,
    ) -> Result<Waiting, OAuthError> {
        let now = Instant::now();
        if let Some(request) = &ask.request {
            return self.poll(request, now);
        }
        let client_id = ask.client_id.as_deref().unwrap_or_default();
        let client = self
            .client(client_id)
            .ok_or_else(|| oauth("invalid_client", "unknown client: register first"))?;
        let redirect_uri = ask.redirect_uri.clone().unwrap_or_default();
        if !client.redirect_uris.contains(&redirect_uri) || !self.return_allowed(&redirect_uri) {
            return Err(oauth("invalid_request", "redirect_uri is not the client's"));
        }
        // From here, the assistant hears of a refusal at its return address
        // (RFC 6749 § 4.1.2.1) instead of waiting on a page.
        if lock(&self.book).suspended {
            return Ok(Waiting::Done(self.refusal(
                &redirect_uri,
                "access_denied",
                ask.state.as_deref(),
            )));
        }
        if ask.response_type.as_deref() != Some("code") {
            return Err(oauth(
                "unsupported_response_type",
                "response_type code only",
            ));
        }
        if ask.code_challenge_method.as_deref() != Some("S256") {
            return Err(oauth("invalid_request", "PKCE S256 is required"));
        }
        let challenge = ask.code_challenge.clone().unwrap_or_default();
        if challenge.len() != 43
            || !challenge
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(oauth(
                "invalid_request",
                "code_challenge: BASE64URL(SHA256)",
            ));
        }
        if ask
            .resource
            .as_deref()
            .is_some_and(|r| !r.eq_ignore_ascii_case(&self.options.url))
        {
            return Err(oauth("invalid_target", "resource is not this connector"));
        }
        if ask.state.as_deref().is_some_and(|s| s.len() > 512) {
            return Err(oauth("invalid_request", "state too long"));
        }
        let asked = Level::asked(ask.scope.as_deref()).map_err(|e| oauth("invalid_scope", e))?;
        let user_code = user_code().ok_or_else(|| oauth("server_error", "no random source"))?;
        let request = random_hex(32);
        let caller = place(caller);
        let mut pending = lock(&self.pending);
        pending.retain(|p| now.duration_since(p.since) < PENDING_FOR);
        if pending.len() >= MAX_PENDING
            || pending.iter().filter(|p| p.caller == caller).count() >= MAX_PENDING_PER_CALLER
            || pending.iter().filter(|p| p.client_id == client.id).count() >= MAX_PENDING_PER_CLIENT
        {
            return Err(oauth(
                "temporarily_unavailable",
                "too many authorizations waiting",
            ));
        }
        pending.push(Pending {
            user_code: user_code.clone(),
            request: request.clone(),
            from: from.to_owned(),
            country: country.map(|c| {
                c.chars()
                    .filter(char::is_ascii_alphabetic)
                    .take(2)
                    .collect()
            }),
            caller,
            client_id: client.id,
            client_name: client.name.clone(),
            redirect_uri: redirect_uri.clone(),
            challenge,
            state: ask.state.clone(),
            asked,
            since: now,
            granted: None,
        });
        Ok(Waiting::Code {
            user_code: shown(&user_code),
            request,
            client: client.name,
            host: host_of(&redirect_uri).unwrap_or_default(),
        })
    }

    /// A client registered, granted or not.
    fn client(&self, id: &str) -> Option<Client> {
        let kept = lock(&self.book)
            .clients
            .iter()
            .find(|c| c.id == id)
            .cloned();
        kept.or_else(|| lock(&self.fresh).iter().find(|c| c.id == id).cloned())
    }

    /// The return address with an OAuth error (`access_denied`).
    fn refusal(&self, redirect_uri: &str, error: &str, state: Option<&str>) -> String {
        let sep = if redirect_uri.contains('?') { '&' } else { '?' };
        let mut to = format!(
            "{redirect_uri}{sep}error={error}&iss={}",
            encode(&self.issuer)
        );
        if let Some(state) = state {
            to.push_str("&state=");
            to.push_str(&encode(state));
        }
        to
    }

    fn poll(&self, request: &str, now: Instant) -> Result<Waiting, OAuthError> {
        let mut pending = lock(&self.pending);
        pending.retain(|p| now.duration_since(p.since) < PENDING_FOR);
        let at = pending
            .iter()
            .position(|p| same(&p.request, request))
            .ok_or_else(|| oauth("access_denied", "this authorization expired: start again"))?;
        let Some(grant) = pending[at].granted.clone() else {
            let p = &pending[at];
            return Ok(Waiting::Code {
                user_code: shown(&p.user_code),
                request: p.request.clone(),
                client: p.client_name.clone(),
                host: host_of(&p.redirect_uri).unwrap_or_default(),
            });
        };
        let p = pending.remove(at);
        drop(pending);
        let code = random_hex(32);
        let mut codes = lock(&self.codes);
        codes.retain(|c| now.duration_since(c.since) < CODE_FOR);
        codes.push(Code {
            hash: fingerprint(&code),
            grant,
            client_id: p.client_id,
            redirect_uri: p.redirect_uri.clone(),
            challenge: p.challenge,
            since: now,
        });
        let sep = if p.redirect_uri.contains('?') {
            '&'
        } else {
            '?'
        };
        let mut to = format!(
            "{}{sep}code={code}&iss={}",
            p.redirect_uri,
            encode(&self.issuer)
        );
        if let Some(state) = &p.state {
            to.push_str("&state=");
            to.push_str(&encode(state));
        }
        Ok(Waiting::Done(to))
    }

    /// What a waiting authorization asks, for the person who typed its code.
    /// `typer` is the caller key of the person typing it.
    pub(crate) fn asking(&self, code: &str, typer: &str) -> Option<Asking> {
        let code = typed(code);
        let now = Instant::now();
        let mut pending = lock(&self.pending);
        pending.retain(|p| now.duration_since(p.since) < PENDING_FOR);
        pending
            .iter()
            .find(|p| p.granted.is_none() && same(&p.user_code, &code))
            .map(|p| Asking {
                client: p.client_name.clone(),
                redirect_host: host_of(&p.redirect_uri).unwrap_or_default(),
                scope: p.asked,
                age_s: now.duration_since(p.since).as_secs(),
                from: p.from.clone(),
                country: p.country.clone(),
                same_place: p.caller == place(typer),
            })
    }

    /// A person typed the code and confirmed with the house's code: the
    /// grant, at most what was asked, for `days`.
    pub(crate) async fn grant(
        &self,
        code: &str,
        level: Option<Level>,
        days: u32,
        person: String,
        by: String,
    ) -> Result<Grant, &'static str> {
        if self.broken {
            return Err("store");
        }
        if !DAYS.contains(&days) || days > self.options.max_days {
            return Err("days");
        }
        let person_since = self.people.since(&person).ok_or("person")?;
        // A guest is bounded to its rooms; a grant is not: none of its own.
        if self.people.get(&person).is_none_or(|p| p.is_guest()) {
            return Err("person");
        }
        let code = typed(code);
        let now = Instant::now();
        let grant = {
            let mut pending = lock(&self.pending);
            pending.retain(|p| now.duration_since(p.since) < PENDING_FOR);
            let p = pending
                .iter_mut()
                .find(|p| p.granted.is_none() && same(&p.user_code, &code))
                .ok_or("code")?;
            let level = level.unwrap_or(p.asked);
            if level > p.asked {
                return Err("scope");
            }
            let created = now_ms();
            let grant = Grant {
                id: format!("g{}", random_hex(6)),
                client_id: p.client_id.clone(),
                client_name: p.client_name.clone(),
                redirect_uri: p.redirect_uri.clone(),
                level,
                person: Some(person),
                person_since,
                by,
                created,
                expires: created + u64::from(days) * 24 * 3600 * 1000,
                last_used: None,
                access: Vec::new(),
                refresh: None,
                spent: Vec::new(),
            };
            let mut book = lock(&self.book);
            if book.suspended {
                return Err("suspended");
            }
            book.grants.retain(|g| g.expires > created);
            if book.grants.len() >= MAX_GRANTS {
                return Err("full");
            }
            book.grants.push(grant.clone());
            // The client is kept from now on, with its grant.
            let fresh = lock(&self.fresh)
                .iter()
                .find(|c| c.id == grant.client_id)
                .cloned();
            if !book.clients.iter().any(|c| c.id == grant.client_id) {
                // Gone from memory meanwhile (many registrations): the
                // waiting request names it, with its return address.
                book.clients.push(fresh.unwrap_or_else(|| Client {
                    id: grant.client_id.clone(),
                    name: grant.client_name.clone(),
                    redirect_uris: vec![grant.redirect_uri.clone()],
                    created,
                }));
            }
            p.granted = Some(grant.id.clone());
            grant
        };
        self.save().await;
        tracing::info!(
            grant = grant.id,
            client = grant.client_name,
            scope = grant.level.name(),
            by = grant.by,
            "connector granted"
        );
        self.journal(
            Origin::Ui,
            Some(grant.by.clone()),
            ConnectorEvent::Granted,
            Some(&grant),
        );
        // The house hears of it, as of a new phone (I8).
        self.tell(moli_i18n::tr!(
            "connecteur.avis.accorde",
            client = grant.client_name,
            scope = moli_i18n::tr!(&format!("connecteur.portee.{}", grant.level.name())),
            days = days,
            by = grant.by
        ));
        Ok(grant)
    }

    /// Journals a grant's event (never a token).
    fn journal(
        &self,
        origin: Origin,
        actor: Option<String>,
        event: ConnectorEvent,
        grant: Option<&Grant>,
    ) {
        self.hub.record_connector(
            origin,
            actor,
            event,
            grant.map(|g| g.id.clone()),
            grant.map(|g| g.client_name.clone()),
            grant.map(|g| g.level.name().to_owned()),
        );
    }

    /// Who acts through a grant, in the journal: never what the client
    /// calls itself alone.
    fn actor(grant: &Grant) -> String {
        moli_i18n::tr!(
            "connecteur.acteur",
            client = grant.client_name,
            by = grant.by
        )
    }

    /// The grants a demoted person no longer holds go (a guest holds none,
    /// a member no `configurer`): they would come back with the role.
    pub(crate) fn watch(self: &Arc<Self>) {
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let mut demoted = self.people.demotions();
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let person = match demoted.recv().await {
                    Ok(person) => Some(person),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => None,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                let Some(me) = me.upgrade() else { return };
                me.drop_demoted(person.as_deref()).await;
            }
        });
    }

    async fn drop_demoted(&self, person: Option<&str>) {
        let gone: Vec<Grant> = {
            let mut book = lock(&self.book);
            let (gone, kept): (Vec<Grant>, Vec<Grant>) =
                std::mem::take(&mut book.grants).into_iter().partition(|g| {
                    person.is_none_or(|p| g.person.as_deref() == Some(p)) && !self.still_here(g)
                });
            book.grants = kept;
            gone
        };
        if gone.is_empty() {
            return;
        }
        self.save().await;
        for grant in &gone {
            tracing::warn!(grant = grant.id, "connector grant removed: role lessened");
            self.journal(
                Origin::Ui,
                Some(Self::actor(grant)),
                ConnectorEvent::PersonGone,
                Some(grant),
            );
        }
    }

    /// A first use was marked: written once, so that a restart does not
    /// journal it again.
    pub(crate) async fn save_if_used(&self) {
        if self.dirty.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.save().await;
        }
    }

    pub(crate) fn suspended(&self) -> bool {
        lock(&self.book).suspended
    }

    /// The kept grants could not be read (nothing comes back on).
    pub(crate) fn broken(&self) -> bool {
        self.broken
    }

    /// A notice for the house.
    fn tell(&self, message: String) {
        self.hub.notice(moli_core::Notice {
            title: Some(moli_i18n::tr!("connecteur.avis.titre")),
            message,
            from: Some("Moli".into()),
            ts: now_ms(),
            to: None,
        });
    }

    /// Whether the grant's person is still of the house (a person who
    /// leaves takes their grants along).
    /// The very person, not one added again under the same name; and an
    /// owner still, for a grant that configures.
    fn still_here(&self, grant: &Grant) -> bool {
        let Some(person) = grant.person.as_deref() else {
            return false;
        };
        // A guest holds none (bounded to its rooms, a grant is not); an
        // owner no more loses `configurer` (people.rs tells of it, and the
        // grant goes: see `drop_demoted`).
        self.people.since(person) == Some(grant.person_since)
            && self.people.get(person).is_some_and(|p| {
                !p.is_guest() && (grant.level != Level::Configurer || p.is_owner())
            })
    }

    fn issue(grant: &mut Grant, now: u64) -> Tokens {
        let access = format!("moli_ca_{}", random_hex(32));
        let refresh = format!("moli_cr_{}", random_hex(32));
        grant.access.retain(|t| t.expires > now);
        // A few live at once (a retry, two windows), never many.
        while grant.access.len() >= 4 {
            grant.access.remove(0);
        }
        grant.access.push(Token {
            hash: fingerprint(&access),
            expires: now + ACCESS_FOR_S * 1000,
        });
        grant.refresh = Some(Token {
            hash: fingerprint(&refresh),
            expires: (now + REFRESH_IDLE_MS).min(grant.expires),
        });
        Tokens {
            access_token: access,
            token_type: "Bearer",
            expires_in: ACCESS_FOR_S,
            refresh_token: refresh,
            scope: grant.level.name(),
        }
    }

    /// `grant_type=authorization_code`.
    pub(crate) async fn exchange(
        &self,
        code: &str,
        client_id: &str,
        redirect_uri: &str,
        verifier: &str,
        resource: Option<&str>,
    ) -> Result<Tokens, OAuthError> {
        let wanted = fingerprint(code);
        let now = Instant::now();
        let code = {
            let mut codes = lock(&self.codes);
            codes.retain(|c| now.duration_since(c.since) < CODE_FOR);
            let at = codes
                .iter()
                .position(|c| same(&c.hash, &wanted))
                .ok_or_else(|| oauth("invalid_grant", "unknown or expired code"))?;
            // Single use, whatever comes next.
            codes.remove(at)
        };
        if code.client_id != client_id || code.redirect_uri != redirect_uri {
            return Err(oauth("invalid_grant", "client_id or redirect_uri differ"));
        }
        if !pkce(verifier, &code.challenge) {
            return Err(oauth("invalid_grant", "code_verifier does not match"));
        }
        if resource.is_some_and(|r| !r.eq_ignore_ascii_case(&self.options.url)) {
            return Err(oauth("invalid_target", "resource is not this connector"));
        }
        let tokens = {
            let mut book = lock(&self.book);
            if book.suspended {
                return Err(oauth(
                    "temporarily_unavailable",
                    "remote access is switched off",
                ));
            }
            let now = now_ms();
            let grant = book
                .grants
                .iter_mut()
                .find(|g| g.id == code.grant && g.expires > now)
                .ok_or_else(|| oauth("invalid_grant", "the grant is gone"))?;
            Self::issue(grant, now)
        };
        self.save().await;
        Ok(tokens)
    }

    /// `grant_type=refresh_token`: rotated; one already traded revokes
    /// the grant.
    pub(crate) async fn refresh(&self, token: &str, client_id: &str) -> Result<Tokens, OAuthError> {
        let wanted = fingerprint(token);
        let now = now_ms();
        // What was removed, and why, for the journal once the lock is gone.
        let mut removed: Option<(ConnectorEvent, Grant)> = None;
        let outcome = {
            let mut book = lock(&self.book);
            if book.suspended {
                return Err(oauth(
                    "temporarily_unavailable",
                    "remote access is switched off",
                ));
            }
            // Only the one just traded may come back (two requests at once);
            // an older one is a theft.
            let replayed = book.grants.iter().enumerate().find_map(|(i, g)| {
                let at = g.spent.iter().position(|s| same(&s.hash, &wanted))?;
                let latest = at + 1 == g.spent.len();
                Some((
                    i,
                    latest && now.saturating_sub(g.spent[at].at) <= REPLAY_GRACE_MS,
                ))
            });
            if let Some((at, true)) = replayed {
                // Just traded: two requests at once, or a retry. Logged:
                // a thief a little ahead of the client would look the same.
                tracing::warn!(
                    grant = book.grants[at].id,
                    "connector: refresh token just traded came back"
                );
                return Err(oauth(
                    "invalid_grant",
                    "refresh token already used: use the newer one",
                ));
            }
            if let Some((at, false)) = replayed {
                removed = Some((ConnectorEvent::Replayed, book.grants.remove(at)));
                Err(oauth(
                    "invalid_grant",
                    "refresh token reused: the grant is revoked",
                ))
            } else {
                let at = book
                    .grants
                    .iter()
                    .position(|g| {
                        g.refresh
                            .as_ref()
                            .is_some_and(|r| same(&r.hash, &wanted) && r.expires > now)
                    })
                    .ok_or_else(|| oauth("invalid_grant", "unknown or expired refresh token"))?;
                if book.grants[at].client_id != client_id || book.grants[at].expires <= now {
                    return Err(oauth("invalid_grant", "not this client's, or expired"));
                }
                if self.still_here(&book.grants[at]) {
                    let grant = &mut book.grants[at];
                    let used = grant.refresh.take().map(|r| r.hash).unwrap_or_default();
                    grant.spent.push(Spent {
                        hash: used,
                        at: now,
                    });
                    if grant.spent.len() > 32 {
                        grant.spent.remove(0);
                    }
                    Ok(Self::issue(grant, now))
                } else {
                    removed = Some((ConnectorEvent::PersonGone, book.grants.remove(at)));
                    Err(oauth("invalid_grant", "the grant is gone"))
                }
            }
        };
        self.save().await;
        if let Some((event, grant)) = removed {
            tracing::warn!(
                grant = grant.id,
                client = grant.client_name,
                ?event,
                "connector grant removed"
            );
            self.journal(Origin::Mcp, Some(Self::actor(&grant)), event, Some(&grant));
            if event == ConnectorEvent::Replayed {
                self.tell(moli_i18n::tr!(
                    "connecteur.avis.rejeu",
                    client = grant.client_name
                ));
            }
        }
        outcome
    }

    /// The grant an access token belongs to, and what it may do; none when
    /// anything is off (expired, revoked, suspended, a person gone).
    /// Its actor too, for the journal: `Claude (connecteur de Sam)`.
    pub(crate) fn verify(&self, token: &str) -> Option<(String, Level, String)> {
        let wanted = fingerprint(token);
        let now = now_ms();
        let mut book = lock(&self.book);
        if book.suspended {
            return None;
        }
        let grant = book.grants.iter_mut().find(|g| {
            g.expires > now
                && g.access
                    .iter()
                    .any(|t| t.expires > now && same(&t.hash, &wanted))
        })?;
        if !self.still_here(grant) {
            return None;
        }
        let first = grant.last_used.is_none();
        grant.last_used = Some(now);
        let found = (grant.id.clone(), grant.level, Self::actor(grant));
        let first = first.then(|| grant.clone());
        if first.is_some() {
            self.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        drop(book);
        if let Some(grant) = first {
            self.journal(
                Origin::Mcp,
                Some(Self::actor(&grant)),
                ConnectorEvent::FirstUse,
                Some(&grant),
            );
        }
        Some(found)
    }

    /// The live grants, newest first.
    pub(crate) fn grants(&self) -> (Vec<Grant>, bool) {
        let now = now_ms();
        let book = lock(&self.book);
        let mut grants: Vec<Grant> = book
            .grants
            .iter()
            .filter(|g| g.expires > now && self.still_here(g))
            .cloned()
            .collect();
        grants.sort_by_key(|g| std::cmp::Reverse(g.created));
        (grants, book.suspended)
    }

    pub(crate) fn get(&self, id: &str) -> Option<Grant> {
        lock(&self.book).grants.iter().find(|g| g.id == id).cloned()
    }

    /// Revokes one grant (`Some`) or all of them, by `by`; how many went.
    pub(crate) async fn revoke(&self, id: Option<&str>, by: &str) -> usize {
        let gone: Vec<Grant> = {
            let mut book = lock(&self.book);
            let (gone, kept): (Vec<Grant>, Vec<Grant>) = std::mem::take(&mut book.grants)
                .into_iter()
                .partition(|g| id.is_none_or(|id| g.id == id));
            book.grants = kept;
            // A client no grant names is forgotten with it.
            let Book {
                grants, clients, ..
            } = &mut *book;
            clients.retain(|c| grants.iter().any(|g| g.client_id == c.id));
            gone
        };
        if !gone.is_empty() {
            self.save().await;
            tracing::info!(
                grant = id.unwrap_or("all"),
                gone = gone.len(),
                "connector revoked"
            );
            for grant in &gone {
                self.journal(
                    Origin::Ui,
                    Some(by.to_owned()),
                    ConnectorEvent::Revoked,
                    Some(grant),
                );
            }
        }
        gone.len()
    }

    /// Suspends every grant, or lets them be used again, by `by`.
    pub(crate) async fn suspend(&self, suspended: bool, by: &str) {
        lock(&self.book).suspended = suspended;
        if suspended {
            lock(&self.pending).clear();
            lock(&self.codes).clear();
        }
        self.save().await;
        tracing::info!(suspended, "connector remote access");
        let event = if suspended {
            ConnectorEvent::Suspended
        } else {
            ConnectorEvent::Resumed
        };
        self.journal(Origin::Ui, Some(by.to_owned()), event, None);
    }
}

/// Characters that change how a text reads without showing (direction
/// marks, zero widths): not in a client's name.
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_url_is_https_and_ends_with_the_connector_path() {
        let ok = ConnectorOptions {
            url: "https://Maison.example/connector/mcp".into(),
            max_days: 365,
            ..ConnectorOptions::default()
        };
        assert!(ok.check().is_ok());
        assert_eq!(ok.host().as_deref(), Some("maison.example"));
        for url in [
            "http://maison.example/connector/mcp",
            "https://maison.example/mcp",
            "https://maison.example/x/connector/mcp",
            "https:///connector/mcp",
            "https://user@example.com/connector/mcp",
        ] {
            let bad = ConnectorOptions {
                url: url.into(),
                ..ok.clone()
            };
            assert!(bad.check().is_err(), "{url}");
        }
    }

    #[test]
    fn a_code_reads_without_ambiguity() {
        for _ in 0..200 {
            let code = user_code().unwrap();
            assert_eq!(code.len(), 8);
            assert!(code.bytes().all(|b| ALPHABET.contains(&b)), "{code}");
        }
        assert_eq!(typed(" abcd-efgh "), "ABCDEFGH");
        assert_eq!(shown("ABCDEFGH"), "ABCD-EFGH");
    }

    #[test]
    fn scopes_nest_and_the_highest_asked_counts() {
        assert_eq!(Level::asked(Some("lire")).unwrap(), Level::Lire);
        assert_eq!(
            Level::asked(Some("lire piloter offline_access")).unwrap(),
            Level::Piloter
        );
        assert_eq!(Level::asked(None).unwrap(), Level::Configurer);
        assert!(Level::asked(Some("admin")).is_err());
        assert!(Level::Lire < Level::Piloter && Level::Piloter < Level::Configurer);
    }

    #[test]
    fn pkce_is_s256() {
        // RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(pkce(verifier, challenge));
        assert!(!pkce(
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXx",
            challenge
        ));
        assert!(!pkce("short", challenge));
    }

    #[test]
    fn hosts_are_read_from_the_authority_only() {
        assert_eq!(
            host_of("https://claude.ai/api/mcp/auth_callback").as_deref(),
            Some("claude.ai")
        );
        assert_eq!(
            host_of("http://127.0.0.1:3333/cb").as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(host_of("https://claude.ai@example.com/cb"), None);
        assert_eq!(host_of("https://[::1]:80/cb").as_deref(), Some("::1"));
        assert_eq!(encode("a b&c"), "a%20b%26c");
    }
}
