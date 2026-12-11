//! `[server.remote]`: the ways in from outside the house that the
//! installation declares (docs/SECURITY-MODEL.md, step 2). Nothing declared:
//! Moli behaves as before (the home network, Cloudflare Access).
//!
//! - `vpn`: subnets of a VPN (WireGuard, Tailscale…). Their callers are the
//!   household, but from outside: what stays at home ([`home_only`]) is
//!   refused to them.
//! - `proxies`: the addresses of reverse proxies. What they relay is a
//!   stranger's until a person signs in; the client is the last hop of
//!   `X-Forwarded-For`, the one the proxy added (what the client wrote
//!   before is never believed). Any other relay header stays a stranger's.

use std::net::IpAddr;

use axum::http::HeaderMap;
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteConfig {
    #[serde(default)]
    pub vpn: Vec<Net>,
    #[serde(default)]
    pub proxies: Vec<IpAddr>,
}

/// A subnet, written `10.6.0.0/24` or `fd7a:115c:a1e0::/48`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Net {
    addr: IpAddr,
    prefix: u8,
}

impl TryFrom<String> for Net {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let bad = || format!("{text:?} is not a subnet (like 10.6.0.0/24)");
        let (addr, prefix) = text.split_once('/').ok_or_else(bad)?;
        let addr: IpAddr = addr.parse().map_err(|_| bad())?;
        let prefix: u8 = prefix.parse().map_err(|_| bad())?;
        // `::ffff:10.0.0.0/104` is `10.0.0.0/8`: the prefix follows the address.
        let addr = addr.to_canonical();
        let prefix = if text.contains(':') && addr.is_ipv4() {
            prefix.checked_sub(96).ok_or_else(bad)?
        } else {
            prefix
        };
        let max = if addr.is_ipv4() { 32 } else { 128 };
        if prefix > max {
            return Err(bad());
        }
        let net = Self { addr, prefix };
        // `172.31.0.0/11` would reach public ranges below its written start.
        if !net.contains(net.addr) || net.network() != net.addr {
            return Err(format!(
                "{text:?} has host bits set: write the network address ({}/{prefix})",
                net.network()
            ));
        }
        Ok(net)
    }
}

impl Net {
    /// The first address of the subnet.
    fn network(&self) -> IpAddr {
        match self.addr {
            IpAddr::V4(v4) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                IpAddr::V4((u32::from(v4) & mask).into())
            }
            IpAddr::V6(v6) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                IpAddr::V6((u128::from(v6) & mask).into())
            }
        }
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let bits = |ip: IpAddr| match ip.to_canonical() {
            IpAddr::V4(v4) => (u128::from(u32::from(v4)) << 96, true),
            IpAddr::V6(v6) => (u128::from(v6), false),
        };
        let ((net, v4), (ip, ip_v4)) = (bits(self.addr), bits(ip));
        let mask = u128::MAX
            .checked_shl(128 - u32::from(self.prefix))
            .unwrap_or(0);
        v4 == ip_v4 && net & mask == ip & mask
    }

    /// A private address: the home network's ranges or Tailscale's.
    pub fn is_home_address(ip: IpAddr) -> bool {
        block(ip).is_some()
    }

    /// Inside the home network's ranges or Tailscale's (100.64.0.0/10):
    /// never a piece of the public Internet.
    fn is_private(&self) -> bool {
        let last = match self.addr {
            IpAddr::V4(v4) => {
                let span = 1u32.checked_shl(32 - u32::from(self.prefix)).unwrap_or(0);
                IpAddr::V4((u32::from(v4) | span.wrapping_sub(1)).into())
            }
            IpAddr::V6(v6) => {
                let span = 1u128.checked_shl(128 - u32::from(self.prefix)).unwrap_or(0);
                IpAddr::V6((u128::from(v6) | span.wrapping_sub(1)).into())
            }
        };
        block(self.addr).is_some() && block(self.addr) == block(last)
    }
}

