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
use matter_controller::{
    MatterController, MessageLink, NetworkCredentials, Node, ReadPath, ThreadDataset,
};
use moli_runtime::matter_admin::{
    AdminError, FabricRemoval, MatterAdmin, MatterFabric, MatterNode, RemovedFabric,
};
use moli_runtime::pairing::{
    Pairing, PairingError, PairingEvent, PairingRequest, PairingSession, PairingVia,
};
use moli_runtime::{BoxFuture, DurableSecrets};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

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

/// The Operational Credentials cluster and its `CurrentFabricIndex` attribute,
/// as the Matter spec numbers them.
const OPERATIONAL_CREDENTIALS_CLUSTER: u32 = 0x003E;
const ATTR_CURRENT_FABRIC_INDEX: u32 = 0x0005;
/// Matter's shared test vendor ID, also used by Moli. It identifies a
/// candidate only: the UI must warn that other Moli/test controllers share it.
const MOLI_TEST_VENDOR_ID: u16 = matter_controller::builder::DEFAULT_ADMIN_VENDOR_ID;
const ADMIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// One administration request, handed to the driver loop (the controller and
/// the live device map live there).
pub(crate) enum AdminRequest {
    Nodes {
        reply: oneshot::Sender<Result<Vec<MatterNode>, AdminError>>,
    },
    Fabrics {
        node_id: u64,
        reply: oneshot::Sender<Result<Vec<MatterFabric>, AdminError>>,
    },
    Forget {
        node_id: u64,
        reply: oneshot::Sender<Result<bool, AdminError>>,
    },
    RemoveFabric {
        node_id: u64,
        fabric_index: u8,
        reply: oneshot::Sender<Result<RemovedFabric, AdminError>>,
    },
}

/// The driver's answer to a person administering a Matter device from the
/// interface. Holds only the channel: the controller stays in the loop.
#[derive(Debug)]
pub(crate) struct AdminService {
    requests: mpsc::Sender<AdminRequest>,
}

impl AdminService {
    pub(crate) fn new(requests: mpsc::Sender<AdminRequest>) -> Self {
        Self { requests }
    }

    async fn ask<T>(
        &self,
        request: impl FnOnce(oneshot::Sender<Result<T, AdminError>>) -> AdminRequest,
    ) -> Result<T, AdminError> {
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(request(reply))
            .await
            .map_err(|_| AdminError::Unavailable)?;
        answer.await.map_err(|_| AdminError::Unavailable)?
    }
}

impl MatterAdmin for AdminService {
    fn nodes(&self) -> BoxFuture<'_, Result<Vec<MatterNode>, AdminError>> {
        Box::pin(async move { self.ask(|reply| AdminRequest::Nodes { reply }).await })
    }

    fn fabrics(&self, node_id: u64) -> BoxFuture<'_, Result<Vec<MatterFabric>, AdminError>> {
        Box::pin(async move {
            self.ask(|reply| AdminRequest::Fabrics { node_id, reply })
                .await
        })
    }

    fn forget(&self, node_id: u64) -> BoxFuture<'_, Result<bool, AdminError>> {
        Box::pin(async move {
            self.ask(|reply| AdminRequest::Forget { node_id, reply })
                .await
        })
    }

    fn remove_fabric(
        &self,
        node_id: u64,
        fabric_index: u8,
    ) -> BoxFuture<'_, Result<RemovedFabric, AdminError>> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            self.requests
                .send(AdminRequest::RemoveFabric {
                    node_id,
                    fabric_index,
                    reply,
                })
                .await
                .map_err(|_| AdminError::Unavailable)?;
            // Once queued, a dropped reply can mean RemoveFabric reached the
            // device before the pilot stopped; never present it as a safe retry.
            answer.await.map_err(|_| AdminError::Uncertain)?
        })
    }
}

/// Serves the local forget operation in the driver loop. It touches the live
/// device map and watcher handles, but never performs network I/O.
pub(crate) async fn forget(
    controller: &MatterController,
    devices: &mut BTreeMap<moli_core::DeviceId, (u64, u16, crate::Endpoint)>,
    watchers: &mut BTreeMap<u64, tokio::task::AbortHandle>,
    watched: &mut std::collections::BTreeSet<u64>,
    ctx: &moli_runtime::DriverCtx,
    node_id: u64,
    reply: oneshot::Sender<Result<bool, AdminError>>,
) {
    let known = controller
        .nodes()
        .await
        .map_err(|_| AdminError::Unavailable);
    let result = match known {
        Ok(nodes) if nodes.iter().any(|node| node.node_id == node_id) => {
            match controller.forget_node(node_id).await {
                Ok(forgotten) => {
                    if forgotten {
                        if let Some(handle) = watchers.remove(&node_id) {
                            handle.abort();
                        }
                        watched.remove(&node_id);
                        let gone: Vec<_> = devices
                            .iter()
                            .filter(|(_, (node, _, _))| *node == node_id)
                            .map(|(id, _)| id.clone())
                            .collect();
                        for id in gone {
                            devices.remove(&id);
                            ctx.remove_device(&id);
                        }
                    }
                    Ok(forgotten)
                }
                Err(_) => Err(AdminError::Unavailable),
            }
        }
        Ok(_) => Err(AdminError::UnknownNode),
        Err(error) => Err(error),
    };
    let _ = reply.send(result);
}

