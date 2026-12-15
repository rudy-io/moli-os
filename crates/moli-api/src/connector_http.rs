//! The connector's routes: its OAuth metadata and endpoints (public, the
//! assistants' servers call them), its MCP (`/connector/mcp`, an access
//! token and nothing else) and the dashboard's page (Réglages › Connecteurs).
//! The rules are in `connector.rs`.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, Path, Query, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use rmcp::transport::streamable_http_server::{
    StreamableHttpService, session::local::LocalSessionManager,
};
use serde::Deserialize;
use serde_json::json;
use tower::ServiceExt as _;

use crate::caller::{Caller, Via};
use crate::connector::{Authorize, Connectors, Level, MCP_PATH, OAuthError, SCOPES, Waiting};
use crate::mcp::MoliMcp;
use crate::people::People;
use crate::session::Sessions;

/// The house's connector, when `[mcp.remote]` declares it.
#[derive(Clone, Debug)]
pub(crate) struct Remote(pub(crate) Option<Arc<Connectors>>);

type Service = StreamableHttpService<MoliMcp, LocalSessionManager>;

/// The connector's MCP, one service per scope (`lire`, `piloter`,
/// `configurer`): a grant reaches the tools of its own only.
#[derive(Clone)]
pub(crate) struct Mcp(pub(crate) Option<Arc<[Service; 3]>>);

impl std::fmt::Debug for Mcp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Mcp").field(&self.0.is_some()).finish()
    }
}

fn not_here() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": moli_i18n::tr!("connecteur.absent") })),
    )
        .into_response()
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `/.well-known/oauth-protected-resource` (RFC 9728), and its variant
/// suffixed with the connector's path.
pub(crate) async fn resource_metadata(Extension(Remote(remote)): Extension<Remote>) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    Json(json!({
        "resource": c.options.url,
        "authorization_servers": [c.issuer],
        "scopes_supported": SCOPES,
        "bearer_methods_supported": ["header"],
        "resource_name": "Moli OS",
    }))
    .into_response()
}

/// `/.well-known/oauth-authorization-server` (RFC 8414).
pub(crate) async fn server_metadata(Extension(Remote(remote)): Extension<Remote>) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    let at = |path: &str| format!("{}{path}", c.issuer);
    Json(json!({
        "issuer": c.issuer,
        "authorization_endpoint": at("/oauth/authorize"),
        "token_endpoint": at("/oauth/token"),
        "registration_endpoint": at("/oauth/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": SCOPES,
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": false,
    }))
    .into_response()
}

fn oauth_error(OAuthError(code, why): OAuthError) -> Response {
    let status = if code == "invalid_client" {
        StatusCode::UNAUTHORIZED
    } else if code == "temporarily_unavailable" {
        // Switched off: the client keeps its tokens for when it comes back.
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::BAD_REQUEST
    };
    no_store(
        (
            status,
            Json(json!({ "error": code, "error_description": why })),
        )
            .into_response(),
    )
}

#[derive(Debug, Deserialize)]
pub(crate) struct Registration {
    #[serde(default)]
    redirect_uris: Vec<String>,
    client_name: Option<String>,
    token_endpoint_auth_method: Option<String>,
}

