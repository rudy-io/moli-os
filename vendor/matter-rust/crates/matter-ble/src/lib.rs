//! Matter BLE commissioning transport.
//!
//! Sans-IO BTP (Bluetooth Transport Protocol, Matter spec 4.18/4.19) engine —
//! handshake codec, segmentation/reassembly, ack windows.
//!
//! Byte-grounded against connectedhomeip `src/ble/` (`BtpEngine`, `BLEEndPoint`,
//! `BleLayer`) and `test-vectors/btp/`.
//!
//! Moli vendors only this core: the upstream btleplug `central` module is not
//! part of the export (see `MOLI-PROVENANCE.md`).

pub mod advert;
pub mod handshake;
pub mod session;

mod error;
pub use error::BtpError;
