use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use moli_core::{DeviceId, Origin, PointId, Value};
use moli_runtime::guard::Dashboard;
use moli_runtime::{ApprovalError, CommandError, Hub, LabelError, LabelPatch};
use serde::Deserialize;
use serde_json::json;

use crate::caller::{Caller, Via};
use crate::people::People;
use crate::plan::PlanDir;
use crate::session::{ClaimError, LoginError, Sessions};

const VERSION: &str = env!("CARGO_PKG_VERSION");

type Humans = Extension<Arc<Sessions>>;

pub(crate) async fn health(State(hub): State<Hub>) -> Response {
    let snapshot = hub.snapshot();
    Json(json!({
        "name": "moli-os",
        "version": VERSION,
        "stats": hub.stats(),
        "guard": hub.guard_status(),
        "drivers": snapshot.drivers,
        // Journal entries lost on disk since the start: never silently.
        "journal_failures": hub.journal_failures(),
    }))
    .into_response()
}

/// The house; a guest's rooms only, for a guest.
pub(crate) async fn devices(State(hub): State<Hub>, caller: Caller) -> Response {
    match caller.person.as_ref().filter(|p| p.is_guest()) {
        Some(guest) => Json(guest.guest_view(&hub).0).into_response(),
        None => Json(hub.snapshot()).into_response(),
    }
}

pub(crate) async fn device(
    State(hub): State<Hub>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    let id = DeviceId::from(id);
    // A guest reads what it may command: its rooms' devices.
    if let Err(no) = guest_may(&hub, &caller, &id) {
        return no;
    }
    match hub.device(&id) {
        Some(view) => Json(view).into_response(),
        None => error(StatusCode::NOT_FOUND, "unknown device"),
    }
}

#[derive(Deserialize)]
pub(crate) struct CommandBody {
    point: PointId,
    value: Value,
    #[serde(default)]
    actor: Option<String>,
}

/// Who is acting. Declaring is not proving: `ui` with a human session (PIN)
/// is a person; without one, the household (home network, or a person
/// Cloudflare Access let in) when the dashboard is trusted, whom the guard
/// still asks for the code where it matters; `cli` takes this very machine,
/// not the tunnel that also ends here.
pub(crate) fn origin(hub: &Hub, headers: &HeaderMap, humans: &Sessions, caller: &Caller) -> Origin {
    match headers.get("x-moli-origin").and_then(|v| v.to_str().ok()) {
        Some("ui") if humans.is_human(headers, &caller.key) => Origin::Ui,
        Some("ui") if hub.dashboard() == Dashboard::Trusted && caller.is_household() => {
            Origin::Household
        }
        Some("cli") if caller.is_local_machine() => Origin::Cli,
        _ => Origin::Api,
    }
}

/// Who the journal names. For the dashboard, the house says who clicked
/// (what a client declares about itself could pass for a person); agents
/// name themselves, under their own origin.
fn journal_actor(origin: Origin, declared: Option<String>, caller: &Caller) -> Option<String> {
    match origin {
        Origin::Ui | Origin::Household => Some(caller.describe()),
        _ => declared,
    }
}

/// A guest commands in its rooms only.
#[allow(clippy::result_large_err)]
fn guest_may(hub: &Hub, caller: &Caller, device: &DeviceId) -> Result<(), Response> {
    let Some(person) = caller.person.as_ref().filter(|p| p.is_guest()) else {
        return Ok(());
    };
    if person.guest_sees(hub, device) {
        return Ok(());
    }
    Err(error(
        StatusCode::FORBIDDEN,
        &moli_i18n::tr!("serveur.personnes.invite_piece"),
    ))
}

pub(crate) async fn command(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    caller: Caller,
    headers: HeaderMap,
    Json(body): Json<CommandBody>,
) -> Response {
    if let Some((device, _)) = body.point.split()
        && let Err(no) = guest_may(&hub, &caller, &device)
    {
        return no;
    }
    let origin = origin(&hub, &headers, &humans, &caller);
    let actor = journal_actor(origin, body.actor, &caller);
    // Who asks, as the house knows them: what they leave waiting for a
    // person is theirs, replaced by nobody else's order.
    let asker = caller.asker();
    match hub
        .command_from(&body.point, body.value, origin, actor, Some(&asker))
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        // Accepted, not executed: a human decides.
        Err(CommandError::NeedsApproval { id, reason }) => (
            StatusCode::ACCEPTED,
            Json(json!({ "ok": false, "pending": id, "reason": reason })),
        )
            .into_response(),
        Err(e) => error(command_status(&e), &e.to_string()),
    }
}

pub(crate) async fn ambiances() -> Response {
    Json(moli_ambiance::AMBIANCES).into_response()
}

/// Most lights one gesture reaches (a whole floor is fine).
pub(crate) const MAX_AMBIANCE_LIGHTS: usize = 32;

#[derive(Deserialize)]
pub(crate) struct AmbianceBody {
    /// The lights (a group stands for its members).
    lights: Vec<DeviceId>,
    /// An ambiance id (`GET /api/ambiances`)…
    #[serde(default)]
    ambiance: Option<String>,
    /// …or one colour, `#rrggbb`, for every colour lamp…
    #[serde(default)]
    color: Option<String>,
    /// …or one white, in kelvins, for every lamp that has whites.
    #[serde(default)]
    white: Option<u32>,
    #[serde(default)]
    actor: Option<String>,
}

