//! The one socket every device is reached through. The protocol has no
//! authentication: an answer counts only if it comes from the address and
//! port asked, with the method and the number asked (numbers start at
//! random), and from the device expected when it says which one it is.

use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use ring::rand::{SecureRandom as _, SystemRandom};
use serde_json::{Map, Value, json};
use tokio::net::UdpSocket;
use tokio::time::Instant;

use crate::proto::{self, Mac};

/// How long a device has to answer a message sent once (a poll).
pub const ONCE: Duration = Duration::from_millis(500);
/// All the questions of one piece of work: sent at 0, 0.4 and 1.2 s.
pub const READ: Duration = Duration::from_secs(2);
/// An order: sent at 0, 0.4, 1.2 and 2.7 s, within the hub's 5 s.
pub const ORDER: Duration = Duration::from_secs(4);
const FIRST_RETRY: Duration = Duration::from_millis(400);
const LAST_RETRY: Duration = Duration::from_millis(1500);
/// How long a search listens, in two rounds of messages.
const SEARCH_ROUND: Duration = Duration::from_millis(600);
/// Addresses outside `hosts` one search keeps at most.
const MAX_HEARD: usize = 256;

/// What came back.
#[derive(Debug)]
pub enum Answer {
    Got(Map<String, Value>),
    /// The device refused the message, with this code.
    Refused(i64),
    Silent,
}

impl Answer {
    pub fn result(self) -> Option<Map<String, Value>> {
        match self {
            Self::Got(result) => Some(result),
            Self::Refused(_) | Self::Silent => None,
        }
    }
}

/// How long to wait for an answer.
#[derive(Clone, Copy, Debug)]
pub struct Patience {
    pub until: Instant,
    /// Send again at growing intervals, else once only.
    pub resend: bool,
}

impl Patience {
    pub fn once() -> Self {
        Self {
            until: Instant::now() + ONCE,
            resend: false,
        }
    }

    pub fn insist(time: Duration) -> Self {
        Self {
            until: Instant::now() + time,
            resend: true,
        }
    }
}

pub struct Link {
    socket: UdpSocket,
    number: u32,
}

