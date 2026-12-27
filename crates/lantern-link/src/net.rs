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

/// One IPv4 network this PC is on: its own address there, the network's
/// broadcast address (if it has one), and whether it's up, running, not
/// the PC talking to itself and not a VPN or a network for containers or
/// virtual machines (see [`virtual_network`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interface {
    pub address: Ipv4Addr,
    pub broadcast: Option<Ipv4Addr>,
    pub usable: bool,
}

/// True for a network by its name that is a VPN (ZeroTier, Tailscale,
/// WireGuard, tunnels) or one made for containers or virtual machines
/// (Docker, Podman, libvirt, VirtualBox, VMware, LXC). Its addresses look
/// like home ones, but the people on it aren't at home, so this PC's hello
/// (with its Link name) isn't sent there.
pub fn virtual_network(name: &str) -> bool {
    const NOT_HOME: [&str; 19] = [
        "zt",
        "tap",
        "tun",
        "wg",
        "tailscale",
        "ham",
        "docker",
        "br-",
        "virbr",
        "veth",
        "vmnet",
        "vboxnet",
        "lxcbr",
        "lxdbr",
        "podman",
        "cni",
        "flannel",
        "cali",
        "nordlynx",
    ];
    NOT_HOME.iter().any(|p| name.starts_with(p))
}

/// The broadcast address of every home network this PC is on, like
/// `192.168.1.255`. `255.255.255.255` only goes out on the network with the
/// way to the internet, so a PC on two home networks (wired and Wi-Fi, say)
/// says hello on each of these too. Only home networks: never a VPN, a
/// network for containers or virtual machines, or the internet.
pub fn home_broadcasts() -> Vec<Ipv4Addr> {
    pick_home_broadcasts(&interfaces())
}

/// The home broadcast addresses among `list`, each once.
pub fn pick_home_broadcasts(list: &[Interface]) -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for i in list {
        let Some(b) = i.broadcast else { continue };
        if i.usable
            && kind(IpAddr::V4(i.address)) == NetKind::Home
            && kind(IpAddr::V4(b)) == NetKind::Home
            && b != Ipv4Addr::BROADCAST
            && !out.contains(&b)
        {
            out.push(b);
        }
    }
    out
}

/// The broadcast address of the network `address` is on, for a network
/// `prefix` bits long (`192.168.1.20` and 24 give `192.168.1.255`). None
/// for a network too small to have one (31 or 32 bits) or a prefix that
/// can't be.
pub fn broadcast_of(address: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    if prefix == 0 || prefix > 30 {
        return None;
    }
    let host = u32::MAX >> prefix;
    Some(Ipv4Addr::from(u32::from(address) | host))
}

/// True for a Windows network adapter, by its name or description, that is
/// a VPN or one made for virtual machines or containers (Hyper-V and WSL,
/// VirtualBox, VMware, TAP and WireGuard tunnels, Tailscale, ZeroTier and
/// the like). Like `virtual_network` on Linux: its addresses look like a
/// home network's but aren't the home's.
pub fn virtual_adapter(name: &str) -> bool {
    const NOT_HOME: [&str; 16] = [
        "vethernet",
        "hyper-v",
        "virtualbox",
        "vmware",
        "tap-windows",
        "tap adapter",
        "wireguard",
        "wintun",
        "tailscale",
        "zerotier",
        "nordlynx",
        "openvpn",
        "hamachi",
        "docker",
        "wsl",
        "npcap loopback",
    ];
    let name = name.to_lowercase();
    NOT_HOME.iter().any(|p| name.contains(p))
}