/// The look asked for: one of an ambiance id, a colour or a white. Shared
/// with MCP's `apply_ambiance`.
pub(crate) fn look<'a>(
    ambiance: Option<&str>,
    color: Option<&'a str>,
    white: Option<u32>,
) -> Result<moli_ambiance::Look<'a>, (StatusCode, &'static str)> {
    match (ambiance, color, white) {
        (Some(id), None, None) => moli_ambiance::find(id)
            .map(moli_ambiance::Look::Ambiance)
            .ok_or((StatusCode::NOT_FOUND, "unknown ambiance")),
        (None, Some(hex), None) if moli_core::color::hex_to_xy(hex).is_some() => {
            Ok(moli_ambiance::Look::Color(hex))
        }
        (None, Some(_), None) => Err((StatusCode::BAD_REQUEST, "color: #rrggbb")),
        (None, None, Some(k)) if (1500..=10_000).contains(&k) => Ok(moli_ambiance::Look::White(k)),
        (None, None, Some(_)) => Err((StatusCode::BAD_REQUEST, "white: 1500 to 10000 K")),
        _ => Err((StatusCode::BAD_REQUEST, "one of ambiance, color or white")),
    }
}

/// A look for several lights at once: each order goes through the guard.
pub(crate) async fn ambiance(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    caller: Caller,
    headers: HeaderMap,
    Json(body): Json<AmbianceBody>,
) -> Response {
    if body.lights.is_empty() || body.lights.len() > MAX_AMBIANCE_LIGHTS {
        return error(
            StatusCode::BAD_REQUEST,
            &format!("between 1 and {MAX_AMBIANCE_LIGHTS} lights"),
        );
    }
    let look = match look(body.ambiance.as_deref(), body.color.as_deref(), body.white) {
        Ok(look) => look,
        Err((status, message)) => return error(status, message),
    };
    for light in &body.lights {
        if let Err(no) = guest_may(&hub, &caller, light) {
            return no;
        }
    }
    let origin = origin(&hub, &headers, &humans, &caller);
    let actor = journal_actor(origin, body.actor, &caller);
    let asker = caller.asker();
    let report = moli_ambiance::apply(&hub, look, &body.lights, origin, actor, Some(&asker)).await;
    Json(report).into_response()
}

/// The orders held for a human; for a guest, those of its rooms only.
pub(crate) async fn approvals(State(hub): State<Hub>, caller: Caller) -> Response {
    match caller.person.as_ref().filter(|p| p.is_guest()) {
        Some(guest) => Json(guest.guest_view(&hub).0.approvals).into_response(),
        None => Json(hub.approvals()).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct DecisionBody {
    approve: bool,
    /// The point the human saw on the card.
    point: PointId,
    /// The house's code, typed for this very order: some want it each time
    /// (`[guard] code_each_time`), an open session or not.
    #[serde(default)]
    pin: Option<String>,
}

/// Approve or deny a held order: a human session (PIN) is required, even
/// from a trusted dashboard: releasing what an agent asked for is a decision.
pub(crate) async fn decide(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    caller: Caller,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Json(body): Json<DecisionBody>,
) -> Response {
    let human = humans.is_human(&headers, &caller.key);
    let origin = if human { Origin::Ui } else { Origin::Api };
    let actor = Some(caller.describe());
    // Checked now, behind the same lockout as signing in, and only for a
    // person in a session: without one, the decision is refused anyway, and
    // this route must not become a place to try codes.
    let code_typed = match body.pin.as_deref() {
        Some(pin) if body.approve && human => match humans.verify(pin, &caller) {
            Ok(()) => true,
            Err(e) => return crate::people_api::login_error(e, "serveur.code.incorrect"),
        },
        _ => false,
    };
    match hub
        .resolve_approval_with_code(id, &body.point, body.approve, origin, actor, code_typed)
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e @ ApprovalError::CodeNeeded) => error(StatusCode::UNAUTHORIZED, &e.to_string()),
        Err(e @ (ApprovalError::HumanOnly | ApprovalError::OpeningNeedsPerson)) => {
            error(StatusCode::FORBIDDEN, &e.to_string())
        }
        Err(e @ (ApprovalError::Unknown | ApprovalError::Expired)) => {
            error(StatusCode::GONE, &e.to_string())
        }
        Err(e @ ApprovalError::Mismatch) => error(StatusCode::CONFLICT, &e.to_string()),
        Err(ApprovalError::Command(e)) => error(command_status(&e), &e.to_string()),
    }
}

pub(crate) fn command_status(e: &CommandError) -> StatusCode {
    match e {
        CommandError::NeedsApproval { .. } => StatusCode::ACCEPTED,
        CommandError::UnknownPoint => StatusCode::NOT_FOUND,
        CommandError::ReadOnly => StatusCode::FORBIDDEN,
        CommandError::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
        CommandError::DriverUnavailable | CommandError::Busy => StatusCode::SERVICE_UNAVAILABLE,
        CommandError::Timeout | CommandError::OutcomeUnknown => StatusCode::GATEWAY_TIMEOUT,
        CommandError::Driver(_) | CommandError::DriverRefused(_) => StatusCode::BAD_GATEWAY,
        CommandError::Mirror => StatusCode::CONFLICT,
    }
}

