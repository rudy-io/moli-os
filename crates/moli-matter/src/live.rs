//! Pairing from the interface while the driver runs: no restart, no code in
//! the vault, nothing typed in a terminal.
//!
//! The code a person types reaches the running controller in memory
//! ([`Service`], registered with the hub). A device already on the network
//! (shared from another app) is commissioned over IP. A factory-fresh Thread
//! device is commissioned over Bluetooth relayed by the screen ([`crate::btp`])
//! and given the house's Thread network: the active dataset of the border
//! router (its REST API), or the one a person pasted once, kept in the vault.

use crate::btp::{self, LinkEnd, Relay};
use matter_controller::{MatterController, MessageLink, NetworkCredentials, ThreadDataset};
use moli_runtime::pairing::{
    Pairing, PairingError, PairingEvent, PairingRequest, PairingSession, PairingVia,
};
use moli_runtime::{BoxFuture, DurableSecrets};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;

/// The vault key of a Thread dataset pasted in the interface (hex).
const DATASET: &str = "thread_dataset";
/// Longest code accepted (a QR payload is about 22 characters).
const MAX_CODE: usize = 512;
/// A Thread operational dataset is at most 254 bytes.
const MAX_DATASET: usize = 254;
/// Port of the OpenThread border router REST API (`otbr-agent`).
pub(crate) const OTBR_PORT: u16 = 8081;

/// One pairing, handed to the driver loop.
pub(crate) struct Job {
    code: String,
    /// `None`: the device is already on the network.
    thread: Option<(ThreadDataset, Relay, u16, bool)>,
    events: mpsc::Sender<PairingEvent>,
    direct: Direct,
    _busy: Busy,
}

/// Where a device already on the network listens, when a human gave it
/// (`pairing_address`), with its sleep pace.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Direct {
    pub address: Option<SocketAddr>,
    pub pace: Option<(Duration, Duration)>,
}

/// The driver's answer to a person who pairs from the interface.
#[derive(Debug)]
pub(crate) struct Service {
    jobs: mpsc::Sender<Job>,
    busy: Arc<AtomicBool>,
    /// The border router's REST API (`host`, port).
    otbr: Option<(String, u16)>,
    secrets: DurableSecrets,
    direct: Direct,
}

impl Service {
    pub(crate) fn new(
        jobs: mpsc::Sender<Job>,
        otbr: Option<(String, u16)>,
        secrets: DurableSecrets,
        direct: Direct,
    ) -> Self {
        Self {
            jobs,
            busy: Arc::new(AtomicBool::new(false)),
            otbr,
            secrets,
            direct,
        }
    }

    /// The Thread network to give a new device: the one pasted now (kept for
    /// next time), the border router's, or the one kept from before.
    async fn dataset(&self, pasted: Option<&str>) -> Result<ThreadDataset, PairingError> {
        if let Some(pasted) = pasted.map(str::trim).filter(|s| !s.is_empty()) {
            let dataset = parse_dataset(pasted).ok_or(PairingError::InvalidDataset)?;
            let secrets = self.secrets.clone();
            let hex = hex(dataset.as_bytes());
            let kept = tokio::task::spawn_blocking(move || secrets.set(DATASET, &hex)).await;
            if !matches!(kept, Ok(Ok(()))) {
                // Still usable for this pairing; it will be asked again.
                tracing::warn!("Matter: the Thread dataset could not be kept in the vault");
            }
            return Ok(dataset);
        }
        if let Some((host, port)) = &self.otbr {
            if let Some(dataset) = from_border_router(host, *port).await {
                return Ok(dataset);
            }
            tracing::warn!("Matter: the border router gave no active Thread dataset");
        }
        self.secrets
            .get(DATASET)
            .and_then(|kept| parse_dataset(&kept))
            .ok_or(PairingError::NoThreadNetwork)
    }
}

