//! Administering a Matter device from the interface.
//!
//! Two distinct gestures, never one:
//!
//! - **Forget locally**: drop the controller's own record of the device. The
//!   device is not contacted and keeps Moli's fabric: it can be paired again.
//! - **Remove a fabric on the device**: delete one stale fabric marked with
//!   Matter's shared Moli/test vendor ID. The active fabric and other vendor
//!   IDs are refused; the interface warns that the marker is not unique.
//!
//! A driver able to do this registers a [`MatterAdmin`] with
//! [`crate::DriverCtx::provide_matter_admin`]. Calls are explicit and never
//! retried: an uncertain answer is reported as [`AdminError::Uncertain`] so the
//! interface asks the person to look again instead of repeating a destructive
//! gesture.

use crate::BoxFuture;

/// A node commissioned on the controller's fabric.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatterNode {
    /// Operational node id on the controller's fabric.
    pub node_id: u64,
    /// The name the house gives the device, when it has one.
    pub label: Option<String>,
    /// The controller-side fabric id this node belongs to.
    pub fabric_id: u64,
    /// Device vendor id (`BasicInformation`), best effort.
    pub vendor_id: Option<u16>,
    /// Device product id (`BasicInformation`), best effort.
    pub product_id: Option<u16>,
    /// The device answered recently.
    pub online: bool,
}

/// Why a fabric may or may not be removed from the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FabricRemoval {
    /// A stale fabric with the shared Moli/test vendor ID: it is a candidate.
    Allowed,
    /// The fabric this controller is using right now: never removed.
    Active,
    /// A different vendor ID, so it is never offered for removal.
    ThirdParty,
    /// The device did not say which fabric is active: fail closed.
    Unknown,
}

impl FabricRemoval {
    /// A short code the interface words.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Active => "active",
            Self::ThirdParty => "third_party",
            Self::Unknown => "unknown",
        }
    }
}

/// One entry of the device's own fabric table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatterFabric {
    /// Device-local, 1-based fabric index.
    pub fabric_index: u8,
    /// 64-bit fabric id.
    pub fabric_id: u64,
    /// Short SHA-256 fingerprint of the fabric's root public key.
    pub root_key_fingerprint: String,
    /// The device's node id on that fabric.
    pub node_id: u64,
    /// Vendor id of the administrator that created the fabric.
    pub vendor_id: u16,
    /// Operator-assigned label (may be empty).
    pub label: String,
    /// Whether this is the fabric the controller is talking over.
    pub active: bool,
    /// The fabric's vendor ID matches the shared Moli/Matter-test ID. This is
    /// only a candidate label, not proof which controller created the fabric.
    pub moli_test_vendor: bool,
    /// Whether the interface may offer to remove it, and why not.
    pub removal: FabricRemoval,
}

/// Safe public identifiers recorded when a fabric is removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemovedFabric {
    /// The 64-bit Matter fabric ID, excluding its key material.
    pub fabric_id: u64,
    /// Vendor ID advertised by the fabric administrator.
    pub vendor_id: u16,
}

/// Why an administration call could not do what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminError {
    /// No Matter driver is running, or it stopped.
    Unavailable,
    /// The controller does not know this node.
    UnknownNode,
    /// The device has no such fabric.
    UnknownFabric,
    /// The device did not answer.
    Unreachable,
    /// The target is the controller's active fabric.
    ActiveFabric,
    /// The target's vendor ID is not the shared Moli/test marker.
    ThirdParty,
    /// The device rejected the request and nothing changed.
    Rejected,
    /// The request may have reached the device: never retry automatically.
    Uncertain,
}

impl AdminError {
    /// A short code the interface words.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::UnknownNode => "unknown_node",
            Self::UnknownFabric => "unknown_fabric",
            Self::Unreachable => "device_unreachable",
            Self::ActiveFabric => "active_fabric",
            Self::ThirdParty => "third_party_fabric",
            Self::Rejected => "device_rejected",
            Self::Uncertain => "outcome_uncertain",
        }
    }
}

/// A running driver that administers its Matter devices on a person's request.
pub trait MatterAdmin: std::fmt::Debug + Send + Sync + 'static {
    /// The nodes this controller currently knows.
    fn nodes(&self) -> BoxFuture<'_, Result<Vec<MatterNode>, AdminError>>;

    /// The device's own fabric table, read over the wire.
    fn fabrics(&self, node_id: u64) -> BoxFuture<'_, Result<Vec<MatterFabric>, AdminError>>;

    /// Forget `node_id` locally, without contacting the device.
    ///
    /// `Ok(true)` when a node was forgotten, `Ok(false)` when there was none.
    fn forget(&self, node_id: u64) -> BoxFuture<'_, Result<bool, AdminError>>;

    /// Remove `fabric_index` from the device.
    ///
    /// The implementation re-reads the table first: only a stale fabric with
    /// the shared Moli/test vendor ID is allowed; the active fabric and other
    /// vendor IDs are refused. The UI warns this ID is not unique.
    fn remove_fabric(
        &self,
        node_id: u64,
        fabric_index: u8,
    ) -> BoxFuture<'_, Result<RemovedFabric, AdminError>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_stable_and_distinct() {
        let codes = [
            AdminError::Unavailable.code(),
            AdminError::UnknownNode.code(),
            AdminError::UnknownFabric.code(),
            AdminError::Unreachable.code(),
            AdminError::ActiveFabric.code(),
            AdminError::ThirdParty.code(),
            AdminError::Rejected.code(),
            AdminError::Uncertain.code(),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for code in codes {
            assert!(seen.insert(code), "duplicate code {code}");
        }
    }

    #[test]
    fn a_removal_never_reads_allowed_for_active_or_third_party() {
        assert_eq!(FabricRemoval::Allowed.code(), "allowed");
        assert_ne!(FabricRemoval::Active.code(), "allowed");
        assert_ne!(FabricRemoval::ThirdParty.code(), "allowed");
        assert_ne!(FabricRemoval::Unknown.code(), "allowed");
    }
}