pub(crate) async fn set_label(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    caller: Caller,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(patch): Json<LabelPatch>,
) -> Response {
    let origin = origin(&hub, &headers, &humans, &caller);
    let actor = journal_actor(origin, None, &caller);
    match hub
        .set_label(&DeviceId::from(id), patch, origin, actor)
        .await
    {
        Ok(label) => Json(label).into_response(),
        Err(LabelError::UnknownDevice) => error(StatusCode::NOT_FOUND, "unknown device"),
        Err(e @ LabelError::Guarded(_)) => error(StatusCode::FORBIDDEN, &e.to_string()),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Deserialize)]
pub(crate) struct PointName {
    name: String,
}

/// A point's own name (a power strip's outlet): `{"name": "Écran"}`, `""`
/// forgets it. A name `home.json` gives it (`outlets`) counts as one: an
/// agent may not cover it with its own.
pub(crate) async fn set_point_label(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    Extension(HomeFile(home)): Extension<HomeFile>,
    caller: Caller,
    Path((id, key)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<PointName>,
) -> Response {
    let origin = origin(&hub, &headers, &humans, &caller);
    let actor = journal_actor(origin, None, &caller);
    let named_elsewhere = match &home {
        Some(path) => named_in_home(path, &id, &key).await,
        None => false,
    };
    match hub
        .set_point_label(
            &DeviceId::from(id),
            &key,
            &body.name,
            named_elsewhere,
            origin,
            actor,
        )
        .await
    {
        Ok(label) => Json(label).into_response(),
        Err(LabelError::UnknownDevice) => error(StatusCode::NOT_FOUND, "unknown device"),
        Err(LabelError::UnknownPoint) => error(StatusCode::NOT_FOUND, "unknown point"),
        Err(e @ LabelError::Guarded(_)) => error(StatusCode::FORBIDDEN, &e.to_string()),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// `home.json` names this point (`outlets.<id>.<key>`, a non-empty name).
/// A file that cannot be read or parsed counts as a name: an agent then
/// waits for a person rather than guess.
async fn named_in_home(path: &std::path::Path, id: &str, key: &str) -> bool {
    let bytes = match tokio::fs::read(path).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    let Ok(home) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return true;
    };
    home.get("outlets")
        .and_then(|o| o.get(id))
        .and_then(|d| d.get(key))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|name| !name.trim().is_empty())
}

// ---- human sessions ---------------------------------------------------------

pub(crate) async fn session(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: HeaderMap,
) -> Response {
    let who = match &caller.via {
        Via::Access { email } => Some(email.as_str()),
        _ => None,
    };
    let owner = crate::people_api::is_owner(&caller, &humans, &persons, &headers);
    Json(json!({
        // The person Moli recognised (Access e-mail, password), if any.
        "person": caller.person,
        // From the Internet without signing in: only the sign-in page.
        "login_required": caller.via == Via::Outside,
        "human": humans.is_human(&headers, &caller.key),
        "pin_configured": humans.pin_configured(),
        "locked": humans.locked(&caller.key),
        // Commands from this dashboard need no code.
        "trusted": hub.dashboard() == Dashboard::Trusted && caller.is_household(),
        "via": caller.via_name(),
        "who": who,
        // May choose the code without the current one (`PUT /api/session/pin`).
        "owner": owner,
        // The Atelier (every device, raw): owners only, or everyone in a
        // house that has no owner yet.
        "atelier": owner || (!persons.has_owner() && !humans.has_owners()),
        // A new house: the installation code (logs) chooses the first code.
        "setup": humans.setup_pending(),
        // The shortest code this house accepts.
        "min_pin": humans.min_pin_len(),
        // The house's language, and those it could speak.
        "language": moli_i18n::language(),
        "languages": moli_i18n::languages(),
        // The name the house gave its assistant (« Moli » by default).
        "assistant": moli_i18n::assistant(),
        // May change the code: an owner, or anyone with the current code in
        // a house without owners.
        "can_change": owner || (!humans.has_owners() && humans.pin_configured()),
    }))
    .into_response()
}

#[derive(Deserialize)]
pub(crate) struct PinBody {
    pin: String,
    /// The current code, for whoever is not an owner through Access.
    #[serde(default)]
    current: Option<String>,
}

/// A new dashboard code: kept encrypted by Moli, it replaces the vault's,
/// and every session opened with the old one ends; the house is told. A
/// house with owners (Cloudflare Access proves the e-mail): they alone choose
/// it. A house without: whoever proves the current code (same lockouts as
/// the code itself).
pub(crate) async fn set_pin(
    Extension(humans): Humans,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: HeaderMap,
    Json(body): Json<PinBody>,
) -> Response {
    let owner = crate::people_api::is_owner(&caller, &humans, &persons, &headers);
    let has_owners = humans.has_owners() || persons.has_owner();
    if !owner && has_owners {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.code.proprietaire_seul"),
        );
    }
    if !owner {
        let Some(current) = body.current.as_deref() else {
            return error(
                StatusCode::FORBIDDEN,
                &moli_i18n::tr!("serveur.code.actuel_d_abord"),
            );
        };
        match humans.verify(current, &caller) {
            Ok(()) => {}
            Err(LoginError::Wrong) => {
                return error(
                    StatusCode::UNAUTHORIZED,
                    &moli_i18n::tr!("serveur.code.actuel_incorrect"),
                );
            }
            Err(LoginError::Locked) => {
                return error(
                    StatusCode::TOO_MANY_REQUESTS,
                    &moli_i18n::tr!("serveur.code.trop_d_essais"),
                );
            }
            Err(LoginError::Disabled) => {
                return error(
                    StatusCode::CONFLICT,
                    &moli_i18n::tr!("serveur.code.installer_d_abord"),
                );
            }
        }
    }
    match humans.set_pin(&body.pin, &caller.describe()).await {
        Ok(()) => {
            tracing::info!(client = %caller.describe(), owner, "dashboard code changed");
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

#[derive(Deserialize)]
pub(crate) struct SetupBody {
    /// The installation code, from the logs.
    code: String,
    /// The house's code, chosen now.
    pin: String,
    /// The house's language, chosen now (kept in `settings.json`).
    #[serde(default)]
    language: Option<String>,
}

/// Where the house keeps what it chose from the dashboard.
#[derive(Clone)]
pub(crate) struct SettingsFile(pub(crate) Option<std::path::PathBuf>);

/// The installation of a new house: the code from the machine's logs proves
/// its owner, who chooses the house's code; the session opens at once.
pub(crate) async fn setup(
    Extension(humans): Humans,
    Extension(SettingsFile(settings)): Extension<SettingsFile>,
    caller: Caller,
    Json(body): Json<SetupBody>,
) -> Response {
    // The chosen language first: the house announces its installation in it,
    // and an error answers in it too. Put back if the installation fails.
    let before = moli_i18n::language();
    let chosen = humans.setup_pending()
        && body
            .language
            .as_deref()
            .is_some_and(moli_i18n::set_language);
    let claimed = humans.claim(&body.code, &body.pin, &caller).await;
    if chosen && claimed.is_err() {
        moli_i18n::set_language(&before);
    }
    match claimed {
        Ok(token) => {
            tracing::info!(client = %caller.describe(), "installation done");
            if chosen {
                let kept = settings
                    .as_deref()
                    .map(|path| crate::settings::set_language(path, &moli_i18n::language()));
                if let Some(Err(e)) = kept {
                    tracing::warn!(error = %e, "language chosen but not kept (settings.json)");
                }
            }
            (
                [(SET_COOKIE, Sessions::cookie(&token))],
                Json(json!({ "human": true })),
            )
                .into_response()
        }
        Err(ClaimError::NotNeeded) => error(
            StatusCode::CONFLICT,
            &moli_i18n::tr!("serveur.code.deja_installee"),
        ),
        Err(ClaimError::Expired) => error(
            StatusCode::GONE,
            &moli_i18n::tr!("serveur.code.installation_expiree"),
        ),
        Err(ClaimError::Wrong) => error(
            StatusCode::UNAUTHORIZED,
            &moli_i18n::tr!("serveur.code.installation_incorrect"),
        ),
        Err(ClaimError::Locked) => error(
            StatusCode::TOO_MANY_REQUESTS,
            &moli_i18n::tr!("serveur.code.trop_d_essais"),
        ),
        Err(ClaimError::Rejected(why)) => error(StatusCode::UNPROCESSABLE_ENTITY, &why),
    }
}

/// The house's code (`{pin}`, from the household), or a person's password
/// (`{login, password}`, from anywhere).
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum LoginBody {
    Person { login: String, password: String },
    Pin { pin: String },
}

pub(crate) async fn login(
    Extension(humans): Humans,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    Json(body): Json<LoginBody>,
) -> Response {
    let pin = match body {
        LoginBody::Person { login, password } => {
            return match persons.login(&humans, &login, &password, &caller).await {
                Ok((token, person)) => (
                    [(SET_COOKIE, People::cookie(&token))],
                    Json(json!({ "person": person })),
                )
                    .into_response(),
                Err(e) => {
                    crate::people_api::login_error(e, "serveur.personnes.identifiants_incorrects")
                }
            };
        }
        LoginBody::Pin { pin } => pin,
    };
    if !caller.is_household() {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.acces.refuse"),
        );
    }
    match humans.login(&pin, &caller).await {
        Ok(token) => (
            [(SET_COOKIE, Sessions::cookie(&token))],
            Json(json!({ "human": true })),
        )
            .into_response(),
        Err(LoginError::Wrong) => error(
            StatusCode::UNAUTHORIZED,
            &moli_i18n::tr!("serveur.code.incorrect"),
        ),
        Err(LoginError::Locked) => error(
            StatusCode::TOO_MANY_REQUESTS,
            &moli_i18n::tr!("serveur.code.trop_d_essais"),
        ),
        Err(LoginError::Disabled) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            &moli_i18n::tr!("serveur.code.installer"),
        ),
    }
}

pub(crate) async fn logout(
    Extension(humans): Humans,
    Extension(persons): Extension<Arc<People>>,
    headers: HeaderMap,
) -> Response {
    humans.logout(&headers).await;
    persons.logout(&headers).await;
    (
        axum::response::AppendHeaders([
            (SET_COOKIE, Sessions::clear_cookie()),
            (SET_COOKIE, People::clear_cookie()),
        ]),
        Json(json!({ "human": false, "person": null })),
    )
        .into_response()
}

// ---- comparison with Home Assistant -----------------------------------------

#[derive(Clone)]
pub(crate) struct BenchFile(pub(crate) Option<std::path::PathBuf>);

pub(crate) async fn bench(Extension(BenchFile(path)): Extension<BenchFile>) -> Response {
    match read_bench(path.as_deref()).await {
        Some(bench) => Json(bench).into_response(),
        None => error(StatusCode::NOT_FOUND, "no comparison available yet"),
    }
}

/// The house's machines as a host script measures them (`data/infra.json`:
/// containers, disks), next to `home.json`.
#[derive(Clone)]
pub(crate) struct InfraFile(pub(crate) Option<std::path::PathBuf>);

pub(crate) async fn infra(Extension(InfraFile(path)): Extension<InfraFile>) -> Response {
    match read_bench(path.as_deref()).await {
        Some(infra) => Json(infra).into_response(),
        None => error(
            StatusCode::NOT_FOUND,
            "no host measurement yet (data/infra.json)",
        ),
    }
}

/// The host script's latest measurement, if any.
pub(crate) async fn read_bench(path: Option<&std::path::Path>) -> Option<serde_json::Value> {
    let bytes = tokio::fs::read(path?).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

// ---- history ----------------------------------------------------------------

/// The history handle, if recording is enabled.
#[derive(Clone)]
pub(crate) struct Recorded(pub(crate) Option<moli_history::History>);

#[derive(Deserialize)]
pub(crate) struct HistoryQuery {
    point: String,
    #[serde(default = "default_hours")]
    hours: f64,
    #[serde(default = "default_points")]
    points: usize,
}

fn default_hours() -> f64 {
    24.0
}

fn default_points() -> usize {
    300
}

pub(crate) async fn history(
    State(hub): State<Hub>,
    Extension(Recorded(history)): Extension<Recorded>,
    caller: Caller,
    Query(q): Query<HistoryQuery>,
) -> Response {
    // A guest reads its rooms' points only (never anyone's whereabouts).
    if caller
        .person
        .as_ref()
        .is_some_and(crate::people::PersonRef::is_guest)
    {
        let point = PointId::from(q.point.as_str());
        // A point that names no device is in none of its rooms.
        let device = point
            .split()
            .map_or_else(|| DeviceId::from(""), |(id, _)| id);
        if let Err(no) = guest_may(&hub, &caller, &device) {
            return no;
        }
    }
    let Some(history) = history else {
        return error(StatusCode::NOT_FOUND, "history is disabled");
    };
    let to = moli_core::now_ms();
    let span = window_ms(q.hours);
    match history
        .series(
            &q.point,
            to.saturating_sub(span),
            to,
            q.points.clamp(10, 2_000),
        )
        .await
    {
        Ok(series) => Json(series).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// Hours → ms, clamped to [1 min, 20 years] (the points kept for ever,
/// hour by hour, go that far back; the others simply have nothing there).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn window_ms(hours: f64) -> u64 {
    let hours = if hours.is_finite() { hours } else { 24.0 };
    (hours.clamp(1.0 / 60.0, 24.0 * 366.0 * 20.0) * 3_600_000.0) as u64
}

// ---- family dashboard layout --------------------------------------------------

#[derive(Clone)]
pub(crate) struct HomeFile(pub(crate) Option<std::path::PathBuf>);

/// The dashboard layout; `{}` (automatic layout) when there is none. Each
/// room says whether it is outside (`rooms[].outside`, see `outside.rs`).
pub(crate) async fn home(
    State(hub): State<Hub>,
    caller: Caller,
    Extension(HomeFile(path)): Extension<HomeFile>,
    Extension(PlanDir(dir)): Extension<PlanDir>,
) -> Response {
    let mut layout = match &path {
        None => serde_json::Map::new(),
        Some(path) => match tokio::fs::read(path).await {
            Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(serde_json::Value::Object(layout)) => layout,
                // Not an object: served as it is, nothing to say about rooms.
                Ok(other) => return Json(other).into_response(),
                Err(e) => {
                    return error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("home.json: {e}"),
                    );
                }
            },
            Err(_) => serde_json::Map::new(),
        },
    };
    // A card name the dashboard does not know is left out: said in the log.
    crate::home_layout::log_once(&serde_json::Value::Object(layout.clone()));
    // The house's position is not the dashboard's business (a guest reads this too).
    layout.remove("location");

    let plan = match &dir {
        Some(dir) => tokio::fs::read(dir.join("plan.json"))
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok()),
        None => None,
    };
    // A guest learns no room beyond the devices it sees.
    let guest = caller.person.as_ref().filter(|p| p.is_guest());
    let devices = match guest {
        Some(guest) => guest.guest_view(&hub).0.devices,
        None => hub.snapshot().devices,
    };
    // The house's own cards: bounded, and only what this caller sees.
    crate::home_layout::cards(&mut layout, &devices, guest.is_some());
    crate::home_layout::people(&mut layout, guest.map(|g| g.id.as_str()));
    let rooms: Vec<&str> = devices
        .iter()
        .filter_map(|d| d.label.room.as_deref().or(d.device.native_room.as_deref()))
        .collect();
    crate::outside::resolve(&mut layout, plan.as_ref(), rooms);
    Json(serde_json::Value::Object(layout)).into_response()
}