impl Pairing for Service {
    fn start(
        &self,
        request: PairingRequest,
    ) -> BoxFuture<'_, Result<PairingSession, PairingError>> {
        Box::pin(async move {
            let code = request.code.trim();
            let payload = (!code.is_empty() && code.len() <= MAX_CODE)
                .then(|| parse_code(code))
                .flatten()
                .ok_or(PairingError::InvalidCode)?;
            let busy = Busy::take(&self.busy).ok_or(PairingError::Busy)?;
            let (events, session_events) = mpsc::channel(64);
            let (thread, relay, discriminator) = match request.via {
                PairingVia::Network => (None, None, None),
                PairingVia::Bluetooth => {
                    let dataset = self.dataset(request.thread_dataset.as_deref()).await?;
                    let (reports_tx, reports) = mpsc::channel(64);
                    let found = payload.discriminator;
                    let (value, short) = (found.as_u16(), found.is_short());
                    let relay = Relay {
                        events: events.clone(),
                        reports,
                    };
                    (
                        Some((dataset, relay, value, short)),
                        Some(reports_tx),
                        Some((value, short)),
                    )
                }
            };
            self.jobs
                .send(Job {
                    code: code.to_owned(),
                    thread,
                    events,
                    direct: self.direct,
                    _busy: busy,
                })
                .await
                .map_err(|_| PairingError::Unavailable)?;
            Ok(PairingSession {
                discriminator,
                events: session_events,
                relay,
            })
        })
    }
}

/// Runs one pairing to its end. Returns the new node when it is on the fabric.
pub(crate) async fn pair(controller: MatterController, job: Job) -> Option<u64> {
    let Job {
        code,
        thread,
        events,
        direct,
        _busy,
    } = job;
    let result = if let Some((dataset, mut relay, discriminator, short)) = thread {
        let _ = events.send(PairingEvent::Stage("connecting")).await;
        match btp::connect(&mut relay, discriminator, short).await {
            Err(end) => Err(link_failure(end).unwrap_or("bluetooth_lost")),
            Ok(session) => {
                let (to_controller, controller_in) = mpsc::channel(16);
                let (controller_out, from_controller) = mpsc::channel(16);
                let link = MessageLink::new(controller_out, controller_in);
                let (commissioned, end) = tokio::join!(
                    controller.commission_over_link(
                        &code,
                        NetworkCredentials::Thread(dataset),
                        link,
                        None,
                    ),
                    btp::pump(relay, session, to_controller, from_controller),
                );
                commissioned
                    .map_err(|error| link_failure(end).unwrap_or_else(|| failure(&error, true)))
            }
        }
    } else {
        let _ = events.send(PairingEvent::Stage("connecting")).await;
        match direct.address {
            Some(address) => {
                controller
                    .commission_at(&code, address, direct.pace, None)
                    .await
            }
            None => controller.commission(&code, None).await,
        }
        .map_err(|error| failure(&error, false))
    };
    match result {
        Ok(node) => {
            let _ = events.send(PairingEvent::Done).await;
            Some(node.node_id)
        }
        Err(code) => {
            let _ = events.send(PairingEvent::Failed(code)).await;
            None
        }
    }
}

/// Why a Bluetooth leg that ended on its own failed the pairing (`None`: the
/// controller ended it, its own error tells why).
fn link_failure(end: LinkEnd) -> Option<&'static str> {
    match end {
        LinkEnd::Closed => None,
        LinkEnd::Lost | LinkEnd::Protocol => Some("bluetooth_lost"),
        LinkEnd::WrongDevice => Some("wrong_device"),
        LinkEnd::NeverConnected => Some("no_device"),
    }
}

/// A short code for the interface. Logs only bounded variant names, never the
/// fields (they can hold addresses or the code).
fn failure(error: &matter_controller::Error, thread: bool) -> &'static str {
    let kinds = crate::pairing::error_kinds(&format!("{error:?}"));
    tracing::warn!(kinds, "Matter pairing failed");
    if kinds.starts_with("SetupCode") {
        "invalid_code"
    } else if kinds.contains("Attestation") {
        "device_not_certified"
    } else if kinds.starts_with("Driver/Crypto") || kinds.starts_with("Driver/Handshake") {
        "code_refused"
    } else if kinds.starts_with("Driver/Discovery") || kinds.contains("CaseEstablishmentFailed") {
        if thread { "network_join" } else { "not_found" }
    } else if kinds.starts_with("Driver/Timeout") {
        "timeout"
    } else {
        "failed"
    }
}

fn parse_code(code: &str) -> Option<matter_commissioning::SetupPayload> {
    if code.starts_with("MT:") {
        matter_commissioning::parse_qr(code).ok()
    } else {
        matter_commissioning::parse_manual_code(code).ok()
    }
}

