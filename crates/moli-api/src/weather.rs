//! The sky over the house, for the dashboard (crate `moli-weather`).
//!
//! - `GET /api/weather/forecast`: the next 24 hours and the next 7 days.
//! - `GET /api/weather/map`: the weather map around the house: the area,
//!   the next day's wind, clouds and rain on a grid, and which land tiles
//!   it stands on.
//! - `GET /api/weather/land/{z}/{x}/{y}`: one of those tiles (Terrarium PNG:
//!   elevations), only the house's area, kept forever by the browser.
//! - `GET /api/weather/planes`: the planes over that map right now.
//! - `GET /api/weather/planes/{call}/route`: where a flight comes from and
//!   goes to (null when unknown).

use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use moli_runtime::Hub;
use moli_weather::Weather;
use serde_json::json;

#[derive(Clone)]
pub(crate) struct Sky(pub(crate) Option<Weather>);

pub(crate) fn routes(weather: Option<Weather>) -> Router<Hub> {
    Router::new()
        .route("/api/weather/forecast", get(forecast))
        .route("/api/weather/map", get(map))
        .route("/api/weather/land/{z}/{x}/{y}", get(land))
        .route("/api/weather/planes", get(planes))
        .route("/api/weather/planes/{call}/route", get(route))
        .layer(Extension(Sky(weather)))
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, axum::Json(json!({ "error": message }))).into_response()
}

fn unplaced() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "the house has no position (latitude, longitude)",
    )
}

pub(crate) async fn forecast(Extension(Sky(weather)): Extension<Sky>) -> Response {
    let Some(weather) = weather else {
        return unplaced();
    };
    match weather.forecast().await {
        Ok(f) => axum::Json(f).into_response(),
        // Not placed yet (a position chosen later places it, no restart needed).
        Err(e) if e.is::<moli_weather::Unplaced>() => unplaced(),
        Err(e) => error(StatusCode::BAD_GATEWAY, &format!("{e:#}")),
    }
}

pub(crate) async fn map(Extension(Sky(weather)): Extension<Sky>) -> Response {
    let Some(weather) = weather else {
        return unplaced();
    };
    match weather.map().await {
        Ok(m) => axum::Json(m).into_response(),
        // Not placed yet (a position chosen later places it, no restart needed).
        Err(e) if e.is::<moli_weather::Unplaced>() => unplaced(),
        Err(e) => error(StatusCode::BAD_GATEWAY, &format!("{e:#}")),
    }
}

pub(crate) async fn planes(Extension(Sky(weather)): Extension<Sky>) -> Response {
    let Some(weather) = weather else {
        return unplaced();
    };
    match weather.planes().await {
        Ok(p) => axum::Json(p).into_response(),
        Err(e) if e.is::<moli_weather::Unplaced>() => unplaced(),
        Err(e) => error(StatusCode::BAD_GATEWAY, &format!("{e:#}")),
    }
}

pub(crate) async fn route(
    Extension(Sky(weather)): Extension<Sky>,
    Path(call): Path<String>,
) -> Response {
    let call = call.trim();
    if !(2..=8).contains(&call.len()) || !call.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return error(StatusCode::BAD_REQUEST, "not a call sign");
    }
    let Some(weather) = weather else {
        return unplaced();
    };
    match weather.flight_route(call).await {
        Ok(r) => axum::Json(r).into_response(),
        Err(e) => error(StatusCode::BAD_GATEWAY, &format!("{e:#}")),
    }
}

pub(crate) async fn land(
    Extension(Sky(weather)): Extension<Sky>,
    Path((z, x, y)): Path<(u32, u32, String)>,
) -> Response {
    let Some(weather) = weather else {
        return unplaced();
    };
    let Ok(y) = y.strip_suffix(".png").unwrap_or(&y).parse() else {
        return error(StatusCode::NOT_FOUND, "no such tile");
    };
    match weather.land_tile(z, x, y).await {
        // The land does not change.
        Some(png) => (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "private, max-age=2592000, immutable"),
            ],
            png,
        )
            .into_response(),
        None => error(StatusCode::NOT_FOUND, "no such tile"),
    }
}