/// Every IPv4 network this PC is on (Linux and Windows; elsewhere an empty
/// list, and the hello goes to `255.255.255.255` only).
#[cfg(target_os = "linux")]
pub fn interfaces() -> Vec<Interface> {
    use std::ffi::{c_char, c_int, c_uint, c_void};
    // The C library's own list of networks (getifaddrs). The layouts are
    // the same in glibc and musl.
    #[repr(C)]
    struct IfAddrs {
        next: *mut IfAddrs,
        name: *mut c_char,
        flags: c_uint,
        addr: *mut SockAddrIn,
        netmask: *mut SockAddrIn,
        broadcast: *mut SockAddrIn,
        data: *mut c_void,
    }
    #[repr(C)]
    struct SockAddrIn {
        family: u16,
        port: u16,
        addr: [u8; 4],
    }
    unsafe extern "C" {
        fn getifaddrs(out: *mut *mut IfAddrs) -> c_int;
        fn freeifaddrs(list: *mut IfAddrs);
    }
    const AF_INET: u16 = 2;
    const IFF_UP: c_uint = 0x1;
    const IFF_BROADCAST: c_uint = 0x2;
    const IFF_LOOPBACK: c_uint = 0x8;
    const IFF_RUNNING: c_uint = 0x40;
    let mut out = Vec::new();
    let mut list: *mut IfAddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list` with a list the C library owns; it is
    // only read while walking it and freed once, below. An entry's address
    // is only read as IPv4 after its family says it is one.
    unsafe {
        if getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut at = list;
        while !at.is_null() {
            let i = &*at;
            if !i.addr.is_null() && (*i.addr).family == AF_INET {
                let broadcast = (i.flags & IFF_BROADCAST != 0
                    && !i.broadcast.is_null()
                    && (*i.broadcast).family == AF_INET)
                    .then(|| Ipv4Addr::from((*i.broadcast).addr));
                let name = if i.name.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(i.name)
                        .to_string_lossy()
                        .into_owned()
                };
                out.push(Interface {
                    address: Ipv4Addr::from((*i.addr).addr),
                    broadcast,
                    usable: i.flags & (IFF_UP | IFF_RUNNING) == (IFF_UP | IFF_RUNNING)
                        && i.flags & IFF_LOOPBACK == 0
                        && !virtual_network(&name),
                });
            }
            at = i.next;
        }
        freeifaddrs(list);
    }
    out
}

/// Every IPv4 network this PC is on, from Windows' own list of network
/// adapters (GetAdaptersAddresses, in iphlpapi.dll that comes with every
/// Windows). Windows doesn't give a broadcast address, so it's worked out
/// from each address and its network's length.
#[cfg(windows)]
pub fn interfaces() -> Vec<Interface> {
    use std::ffi::c_void;
    // The start of IP_ADAPTER_ADDRESSES_LH and IP_ADAPTER_UNICAST_ADDRESS_LH
    // (iptypes.h), only as far as the fields read here. Windows fills the
    // whole of each; only these leading fields are read.
    #[repr(C)]
    struct Adapter {
        length_and_index: u64,
        next: *mut Adapter,
        adapter_name: *mut u8,
        first_unicast: *mut Unicast,
        first_anycast: *mut c_void,
        first_multicast: *mut c_void,
        first_dns_server: *mut c_void,
        dns_suffix: *mut u16,
        description: *mut u16,
        friendly_name: *mut u16,
        physical_address: [u8; 8],
        physical_address_length: u32,
        flags: u32,
        mtu: u32,
        if_type: u32,
        oper_status: u32,
    }
    #[repr(C)]
    struct Unicast {
        length_and_flags: u64,
        next: *mut Unicast,
        address: SocketAddress,
        prefix_origin: u32,
        suffix_origin: u32,
        dad_state: u32,
        valid_lifetime: u32,
        preferred_lifetime: u32,
        lease_lifetime: u32,
        on_link_prefix_length: u8,
    }
    // (A struct of its own, as Windows has it: its padding at the end moves
    // everything after it.)
    #[repr(C)]
    struct SocketAddress {
        sockaddr: *mut SockAddrIn,
        sockaddr_length: i32,
    }
    // Where Windows puts it (64-bit), checked when this is built.
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(std::mem::offset_of!(Unicast, on_link_prefix_length) == 56);
    #[repr(C)]
    struct SockAddrIn {
        family: u16,
        port: u16,
        addr: [u8; 4],
    }
    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetAdaptersAddresses(
            family: u32,
            flags: u32,
            reserved: *mut c_void,
            addresses: *mut Adapter,
            size: *mut u32,
        ) -> u32;
    }
    const AF_INET: u32 = 2;
    // Skip what isn't needed: anycast, multicast and DNS server lists.
    const FLAGS: u32 = 0x2 | 0x4 | 0x8;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    const IF_TYPE_TUNNEL: u32 = 131;
    const IF_TYPE_PPP: u32 = 23;
    const OPER_STATUS_UP: u32 = 1;

    /// A wide (UTF-16) text Windows ends with a zero.
    ///
    /// SAFETY: `p` is null or points at a zero-ended UTF-16 text.
    unsafe fn wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut n = 0;
        // SAFETY: read up to the zero that ends the text (capped, so a
        // broken list can't run on forever).
        unsafe {
            while n < 512 && *p.add(n) != 0 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        }
    }

    let mut out = Vec::new();
    // Windows asks for about 15 KB to start with; it says how much more it
    // needs if that's too little. A Vec of u64 keeps the list aligned.
    let mut size: u32 = 15 * 1024;
    let mut buf: Vec<u64> = Vec::new();
    let mut got = false;
    for _ in 0..3 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        size = (buf.len() * 8) as u32;
        // SAFETY: `buf` is `size` bytes, writable and aligned for the list.
        let r = unsafe {
            GetAdaptersAddresses(
                AF_INET,
                FLAGS,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if r == 0 {
            got = true;
            break;
        }
        if r != ERROR_BUFFER_OVERFLOW {
            return out;
        }
    }
    if !got {
        return out;
    }
    // SAFETY: Windows filled `buf` with a list of adapters, each with a
    // list of addresses, all pointing inside `buf`, which lives until the
    // end of this function. An address is only read as IPv4 after its
    // family says it is one.
    unsafe {
        let mut at: *const Adapter = buf.as_ptr().cast();
        while !at.is_null() {
            let a = &*at;
            let name = wide(a.friendly_name);
            let description = wide(a.description);
            let usable = a.oper_status == OPER_STATUS_UP
                && !matches!(
                    a.if_type,
                    IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL | IF_TYPE_PPP
                )
                && !virtual_adapter(&name)
                && !virtual_adapter(&description);
            let mut u = a.first_unicast as *const Unicast;
            while !u.is_null() {
                let ua = &*u;
                if !ua.address.sockaddr.is_null()
                    && ua.address.sockaddr_length as usize >= std::mem::size_of::<SockAddrIn>()
                    && u32::from((*ua.address.sockaddr).family) == AF_INET
                {
                    let address = Ipv4Addr::from((*ua.address.sockaddr).addr);
                    out.push(Interface {
                        address,
                        broadcast: broadcast_of(address, ua.on_link_prefix_length),
                        usable: usable && !address.is_loopback(),
                    });
                }
                u = ua.next;
            }
            at = a.next;
        }
    }
    drop(buf);
    out
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn interfaces() -> Vec<Interface> {
    Vec::new()
}

/// Ask the system to hold more packets for this socket than it does by
/// default (up to 4 MB, less where it allows less), so a burst of video that
/// comes while this PC is busy for a moment isn't thrown away. Not getting it
/// is no problem: lost pieces are sent again.
pub fn more_room(sock: &std::net::UdpSocket) {
    const WANT: i32 = 4 << 20;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn setsockopt(fd: i32, level: i32, name: i32, value: *const i32, len: u32) -> i32;
        }
        const SOL_SOCKET: i32 = 1;
        // SO_SNDBUF and SO_RCVBUF.
        for name in [7, 8] {
            // SAFETY: a live socket, and a number that outlives the call.
            unsafe { setsockopt(sock.as_raw_fd(), SOL_SOCKET, name, &WANT, 4) };
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        #[link(name = "ws2_32")]
        unsafe extern "system" {
            fn setsockopt(s: usize, level: i32, name: i32, value: *const i32, len: i32) -> i32;
        }
        const SOL_SOCKET: i32 = 0xffff;
        // SO_SNDBUF and SO_RCVBUF.
        for name in [0x1001, 0x1002] {
            // SAFETY: a live socket, and a number that outlives the call.
            unsafe { setsockopt(sock.as_raw_socket() as usize, SOL_SOCKET, name, &WANT, 4) };
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = (sock, WANT);
}

/// Whether the system has so much waiting to go out through this socket that
/// files and video should pause, so there's room left for sound (a quarter).
/// Windows doesn't say: false there.
pub fn nearly_full(sock: &std::net::UdpSocket) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn getsockopt(fd: i32, level: i32, name: i32, value: *mut i32, len: *mut u32) -> i32;
            #[cfg(target_env = "gnu")]
            fn ioctl(fd: i32, what: std::ffi::c_ulong, ...) -> i32;
            #[cfg(not(target_env = "gnu"))]
            fn ioctl(fd: i32, what: i32, ...) -> i32;
        }
        let (mut room, mut len, mut waiting) = (0i32, 4u32, 0i32);
        // SOL_SOCKET and SO_SNDBUF, then SIOCOUTQ.
        // SAFETY: a live socket, and numbers that outlive the calls.
        let ok = unsafe {
            getsockopt(sock.as_raw_fd(), 1, 7, &mut room, &mut len) == 0
                && ioctl(sock.as_raw_fd(), 0x5411, &mut waiting as *mut i32) == 0
        };
        ok && waiting > room / 4 * 3
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = sock;
        false
    }
}

/// Say of the packets sent from now on whether they're in a hurry (sound,
/// pings, all that's small) or can wait (video): Wi-Fi keeps a queue for each,
/// so sound doesn't stand behind a big picture. Only Linux: Windows takes no
/// such mark from a program. Not getting it is no problem.
pub fn in_a_hurry(sock: &std::net::UdpSocket, hurry: bool) {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn setsockopt(fd: i32, level: i32, name: i32, value: *const i32, len: u32) -> i32;
        }
        // "Expedited forwarding", the usual mark for live sound.
        let mark: i32 = if hurry { 46 << 2 } else { 0 };
        // IP_TOS, and IPV6_TCLASS; the one that doesn't fit just fails.
        for (level, name) in [(0, 1), (41, 67)] {
            // SAFETY: a live socket, and a number that outlives the call.
            unsafe { setsockopt(sock.as_raw_fd(), level, name, &mark, 4) };
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (sock, hurry);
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

    #[test]
    fn the_hello_goes_to_each_home_network_once() {
        let at = |a: &str, b: Option<&str>, usable: bool| Interface {
            address: a.parse().unwrap(),
            broadcast: b.map(|b| b.parse().unwrap()),
            usable,
        };
        let list = [
            at("127.0.0.1", None, false),
            at("192.168.1.20", Some("192.168.1.255"), true),
            at("10.0.0.4", Some("10.0.0.255"), true),
            at("10.0.0.9", Some("10.0.0.255"), true),
            at("192.168.50.2", Some("192.168.50.255"), false),
            at("100.101.102.103", Some("100.127.255.255"), true),
            at("81.2.69.160", Some("81.2.69.255"), true),
            at("172.16.0.2", None, true),
            at("192.168.7.2", Some("255.255.255.255"), true),
        ];
        let want: Vec<Ipv4Addr> = vec![
            "192.168.1.255".parse().unwrap(),
            "10.0.0.255".parse().unwrap(),
        ];
        assert_eq!(
            pick_home_broadcasts(&list),
            want,
            "home networks that are up, each once; never a VPN or the internet"
        );
    }

    #[test]
    fn vpns_and_container_networks_are_not_home() {
        for name in [
            "zt5u4abc",
            "tailscale0",
            "wg0",
            "tun0",
            "tap0",
            "docker0",
            "br-1a2b3c",
            "virbr0",
            "veth12ab",
            "vboxnet0",
            "ham0",
        ] {
            assert!(virtual_network(name), "{name}");
        }
        for name in ["eth0", "enp3s0", "eno1", "wlan0", "wlp2s0", "br0", "lo"] {
            assert!(!virtual_network(name), "{name}");
        }
    }

    #[test]
    fn a_broadcast_address_is_worked_out_from_the_network_length() {
        let a: Ipv4Addr = "192.168.0.42".parse().unwrap();
        assert_eq!(broadcast_of(a, 24), Some("192.168.0.255".parse().unwrap()));
        assert_eq!(
            broadcast_of(a, 16),
            Some("192.168.255.255".parse().unwrap())
        );
        assert_eq!(
            broadcast_of("10.1.2.3".parse().unwrap(), 8),
            Some("10.255.255.255".parse().unwrap())
        );
        assert_eq!(broadcast_of(a, 30), Some("192.168.0.43".parse().unwrap()));
        for none in [0, 31, 32, 33, 255] {
            assert_eq!(broadcast_of(a, none), None, "{none}");
        }
        // A Windows PC on a home network says hello on it.
        let list = [Interface {
            address: a,
            broadcast: broadcast_of(a, 24),
            usable: true,
        }];
        assert_eq!(
            pick_home_broadcasts(&list),
            vec!["192.168.0.255".parse::<Ipv4Addr>().unwrap()]
        );
    }

    #[test]
    fn windows_vpn_and_virtual_machine_adapters_are_skipped() {
        for name in [
            "vEthernet (WSL)",
            "vEthernet (Default Switch)",
            "Hyper-V Virtual Ethernet Adapter",
            "VirtualBox Host-Only Ethernet Adapter",
            "VMware Virtual Ethernet Adapter for VMnet8",
            "TAP-Windows Adapter V9",
            "WireGuard Tunnel",
            "Wintun Userspace Tunnel",
            "Tailscale",
            "ZeroTier Virtual Port",
            "NordLynx",
            "OpenVPN Data Channel Offload",
            "LogMeIn Hamachi Virtual Ethernet Adapter",
            "Npcap Loopback Adapter",
        ] {
            assert!(virtual_adapter(name), "{name}");
        }
        for name in [
            "Ethernet",
            "Wi-Fi",
            "Ethernet 2",
            "Intel(R) Ethernet Connection I219-V",
            "Realtek PCIe GbE Family Controller",
            "Intel(R) Wi-Fi 6 AX201 160MHz",
        ] {
            assert!(!virtual_adapter(name), "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_pcs_networks_can_be_read() {
        let list = interfaces();
        assert!(
            list.iter().any(|i| i.address.is_loopback() && !i.usable),
            "{list:?}"
        );
        // Whatever this PC is on, only home broadcast addresses come out.
        for b in home_broadcasts() {
            assert_eq!(kind(IpAddr::V4(b)), NetKind::Home);
        }
    }
}