/// Which private range `ip` is in: the home network's (RFC 1918, link-local,
/// unique-local) or Tailscale's shared range (100.64.0.0/10).
fn block(ip: IpAddr) -> Option<u8> {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            match (a, b) {
                (10, _) => Some(1),
                (172, 16..=31) => Some(2),
                (192, 168) => Some(3),
                (169, 254) => Some(4),
                (100, 64..=127) => Some(5),
                _ => None,
            }
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            if first & 0xfe00 == 0xfc00 {
                Some(6)
            } else if first & 0xffc0 == 0xfe80 {
                Some(7)
            } else {
                None
            }
        }
    }
}

impl RemoteConfig {
    /// What would open the house wider than it says (I6): refused at start
    /// and by `moli-os check-config`.
    pub fn check(&self) -> Result<(), String> {
        for net in &self.vpn {
            if !net.is_private() {
                return Err(format!(
                    "[server.remote] vpn {}/{}: a VPN subnet is private (home ranges or 100.64.0.0/10), never the Internet",
                    net.addr, net.prefix
                ));
            }
        }
        for proxy in &self.proxies {
            let ip = proxy.to_canonical();
            if !(ip.is_loopback() || block(ip).is_some()) {
                return Err(format!(
                    "[server.remote] proxies {proxy}: a proxy is on this machine or the home network"
                ));
            }
            if self.vpn.iter().any(|n| n.contains(ip)) {
                return Err(format!(
                    "[server.remote] proxies {proxy} is inside a vpn subnet: one or the other"
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn in_vpn(&self, ip: IpAddr) -> bool {
        self.vpn.iter().any(|n| n.contains(ip))
    }

    pub(crate) fn is_proxy(&self, peer: IpAddr) -> bool {
        self.proxies.iter().any(|p| p.to_canonical() == peer)
    }

    /// What a client behind the declared proxy `peer` is known by: the last
    /// hop of `X-Forwarded-For` (the one the proxy added), or
    /// `proxy:<address>` when there is none or it is not an address.
    pub(crate) fn client_of(peer: IpAddr, headers: &HeaderMap) -> String {
        headers
            .get_all("x-forwarded-for")
            .iter()
            .next_back()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(hop_ip)
            .map_or_else(
                || format!("proxy:{peer}"),
                // Prefixed: a client that sets the header itself (a proxy that
                // adds none) cannot take the key of a device of the network.
                |ip| format!("via-proxy:{}", ip.to_canonical()),
            )
    }
}

/// A hop as a proxy writes it: `203.0.113.9`, `203.0.113.9:4711`,
/// `2001:db8::1`, `[2001:db8::1]` or `[2001:db8::1]:4711`.
fn hop_ip(hop: &str) -> Option<IpAddr> {
    let hop = hop.trim();
    hop.parse::<IpAddr>()
        .ok()
        .or_else(|| hop.parse::<std::net::SocketAddr>().ok().map(|s| s.ip()))
        .or_else(|| hop.strip_prefix('[')?.strip_suffix(']')?.parse().ok())
}

/// What stays at home (I4): agents (MCP), the house's machines and
/// satellites, the past of the cameras (review), the installation and the integrations' setup, and what
/// writes secrets or the house's code. Refused to whoever comes in through `[server.remote]`; mirrored by
/// the `distant` column of `tests/routes.txt`.
#[doc(hidden)]
#[must_use]
pub fn home_only(path: &str) -> bool {
    let under = |prefix: &str| {
        path.strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    under("/mcp")
        || under("/api/integrations")
        || path.starts_with("/api/machines/")
        || path.starts_with("/api/voice/")
        || path
            .strip_prefix("/api/devices/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(_, tail)| tail == "review" || tail.starts_with("review/"))
        // A calendar's file replaced by one sent (#375): files are dropped
        // from home.
        || path
            .strip_prefix("/api/calendars/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(_, id)| !id.is_empty() && id != "events" && !id.starts_with("events/"))
        || matches!(
            path,
            "/api/infra"
                | "/api/session/setup"
                | "/api/session/pin"
                | "/api/assistant/listen"
                | "/api/assistant/key"
                | "/api/automations/import"
                | "/api/calendars/online"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(s: &str) -> Net {
        Net::try_from(s.to_owned()).unwrap()
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn a_subnet_holds_its_addresses_only() {
        let wg = net("10.6.0.0/24");
        assert!(wg.contains(ip("10.6.0.7")));
        assert!(wg.contains(ip("::ffff:10.6.0.7")));
        assert!(!wg.contains(ip("10.6.1.7")));
        assert!(!wg.contains(ip("fd00::1")));
        let ts = net("fd7a:115c:a1e0::/48");
        assert!(ts.contains(ip("fd7a:115c:a1e0:ab12::1")));
        assert!(!ts.contains(ip("fd7a:115c:a1e1::1")));
        assert!(net("0.0.0.0/0").contains(ip("8.8.8.8")));
        // A mapped subnet is the IPv4 one, and its prefix follows.
        assert_eq!(net("::ffff:10.0.0.0/104"), net("10.0.0.0/8"));
        for bad in [
            "10.6.0.0",
            "10.6.0.0/33",
            "fd00::/129",
            "maison/24",
            // Host bits: the subnet is the network address's.
            "172.31.0.0/11",
            "100.127.0.0/9",
            "10.6.0.7/24",
            "::ffff:10.0.0.0/64",
            "::ffff:10.0.0.0/129",
        ] {
            assert!(Net::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }

    #[test]
    fn what_would_open_the_house_to_the_internet_is_refused() {
        let ok = RemoteConfig {
            vpn: vec![
                net("10.6.0.0/24"),
                net("100.64.0.0/10"),
                net("fd7a:115c:a1e0::/48"),
            ],
            proxies: vec![ip("192.168.0.45"), ip("127.0.0.1")],
        };
        assert_eq!(ok.check(), Ok(()));
        for vpn in [
            "0.0.0.0/0",
            "8.8.8.0/24",
            "10.0.0.0/7",
            "100.0.0.0/8",
            "::/0",
        ] {
            let config = RemoteConfig {
                vpn: vec![net(vpn)],
                proxies: Vec::new(),
            };
            assert!(config.check().is_err(), "{vpn}");
        }
        let public_proxy = RemoteConfig {
            vpn: Vec::new(),
            proxies: vec![ip("203.0.113.9")],
        };
        assert!(public_proxy.check().is_err());
        let proxy_in_vpn = RemoteConfig {
            vpn: vec![net("10.6.0.0/24")],
            proxies: vec![ip("10.6.0.1")],
        };
        assert!(proxy_in_vpn.check().is_err());
    }

    #[test]
    fn only_the_hop_the_proxy_added_is_believed() {
        let peer = ip("192.168.0.45");
        let key = |xff: Option<&str>| {
            let mut headers = HeaderMap::new();
            if let Some(xff) = xff {
                // The client wrote the first hop; the proxy appended the last.
                headers.insert("x-forwarded-for", xff.parse().unwrap());
            }
            headers.insert("x-real-ip", "192.168.0.20".parse().unwrap());
            RemoteConfig::client_of(peer, &headers)
        };
        assert_eq!(key(Some("10.0.0.1, 203.0.113.9")), "via-proxy:203.0.113.9");
        // With a port, or bracketed: still the address.
        assert_eq!(key(Some("203.0.113.9:4711")), "via-proxy:203.0.113.9");
        assert_eq!(key(Some("[2001:db8::1]:4711")), "via-proxy:2001:db8::1");
        assert_eq!(key(Some("[2001:db8::1]")), "via-proxy:2001:db8::1");
        assert_eq!(key(Some("nobody")), "proxy:192.168.0.45");
        assert_eq!(key(None), "proxy:192.168.0.45");
    }

    #[test]
    fn agents_machines_and_secrets_stay_at_home() {
        for path in [
            "/mcp",
            "/mcp/",
            "/api/machines/pc",
            "/api/machines/pc/remote",
            "/api/voice/salon",
            "/api/session/pin",
            "/api/session/setup",
            "/api/assistant/key",
            "/api/calendars/online",
            "/api/infra",
            "/api/integrations/tuya-cloud",
            "/api/integrations/airzone/discover",
            "/api/devices/cam/review",
            "/api/devices/cam/review/events/e1/clip",
        ] {
            assert!(home_only(path), "{path}");
        }
        for path in [
            "/",
            "/mcpx",
            "/api/integrationsx",
            "/api/devices",
            "/api/devices/cam",
            "/api/devices/cam/reviewed",
            "/api/session",
            "/api/command",
            "/api/assistant",
        ] {
            assert!(!home_only(path), "{path}");
        }
    }
}