// ---- published media ----------------------------------------------------------

/// A short-lived media a device fetches back (an announcement for a Sonos).
/// Its name is 128 random bits: knowing it is the only way in, and it is
/// gone after a few minutes.
pub(crate) async fn media(
    State(hub): State<Hub>,
    caller: Caller,
    Path(name): Path<String>,
) -> Response {
    let media = hub.published_media(&name);
    // Who fetched what: an announcement nobody fetched is visible here.
    tracing::info!(
        client = caller.key,
        name,
        found = media.is_some(),
        bytes = media.as_ref().map_or(0, |m| m.bytes.len()),
        "media fetched"
    );
    match media {
        Some(media) => (
            [
                (axum::http::header::CONTENT_TYPE, media.content_type),
                (axum::http::header::CACHE_CONTROL, "no-store".to_owned()),
            ],
            media.bytes,
        )
            .into_response(),
        None => error(StatusCode::NOT_FOUND, "no such media (expired?)"),
    }
}

// ---- camera images ----------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LiveBody {
    /// The browser's WebRTC offer (SDP).
    sdp: String,
}

/// An SDP is a few kilobytes; more is not an offer.
const MAX_SDP: usize = 64 * 1024;

/// Live video the browser plays (WebRTC): the browser's offer goes to the
/// device, its answer comes back; the video itself never passes through
/// Moli. Who may see a camera's image may see this.
pub(crate) async fn live(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    caller: Caller,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<LiveBody>,
) -> Response {
    use moli_runtime::media::LiveError;
    let id = DeviceId::from(id);
    if caller
        .person
        .as_ref()
        .is_some_and(crate::people::PersonRef::is_guest)
    {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.personnes.invite_limite"),
        );
    }
    if let Some(room) = hub.image_protection(&id)
        && !humans.is_human(&headers, &caller.key)
    {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.camera.protegee", room = room),
        );
    }
    if body.sdp.len() > MAX_SDP || !body.sdp.starts_with("v=0") {
        return error(StatusCode::BAD_REQUEST, "not a WebRTC offer (SDP)");
    }
    // The browser's address, when it is on the home network: the device
    // sends its video there.
    let viewer = matches!(caller.via, Via::Lan | Via::Loopback)
        .then(|| caller.key.parse::<std::net::IpAddr>().ok())
        .flatten();
    match hub.live_answer(&id, body.sdp, viewer).await {
        Ok(sdp) => Json(json!({ "sdp": sdp })).into_response(),
        Err(e @ (LiveError::UnknownDevice | LiveError::NoLive)) => {
            error(StatusCode::NOT_FOUND, &e.to_string())
        }
        Err(e) => error(StatusCode::BAD_GATEWAY, &e.to_string()),
    }
}

