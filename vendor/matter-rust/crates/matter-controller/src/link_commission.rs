//! Commissioning over a caller-supplied message link (Moli adaptation).
//!
//! [`crate::MatterController::commission_over_link`] runs the same BLE
//! commissioning flow as the upstream `ble` feature — PASE and every
//! pre-operational stage over the link, network provisioning, then CASE over
//! IP once the device has joined its network — but the link is not a local
//! Bluetooth adapter: it is whatever carries **whole Matter messages** to the
//! device and back. In Moli that is a BTP session whose GATT writes and
//! indications are relayed by the phone or browser showing the interface.
//!
//! Reliability is the link's job (BTP acknowledges every fragment), exactly as
//! on the upstream BLE path, so the driver runs with
//! `TransportReliability::TransportProvides` through `commission_ble`.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use tokio::sync::{mpsc, Mutex};

use matter_commissioning::driver::{commission_ble, AsyncDatagram, BleDriverConfig, STREAM_PEER};
use matter_commissioning::NetworkCredentials;

use crate::error::Error;

/// The controller's end of a link carrying whole Matter messages to a device
/// being commissioned: what the controller sends goes out on `outbound`, what
/// the device answers arrives on `inbound`.
///
/// Closing either side (dropping the peer's sender or receiver) ends the link:
/// the commission in progress then fails and rolls back like a dropped BLE
/// connection.
#[derive(Debug)]
pub struct MessageLink {
    outbound: mpsc::Sender<Vec<u8>>,
    inbound: Mutex<mpsc::Receiver<Vec<u8>>>,
}

impl MessageLink {
    /// A link that sends whole messages on `outbound` and receives them on
    /// `inbound`.
    #[must_use]
    pub fn new(outbound: mpsc::Sender<Vec<u8>>, inbound: mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            outbound,
            inbound: Mutex::new(inbound),
        }
    }
}

impl AsyncDatagram for MessageLink {
    /// `peer` is ignored: the link is already bound to its device. A closed
    /// link maps to [`io::ErrorKind::BrokenPipe`], the driver's
    /// transport-failure rollback trigger.
    async fn send_to(&self, buf: &[u8], _peer: SocketAddr) -> io::Result<()> {
        self.outbound
            .send(buf.to_vec())
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "link closed"))
    }

    /// The next whole message from the device, reported from the sentinel
    /// [`STREAM_PEER`] like the upstream BTP channel.
    async fn recv_from(&self) -> io::Result<(Vec<u8>, SocketAddr)> {
        let mut inbound = self.inbound.lock().await;
        let message = inbound
            .recv()
            .await
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "link closed"))?;
        Ok((message, STREAM_PEER))
    }
}

/// Run a full commission over `link`, off the actor loop (mirrors the upstream
/// `run_commission_ble_task` without the Bluetooth central). Takes only owned
/// inputs so the future is `'static` + `Send` and can be `tokio::spawn`ed.
///
/// # Errors
///
/// [`Error::Operational`] if the operational socket or mDNS cannot be bound;
/// [`Error::Driver`] for any commissioning-protocol failure, including a link
/// that closes mid-way.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_commission_link_task(
    link: MessageLink,
    setup_payload: matter_commissioning::SetupPayload,
    trust: Arc<crate::trust::AttestationTrust>,
    fabric_record: matter_commissioning::FabricRecord,
    commissioner_node_id: u64,
    ipk_epoch_key: [u8; 16],
    commissioner_noc: matter_cert::MatterCertificate,
    commissioner_pkcs8: Vec<u8>,
    assigned_node_id: u64,
    admin_vendor_id: u16,
    now: matter_cert::MatterTime,
    rng: Arc<dyn matter_commissioning::NocRng>,
    network: NetworkCredentials,
    multicast_if: Option<u32>,
) -> Result<matter_commissioning::CommissionedFabric, Error> {
    use matter_commissioning::CommissionerConfig;

    // CASE and post-CASE traffic run over UDP, and mDNS resolves the
    // just-provisioned device's operational address (through the Thread
    // border router for a Thread device).
    let udp = matter_transport::TokioUdpTransport::bind_with_multicast_if(0, multicast_if)
        .await
        .map_err(|e| Error::Operational(format!("commission bind: {e}")))?;
    let mut discovery = matter_transport::MdnsSdDiscovery::new()
        .map_err(|e| Error::Operational(format!("commission mdns: {e}")))?;

    let commissioner = CommissionerConfig {
        pase_attestation_challenge: [0u8; 16], // commission_ble overwrites from live PASE
        fabric: &fabric_record,
        setup_payload: &setup_payload,
        paa_trust_store: &trust.paa,
        cd_signing_roots: &trust.cd,
        commissioner_node_id,
        assigned_node_id,
        ipk_epoch_key,
        case_admin_subject: commissioner_node_id,
        admin_vendor_id,
        now,
        rng,
        network,
    };
    let config = BleDriverConfig {
        commissioner,
        passcode: setup_payload.passcode.as_u32(),
        commissioner_noc: &commissioner_noc,
        commissioner_signer_pkcs8: &commissioner_pkcs8,
    };
    // The link stays open until the driver returns, so a rollback over PASE
    // (on a CASE failure) still reaches the device; it closes when dropped.
    commission_ble(&link, &udp, &mut discovery, config)
        .await
        .map_err(Error::from)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Test code: unwrap/expect are allowed in tests (CONTRIBUTING.md).
mod tests {
    use super::*;

    #[tokio::test]
    async fn messages_cross_the_link_whole() {
        let (out_tx, mut out_rx) = mpsc::channel(4);
        let (in_tx, in_rx) = mpsc::channel(4);
        let link = MessageLink::new(out_tx, in_rx);

        link.send_to(b"to-device", STREAM_PEER).await.unwrap();
        assert_eq!(out_rx.recv().await.unwrap(), b"to-device");

        in_tx.send(b"from-device".to_vec()).await.unwrap();
        let (message, peer) = link.recv_from().await.unwrap();
        assert_eq!(message, b"from-device");
        assert_eq!(peer, STREAM_PEER);
    }

    #[tokio::test]
    async fn a_closed_link_is_a_broken_pipe() {
        let (out_tx, out_rx) = mpsc::channel(4);
        let (in_tx, in_rx) = mpsc::channel(4);
        let link = MessageLink::new(out_tx, in_rx);

        drop(in_tx);
        assert_eq!(
            link.recv_from().await.unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        drop(out_rx);
        assert_eq!(
            link.send_to(b"x", STREAM_PEER).await.unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }
}
