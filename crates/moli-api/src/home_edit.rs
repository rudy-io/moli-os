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

/// `DELETE /api/home/custom/{id}`: one of the house's cards is deleted, out
/// of `cards` and off the Accueil. A person only (an agent asks, through
/// `delete_card`, and a person decides here).
pub(crate) async fn delete_card(
    State(hub): State<Hub>,
    caller: Caller,
    Extension(HomeFile(path)): Extension<HomeFile>,
    Path(id): Path<String>,
) -> Response {
    let Some(path) = path else {
        return refused(StatusCode::CONFLICT, "serveur.accueil.sans_fichier");
    };
    let gone = {
        let id = id.clone();
        tokio::task::spawn_blocking(move || moli_assistant::delete_custom_card(&path, &id))
            .await
            .map_err(std::io::Error::other)
            .and_then(std::convert::identity)
    };
    match gone {
        Ok(Some(card)) => {
            hub.layout_changed();
            hub.record_setting(
                Origin::Ui,
                Some(caller.describe()),
                &format!("home.cards.{id}"),
                Some(Value::Text(card.to_string().into())),
                Value::Text("—".into()),
            );
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(None) => refused(StatusCode::NOT_FOUND, "serveur.accueil.carte_inconnue"),
        Err(e) => written_error(&e),
    }
}

/// `POST /api/home/custom/{id}/keep`: the card stays, an agent's request to
/// delete it is gone (journaled when there was one).
pub(crate) async fn keep_card(
    State(hub): State<Hub>,
    caller: Caller,
    Extension(HomeFile(path)): Extension<HomeFile>,
    Path(id): Path<String>,
) -> Response {
    let Some(path) = path else {
        return refused(StatusCode::CONFLICT, "serveur.accueil.sans_fichier");
    };
    let kept = {
        let id = id.clone();
        tokio::task::spawn_blocking(move || {
            moli_assistant::ask_delete_custom_card(&path, &id, None)
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(std::convert::identity)
    };
    match kept {
        Ok(Some(asked)) => {
            if let Some(asked) = asked {
                hub.layout_changed();
                hub.record_setting(
                    Origin::Ui,
                    Some(caller.describe()),
                    &format!("home.cards.{id}.delete_asked"),
                    Some(Value::Text(asked.into())),
                    Value::Text("—".into()),
                );
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(None) => refused(StatusCode::NOT_FOUND, "serveur.accueil.carte_inconnue"),
        Err(e) => written_error(&e),
    }
}

fn written_error(e: &std::io::Error) -> Response {
    if e.kind() == ErrorKind::InvalidData {
        refused(StatusCode::CONFLICT, "serveur.accueil.illisible")
    } else {
        refused(
            StatusCode::INTERNAL_SERVER_ERROR,
            "serveur.accueil.non_ecrit",
        )
    }
}