/// `POST /oauth/register` (RFC 7591).
pub(crate) async fn register(
    Extension(Remote(remote)): Extension<Remote>,
    Json(asked): Json<Registration>,
) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    match c.register(
        asked.client_name.as_deref(),
        &asked.redirect_uris,
        asked.token_endpoint_auth_method.as_deref(),
    ) {
        Ok((id, name, redirect_uris)) => no_store(
            (
                StatusCode::CREATED,
                Json(json!({
                    "client_id": id,
                    "client_name": name,
                    "redirect_uris": redirect_uris,
                    "token_endpoint_auth_method": "none",
                    "grant_types": ["authorization_code", "refresh_token"],
                    "response_types": ["code"],
                })),
            )
                .into_response(),
        ),
        Err(e) => oauth_error(e),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The page the assistant opens: no password, a code to type at home.
fn page(title: &str, body: &str, refresh: Option<&str>) -> String {
    let refresh = refresh.map_or_else(String::new, |to| {
        format!(
            r#"<meta http-equiv="refresh" content="3;url={}">"#,
            escape(to)
        )
    });
    format!(
        r#"<!doctype html><html lang="{lang}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="robots" content="noindex">{refresh}<title>{title}</title><style>body{{font:16px/1.5 system-ui,sans-serif;max-width:32rem;margin:3rem auto;padding:0 1.25rem;color:#1d2433;background:#f7f5f0}}h1{{font-size:1.3rem}}.code{{font:700 2.4rem/1.2 ui-monospace,monospace;letter-spacing:.12em;padding:1rem 1.25rem;background:#fff;border-radius:12px;text-align:center;margin:1.25rem 0}}.muted{{color:#5a6273;font-size:.9rem}}</style></head><body>{body}</body></html>"#,
        lang = escape(&moli_i18n::language()),
        title = escape(title),
    )
}

/// `GET /oauth/authorize`: a code to type in the dashboard, polled until a
/// person gives the grant, then the assistant's return address.
pub(crate) async fn authorize(
    Extension(Remote(remote)): Extension<Remote>,
    caller: Caller,
    headers: HeaderMap,
    Query(ask): Query<Authorize>,
) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    let title = moli_i18n::tr!("connecteur.page.titre");
    // Shown to the person who types the code: where the page was opened.
    let from = crate::connector::place(&caller.key);
    let country = headers.get("cf-ipcountry").and_then(|v| v.to_str().ok());
    let mut response = match c.authorize(&ask, &caller.key, &from, country) {
        Ok(Waiting::Done(to)) => Redirect::to(&to).into_response(),
        Ok(Waiting::Code {
            user_code,
            request,
            client,
            host,
        }) => {
            let body = format!(
                r#"<h1>{}</h1><p>{}</p><div class="code">{}</div><p>{}</p><p class="muted">{}</p>"#,
                escape(&moli_i18n::tr!("connecteur.page.demande", client = client)),
                escape(&moli_i18n::tr!("connecteur.page.ou")),
                escape(&user_code),
                escape(&moli_i18n::tr!("connecteur.page.retour", host = host)),
                escape(&moli_i18n::tr!("connecteur.page.attente")),
            );
            let poll = format!("/oauth/authorize?request={request}");
            Html(page(&title, &body, Some(&poll))).into_response()
        }
        Err(OAuthError(code, why)) => {
            let body = format!(
                "<h1>{}</h1><p>{}</p><p class=\"muted\">{} ({})</p>",
                escape(&title),
                escape(&moli_i18n::tr!("connecteur.page.erreur")),
                escape(&why),
                escape(code),
            );
            (StatusCode::BAD_REQUEST, Html(page(&title, &body, None))).into_response()
        }
    };
    // The page shows a code: never kept, never sent to another site.
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenRequest {
    grant_type: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    client_id: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
}

/// `POST /oauth/token`.
pub(crate) async fn token(
    Extension(Remote(remote)): Extension<Remote>,
    axum::Form(asked): axum::Form<TokenRequest>,
) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    let client_id = asked.client_id.as_deref().unwrap_or_default();
    let outcome = match asked.grant_type.as_str() {
        "authorization_code" => {
            c.exchange(
                asked.code.as_deref().unwrap_or_default(),
                client_id,
                asked.redirect_uri.as_deref().unwrap_or_default(),
                asked.code_verifier.as_deref().unwrap_or_default(),
                asked.resource.as_deref(),
            )
            .await
        }
        "refresh_token" => {
            c.refresh(
                asked.refresh_token.as_deref().unwrap_or_default(),
                client_id,
            )
            .await
        }
        _ => Err(OAuthError(
            "unsupported_grant_type",
            "authorization_code or refresh_token".to_owned(),
        )),
    };
    match outcome {
        Ok(tokens) => no_store(Json(tokens).into_response()),
        Err(e) => oauth_error(e),
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

/// `POST /connector/mcp`: an access token of a live grant, then the tools
/// of its scope, under the guard. Nothing else opens it: no cookie, no
/// admin key, not the home network.
pub(crate) async fn mcp(
    Extension(Remote(remote)): Extension<Remote>,
    Extension(Mcp(services)): Extension<Mcp>,
    mut request: Request,
) -> Response {
    let (Some(c), Some(services)) = (remote, services) else {
        return not_here();
    };
    if c.suspended() {
        // Not 401: the client would refresh, be refused, and drop the
        // grant that comes back with the access.
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "300")],
            Json(json!({ "error": "temporarily_unavailable" })),
        )
            .into_response();
    }
    let verified = bearer(request.headers()).and_then(|t| c.verify(t));
    c.save_if_used().await;
    let Some((grant, level, actor)) = verified else {
        let challenge = format!(
            r#"Bearer error="invalid_token", resource_metadata="{}/.well-known/oauth-protected-resource{MCP_PATH}""#,
            c.issuer
        );
        let mut response = (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid_token" })),
        )
            .into_response();
        if let Ok(value) = HeaderValue::from_str(&challenge) {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, value);
        }
        return response;
    };
    if !c.allow(&grant) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "60")],
            Json(json!({ "error": "too_many_requests" })),
        )
            .into_response();
    }
    // The journal names the grant, not what the agent declares.
    request
        .extensions_mut()
        .insert(crate::mcp::ConnectorActor(actor));
    // Who asks, from now on: the grant (a held order is its own).
    if let Some(caller) = request.extensions_mut().get_mut::<Caller>() {
        caller.via = Via::Connector;
        caller.person = None;
        caller.admin_agent = None;
        caller.key = format!("connector:{grant}");
    }
    let service = services[level.index()].clone();
    match service.oneshot(request).await {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    }
}