/// A fresh camera image. A protected camera (its room, itself) shows itself only to
/// a human session (PIN): an agent or a script never looks into a bedroom.
pub(crate) async fn snapshot(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    caller: Caller,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    use moli_runtime::media::SnapshotError;
    let id = DeviceId::from(id);
    if caller
        .person
        .as_ref()
        .is_some_and(crate::people::PersonRef::is_guest)
    {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.personnes.invite_limite"),
        );
    }
    if let Some(room) = hub.image_protection(&id)
        && !humans.is_human(&headers, &caller.key)
    {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.camera.protegee", room = room),
        );
    }
    match hub.camera_image(&id).await {
        Ok(image) => (
            [
                (axum::http::header::CONTENT_TYPE, image.content_type),
                (axum::http::header::CACHE_CONTROL, "no-store".to_owned()),
            ],
            image.bytes,
        )
            .into_response(),
        Err(e @ (SnapshotError::UnknownDevice | SnapshotError::NotACamera)) => {
            error(StatusCode::NOT_FOUND, &e.to_string())
        }
        Err(e) => error(StatusCode::BAD_GATEWAY, &e.to_string()),
    }
}

// ---- printing ---------------------------------------------------------------

/// Biggest page taken (the dashboard sends 0.5 to 3 MB; Moli lives in 128 MB).
pub(crate) const MAX_PAGE: usize = 16 * 1024 * 1024;
/// IPP names are 255 bytes at most.
const MAX_NAME_BYTES: usize = 240;

