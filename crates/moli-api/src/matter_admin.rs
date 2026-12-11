//! Administering Matter devices from the interface.
//!
//! Two clearly different gestures, both reserved to the owner of the house and
//! both explicit:
//!
//! - **Forget locally** (`…/forget`): drops Moli's own record of the device.
//!   Nothing is sent to the device; it can be paired again.
//! - **Remove a fabric on the device** (`…/fabrics/{index}/remove`): asks the
//!   device to delete one *stale* Moli fabric. The active fabric and any other
//!   administrator's fabric are refused. A fresh house code is required, and
//!   an uncertain answer is reported as such: never retried automatically.
//!
//! Both are refused to scripts, agents and ordinary commands: the caller must
//! be a signed-in person on this screen (`Origin::Ui`) and the owner.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use moli_core::Origin;
use moli_runtime::Hub;
use moli_runtime::matter_admin::AdminError;
use serde::{Deserialize, Serialize};

use crate::{
    caller::Caller,
    people::People,
    people_api::is_owner,
    rest::origin,
    session::{LoginError, Sessions},
};

#[derive(Debug, Serialize)]
struct NodeView {
    /// 64-bit: sent as a string so JavaScript never rounds it.
    node_id: String,
    label: Option<String>,
    fabric_id: String,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
    online: bool,
}

#[derive(Debug, Serialize)]
struct FabricView {
    fabric_index: u8,
    fabric_id: String,
    node_id: String,
    vendor_id: u16,
    label: String,
    active: bool,
    ours: bool,
    /// `allowed`, `active`, `third_party` or `unknown`.
    removal: &'static str,
}

#[derive(Debug, Serialize)]
struct Nodes {
    nodes: Vec<NodeView>,
}

#[derive(Debug, Serialize)]
struct Fabrics {
    fabrics: Vec<FabricView>,
}

#[derive(Debug, Serialize)]
struct Forgotten {
    forgotten: bool,
}

#[derive(Debug, Serialize)]
struct Removed {
    removed: bool,
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, Json(serde_json::json!({ "error": code }))).into_response()
}

fn admin_error(failure: AdminError) -> Response {
    let status = match failure {
        AdminError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        AdminError::UnknownNode | AdminError::UnknownFabric => StatusCode::NOT_FOUND,
        AdminError::Unreachable => StatusCode::BAD_GATEWAY,
        AdminError::ActiveFabric | AdminError::ThirdParty | AdminError::Uncertain => {
            StatusCode::CONFLICT
        }
        AdminError::Rejected => StatusCode::UNPROCESSABLE_ENTITY,
    };
    error(status, failure.code())
}

/// A signed-in person on this screen, and the owner of the house.
fn owner(
    hub: &Hub,
    headers: &HeaderMap,
    humans: &Sessions,
    persons: &People,
    caller: &Caller,
) -> bool {
    origin(hub, headers, humans, caller) == Origin::Ui && is_owner(caller, humans, persons, headers)
}

fn number(node_id: &str) -> Option<u64> {
    node_id.parse::<u64>().ok()
}

/// « The Matter devices Moli knows. »
pub(crate) async fn nodes(
    State(hub): State<Hub>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: HeaderMap,
) -> Response {
    if !owner(&hub, &headers, &humans, &persons, &caller) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some((_, admin)) = hub.matter_admin("matter", None) else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "no_matter");
    };
    match admin.nodes().await {
        Ok(nodes) => Json(Nodes {
            nodes: nodes
                .into_iter()
                .map(|node| NodeView {
                    node_id: node.node_id.to_string(),
                    label: node.label,
                    fabric_id: node.fabric_id.to_string(),
                    vendor_id: node.vendor_id,
                    product_id: node.product_id,
                    online: node.online,
                })
                .collect(),
        })
        .into_response(),
        Err(error) => admin_error(error),
    }
}

/// « The fabrics that device holds. »
pub(crate) async fn fabrics(
    State(hub): State<Hub>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: HeaderMap,
    Path(node_id): Path<String>,
) -> Response {
    if !owner(&hub, &headers, &humans, &persons, &caller) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(node_id) = number(&node_id) else {
        return error(StatusCode::BAD_REQUEST, "invalid_node");
    };
    let Some((_, admin)) = hub.matter_admin("matter", None) else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "no_matter");
    };
    match admin.fabrics(node_id).await {
        Ok(fabrics) => Json(Fabrics {
            fabrics: fabrics
                .into_iter()
                .map(|fabric| FabricView {
                    fabric_index: fabric.fabric_index,
                    fabric_id: fabric.fabric_id.to_string(),
                    node_id: fabric.node_id.to_string(),
                    vendor_id: fabric.vendor_id,
                    label: fabric.label,
                    active: fabric.active,
                    ours: fabric.ours,
                    removal: fabric.removal.code(),
                })
                .collect(),
        })
        .into_response(),
        Err(error) => admin_error(error),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ForgetRequest {
    /// The person confirms this exact device.
    confirm: bool,
}

/// « Forget this device, here only. »
pub(crate) async fn forget(
    State(hub): State<Hub>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: HeaderMap,
    Path(node_id): Path<String>,
    Json(request): Json<ForgetRequest>,
) -> Response {
    if !owner(&hub, &headers, &humans, &persons, &caller) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !request.confirm {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "confirmation_required");
    }
    let Some(node_id) = number(&node_id) else {
        return error(StatusCode::BAD_REQUEST, "invalid_node");
    };
    let Some((_, admin)) = hub.matter_admin("matter", None) else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "no_matter");
    };
    match admin.forget(node_id).await {
        Ok(forgotten) => Json(Forgotten { forgotten }).into_response(),
        Err(error) => admin_error(error),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoveRequest {
    confirm: bool,
    /// A fresh house code: this gesture changes what the device itself trusts.
    #[serde(default)]
    pin: Option<String>,
}

/// « Remove this fabric from the device itself. »
pub(crate) async fn remove_fabric(
    State(hub): State<Hub>,
    Extension(humans): Extension<Arc<Sessions>>,
    Extension(persons): Extension<Arc<People>>,
    caller: Caller,
    headers: HeaderMap,
    Path((node_id, fabric_index)): Path<(String, String)>,
    Json(request): Json<RemoveRequest>,
) -> Response {
    if !owner(&hub, &headers, &humans, &persons, &caller) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !request.confirm {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "confirmation_required");
    }
    let Some(pin) = request.pin.as_deref() else {
        return error(StatusCode::FORBIDDEN, "pin_required");
    };
    if let Err(failure) = humans.verify(pin, &caller) {
        let (status, code) = match failure {
            LoginError::Wrong => (StatusCode::UNAUTHORIZED, "invalid_pin"),
            LoginError::Locked => (StatusCode::TOO_MANY_REQUESTS, "pin_rate_limited"),
            LoginError::Disabled => (StatusCode::FORBIDDEN, "pin_disabled"),
        };
        return error(status, code);
    }
    let Some(node_id) = number(&node_id) else {
        return error(StatusCode::BAD_REQUEST, "invalid_node");
    };
    let Ok(fabric_index) = fabric_index.parse::<u8>() else {
        return error(StatusCode::BAD_REQUEST, "invalid_fabric");
    };
    let Some((_, admin)) = hub.matter_admin("matter", None) else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "no_matter");
    };
    match admin.remove_fabric(node_id, fabric_index).await {
        Ok(()) => Json(Removed { removed: true }).into_response(),
        Err(error) => admin_error(error),
    }
}
