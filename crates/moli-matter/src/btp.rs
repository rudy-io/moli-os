//! The Bluetooth leg of a pairing, relayed by the screen that started it.
//!
//! A factory-fresh Thread device speaks only Bluetooth until it is given the
//! house's Thread network. Moli has no Bluetooth of its own: the phone or the
//! browser showing the interface connects to the device and moves bytes, as
//! told ([`PairingEvent::Write`], [`PairingEvent::Listen`]) and as answered
//! ([`RelayEvent`]). Moli runs BTP itself (handshake, segmentation, acks), and
//! hands the controller whole Matter messages: PASE, attestation, certificates
//! and the Thread dataset never leave Moli in clear.

use matter_ble::BtpError;
use matter_ble::advert::CommissionableAdvert;
use matter_ble::handshake::{HandshakeRequest, HandshakeResponse, WINDOW_SIZE};
use matter_ble::session::{BtpSession, Role};
use moli_runtime::pairing::{PairingEvent, RelayEvent};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// The person picks the device on their screen: this can take a while.
const CONNECT_WAIT: Duration = Duration::from_secs(180);
/// One relayed step (a write acknowledged, the handshake answered).
const STEP_WAIT: Duration = Duration::from_secs(15);
/// A due acknowledgement blocked by a write in flight is retried this often.
const BLOCKED_RETRY: Duration = Duration::from_millis(250);

/// How the Bluetooth leg ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkEnd {
    /// The controller is done with the link (paired, or failed on its side).
    Closed,
    /// The device or the screen dropped the link, or nobody answered in time.
    Lost,
    /// The device the screen connected to is not the one the code names.
    WrongDevice,
    /// The person never picked a device.
    NeverConnected,
    /// The device broke BTP (a malformed handshake or fragment).
    Protocol,
}

/// The screen's side: what to tell it, what it reports.
pub(crate) struct Relay {
    pub events: mpsc::Sender<PairingEvent>,
    pub reports: mpsc::Receiver<RelayEvent>,
}

/// Does the advertised service data name the device of `discriminator`
/// (`short`: only its upper four bits are known)? An empty advert (a browser
/// that cannot read it) is not checked: PASE refuses a wrong device anyway.
pub(crate) fn names(advert: &[u8], discriminator: u16, short: bool) -> bool {
    if advert.is_empty() {
        return true;
    }
    let Ok(advert) = CommissionableAdvert::parse(advert) else {
        return false;
    };
    if short {
        advert.discriminator >> 8 == discriminator >> 8
    } else {
        advert.discriminator == discriminator
    }
}

