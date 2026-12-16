// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! Which addresses Lantern Link talks to, and this PC's own addresses.
//!
//! Normally Link only talks to this PC, the home network and private
//! networks (VPNs) the user set up themselves. Anything from the open
//! internet is dropped unread. Only while the user has turned on Link with a
//! PC somewhere else does it also take ordinary internet addresses (see
//! [`public_v4`]); the home router is then asked to let Link's one port
//! through (see `upnp`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};

/// The port the Lantern Link test app and its listener use (UDP), and
/// nothing else. Lantern Audio's "Test with a PC somewhere else" listens
/// here so it can run beside its real Link on `HOME_PORT`.
pub const LINK_PORT: u16 = 47800;

/// The port real Link uses (UDP), at home and over the internet: the "Link
/// with my PCs at home" hello, the paired PCs, and the one port the router
/// is asked to let through. Every copy that links for real, the Lantern
/// Link app and Lantern Audio alike, uses this one; `LINK_PORT` is only for
/// the test app.
pub const HOME_PORT: u16 = 47801;

/// What kind of network an address is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    ThisPc,
    Home,
    Vpn,
    Private,
    Outside,
}

impl NetKind {
    pub fn label(self) -> &'static str {
        match self {
            NetKind::ThisPc => "this PC",
            NetKind::Home => "home network",
            NetKind::Vpn => "private network (VPN)",
            NetKind::Private => "private network",
            NetKind::Outside => "internet",
        }
    }

    /// True when the trip goes over the internet (so a higher delay is
    /// expected than at home).
    pub fn over_internet(self) -> bool {
        // Other private networks (IPv6 fd00:: addresses) are often just
        // a home router's, so they don't count as far away.
        matches!(self, NetKind::Vpn | NetKind::Outside)
    }
}

fn plain(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        v4 => v4,
    }
}

/// What kind of network `ip` is on.
pub fn kind(ip: IpAddr) -> NetKind {
    match plain(ip) {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_loopback() {
                NetKind::ThisPc
            } else if o[0] == 100 && (64..128).contains(&o[1]) {
                // 100.64.0.0/10: private networks such as VPNs.
                NetKind::Vpn
            } else if v4.is_private() || v4.is_link_local() {
                NetKind::Home
            } else {
                NetKind::Outside
            }
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            if v6.is_loopback() {
                NetKind::ThisPc
            } else if (s[0] & 0xfe00) == 0xfc00 {
                NetKind::Private
            } else if (s[0] & 0xffc0) == 0xfe80 {
                NetKind::Home
            } else {
                NetKind::Outside
            }
        }
    }
}

/// True for addresses Link always talks to.
pub fn allowed(ip: IpAddr) -> bool {
    kind(ip) != NetKind::Outside
}

/// True for an ordinary internet address (IPv4) that a PC in another home
/// could have. Multicast, broadcast, example and shared provider addresses
/// are never one.
pub fn public_v4(ip: IpAddr) -> bool {
    match plain(ip) {
        IpAddr::V4(v4) => {
            kind(IpAddr::V4(v4)) == NetKind::Outside
                && !v4.is_multicast()
                && !v4.is_documentation()
                && !crate::upnp::shared_address(v4)
        }
        IpAddr::V6(_) => false,
    }
}

/// True for addresses Link talks to, with the open internet allowed or not.
pub fn allowed_with(ip: IpAddr, internet: bool) -> bool {
    allowed(ip) || (internet && public_v4(ip))
}

/// Turn what the user typed into an address on the home network or a
/// private network: `192.168.1.20`, `192.168.1.20:47800`, `[fe80::1]:47800`
/// or a PC's name. Without a port, Lantern Audio's port is used.
pub fn parse_address(text: &str) -> Result<SocketAddr, String> {
    parse_with(text, false)
}

/// Like [`parse_address`], and also takes an ordinary internet address, for
/// a PC in another home (`203.0.113.7`).
pub fn parse_address_any(text: &str) -> Result<SocketAddr, String> {
    parse_with(text, true)
}

fn parse_with(text: &str, internet: bool) -> Result<SocketAddr, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("No address typed.".into());
    }
    if t.len() > 255 || t.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("That doesn't look like an address. Check it and type it again.".into());
    }
    let ok = |ip: IpAddr| allowed_with(ip, internet);
    let refused = || {
        if internet {
            format!("\"{t}\" isn't an address another PC can have. Check it and type it again.")
        } else {
            format!("\"{t}\" isn't on the home network or a private network.")
        }
    };
    if let Ok(a) = t.parse::<SocketAddr>() {
        return if ok(a.ip()) && a.port() != 0 {
            Ok(a)
        } else {
            Err(refused())
        };
    }
    if let Ok(ip) = t.parse::<IpAddr>() {
        return if ok(ip) {
            Ok(SocketAddr::new(ip, LINK_PORT))
        } else {
            Err(refused())
        };
    }
    // Numbers that aren't a whole address (a typo) aren't looked up as a name.
    if t.bytes()
        .all(|b| b.is_ascii_digit() || b == b'.' || b == b':')
    {
        return Err(format!(
            "\"{t}\" isn't a whole address. It should look like 203.0.113.7 (four numbers from 0 to 255 with dots)."
        ));
    }
    let with_port = if t.contains(':') {
        t.to_string()
    } else {
        format!("{t}:{LINK_PORT}")
    };
    let found: Vec<SocketAddr> = with_port
        .to_socket_addrs()
        .map_err(|_| format!("Couldn't find \"{t}\". Check the address."))?
        .collect();
    // Prefer an address Link will talk to, and IPv4 (simpler for people to read).
    found
        .iter()
        .find(|a| a.is_ipv4() && ok(a.ip()) && a.port() != 0)
        .or_else(|| found.iter().find(|a| ok(a.ip()) && a.port() != 0))
        .copied()
        .ok_or_else(refused)
}