#[derive(Deserialize)]
pub(crate) struct PrintQuery {
    /// What the person printed (a file name).
    #[serde(default)]
    name: Option<String>,
    #[serde(default = "one_copy")]
    copies: u32,
    #[serde(default = "in_colour")]
    color: bool,
    #[serde(default)]
    two_sided: bool,
}

fn one_copy() -> u32 {
    1
}

fn in_colour() -> bool {
    true
}

/// Prints a page or a photo (the body as it is, its type in `content-type`).
/// The household's dashboard only, as an order to a lamp: an agent never
/// spends paper and ink. Checked before the body is read.
pub(crate) async fn print(
    State(hub): State<Hub>,
    Extension(humans): Humans,
    caller: Caller,
    Path(id): Path<String>,
    Query(query): Query<PrintQuery>,
    request: axum::extract::Request,
) -> Response {
    use moli_runtime::media::{Document, PrintError};
    if !matches!(
        origin(&hub, request.headers(), &humans, &caller),
        Origin::Ui | Origin::Household
    ) {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.impression.tableau_seulement"),
        );
    }
    let content_type = request
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    if content_type.is_empty() {
        return error(
            StatusCode::BAD_REQUEST,
            &moli_i18n::tr!("serveur.impression.type_manquant"),
        );
    }
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), MAX_PAGE).await else {
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            &moli_i18n::tr!("serveur.impression.trop_lourde"),
        );
    };
    let name: String = query.name.filter(|n| !n.trim().is_empty()).map_or_else(
        || "Document".to_owned(),
        |n| {
            let mut name = String::new();
            for c in n.trim().chars().take(120) {
                if name.len() + c.len_utf8() > MAX_NAME_BYTES {
                    break;
                }
                name.push(c);
            }
            name
        },
    );
    tracing::info!(client = %caller.describe(), device = %id, name = %name, bytes = bytes.len(), "print asked");
    let document = Document {
        name,
        content_type,
        // Not copied: the body's buffer becomes the document's.
        bytes: Vec::from(bytes),
        copies: query.copies,
        color: query.color,
        two_sided: query.two_sided,
    };
    match hub.print(&DeviceId::from(id), document).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e @ (PrintError::UnknownDevice | PrintError::NotAPrinter)) => {
            error(StatusCode::NOT_FOUND, &e.to_string())
        }
        Err(e) => error(StatusCode::CONFLICT, &e.to_string()),
    }
}