impl Link {
    pub async fn open() -> anyhow::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        socket.set_broadcast(true)?;
        let mut random = [0u8; 4];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| anyhow::anyhow!("no randomness"))?;
        Ok(Self {
            socket,
            // Devices keep it in a signed 32-bit number.
            number: u32::from_le_bytes(random) >> 2,
        })
    }

    fn next(&mut self) -> u32 {
        self.number = (self.number + 1) & (u32::MAX >> 1);
        self.number
    }

    /// One message to one device and its answer. Sent again with the same
    /// number, so an answer to an earlier copy still counts.
    pub async fn ask(
        &mut self,
        to: SocketAddrV4,
        device: Mac,
        method: &str,
        params: &Value,
        patience: Patience,
    ) -> Answer {
        let number = self.next();
        let message = proto::encode(method, number, params);
        let mut wait = FIRST_RETRY;
        let mut buf = [0u8; 2048];
        while Instant::now() < patience.until {
            let _ = self.socket.send_to(&message, to).await;
            let round = if patience.resend {
                (Instant::now() + wait).min(patience.until)
            } else {
                patience.until
            };
            wait = (wait * 2).min(LAST_RETRY);
            while let Some((n, from)) = self.hear(round, &mut buf).await {
                if from != to {
                    continue;
                }
                let Some(reply) = proto::decode(&buf[..n]) else {
                    continue;
                };
                if reply.id != number || reply.method != method || !reply.may_be(device) {
                    continue;
                }
                return match reply.outcome {
                    Ok(result) => Answer::Got(result),
                    Err(code) => Answer::Refused(code),
                };
            }
        }
        Answer::Silent
    }

    /// The next datagram before `until`.
    async fn hear(&self, until: Instant, buf: &mut [u8]) -> Option<(usize, SocketAddrV4)> {
        // Checked here too: a flood always has a datagram ready.
        while Instant::now() < until {
            match tokio::time::timeout_at(until, self.socket.recv_from(buf)).await {
                Err(_) => return None,
                Ok(Ok((n, SocketAddr::V4(from)))) => return Some((n, from)),
                Ok(Ok(_)) => {}
                // Windows reports here a datagram refused by its target.
                Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
        None
    }

    /// Who answers a `getPilot` at `hosts`, and to a broadcast to
    /// `broadcast` if given: each device and the addresses it was heard
    /// from, of those a search may learn (see `believable`).
    pub async fn search(
        &mut self,
        hosts: &[SocketAddrV4],
        broadcast: Option<SocketAddrV4>,
    ) -> BTreeMap<Mac, Vec<SocketAddrV4>> {
        let mut heard = Heard::default();
        let number = self.next();
        let message = proto::encode(proto::GET_PILOT, number, &json!({}));
        let mut buf = [0u8; 2048];
        for _ in 0..2 {
            for at in hosts.iter().chain(&broadcast) {
                let _ = self.socket.send_to(&message, at).await;
            }
            let round = Instant::now() + SEARCH_ROUND;
            while let Some((n, from)) = self.hear(round, &mut buf).await {
                let host = hosts.contains(&from);
                // Devices answer from the port they listen on.
                if !believable(from, hosts, broadcast.is_some())
                    || (!host && broadcast.is_none_or(|b| b.port() != from.port()))
                {
                    continue;
                }
                let Some(reply) = proto::decode(&buf[..n]) else {
                    continue;
                };
                if reply.id != number || reply.method != proto::GET_PILOT {
                    continue;
                }
                if let Some(mac) = reply.mac() {
                    heard.add(from, mac, host);
                }
            }
        }
        heard.devices()
    }
}

/// Whether a search may learn a device at `from`: any address of `hosts`,
/// which a person wrote, else, with a broadcast, one of the home network
/// only. The source of a datagram is easy to forge, and a silent lamp must
/// not be followed out of the house.
fn believable(from: SocketAddrV4, hosts: &[SocketAddrV4], broadcast: bool) -> bool {
    let ip = from.ip();
    hosts.contains(&from) || (broadcast && (ip.is_private() || ip.is_link_local()))
}

/// What one search hears, whatever is sent to it: one device per address
/// (the first it says), and a bounded number of addresses.
#[derive(Default)]
struct Heard {
    /// Each address with its device and its rank.
    at: HashMap<SocketAddrV4, (usize, Mac)>,
    strangers: usize,
}

impl Heard {
    /// `host`: an address of the configuration, always kept.
    fn add(&mut self, from: SocketAddrV4, mac: Mac, host: bool) {
        if self.at.contains_key(&from) || (!host && self.strangers >= MAX_HEARD) {
            return;
        }
        self.strangers += usize::from(!host);
        self.at.insert(from, (self.at.len(), mac));
    }

    /// Each device and its addresses, the first heard first.
    fn devices(self) -> BTreeMap<Mac, Vec<SocketAddrV4>> {
        let mut heard: Vec<_> = self.at.into_iter().collect();
        heard.sort_by_key(|(_, (rank, _))| *rank);
        let mut devices: BTreeMap<Mac, Vec<SocketAddrV4>> = BTreeMap::new();
        for (from, (_, mac)) in heard {
            devices.entry(mac).or_default().push(from);
        }
        devices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(n: usize) -> Mac {
        Mac::parse(&format!("02{n:010x}")).unwrap()
    }

    fn at(n: usize) -> SocketAddrV4 {
        let [.., a, b] = n.to_be_bytes();
        SocketAddrV4::new(Ipv4Addr::new(192, 168, a, b), proto::PORT)
    }

    #[test]
    fn a_search_learns_only_addresses_of_the_home() {
        let at = |ip: [u8; 4]| SocketAddrV4::new(Ipv4Addr::from(ip), proto::PORT);
        let public = at([203, 0, 113, 7]);
        for home in [
            [192, 168, 77, 10],
            [10, 0, 0, 4],
            [172, 16, 3, 2],
            [169, 254, 1, 1],
        ] {
            assert!(believable(at(home), &[], true), "{home:?}");
            assert!(!believable(at(home), &[], false), "{home:?}");
        }
        assert!(!believable(public, &[], true));
        // A person wrote it: theirs to decide.
        assert!(believable(public, &[public], false));
    }

    #[test]
    fn a_flood_is_bounded_and_does_not_hide_a_configured_device() {
        let mut heard = Heard::default();
        // One address claiming many devices: the first only.
        for n in 1..1000 {
            heard.add(at(1), mac(n), false);
        }
        assert_eq!(heard.at.len(), 1);
        // One device claimed from many addresses.
        for n in 1..1000 {
            heard.add(at(n), mac(1), false);
        }
        assert_eq!(heard.at.len(), MAX_HEARD);
        heard.add(at(5000), mac(5000), true);
        let devices = heard.devices();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[&mac(1)][..2], [at(1), at(2)]);
        assert_eq!(devices[&mac(5000)], [at(5000)]);
    }
}