/// Serves admin reads/removals away from the driver loop. A sleeping or
/// unreachable Matter device must not pause commands, subscriptions, pairing,
/// or shutdown. Remove timeout is uncertain because the device may have acted.
pub(crate) async fn administer_network(
    controller: &MatterController,
    request: AdminRequest,
    device_status: std::collections::BTreeMap<u64, (Option<String>, bool)>,
) {
    match request {
        AdminRequest::Nodes { reply } => {
            let result = tokio::time::timeout(ADMIN_TIMEOUT, controller.nodes())
                .await
                .map_err(|_| AdminError::Unavailable)
                .and_then(|result| result.map_err(|_| AdminError::Unavailable))
                .map(|nodes| {
                    nodes
                        .into_iter()
                        .map(|node| {
                            let (label, online) = device_status
                                .get(&node.node_id)
                                .cloned()
                                .unwrap_or((None, false));
                            MatterNode {
                                node_id: node.node_id,
                                label: label.or(node.label.clone()),
                                fabric_id: node.fabric_id,
                                vendor_id: node.vendor_id,
                                product_id: node.product_id,
                                online,
                            }
                        })
                        .collect()
                });
            let _ = reply.send(result);
        }
        AdminRequest::Fabrics { node_id, reply } => {
            let result = tokio::time::timeout(ADMIN_TIMEOUT, fabrics_for(controller, node_id))
                .await
                .map_err(|_| AdminError::Unreachable)
                .and_then(std::convert::identity);
            let _ = reply.send(result);
        }
        AdminRequest::RemoveFabric {
            node_id,
            fabric_index,
            reply,
        } => {
            let result = match tokio::time::timeout(
                ADMIN_TIMEOUT,
                remove_device_fabric(controller, node_id, fabric_index),
            )
            .await
            {
                Ok(result) => result,
                Err(_) => Err(AdminError::Uncertain),
            };
            let _ = reply.send(result);
        }
        AdminRequest::Forget { reply, .. } => {
            let _ = reply.send(Err(AdminError::Unavailable));
        }
    }
}

/// The device's own fabric table, with each entry classified for the
/// interface. Reading `CurrentFabricIndex` fails closed: when the device does
/// not say which fabric is active, nothing is offered for removal.
async fn fabrics_for(
    controller: &MatterController,
    node_id: u64,
) -> Result<Vec<MatterFabric>, AdminError> {
    let known = controller
        .nodes()
        .await
        .map_err(|_| AdminError::Unavailable)?;
    if !known.iter().any(|node| node.node_id == node_id) {
        return Err(AdminError::UnknownNode);
    }
    let node = controller.node(node_id);
    let descriptors = node
        .list_fabrics()
        .await
        .map_err(|_| AdminError::Unreachable)?;
    let current = current_fabric_index(&node).await;
    Ok(descriptors
        .into_iter()
        .map(|fabric| {
            let active = current == Some(fabric.fabric_index);
            let moli_test_vendor = fabric.vendor_id == MOLI_TEST_VENDOR_ID;
            MatterFabric {
                fabric_index: fabric.fabric_index,
                fabric_id: fabric.fabric_id,
                root_key_fingerprint: short_fingerprint(&fabric.root_public_key),
                node_id: fabric.node_id,
                vendor_id: fabric.vendor_id,
                label: fabric.label,
                active,
                moli_test_vendor,
                removal: removal_for(moli_test_vendor, fabric.fabric_index, current),
            }
        })
        .collect())
}

fn short_fingerprint(root_public_key: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let digest = ring::digest::digest(&ring::digest::SHA256, root_public_key);
    let mut fingerprint = String::with_capacity(16);
    for byte in &digest.as_ref()[..8] {
        fingerprint.push(char::from(HEX[usize::from(byte >> 4)]));
        fingerprint.push(char::from(HEX[usize::from(byte & 0x0F)]));
    }
    fingerprint
}

