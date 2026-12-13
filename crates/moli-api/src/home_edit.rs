//! A person puts a card on the Accueil, or takes one off it (#343):
//! `home.json` › `home`, the list of the whole house. The change goes through
//! `moli_assistant::set_home_card`, like every other edit of the file (bricks,
//! hidden devices, rooms): one writer at a time, written whole then swapped
//! in. A person only, journaled.

use axum::Extension;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use moli_core::{Origin, Value};
use moli_runtime::Hub;
use serde_json::json;
use std::io::ErrorKind;

use crate::caller::Caller;
use crate::home_layout::HOME_CARDS;
use crate::rest::HomeFile;

/// `POST /api/home/cards/{name}`: the card goes on the Accueil (at the end
/// of the list). Without a list, the house's own cards are already there.
pub(crate) async fn add(
    State(hub): State<Hub>,
    caller: Caller,
    Extension(HomeFile(path)): Extension<HomeFile>,
    Path(name): Path<String>,
) -> Response {
    change(&hub, &caller, path, name, true).await
}

/// `DELETE /api/home/cards/{name}`: the card leaves the Accueil (it stays
/// in `cards`). Without a list yet, one is written: the Accueil as it was,
/// without this card.
pub(crate) async fn remove(
    State(hub): State<Hub>,
    caller: Caller,
    Extension(HomeFile(path)): Extension<HomeFile>,
    Path(name): Path<String>,
) -> Response {
    change(&hub, &caller, path, name, false).await
}

async fn change(
    hub: &Hub,
    caller: &Caller,
    path: Option<std::path::PathBuf>,
    name: String,
    on: bool,
) -> Response {
    let Some(path) = path else {
        return refused(StatusCode::CONFLICT, "serveur.accueil.sans_fichier");
    };
    let saved = tokio::task::spawn_blocking(move || {
        moli_assistant::set_home_card(&path, &name, on, HOME_CARDS)
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(std::convert::identity);
    let list = match saved {
        Ok(Some(list)) => list,
        Ok(None) => {
            return refused(
                StatusCode::UNPROCESSABLE_ENTITY,
                "serveur.accueil.carte_inconnue",
            );
        }
        Err(e) if e.kind() == ErrorKind::InvalidData => {
            return refused(StatusCode::CONFLICT, "serveur.accueil.illisible");
        }
        Err(_) => {
            return refused(
                StatusCode::INTERNAL_SERVER_ERROR,
                "serveur.accueil.non_ecrit",
            );
        }
    };
    if list.after != list.before {
        hub.layout_changed();
        let words = |list: &Option<Vec<String>>| {
            list.as_ref()
                .map_or_else(|| "—".to_owned(), |l| l.join(", "))
        };
        hub.record_setting(
            Origin::Ui,
            Some(caller.describe()),
            "home.home",
            Some(Value::Text(words(&list.before).into())),
            Value::Text(words(&list.after).into()),
        );
    }
    Json(json!({ "home": list.after })).into_response()
}

fn refused(status: StatusCode, key: &str) -> Response {
    (status, Json(json!({ "error": moli_i18n::tr(key) }))).into_response()
}