/// The address this PC would use to reach `to`, without sending anything.
fn route_to(to: IpAddr) -> Option<IpAddr> {
    let bind: SocketAddr = match to {
        IpAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        IpAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let s = UdpSocket::bind(bind).ok()?;
    // "connect" on UDP only picks the route; no packet leaves the PC.
    s.connect(SocketAddr::new(to, 53)).ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

/// This PC's address on the home network, for other PCs at home.
pub fn home_address() -> Option<IpAddr> {
    // 192.0.2.1 is a documentation address: any route to it shows the
    // address this PC uses on its main network. Nothing is sent.
    route_to(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))).filter(|ip| kind(*ip) == NetKind::Home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn only_home_and_private_networks() {
        for ok in [
            "127.0.0.1",
            "192.168.1.20",
            "10.0.0.5",
            "172.16.3.4",
            "100.64.0.1",
            "100.127.255.254",
            "169.254.1.1",
            "::1",
            "fd7a:115c:a1e0::1",
            "fd00::5",
            "fe80::1",
            "::ffff:192.168.1.2",
        ] {
            assert!(allowed(ip(ok)), "{ok}");
        }
        for no in [
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.1",
            "172.32.0.1",
            "1.1.1.1",
            "2001:4860::8888",
            "::ffff:8.8.8.8",
        ] {
            assert!(!allowed(ip(no)), "{no}");
        }
        assert_eq!(kind(ip("100.101.102.103")), NetKind::Vpn);
        assert_eq!(kind(ip("fd7a:115c:a1e0::1")), NetKind::Private);
        assert!(kind(ip("100.101.102.103")).over_internet());
        assert!(!kind(ip("192.168.0.9")).over_internet());
    }

    #[test]
    fn typed_addresses() {
        assert_eq!(
            parse_address(" 100.101.102.103 ").unwrap(),
            "100.101.102.103:47800".parse().unwrap()
        );
        assert_eq!(
            parse_address("192.168.1.20:5000").unwrap(),
            "192.168.1.20:5000".parse().unwrap()
        );
        assert_eq!(
            parse_address("fd7a:115c:a1e0::1").unwrap(),
            "[fd7a:115c:a1e0::1]:47800".parse().unwrap()
        );
        assert_eq!(parse_address("localhost").unwrap().port(), LINK_PORT);
        assert!(parse_address("").is_err());
        assert!(
            parse_address("8.8.8.8").is_err(),
            "the open internet is refused"
        );
        assert!(parse_address("192.168.1.20:0").is_err());
        assert!(parse_address("192.168.1.20 ; rm").is_err());
        assert!(parse_address(&"a".repeat(300)).is_err());
    }

    #[test]
    fn internet_addresses_only_when_asked() {
        assert_eq!(
            parse_address_any("81.2.69.160").unwrap(),
            "81.2.69.160:47800".parse().unwrap()
        );
        assert_eq!(parse_address_any("81.2.69.160:5000").unwrap().port(), 5000);
        assert!(
            parse_address_any("192.168.1.20").is_ok(),
            "home still works"
        );
        assert!(
            parse_address_any("300.1.1.1")
                .unwrap_err()
                .contains("isn't a whole address")
        );
        assert!(
            parse_address_any("81.2.69")
                .unwrap_err()
                .contains("isn't a whole address")
        );
        for no in [
            "224.0.0.1",
            "255.255.255.255",
            "0.0.0.0",
            "192.0.2.4",
            "203.0.113.9",
            "2001:4860::8888",
            "81.2.69.160:0",
            "999.1.1.1",
        ] {
            assert!(parse_address_any(no).is_err(), "{no}");
        }
        assert!(public_v4(ip("81.2.69.160")));
        assert!(public_v4(ip("::ffff:81.2.69.160")));
        assert!(!public_v4(ip("100.70.1.1")) && !public_v4(ip("10.0.0.1")));
        assert!(allowed_with(ip("1.1.1.1"), true) && !allowed_with(ip("1.1.1.1"), false));
        assert!(kind(ip("1.1.1.1")).over_internet());
    }

    #[test]
    fn own_addresses_never_outside() {
        if let Some(h) = home_address() {
            assert_eq!(kind(h), NetKind::Home);
        }
    }
}
