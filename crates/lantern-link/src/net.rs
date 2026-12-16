// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! Which addresses Lantern Link talks to, and this PC's own addresses.
//!
//! Link only talks to this PC, the home network and private networks that
//! only the user's own devices (and devices they shared with) can join, like
//! Tailscale. Anything from the open internet is dropped unread. To test
//! between two places, both PCs join the same private network; nobody needs
//! to open ports on a router.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};

/// The port Lantern Audio listens on for Link (UDP).
pub const LINK_PORT: u16 = 47800;

/// What kind of network an address is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    ThisPc,
    Home,
    Tailscale,
    Private,
    Outside,
}

impl NetKind {
    pub fn label(self) -> &'static str {
        match self {
            NetKind::ThisPc => "this PC",
            NetKind::Home => "home network",
            NetKind::Tailscale => "Tailscale",
            NetKind::Private => "private network",
            NetKind::Outside => "internet",
        }
    }

    /// True when the trip goes over the internet (so a higher delay is
    /// expected than at home).
    pub fn over_internet(self) -> bool {
        // Other private networks (IPv6 fd00:: addresses) are often just
        // a home router's, so only Tailscale counts as far away.
        matches!(self, NetKind::Tailscale)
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
                // 100.64.0.0/10: Tailscale (and other private networks).
                NetKind::Tailscale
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
            } else if s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0 {
                NetKind::Tailscale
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

/// True for addresses Link will talk to.
pub fn allowed(ip: IpAddr) -> bool {
    kind(ip) != NetKind::Outside
}

/// Turn what the user typed into an address: `100.101.102.103`,
/// `192.168.1.20:47800`, `[fd7a::1]:47800` or a name such as `gamingpc`
/// (Tailscale gives each PC a name). Without a port, Lantern Audio's port
/// is used.
pub fn parse_address(text: &str) -> Result<SocketAddr, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("No address typed.".into());
    }
    let outside = || format!("\"{t}\" isn't on the home network or a private network like Tailscale.");
    if let Ok(a) = t.parse::<SocketAddr>() {
        return if allowed(a.ip()) { Ok(a) } else { Err(outside()) };
    }
    if let Ok(ip) = t.parse::<IpAddr>() {
        return if allowed(ip) { Ok(SocketAddr::new(ip, LINK_PORT)) } else { Err(outside()) };
    }
    let with_port = if t.contains(':') { t.to_string() } else { format!("{t}:{LINK_PORT}") };
    let found: Vec<SocketAddr> = with_port.to_socket_addrs().map_err(|_| format!("Couldn't find \"{t}\". Check the address."))?.collect();
    // Prefer an address Link will talk to, and IPv4 (simpler for people to read).
    found
        .iter()
        .find(|a| a.is_ipv4() && allowed(a.ip()))
        .or_else(|| found.iter().find(|a| allowed(a.ip())))
        .copied()
        .ok_or_else(outside)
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

/// This PC's own addresses that other PCs can use: (Tailscale, home network).
pub fn my_addresses() -> (Option<IpAddr>, Option<IpAddr>) {
    // 100.100.100.100 is Tailscale's own helper address; if Tailscale is on,
    // the route to it leaves from this PC's Tailscale address.
    let ts = route_to(IpAddr::V4(Ipv4Addr::new(100, 100, 100, 100))).filter(|ip| kind(*ip) == NetKind::Tailscale);
    // 192.0.2.1 is a documentation address: any route to it shows the
    // address this PC uses on its main network.
    let home = route_to(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))).filter(|ip| kind(*ip) == NetKind::Home);
    (ts, home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn only_home_and_private_networks() {
        for ok in ["127.0.0.1", "192.168.1.20", "10.0.0.5", "172.16.3.4", "100.64.0.1", "100.127.255.254", "169.254.1.1", "::1", "fd7a:115c:a1e0::1", "fd00::5", "fe80::1", "::ffff:192.168.1.2"] {
            assert!(allowed(ip(ok)), "{ok}");
        }
        for no in ["8.8.8.8", "100.63.255.255", "100.128.0.1", "172.32.0.1", "1.1.1.1", "2001:4860::8888", "::ffff:8.8.8.8"] {
            assert!(!allowed(ip(no)), "{no}");
        }
        assert_eq!(kind(ip("100.101.102.103")), NetKind::Tailscale);
        assert!(kind(ip("100.101.102.103")).over_internet());
        assert!(!kind(ip("192.168.0.9")).over_internet());
    }

    #[test]
    fn typed_addresses() {
        assert_eq!(parse_address(" 100.101.102.103 ").unwrap(), "100.101.102.103:47800".parse().unwrap());
        assert_eq!(parse_address("192.168.1.20:5000").unwrap(), "192.168.1.20:5000".parse().unwrap());
        assert_eq!(parse_address("fd7a:115c:a1e0::1").unwrap(), "[fd7a:115c:a1e0::1]:47800".parse().unwrap());
        assert_eq!(parse_address("localhost").unwrap().port(), LINK_PORT);
        assert!(parse_address("").is_err());
        assert!(parse_address("8.8.8.8").is_err(), "the open internet is refused");
    }

    #[test]
    fn own_addresses_never_outside() {
        let (ts, home) = my_addresses();
        if let Some(t) = ts {
            assert_eq!(kind(t), NetKind::Tailscale);
        }
        if let Some(h) = home {
            assert_eq!(kind(h), NetKind::Home);
        }
    }
}