/// Pumps whole messages between the controller (`to_controller`,
/// `from_controller`) and the relayed fragments of a connected `session`,
/// until the link ends. Dropping its channels on return closes the
/// controller's link, which then fails and rolls back if it was not done.
pub(crate) async fn pump(
    mut relay: Relay,
    mut session: BtpSession,
    to_controller: mpsc::Sender<Vec<u8>>,
    mut from_controller: mpsc::Receiver<Vec<u8>>,
) -> LinkEnd {
    let mut outbox: VecDeque<Vec<u8>> = VecDeque::new();
    // A write is out on the screen, waiting for its acknowledgement.
    let mut writing: Option<Instant> = None;
    loop {
        // One whole message at a time goes to the session (BTP fragments a
        // single message at once); the next waits for the previous to leave.
        if let Some(next) = outbox.front() {
            match session.queue_message(next) {
                Ok(()) => {
                    outbox.pop_front();
                }
                Err(BtpError::MessageInFlight) => {}
                Err(_) => return LinkEnd::Protocol,
            }
        }
        let mut wake = None;
        if writing.is_none()
            && let Some(fragment) = session.next_gatt_write(Instant::now())
        {
            if !emit(&relay, PairingEvent::Write(fragment)).await {
                return LinkEnd::Lost;
            }
            writing = Some(Instant::now() + STEP_WAIT);
        }
        // Timers: a standalone acknowledgement due, or the 15 s ack deadline.
        loop {
            let now = Instant::now();
            match session.poll_timeout() {
                None => break,
                Some(due) if due > now => {
                    wake = Some(due);
                    break;
                }
                Some(_) => match session.handle_timeout(now) {
                    Err(_) => return LinkEnd::Lost,
                    Ok(Some(ack)) => {
                        if !emit(&relay, PairingEvent::Write(ack)).await {
                            return LinkEnd::Lost;
                        }
                        writing = Some(now + STEP_WAIT);
                    }
                    // Blocked by the write in flight: retry shortly.
                    Ok(None) => {
                        wake = Some(now + BLOCKED_RETRY);
                        break;
                    }
                },
            }
        }
        let wake = [wake, writing].into_iter().flatten().min();
        let timer = async {
            match wake {
                Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            report = relay.reports.recv() => match report {
                Some(RelayEvent::Written) => {
                    session.gatt_write_completed(Instant::now());
                    writing = None;
                }
                Some(RelayEvent::Indication(bytes)) => {
                    match session.on_indication(&bytes, Instant::now()) {
                        Ok(Some(message)) => {
                            if to_controller.send(message).await.is_err() {
                                return LinkEnd::Closed;
                            }
                        }
                        Ok(None) => {}
                        Err(_) => return LinkEnd::Protocol,
                    }
                }
                Some(RelayEvent::Listening | RelayEvent::Connected { .. }) => {}
                Some(RelayEvent::Closed) | None => return LinkEnd::Lost,
            },
            message = from_controller.recv() => match message {
                Some(message) => outbox.push_back(message),
                None => return LinkEnd::Closed,
            },
            () = timer => {
                if writing.is_some_and(|deadline| Instant::now() >= deadline) {
                    return LinkEnd::Lost;
                }
            }
        }
    }
}

/// Waits for the screen to connect, checks the device, and runs the BTP
/// handshake: request on C1 first, then indications on C2 (a device refuses
/// a subscription that comes before the request). The controller starts only
/// after this: its PASE must not time out while a person picks the device.
pub(crate) async fn connect(
    relay: &mut Relay,
    discriminator: u16,
    short: bool,
) -> Result<BtpSession, LinkEnd> {
    match report(relay, CONNECT_WAIT).await {
        Some(RelayEvent::Connected { advert }) => {
            if !names(&advert, discriminator, short) {
                return Err(LinkEnd::WrongDevice);
            }
        }
        Some(RelayEvent::Closed) => return Err(LinkEnd::Lost),
        None => return Err(LinkEnd::NeverConnected),
        Some(_) => return Err(LinkEnd::Protocol),
    }
    let request = HandshakeRequest {
        mtu: 0,
        window: WINDOW_SIZE,
    };
    if !emit(relay, PairingEvent::Stage("securing")).await
        || !emit(relay, PairingEvent::Write(request.encode().to_vec())).await
    {
        return Err(LinkEnd::Lost);
    }
    match report(relay, STEP_WAIT).await {
        Some(RelayEvent::Written) => {}
        Some(RelayEvent::Closed) | None => return Err(LinkEnd::Lost),
        Some(_) => return Err(LinkEnd::Protocol),
    }
    if !emit(relay, PairingEvent::Listen).await {
        return Err(LinkEnd::Lost);
    }
    // `Listening` and the answer can come in either order.
    let answer = loop {
        match report(relay, STEP_WAIT).await {
            Some(RelayEvent::Listening) => {}
            Some(RelayEvent::Indication(bytes)) => break bytes,
            Some(RelayEvent::Closed) | None => return Err(LinkEnd::Lost),
            Some(_) => return Err(LinkEnd::Protocol),
        }
    };
    let response = HandshakeResponse::parse(&answer).map_err(|_| LinkEnd::Protocol)?;
    Ok(BtpSession::new(
        Role::Central,
        response.segment_size,
        response.window,
        Instant::now(),
    ))
}

/// The screen's next report, or `None` after `wait` (or if it went away).
async fn report(relay: &mut Relay, wait: Duration) -> Option<RelayEvent> {
    tokio::time::timeout(wait, relay.reports.recv())
        .await
        .ok()
        .flatten()
}

/// Tells the screen; `false` once nobody listens (the pairing was cancelled).
async fn emit(relay: &Relay, event: PairingEvent) -> bool {
    relay.events.send(event).await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A commissionable advert: opcode 0, discriminator 0xF00 (12 bits, LE,
    // version in the upper nibble of byte 2), vendor 0xFFF1, product 0x8000.
    const ADVERT: [u8; 8] = [0x00, 0x00, 0x0F, 0xF1, 0xFF, 0x00, 0x80, 0x00];

    #[test]
    fn the_advert_must_name_the_device_of_the_code() {
        assert!(names(&ADVERT, 0xF00, false));
        assert!(!names(&ADVERT, 0xF01, false));
        // A manual code knows only the upper four bits.
        assert!(names(&ADVERT, 0xF00, true));
        assert!(!names(&ADVERT, 0xE00, true));
        assert!(!names(&[0x01, 0, 0, 0, 0, 0, 0, 0], 0xF00, false));
        assert!(names(&[], 0xF00, false));
    }

    async fn run(
        mut relay: Relay,
        discriminator: u16,
        short: bool,
        to_controller: mpsc::Sender<Vec<u8>>,
        from_controller: mpsc::Receiver<Vec<u8>>,
    ) -> LinkEnd {
        match connect(&mut relay, discriminator, short).await {
            Ok(session) => pump(relay, session, to_controller, from_controller).await,
            Err(end) => end,
        }
    }

    fn relay() -> (
        Relay,
        mpsc::Receiver<PairingEvent>,
        mpsc::Sender<RelayEvent>,
    ) {
        let (events, told) = mpsc::channel(16);
        let (reports_tx, reports) = mpsc::channel(16);
        (Relay { events, reports }, told, reports_tx)
    }

    /// The handshake response a chip peripheral sends: version 4, segment
    /// size 244, window 6.
    const RESPONSE: [u8; 6] = [0x65, 0x6c, 0x04, 0xf4, 0x00, 0x06];

    #[tokio::test]
    async fn handshake_then_a_message_each_way() {
        let (relay, mut told, screen) = relay();
        let (to_controller, mut controller_in) = mpsc::channel(4);
        let (controller_out, from_controller) = mpsc::channel(4);
        let link = tokio::spawn(run(relay, 0xF00, false, to_controller, from_controller));

        screen
            .send(RelayEvent::Connected {
                advert: ADVERT.to_vec(),
            })
            .await
            .unwrap();
        assert_eq!(told.recv().await, Some(PairingEvent::Stage("securing")));
        let Some(PairingEvent::Write(request)) = told.recv().await else {
            panic!("handshake request expected");
        };
        assert_eq!(&request[..2], &[0x65, 0x6c]);
        screen.send(RelayEvent::Written).await.unwrap();
        assert_eq!(told.recv().await, Some(PairingEvent::Listen));
        screen
            .send(RelayEvent::Indication(RESPONSE.to_vec()))
            .await
            .unwrap();
        screen.send(RelayEvent::Listening).await.unwrap();

        // The controller's message leaves as one fragment (begin + end).
        controller_out.send(b"pase".to_vec()).await.unwrap();
        let Some(PairingEvent::Write(fragment)) = told.recv().await else {
            panic!("a fragment expected");
        };
        assert!(fragment.ends_with(b"pase"));
        screen.send(RelayEvent::Written).await.unwrap();

        // The device answers with one fragment: flags begin|end|ack, ack 0,
        // sequence 1, length 2, payload.
        screen
            .send(RelayEvent::Indication(vec![
                0x0D, 0x00, 0x01, 0x02, 0x00, b'o', b'k',
            ]))
            .await
            .unwrap();
        assert_eq!(controller_in.recv().await.unwrap(), b"ok");

        // The controller is done: the link ends on its side.
        drop(controller_out);
        assert_eq!(link.await.unwrap(), LinkEnd::Closed);
    }

    #[tokio::test]
    async fn a_device_that_is_not_the_one_of_the_code_is_refused() {
        let (relay, _told, screen) = relay();
        let (to_controller, _controller_in) = mpsc::channel(4);
        let (_controller_out, from_controller) = mpsc::channel(4);
        let link = tokio::spawn(run(relay, 0x123, false, to_controller, from_controller));
        screen
            .send(RelayEvent::Connected {
                advert: ADVERT.to_vec(),
            })
            .await
            .unwrap();
        assert_eq!(link.await.unwrap(), LinkEnd::WrongDevice);
    }

    #[tokio::test]
    async fn a_dropped_link_ends_the_leg() {
        let (relay, mut told, screen) = relay();
        let (to_controller, _controller_in) = mpsc::channel(4);
        let (_controller_out, from_controller) = mpsc::channel(4);
        let link = tokio::spawn(run(relay, 0xF00, false, to_controller, from_controller));
        screen
            .send(RelayEvent::Connected {
                advert: ADVERT.to_vec(),
            })
            .await
            .unwrap();
        let _ = told.recv().await;
        screen.send(RelayEvent::Closed).await.unwrap();
        assert_eq!(link.await.unwrap(), LinkEnd::Lost);
    }
}