// The dashboard's page.

/// Who acts, as the journal names them.
fn who(caller: &Caller) -> String {
    caller
        .person
        .as_ref()
        .map_or_else(|| caller.describe(), |p| p.name.clone())
}

/// The house's code was wrong, tried too often, or not set yet.
fn code_refusal(e: &crate::session::LoginError) -> Response {
    use crate::session::LoginError;
    match e {
        LoginError::Wrong => refused(StatusCode::UNAUTHORIZED, "serveur.code.actuel_incorrect"),
        LoginError::Locked => refused(StatusCode::TOO_MANY_REQUESTS, "serveur.code.trop_d_essais"),
        LoginError::Disabled => refused(StatusCode::CONFLICT, "serveur.code.installer_d_abord"),
    }
}

fn refused(status: StatusCode, key: &str) -> Response {
    (status, Json(json!({ "error": moli_i18n::tr!(key) }))).into_response()
}

fn view(g: &crate::connector::Grant, caller: &Caller) -> serde_json::Value {
    json!({
        "id": g.id,
        "client": g.client_name,
        "redirect_host": g.redirect_host(),
        "scope": g.level,
        "by": g.by,
        "created": g.created,
        "expires": g.expires,
        "last_used": g.last_used,
        "mine": g.person.is_some() && g.person == caller.person.as_ref().map(|p| p.id.clone()),
    })
}

