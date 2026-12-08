//! Pairing a new device from the interface, while its driver runs.
//!
//! A driver able to bring a new device into the house on a person's request
//! (Matter) registers a [`Pairing`] with [`crate::DriverCtx::provide_pairing`].
//! The interface starts a [`PairingSession`] with the code the person typed:
//! the code goes straight to the running driver, in memory, and is never
//! written anywhere. No restart: the driver lists the new device itself.
//!
//! When the device can only be reached over Bluetooth (a factory-fresh Thread
//! device), the session asks the screen that started it (a phone, a browser)
//! to relay a Bluetooth link: Moli says what to write and when to listen
//! ([`PairingEvent::Write`], [`PairingEvent::Listen`]), the screen reports what
//! the device answered ([`RelayEvent`]). The screen only moves bytes: the
//! protocol, the keys and the network credentials stay in Moli.

use tokio::sync::mpsc;

/// What a person asks to pair.
#[derive(Clone)]
pub struct PairingRequest {
    /// The code printed on the device or shown by the app that shares it.
    pub code: String,
    pub via: PairingVia,
    /// A Thread network dataset (hex) pasted by the person when no border
    /// router can give it: kept in the vault for the next pairings.
    pub thread_dataset: Option<String>,
}

impl std::fmt::Debug for PairingRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingRequest")
            .field("code", &"…")
            .field("via", &self.via)
            .field("thread_dataset", &self.thread_dataset.as_ref().map(|_| "…"))
            .finish()
    }
}

/// How the device is reached for pairing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingVia {
    /// It is already on the network (shared from another app, or Wi-Fi /
    /// Ethernet): found by the driver itself.
    Network,
    /// A new device that only speaks Bluetooth until it joins the house's
    /// Thread network: the screen relays the Bluetooth link.
    Bluetooth,
}

/// Why a pairing could not start or did not finish. Codes only: the interface
/// words them (`pairing.error.<code>`), and none carries the code or an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingError {
    /// The code is not a valid Matter code.
    InvalidCode,
    /// Another pairing is in progress.
    Busy,
    /// No Thread network to give the device (no border router answers, no
    /// dataset kept).
    NoThreadNetwork,
    /// The pasted Thread dataset is not a valid one.
    InvalidDataset,
    /// The driver cannot pair right now (stopping, no trust roots).
    Unavailable,
}

impl PairingError {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidCode => "invalid_code",
            Self::Busy => "busy",
            Self::NoThreadNetwork => "no_thread_network",
            Self::InvalidDataset => "invalid_dataset",
            Self::Unavailable => "unavailable",
        }
    }
}

/// What the screen must do, or learn, next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingEvent {
    /// Write these bytes to the device's write characteristic (C1), with a
    /// response, then report [`RelayEvent::Written`].
    Write(Vec<u8>),
    /// Start listening to the device's indications (C2), then report
    /// [`RelayEvent::Listening`].
    Listen,
    /// Where the pairing is, for the person (`connecting`, `securing`,
    /// `joining_network`, `finishing`).
    Stage(&'static str),
    /// Paired: the driver lists the new device by itself, nothing to restart.
    Done,
    /// Failed, with a short code the interface words (`code_refused`,
    /// `device_not_certified`, `bluetooth_lost`, `network_join`, `timeout`,
    /// `failed`). Nothing to retry automatically: the person decides.
    Failed(&'static str),
}

impl PairingEvent {
    /// The session is over after this event.
    #[must_use]
    pub fn is_final(&self) -> bool {
        matches!(self, Self::Done | Self::Failed(_))
    }
}

/// What the screen relaying Bluetooth reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayEvent {
    /// Connected to the device; `advert` is the Matter service data it
    /// advertised (to check it is the device the code names).
    Connected { advert: Vec<u8> },
    /// The last [`PairingEvent::Write`] was acknowledged by the device.
    Written,
    /// Indications are on.
    Listening,
    /// The device indicated these bytes.
    Indication(Vec<u8>),
    /// The link dropped, or the person closed it.
    Closed,
}

/// A pairing in progress. Dropping it cancels the pairing.
#[derive(Debug)]
pub struct PairingSession {
    /// For a Bluetooth pairing: the discriminator the device advertises, and
    /// whether only its upper four bits are known (manual code).
    pub discriminator: Option<(u16, bool)>,
    pub events: mpsc::Receiver<PairingEvent>,
    /// Where the screen reports the Bluetooth link (`None` over the network).
    pub relay: Option<mpsc::Sender<RelayEvent>>,
}

/// A driver that pairs new devices on request.
pub trait Pairing: std::fmt::Debug + Send + Sync + 'static {
    /// Starts pairing. Returns at once: progress comes on the session's
    /// events. One pairing at a time: a second one is [`PairingError::Busy`].
    ///
    /// # Errors
    ///
    /// A [`PairingError`] when the pairing cannot start.
    fn start(
        &self,
        request: PairingRequest,
    ) -> crate::BoxFuture<'_, Result<PairingSession, PairingError>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_never_shows_its_code_or_network() {
        let request = PairingRequest {
            code: "MT:SECRET".into(),
            via: PairingVia::Bluetooth,
            thread_dataset: Some("0e08cafe".into()),
        };
        let shown = format!("{request:?}");
        assert!(!shown.contains("SECRET") && !shown.contains("cafe"));
    }

    #[test]
    fn only_the_end_closes_a_session() {
        assert!(PairingEvent::Done.is_final());
        assert!(PairingEvent::Failed("timeout").is_final());
        assert!(!PairingEvent::Listen.is_final());
        assert!(!PairingEvent::Write(vec![1]).is_final());
        assert_eq!(PairingError::NoThreadNetwork.code(), "no_thread_network");
    }
}