// ---- energy -----------------------------------------------------------------

/// The energy handle, if `[energy]` is configured.
#[derive(Clone)]
pub(crate) struct Metered(pub(crate) Option<moli_energy::Energy>);

pub(crate) async fn energy(Extension(Metered(energy)): Extension<Metered>) -> Response {
    let Some(energy) = energy else {
        return error(StatusCode::NOT_FOUND, "no [energy] meters configured");
    };
    match energy.summary().await {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PriceBody {
    /// The house's price of a kWh, in the currency (0.2319).
    price: f64,
}

/// More than this per kWh is a price typed in cents (23.19 for 0.2319).
const MAX_HOUSE_PRICE: f64 = 5.0;

/// The house's price of a kWh, for the meters without a price of their own:
/// changed by a person (code) or an owner, from now on, journaled.
pub(crate) async fn set_energy_price(
    State(hub): State<Hub>,
    Extension(Metered(energy)): Extension<Metered>,
    Extension(humans): Humans,
    Extension(persons): Extension<Arc<crate::people::People>>,
    caller: Caller,
    headers: HeaderMap,
    Json(body): Json<PriceBody>,
) -> Response {
    let Some(energy) = energy else {
        return error(
            StatusCode::NOT_FOUND,
            &moli_i18n::tr!("serveur.energie.absente"),
        );
    };
    let human = humans.is_human(&headers, &caller.key);
    if !human && !crate::people_api::is_owner(&caller, &humans, &persons, &headers) {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.energie.prix_humain"),
        );
    }
    let price = body.price;
    if !(price.is_finite() && price > 0.0 && price <= MAX_HOUSE_PRICE) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            &moli_i18n::tr!(
                "serveur.energie.prix_invalide",
                currency = energy.config().currency.as_str()
            ),
        );
    }
    match energy.set_house_price(price).await {
        Ok(before) => {
            let origin = if human {
                Origin::Ui
            } else {
                origin(&hub, &headers, &humans, &caller)
            };
            hub.record_setting(
                origin,
                Some(caller.describe()),
                "energy.price",
                before.map(Value::from),
                Value::from(price),
            );
            tracing::info!(client = %caller.describe(), price, "house price of a kWh changed");
            Json(json!({ "price": price, "before": before, "prices": energy.house_prices() }))
                .into_response()
        }
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, &e.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PricesBody {
    /// Every price of the house, each from its `since` (ms, UTC) on.
    prices: Vec<PriceFrom>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PriceFrom {
    since: u64,
    price: f64,
}

/// More prices than this is not a house's history.
const MAX_HOUSE_PRICES: usize = 200;

/// `PUT /api/energy/prices`: the house's whole list of prices, edited from
/// the dashboard (a past price corrected, one added with its date, one
/// removed). The hours already filed take the new prices from the first
/// change on. A person's gesture, like a new price.
pub(crate) async fn set_energy_prices(
    State(hub): State<Hub>,
    Extension(Metered(energy)): Extension<Metered>,
    Extension(humans): Humans,
    Extension(persons): Extension<Arc<crate::people::People>>,
    caller: Caller,
    headers: HeaderMap,
    Json(body): Json<PricesBody>,
) -> Response {
    let Some(energy) = energy else {
        return error(
            StatusCode::NOT_FOUND,
            &moli_i18n::tr!("serveur.energie.absente"),
        );
    };
    let human = humans.is_human(&headers, &caller.key);
    if !human && !crate::people_api::is_owner(&caller, &humans, &persons, &headers) {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.energie.prix_humain"),
        );
    }
    // Without any price, every hour priced by the house would lose its cost.
    if body.prices.is_empty() {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            &moli_i18n::tr!("serveur.energie.prix_liste_vide"),
        );
    }
    let currency = energy.config().currency.as_str();
    if body.prices.len() > MAX_HOUSE_PRICES
        || body
            .prices
            .iter()
            .any(|p| !(p.price.is_finite() && p.price > 0.0 && p.price <= MAX_HOUSE_PRICE))
    {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            &moli_i18n::tr!("serveur.energie.prix_invalide", currency = currency),
        );
    }
    let prices: Vec<moli_energy::HousePrice> = body
        .prices
        .iter()
        .map(|p| moli_energy::HousePrice {
            since: p.since,
            price: p.price,
        })
        .collect();
    // The list as it was, in the journal: a wrong edit can be put back.
    let as_text = |list: &[moli_energy::HousePrice]| {
        Value::Text(serde_json::to_string(list).unwrap_or_default().into())
    };
    let before = as_text(&energy.house_prices());
    let after = as_text(&prices);
    let count = prices.len();
    match energy.set_house_prices(prices).await {
        Ok(repriced) => {
            let origin = if human {
                Origin::Ui
            } else {
                origin(&hub, &headers, &humans, &caller)
            };
            hub.record_setting(
                origin,
                Some(caller.describe()),
                "energy.prices",
                Some(before),
                after,
            );
            tracing::info!(client = %caller.describe(), count, repriced, "house prices edited");
            Json(json!({ "prices": energy.house_prices(), "repriced": repriced })).into_response()
        }
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, &e.to_string()),
    }
}