/// A dataset as the border router and `ot-ctl dataset active -x` print it.
fn parse_dataset(text: &str) -> Option<ThreadDataset> {
    let text = text.trim().trim_matches('"');
    if text.len() > MAX_DATASET * 2 || !text.len().is_multiple_of(2) {
        return None;
    }
    let bytes = text
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[high, low]| {
            let digit = |c: u8| char::from(c).to_digit(16);
            u8::try_from(digit(high)? * 16 + digit(low)?).ok()
        })
        .collect::<Option<Vec<u8>>>()?;
    ThreadDataset::new(bytes).ok()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The active dataset from the border router's REST API (`otbr-agent`,
/// `GET /node/dataset/active`, hex as text). `None` when it does not answer
/// or has no network.
async fn from_border_router(host: &str, port: u16) -> Option<ThreadDataset> {
    let request = http::Request::builder()
        .method(http::Method::GET)
        .uri("/node/dataset/active")
        .header("accept", "text/plain");
    let (status, body) = moli_net::plain(host, port, moli_net::empty(request).ok()?)
        .await
        .ok()?;
    if !status.is_success() {
        return None;
    }
    parse_dataset(std::str::from_utf8(&body).ok()?)
}

/// `host:port` of the border router API, as written in the configuration
/// (`otbr = "192.168.1.x"`, `"otbr.local:8081"`, `"[fd00::1]:8081"`).
pub(crate) fn border_router(text: &str) -> Option<(String, u16)> {
    let text = text.trim();
    if text.is_empty() || text.contains('/') {
        return None;
    }
    if let Ok(address) = text.parse::<SocketAddr>() {
        return Some((address.ip().to_string(), address.port()));
    }
    if let Ok(ip) = text.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        return Some((ip.to_string(), OTBR_PORT));
    }
    match text.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && !host.contains(':') => {
            Some((host.to_owned(), port.parse().ok()?))
        }
        Some(_) => None,
        None => Some((text.to_owned(), OTBR_PORT)),
    }
}

/// One pairing at a time: taken by a request, given back when its job ends.
#[derive(Debug)]
struct Busy(Arc<AtomicBool>);

impl Busy {
    fn take(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self(flag.clone()))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A synthetic dataset built for this test (channel 15, PAN 0x1234, a
    // counting network key, name "Moli-Test"): no real network.
    const DATASET_HEX: &str = "0e080000000000010000000300000f020811111111222222220510000102030405060708090a0b0c0d0e0f0102123403094d6f6c692d54657374";

    #[test]
    fn a_dataset_reads_as_the_border_router_prints_it() {
        let dataset = parse_dataset(DATASET_HEX).unwrap();
        assert_eq!(hex(dataset.as_bytes()), DATASET_HEX);
        assert!(parse_dataset(&format!("\"{}\"\n", DATASET_HEX.to_uppercase())).is_some());
        for bad in ["", "0", "zz", "0e08"] {
            assert!(parse_dataset(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_border_router_is_written_like_any_address() {
        let at = |s: &str| border_router(s);
        assert_eq!(at("192.168.1.2"), Some(("192.168.1.2".into(), 8081)));
        assert_eq!(at("192.168.1.2:9000"), Some(("192.168.1.2".into(), 9000)));
        assert_eq!(at("otbr.local"), Some(("otbr.local".into(), 8081)));
        assert_eq!(at("otbr.local:8081"), Some(("otbr.local".into(), 8081)));
        assert_eq!(at("[fd00::1]:8081"), Some(("fd00::1".into(), 8081)));
        assert_eq!(at("fd00::1"), Some(("fd00::1".into(), 8081)));
        for bad in ["", "http://otbr:8081", "otbr:port"] {
            assert_eq!(at(bad), None, "{bad}");
        }
    }

    #[test]
    fn one_pairing_at_a_time() {
        let flag = Arc::new(AtomicBool::new(false));
        let first = Busy::take(&flag).unwrap();
        assert!(Busy::take(&flag).is_none());
        drop(first);
        assert!(Busy::take(&flag).is_some());
    }

    #[test]
    fn failures_are_worded_without_their_fields() {
        let error = matter_controller::Error::SetupCode("12345".into());
        assert_eq!(failure(&error, true), "invalid_code");
    }
}