/// `GET /api/connectors`.
pub(crate) async fn list(Extension(Remote(remote)): Extension<Remote>, caller: Caller) -> Response {
    let Some(c) = remote else {
        return Json(json!({ "enabled": false, "grants": [] })).into_response();
    };
    let (grants, suspended) = c.grants();
    Json(json!({
        "enabled": true,
        "url": c.options.url,
        "suspended": suspended,
        "broken": c.broken(),
        "max_days": c.options.max_days,
        "grants": grants.iter().map(|g| view(g, &caller)).collect::<Vec<_>>(),
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct Claim {
    code: String,
    scope: Option<String>,
    days: Option<u32>,
    pin: Option<String>,
}

/// `POST /api/connectors/claim` (a person only): without `pin`, what the
/// typed code asks; with the house's code, the grant.
pub(crate) async fn claim(
    Extension(Remote(remote)): Extension<Remote>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: HeaderMap,
    Json(asked): Json<Claim>,
) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    // A grant is a person's: it goes with them.
    let Some(person) = caller.person.as_ref().map(|p| p.id.clone()) else {
        return refused(StatusCode::FORBIDDEN, "connecteur.une_personne");
    };
    let Some(pin) = asked.pin.as_deref() else {
        return match c.asking(&asked.code, &caller.key) {
            Some(asking) => Json(asking).into_response(),
            None => refused(StatusCode::NOT_FOUND, "connecteur.code_inconnu"),
        };
    };
    let level = match asked.scope.as_deref().map(Level::parse) {
        Some(None) => return refused(StatusCode::BAD_REQUEST, "connecteur.portee_inconnue"),
        Some(Some(level)) => Some(level),
        None => None,
    };
    let configure = level.or_else(|| c.asking(&asked.code, &caller.key).map(|a| a.scope))
        == Some(Level::Configurer);
    if configure && !crate::people_api::is_owner(&caller, &humans, &persons, &headers) {
        return refused(StatusCode::FORBIDDEN, "connecteur.configurer_proprietaire");
    }
    if let Err(e) = humans.verify(pin, &caller) {
        return code_refusal(&e);
    }
    let by = who(&caller);
    match c
        .grant(&asked.code, level, asked.days.unwrap_or(90), person, by)
        .await
    {
        Ok(grant) => (StatusCode::CREATED, Json(view(&grant, &caller))).into_response(),
        Err("code") => refused(StatusCode::NOT_FOUND, "connecteur.code_inconnu"),
        Err("scope") => refused(StatusCode::BAD_REQUEST, "connecteur.portee_plus_large"),
        Err("days") => refused(StatusCode::BAD_REQUEST, "connecteur.duree"),
        Err("suspended") => refused(StatusCode::CONFLICT, "connecteur.coupe"),
        Err("person") => refused(StatusCode::FORBIDDEN, "connecteur.une_personne"),
        Err("store") => refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "connecteur.carnet_illisible",
        ),
        Err(_) => refused(StatusCode::CONFLICT, "connecteur.trop"),
    }
}

/// `DELETE /api/connectors/{id}`: the person who gave it, or an owner (in
/// a house that knows nobody, its household).
pub(crate) async fn revoke(
    Extension(Remote(remote)): Extension<Remote>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    let Some(grant) = c.get(&id) else {
        return refused(StatusCode::NOT_FOUND, "connecteur.inconnu");
    };
    let theirs = grant
        .person
        .as_deref()
        .is_none_or(|p| caller.person.as_ref().is_some_and(|me| me.id == p));
    if !theirs && !crate::people_api::is_owner(&caller, &humans, &persons, &headers) {
        return refused(StatusCode::FORBIDDEN, "connecteur.pas_le_votre");
    }
    c.revoke(Some(&id), &who(&caller)).await;
    StatusCode::NO_CONTENT.into_response()
}

/// `DELETE /api/connectors`: every grant, for a leak (safe: it only takes
/// away).
pub(crate) async fn revoke_all(
    Extension(Remote(remote)): Extension<Remote>,
    caller: Caller,
) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    let gone = c.revoke(None, &who(&caller)).await;
    Json(json!({ "revoked": gone })).into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct Suspend {
    suspended: bool,
    pin: Option<String>,
}

/// `PUT /api/connectors/suspended`: anyone of the household switches the
/// remote access off, from anywhere; switching it back on is a person's,
/// with the house's code, from home.
pub(crate) async fn suspend(
    Extension(Remote(remote)): Extension<Remote>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    Json(asked): Json<Suspend>,
) -> Response {
    let Some(c) = remote else {
        return not_here();
    };
    if !asked.suspended {
        // From home: the home network or this very machine, not a tunnel,
        // a proxy, a VPN.
        let home = matches!(caller.via, Via::Lan | Via::Loopback) && !caller.remote;
        if !home || !humans.is_human(&headers, &caller.key) {
            return refused(StatusCode::FORBIDDEN, "connecteur.rallumer");
        }
        let Some(pin) = asked.pin.as_deref() else {
            return refused(StatusCode::FORBIDDEN, "connecteur.rallumer");
        };
        if let Err(e) = humans.verify(pin, &caller) {
            return code_refusal(&e);
        }
        if c.broken() {
            // The grants could not be read: nothing would come back on.
            return refused(StatusCode::CONFLICT, "connecteur.carnet_illisible");
        }
    }
    c.suspend(asked.suspended, &who(&caller)).await;
    Json(json!({ "suspended": asked.suspended })).into_response()
}