#[derive(Deserialize)]
pub(crate) struct SeriesQuery {
    step: moli_energy::Step,
    /// How many buckets back, the current one included.
    #[serde(default)]
    count: Option<usize>,
}

pub(crate) fn default_count(step: moli_energy::Step) -> usize {
    match step {
        moli_energy::Step::Hour => 24,
        moli_energy::Step::Day => 30,
        moli_energy::Step::Month => 12,
    }
}

pub(crate) async fn energy_series(
    Extension(Metered(energy)): Extension<Metered>,
    Query(q): Query<SeriesQuery>,
) -> Response {
    let Some(energy) = energy else {
        return error(StatusCode::NOT_FOUND, "no [energy] meters configured");
    };
    let count = q.count.unwrap_or_else(|| default_count(q.step));
    match energy.recent(q.step, count).await {
        Ok(report) => Json(report).into_response(),
        Err(moli_energy::EnergyError::Invalid(e)) => error(StatusCode::BAD_REQUEST, &e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Deserialize)]
pub(crate) struct JournalQuery {
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    100
}

pub(crate) async fn journal(State(hub): State<Hub>, Query(q): Query<JournalQuery>) -> Response {
    Json(hub.journal(q.limit)).into_response()
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

#[cfg(test)]
mod home_tests {
    use super::*;

    #[tokio::test]
    async fn an_outlet_named_in_home_json_counts_as_named() {
        let dir = std::env::temp_dir().join(format!("moli-outlets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("home.json");
        assert!(!named_in_home(&path, "m:strip", "on_1").await, "no file");
        std::fs::write(
            &path,
            r#"{"outlets":{"m:strip":{"on_1":"Congélateur","on_2":" "}}}"#,
        )
        .unwrap();
        assert!(named_in_home(&path, "m:strip", "on_1").await);
        assert!(!named_in_home(&path, "m:strip", "on_2").await, "blank");
        assert!(!named_in_home(&path, "m:strip", "on_3").await);
        assert!(!named_in_home(&path, "m:other", "on_1").await);
        // Unreadable: an agent waits for a person.
        std::fs::write(&path, "{").unwrap();
        assert!(named_in_home(&path, "m:strip", "on_1").await);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_layout_is_served_without_the_position_of_the_house() {
        let path = std::env::temp_dir().join(format!("moli-home-{}.json", std::process::id()));
        std::fs::write(
            &path,
            r#"{"title":"Chez nous","location":{"place":"Lyon","latitude":45.76,"longitude":4.84}}"#,
        )
        .unwrap();
        let hub = Hub::new(moli_runtime::HubOptions::default()).unwrap();
        let response = home(
            State(hub),
            Caller {
                admin_agent: None,
                via: crate::caller::Via::Lan,
                key: "192.168.0.20".into(),
                person: None,
                remote: false,
            },
            Extension(HomeFile(Some(path.clone()))),
            Extension(PlanDir(None)),
        )
        .await;
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let layout: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(layout["title"], "Chez nous");
        assert!(layout.get("location").is_none(), "{layout}");
        let _ = std::fs::remove_file(path);
    }
}
