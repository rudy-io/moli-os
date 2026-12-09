//! `/api/people/{id}/photo`: a person's photo, shown instead of their
//! initial (the calendar's chips, the people's card).
//!
//! - `GET`: everyone in the household (the picture of a person they live
//!   with); `?v=` in the address only breaks the cache.
//! - `PUT` (the image itself: JPEG, PNG or WebP, at most [`MAX`]) and
//!   `DELETE`: anyone of the household but a guest (a family photo, like
//!   on the fridge), and a guest for their own.
//!
//! The dashboard makes the picture small and square before sending it.
//! Kept beside `people.json`, in `photos/<id>`, never sent elsewhere.

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::json;

use crate::caller::Caller;
use crate::people::People;
use crate::people_api::is_owner;
use crate::session::Sessions;

/// The largest photo kept (a 512 px square JPEG is about 60 kB).
pub(crate) const MAX: usize = 600 * 1024;

fn error(status: StatusCode, key: &str) -> Response {
    (status, Json(json!({ "error": moli_i18n::tr(key) }))).into_response()
}

/// A JPEG, PNG or WebP picture.
pub(crate) fn is_picture(bytes: &[u8]) -> bool {
    kind(bytes).is_some()
}

/// The image's kind, by its first bytes: only pictures are kept.
pub(crate) fn kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Where a person's photo is, if the house keeps files and they exist.
fn path_of(persons: &People, id: &str) -> Option<PathBuf> {
    persons.book().people.iter().find(|p| p.id == id)?;
    Some(persons.photos_dir()?.join(id))
}

/// When a person's photo last changed (ms), for the page's addresses.
pub(crate) fn stamp(persons: &People, id: &str) -> Option<u64> {
    let meta = std::fs::metadata(path_of(persons, id)?).ok()?;
    let ms = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    u64::try_from(ms).ok()
}

pub(crate) async fn get(
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    if !caller.is_household() {
        return error(StatusCode::FORBIDDEN, "serveur.acces.refuse");
    }
    let Some(path) = path_of(&persons, &id) else {
        return error(StatusCode::NOT_FOUND, "serveur.personnes.inconnue");
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let Some(kind) = kind(&bytes) else {
                return error(StatusCode::NOT_FOUND, "serveur.personnes.photo_absente");
            };
            (
                [
                    (header::CONTENT_TYPE, kind),
                    // The address changes with the photo (`?v=`).
                    (header::CACHE_CONTROL, "private, max-age=604800"),
                ],
                bytes,
            )
                .into_response()
        }
        Err(_) => error(StatusCode::NOT_FOUND, "serveur.personnes.photo_absente"),
    }
}

/// Anyone of the household but a guest; a guest, their own photo only.
fn may_change(
    caller: &Caller,
    humans: &Sessions,
    persons: &People,
    headers: &axum::http::HeaderMap,
    id: &str,
) -> bool {
    match caller.person.as_ref() {
        Some(p) if p.id == id => true,
        Some(p) if p.is_guest() => false,
        _ => caller.is_household() || is_owner(caller, humans, persons, headers),
    }
}

pub(crate) async fn put(
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    if !may_change(&caller, &humans, &persons, &headers, &id) {
        return error(StatusCode::FORBIDDEN, "serveur.personnes.photo_interdite");
    }
    let Some(path) = path_of(&persons, &id) else {
        return error(StatusCode::NOT_FOUND, "serveur.personnes.inconnue");
    };
    if bytes.len() > MAX || kind(&bytes).is_none() {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "serveur.personnes.photo_invalide",
        );
    }
    let write = async {
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        // Whole or not at all: a page never reads half a picture.
        let part = path.with_extension("part");
        tokio::fs::write(&part, &bytes).await?;
        tokio::fs::rename(&part, &path).await
    };
    if let Err(e) = write.await {
        tracing::warn!(person = id, error = %e, "photo not written");
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "serveur.personnes.pas_ecrit",
        );
    }
    Json(json!({ "photo": stamp(&persons, &id) })).into_response()
}

pub(crate) async fn delete(
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !may_change(&caller, &humans, &persons, &headers, &id) {
        return error(StatusCode::FORBIDDEN, "serveur.personnes.photo_interdite");
    }
    let Some(path) = path_of(&persons, &id) else {
        return error(StatusCode::NOT_FOUND, "serveur.personnes.inconnue");
    };
    match tokio::fs::remove_file(&path).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            StatusCode::NO_CONTENT.into_response()
        }
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "serveur.personnes.pas_ecrit",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::kind;

    #[test]
    fn only_pictures_are_kept() {
        assert_eq!(kind(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(kind(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(kind(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(kind(b"<svg onload=alert(1)>"), None);
        assert_eq!(kind(b""), None);
    }
}