/// A removal candidate requires a readable active index, a non-active entry,
/// and the shared Moli/Matter-test vendor ID. The UI warns that this ID is not
/// unique to this installation before the person confirms the irreversible act.
fn removal_for(moli_test_vendor: bool, fabric_index: u8, current: Option<u8>) -> FabricRemoval {
    let Some(current) = current else {
        return FabricRemoval::Unknown;
    };
    if current == fabric_index {
        FabricRemoval::Active
    } else if moli_test_vendor {
        FabricRemoval::Allowed
    } else {
        FabricRemoval::ThirdParty
    }
}

async fn current_fabric_index(node: &Node) -> Option<u8> {
    let report = node
        .read(&[ReadPath::concrete(
            0,
            OPERATIONAL_CREDENTIALS_CLUSTER,
            ATTR_CURRENT_FABRIC_INDEX,
        )])
        .await
        .ok()?;
    report
        .into_iter()
        .find_map(|(path, value)| (path.attribute == ATTR_CURRENT_FABRIC_INDEX).then_some(value))
        .and_then(|value| match value {
            matter_codec::Value::Uint(value) => u8::try_from(value).ok(),
            _ => None,
        })
}

/// Removes one fabric from the device, after re-reading and classifying the
/// table *now*: the person may have looked at an earlier answer. The
/// controller library re-checks the active fabric and fails closed.
async fn remove_device_fabric(
    controller: &MatterController,
    node_id: u64,
    fabric_index: u8,
) -> Result<RemovedFabric, AdminError> {
    let fabrics = fabrics_for(controller, node_id).await?;
    let target = fabrics
        .iter()
        .find(|fabric| fabric.fabric_index == fabric_index)
        .ok_or(AdminError::UnknownFabric)?;
    match target.removal {
        FabricRemoval::Allowed => {}
        FabricRemoval::Active => return Err(AdminError::ActiveFabric),
        FabricRemoval::ThirdParty => return Err(AdminError::ThirdParty),
        FabricRemoval::Unknown => return Err(AdminError::Uncertain),
    }
    let removed = RemovedFabric {
        fabric_id: target.fabric_id,
        vendor_id: target.vendor_id,
    };
    match controller.node(node_id).remove_fabric(fabric_index).await {
        Ok(()) => Ok(removed),
        Err(matter_controller::Error::WouldRemoveSelf) => Err(AdminError::ActiveFabric),
        Err(matter_controller::Error::OperationalCredentialsRejected(_)) => {
            Err(AdminError::Rejected)
        }
        // It may have reached the device: never retried automatically.
        Err(_) => Err(AdminError::Uncertain),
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

    #[test]
    fn only_a_stale_moli_or_test_vendor_fabric_is_a_candidate() {
        // The active index is never removed.
        assert_eq!(removal_for(true, 2, Some(2)), FabricRemoval::Active);
        // Other vendor IDs are never candidates.
        assert_eq!(removal_for(false, 3, Some(2)), FabricRemoval::ThirdParty);
        // A stale Moli/test-vendor fabric is a candidate, subject to the UI warning.
        assert_eq!(removal_for(true, 3, Some(2)), FabricRemoval::Allowed);
        // The device did not say which fabric is active: fail closed.
        assert_eq!(removal_for(true, 3, None), FabricRemoval::Unknown);
    }

    #[test]
    fn a_stale_fabric_with_another_vendor_id_is_third_party() {
        assert_eq!(removal_for(false, 4, Some(2)), FabricRemoval::ThirdParty);
        assert_ne!(removal_for(false, 4, Some(2)), FabricRemoval::Allowed);
    }

    #[test]
    fn public_key_fingerprint_is_short_and_stable() {
        let fingerprint = short_fingerprint(&[0x01, 0x02, 0x03]);
        assert_eq!(fingerprint.len(), 16);
        assert_eq!(fingerprint, short_fingerprint(&[0x01, 0x02, 0x03]));
        assert_ne!(fingerprint, short_fingerprint(&[0x01, 0x02, 0x04]));
    }

    #[tokio::test]
    async fn a_lost_remove_reply_is_uncertain_but_an_unavailable_queue_is_not() {
        let (requests, mut receiver) = mpsc::channel(1);
        let admin = AdminService::new(requests);
        let removal = tokio::spawn(async move { admin.remove_fabric(1, 2).await });
        drop(receiver.recv().await.expect("removal request queued"));
        assert_eq!(removal.await.unwrap(), Err(AdminError::Uncertain));

        let (requests, receiver) = mpsc::channel(1);
        drop(receiver);
        let admin = AdminService::new(requests);
        assert_eq!(
            admin.remove_fabric(1, 2).await,
            Err(AdminError::Unavailable)
        );
    }
}
