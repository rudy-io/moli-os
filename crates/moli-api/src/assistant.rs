//! `/api/assistant`: one turn of the conversation with Moli, and speech to
//! text for spoken questions. The orders it gives go through the guard as
//! `Origin::Assistant`, whoever is talking.

use std::sync::Arc;

use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use moli_assistant::{
    Assistant, AssistantError, CorrectionError, MascotPatch, MascotRequest, ProposalError, Speech,
    Turn,
};
use moli_runtime::Hub;
use serde_json::{Map, Value as Json, json};

use crate::caller::Caller;
use crate::session::Sessions;

#[derive(Clone)]
pub(crate) struct Moli(pub(crate) Option<Assistant>);

pub(crate) async fn status(Extension(Moli(moli)): Extension<Moli>) -> Response {
    match moli {
        Some(moli) => axum::Json(moli.status()).into_response(),
        None => axum::Json(
            json!({ "ready": false, "listen": false, "speak": false, "configured": false }),
        )
        .into_response(),
    }
}

pub(crate) async fn turn(
    Extension(Moli(moli)): Extension<Moli>,
    caller: Caller,
    axum::Json(mut turn): axum::Json<Turn>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    // Who asked, as the server knows it: the person when the house knows
    // them, else the device asking. What « annule » may take back is theirs,
    // and so is the task « my request » means.
    turn.asker = Some(caller.asker());
    match moli.turn(turn).await {
        Ok(reply) => axum::Json(reply).into_response(),
        Err(e) => failure(&e),
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct Stop {
    /// The `id` the dashboard gave its turn.
    id: String,
}

/// `POST /api/assistant/stop`: stops the dashboard's turn of that `id`.
/// `{stopped}` says whether one was running.
pub(crate) async fn stop(
    Extension(Moli(moli)): Extension<Moli>,
    axum::Json(stop): axum::Json<Stop>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    axum::Json(json!({ "stopped": moli.stop(&stop.id) })).into_response()
}

#[derive(serde::Deserialize)]
pub(crate) struct Decision {
    approve: bool,
}

/// A person's answer to a change the conversation proposed. Only the
/// dashboard's person decides (a human session: the household alone is not
/// enough): a script or an agent is refused whatever it claims, and the
/// proposal waits for a person.
#[allow(clippy::too_many_arguments)] // axum extractors
pub(crate) async fn decide_proposal(
    State(hub): State<Hub>,
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<crate::people::People>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<u64>,
    axum::Json(body): axum::Json<Decision>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let origin = crate::rest::origin(&hub, &headers, &humans, &caller);
    let owner = crate::people_api::is_owner(&caller, &humans, &persons, &headers);
    match moli
        .decide_proposal_by(id, body.approve, origin, Some(caller.describe()), owner)
        .await
    {
        Ok(said) => axum::Json(json!({ "ok": true, "said": said })).into_response(),
        Err(e) => {
            let status = match e {
                ProposalError::Unknown => StatusCode::GONE,
                // 403: not a person (the dashboard asks for the code); 409: the house's guard refused.
                ProposalError::HumanOnly | ProposalError::OwnersOnly => StatusCode::FORBIDDEN,
                ProposalError::Refused(_) => StatusCode::CONFLICT,
                ProposalError::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            if status == StatusCode::INTERNAL_SERVER_ERROR {
                tracing::warn!(error = %e, "proposal could not be applied");
            }
            (status, axum::Json(json!({ "error": e.to_string() }))).into_response()
        }
    }
}

fn corrections_failure(e: &CorrectionError) -> Response {
    let status = match e {
        CorrectionError::HumanOnly => StatusCode::FORBIDDEN,
        CorrectionError::Unknown => StatusCode::GONE,
        CorrectionError::NotOffered => StatusCode::UNPROCESSABLE_ENTITY,
        CorrectionError::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        tracing::warn!(error = %e, "correction failed");
    }
    (status, axum::Json(json!({ "error": e.to_string() }))).into_response()
}

/// « Défaire »: puts back what the orders of a turn replaced. A person's only.
pub(crate) async fn undo_turn(
    State(hub): State<Hub>,
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let origin = crate::rest::origin(&hub, &headers, &humans, &caller);
    let asker = caller.asker();
    match moli
        .undo_turn(id, origin, Some(caller.describe()), Some(&asker))
        .await
    {
        Ok(said) => axum::Json(json!({ "ok": true, "said": said })).into_response(),
        Err(e) => corrections_failure(&e),
    }
}

/// What a turn could have meant: rooms, devices and what each can do.
pub(crate) async fn turn_choices(
    Extension(Moli(moli)): Extension<Moli>,
    caller: Caller,
    Path(id): Path<u64>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    // Only the one who asked sees what their turn could have meant.
    match moli.choices(id, Some(&caller.asker())).await {
        Ok(choices) => axum::Json(choices).into_response(),
        Err(e) => corrections_failure(&e),
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct Correction {
    /// One thing meant, or several devices that share a command (`choices`).
    #[serde(default)]
    choice: Option<serde_json::Value>,
    #[serde(default)]
    choices: Vec<serde_json::Value>,
    #[serde(default)]
    remember: bool,
}

/// The right answer to a turn, picked among what the house offered; kept as a rule when asked.
pub(crate) async fn correct_turn(
    State(hub): State<Hub>,
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<u64>,
    axum::Json(body): axum::Json<Correction>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let origin = crate::rest::origin(&hub, &headers, &humans, &caller);
    let choices: Vec<serde_json::Value> = body.choice.into_iter().chain(body.choices).collect();
    let (actor, asker) = (Some(caller.describe()), caller.asker());
    match moli
        .correct_many(id, choices, body.remember, origin, actor, Some(&asker))
        .await
    {
        Ok(done) => axum::Json(done).into_response(),
        Err(e) => corrections_failure(&e),
    }
}

/// What Moli learned, and who taught it: a person's to read (the code), as to change.
pub(crate) async fn list_rules(
    State(hub): State<Hub>,
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let origin = crate::rest::origin(&hub, &headers, &humans, &caller);
    match moli.rules_view(origin) {
        Ok(list) => axum::Json(list).into_response(),
        Err(e) => corrections_failure(&e),
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct RuleSwitch {
    enabled: bool,
}

pub(crate) async fn switch_rule(
    State(hub): State<Hub>,
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<u64>,
    axum::Json(body): axum::Json<RuleSwitch>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let origin = crate::rest::origin(&hub, &headers, &humans, &caller);
    match moli.set_rule_enabled(id, body.enabled, origin).await {
        Ok(()) => axum::Json(json!({ "ok": true })).into_response(),
        Err(e) => corrections_failure(&e),
    }
}

pub(crate) async fn delete_rule(
    State(hub): State<Hub>,
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let origin = crate::rest::origin(&hub, &headers, &humans, &caller);
    match moli.delete_rule(id, origin).await {
        Ok(()) => axum::Json(json!({ "ok": true })).into_response(),
        Err(e) => corrections_failure(&e),
    }
}

pub(crate) async fn listen(
    Extension(Moli(moli)): Extension<Moli>,
    headers: HeaderMap,
    audio: Bytes,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let mime = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    match moli.listen(&audio, mime).await {
        Ok(heard) => axum::Json(
            json!({ "text": heard.text, "engine": heard.engine, "unclear": heard.unclear }),
        )
        .into_response(),
        Err(e) => failure(&e),
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct Say {
    text: String,
    /// One of OpenAI's voices, to try another than the configured one.
    #[serde(default)]
    voice: Option<String>,
}

/// One sentence of an answer, spoken (MP3 from the cloud, WAV from Piper).
/// With `accept: audio/pcm`, the cloud voice comes as it is made (16-bit PCM,
/// rate in the content type): the voice starts before the sentence is whole.
pub(crate) async fn speak(
    Extension(Moli(moli)): Extension<Moli>,
    headers: HeaderMap,
    axum::Json(say): axum::Json<Say>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let streamed = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("audio/pcm"));
    let speech = if streamed {
        moli.speak_streamed(&say.text, say.voice.as_deref()).await
    } else {
        moli.speak(&say.text, say.voice.as_deref())
            .await
            .map(Speech::Whole)
    };
    speech_response(speech)
}

/// A voice prepared for a satellite (`<id>.mp3`, 60 s): its player fetches
/// it and plays it while the cloud voice makes it. The id is the only key.
pub(crate) async fn satellite_voice(
    Extension(Moli(moli)): Extension<Moli>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    speech_response(moli.satellite_voice(&name).await)
}

fn speech_response(speech: Result<Speech, AssistantError>) -> Response {
    let voice = header::HeaderName::from_static("x-moli-voice");
    match speech {
        Ok(Speech::Whole(spoken)) => (
            [
                (header::CONTENT_TYPE, spoken.mime),
                (header::CACHE_CONTROL, "no-store"),
                (voice, spoken.engine),
            ],
            spoken.audio,
        )
            .into_response(),
        Ok(Speech::Stream(stream)) => {
            let chunks = futures::stream::unfold(stream.chunks, |mut chunks| async move {
                chunks.recv().await.map(|chunk| (chunk, chunks))
            });
            (
                [
                    (header::CONTENT_TYPE, stream.mime),
                    (header::CACHE_CONTROL, "no-store"),
                    (voice, stream.engine),
                ],
                axum::body::Body::from_stream(chunks),
            )
                .into_response()
        }
        Err(e) => failure(&e),
    }
}

/// The settings card: key filed or not (never the key), voice, tone.
#[derive(serde::Deserialize)]
pub(crate) struct Since {
    #[serde(default = "a_day")]
    hours: u32,
}

fn a_day() -> u32 {
    24
}

/// What was said to Moli: the shared exchanges (satellites, doors), and the caller's own from the
/// dashboard, not the questions of the rest of the household; newest first, at most 30 days.
pub(crate) async fn exchanges(
    Extension(Moli(moli)): Extension<Moli>,
    caller: Caller,
    axum::extract::Query(since): axum::extract::Query<Since>,
) -> Response {
    match moli {
        Some(moli) => axum::Json(json!({
            "exchanges": moli.exchanges_for(since.hours.min(720), &caller.asker()),
            "recording_until": moli.recording_until(),
        }))
        .into_response(),
        None => not_configured(),
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct Recording {
    days: u32,
}

/// The satellites' recordings on for some days (a week at most), or off:
/// they keep what is said in the house, so a person decides (code).
pub(crate) async fn set_recording(
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    axum::Json(recording): axum::Json<Recording>,
) -> Response {
    if !humans.is_human(&headers, &caller.key) {
        return people_only();
    }
    let Some(moli) = moli else {
        return not_configured();
    };
    match moli.set_recording(recording.days) {
        Ok(until) => axum::Json(json!({ "recording_until": until })).into_response(),
        Err(e) => failure(&e),
    }
}

/// What a satellite heard (a WAV kept while recording is on): a person's to
/// hear (code), not any device's of the house.
pub(crate) async fn recording(
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Response {
    if !humans.is_human(&headers, &caller.key) {
        return people_only();
    }
    let Some(path) = moli.and_then(|m| m.recording(&name)) else {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(&path).await {
        Ok(wav) => (
            [
                (header::CONTENT_TYPE, "audio/wav"),
                (header::CACHE_CONTROL, "private, max-age=604800"),
            ],
            wav,
        )
            .into_response(),
        Err(_) => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

/// The evening recap, sent now (to try it).
pub(crate) async fn recap(Extension(Moli(moli)): Extension<Moli>) -> Response {
    match moli {
        Some(moli) => axum::Json(json!({ "sent": moli.send_recap().await })).into_response(),
        None => not_configured(),
    }
}

pub(crate) async fn settings(Extension(Moli(moli)): Extension<Moli>) -> Response {
    match moli {
        Some(moli) => axum::Json(moli.settings()).into_response(),
        None => not_configured(),
    }
}

pub(crate) async fn mascot_appearance(Extension(Moli(moli)): Extension<Moli>) -> Response {
    match moli {
        Some(moli) => axum::Json(moli.mascot_appearance()).into_response(),
        None => not_configured(),
    }
}

pub(crate) async fn set_mascot_appearance(
    Extension(Moli(moli)): Extension<Moli>,
    axum::Json(body): axum::Json<Map<String, Json>>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let Ok(patch) = serde_json::from_value::<MascotPatch>(Json::Object(body)) else {
        return invalid_mascot_request(&moli_i18n::tr!("assistant.mascot.invalid_appearance"));
    };
    match moli.set_mascot_appearance(patch).await {
        Ok(appearance) => axum::Json(appearance).into_response(),
        Err(error) => failure(&error),
    }
}

pub(crate) async fn mascot_action(
    Extension(Moli(moli)): Extension<Moli>,
    axum::Json(body): axum::Json<Map<String, Json>>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    let Ok(request) = serde_json::from_value::<MascotRequest>(Json::Object(body)) else {
        return invalid_mascot_request(&moli_i18n::tr!("assistant.mascot.invalid"));
    };
    match moli.mascot_action(request.action) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(AssistantError::Busy) => (
            StatusCode::TOO_MANY_REQUESTS,
            axum::Json(json!({ "error": moli_i18n::tr!("assistant.mascot.busy") })),
        )
            .into_response(),
        Err(error) => failure(&error),
    }
}

fn invalid_mascot_request(error: &str) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        axum::Json(json!({ "error": error })),
    )
        .into_response()
}

#[derive(serde::Deserialize)]
pub(crate) struct Prefs {
    #[serde(default)]
    voice: Option<String>,
    #[serde(default)]
    style: Option<String>,
    #[serde(default)]
    pace: Option<String>,
}

/// The voice, the tone and the pace: a taste, not a power, so no code asked.
pub(crate) async fn set_settings(
    Extension(Moli(moli)): Extension<Moli>,
    axum::Json(prefs): axum::Json<Prefs>,
) -> Response {
    let Some(moli) = moli else {
        return not_configured();
    };
    match moli
        .set_voice_prefs(
            prefs.voice.as_deref(),
            prefs.style.as_deref(),
            prefs.pace.as_deref(),
        )
        .await
    {
        Ok(settings) => axum::Json(settings).into_response(),
        Err(e) => failure(&e),
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct Key {
    api_key: String,
}

/// The API key, given by a person (code): tested, then filed encrypted.
pub(crate) async fn set_key(
    Extension(Moli(moli)): Extension<Moli>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    headers: HeaderMap,
    axum::Json(key): axum::Json<Key>,
) -> Response {
    if !humans.is_human(&headers, &caller.key) {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(json!({ "error": moli_i18n::tr!("serveur.cle.assistant_humain") })),
        )
            .into_response();
    }
    let Some(moli) = moli else {
        return not_configured();
    };
    match moli.set_key(&key.api_key).await {
        Ok(()) => axum::Json(json!({ "stored": true })).into_response(),
        Err(e) => failure(&e),
    }
}

/// The satellites' recordings: switched on and heard by a person only.
fn people_only() -> Response {
    (
        StatusCode::FORBIDDEN,
        axum::Json(json!({ "error": moli_i18n::tr!("serveur.enregistrement.humain") })),
    )
        .into_response()
}

fn not_configured() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        axum::Json(
            json!({ "error": "the assistant is not configured ([assistant] in moli.toml)" }),
        ),
    )
        .into_response()
}

pub(crate) fn failure(e: &AssistantError) -> Response {
    let status = match e {
        AssistantError::NotConfigured(_) => StatusCode::SERVICE_UNAVAILABLE,
        AssistantError::Busy => StatusCode::TOO_MANY_REQUESTS,
        AssistantError::Invalid(_) => StatusCode::BAD_REQUEST,
        AssistantError::Upstream(_) => StatusCode::BAD_GATEWAY,
    };
    if status != StatusCode::BAD_REQUEST {
        tracing::warn!(error = %e, "assistant");
    }
    (status, axum::Json(json!({ "error": e.to_string() }))).into_response()
}
