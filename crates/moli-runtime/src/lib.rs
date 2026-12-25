//! Moli OS runtime.
//!
//! The [`Hub`] owns the live model of the home (devices, current values,
//! availability, labels), broadcasts every change as an [`Event`], routes
//! validated commands to the driver that owns the target device and keeps an
//! auditable journal of every write. Drivers run under a [`supervisor`] that
//! isolates their failures from the core.
//!
//! [`Event`]: moli_core::Event

mod addresses;
pub mod changes;
mod device_cache;
#[cfg(test)]
mod device_cache_tests;
mod driver;
pub mod guard;
mod hub;
mod journal_log;
mod labels;
pub mod matter_admin;
pub mod media;
pub mod pairing;
mod private_state;
mod private_state_handle;
mod search;
mod secrets;
mod state_cache;
mod stats;
pub mod supervisor;
pub mod tail;
pub mod voice;
pub mod voice_visual;

pub use addresses::KnownAddress;
pub use driver::{BoxFuture, CommandRequest, Driver, DriverCtx, MediaPublisher};
pub use hub::{
    ApprovalError, CONFIRM_WINDOW, CORE_NAMESPACE, CommandError, DeviceView, DriverView, Hub,
    HubOptions, LabelError, LabelPatch, MAX_LABEL, MAX_PENDING, MAX_PENDING_PER_CALLER, MAX_SENDS,
    Opener, Snapshot, opener,
};
pub use private_state_handle::PrivateState;
pub use search::{SEARCH_SOON, search_wait};
pub use secrets::{
    DurableLease, DurableSecrets, MasterKey, forget_secret, get_secret, insert_secret_if_absent,
    secret_names, set_secret,
};
pub use stats::Stats;
pub use supervisor::spawn_driver;
