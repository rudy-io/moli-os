//! A person's house-wide choice to switch a brick of the dashboard on or off
//! (`bricks.off` in home.json). The dashboard owns the catalogue of bricks;
//! the server only keeps the list, so a brick added later needs no change
//! here. Switching a brick off hides it from the dashboard: its drivers keep
//! running and the assistant still reaches its devices.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use moli_core::Origin;
use moli_runtime::Hub;
use serde::Deserialize;
use serde_json::json;

use crate::caller::Caller;
use crate::rest::{HomeFile, origin};
use crate::session::Sessions;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Switch {
    on: bool,
}

/// A brick id: a short word of lower-case letters, digits, `-` or `_`.
fn valid(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

pub(crate) async fn put(
    State(hub): State<Hub>,
    Extension(HomeFile(path)): Extension<HomeFile>,
    Extension(humans): Extension<Arc<Sessions>>,
    caller: Caller,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(change): Json<Switch>,
) -> Response {
    if origin(&hub, &headers, &humans, &caller) != Origin::Ui {
        return error(
            StatusCode::FORBIDDEN,
            &moli_i18n::tr!("serveur.session.humain_seulement"),
        );
    }
    if !valid(&id) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            &moli_i18n::tr!("serveur.briques.identifiant_invalide"),
        );
    }
    let Some(path) = path else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            &moli_i18n::tr!("serveur.visibilite.indisponible"),
        );
    };
    let on = change.on;
    let saved = tokio::task::spawn_blocking(move || moli_assistant::set_brick(&path, &id, on))
        .await
        .map_err(std::io::Error::other)
        .and_then(std::convert::identity);
    match saved {
        Ok(()) => {
            hub.layout_changed();
            Json(json!({ "on": on })).into_response()
        }
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &moli_i18n::tr!("serveur.briques.enregistrement_impossible"),
        ),
    }
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_brick_id_is_a_short_plain_word() {
        for ok in ["plan", "voix", "salon", "a1", "x-y", "x_y"] {
            assert!(super::valid(ok), "{ok}");
        }
        for bad in ["", "Plan", "a b", "a/b", "é", &"x".repeat(33)] {
            assert!(!super::valid(bad), "{bad}");
        }
    }
}
