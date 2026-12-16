// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! Asking the home router to let Link through (UPnP).
//!
//! When the user tests Link with a PC somewhere else, the other PC has to
//! reach this one through the home router. Most routers can open a way in on
//! request (UPnP "port mapping"). This asks for one UDP port, only while Link
//! or its test is on, with a time limit so it closes by itself if Lantern
//! Audio stops without tidying up, and closes it again when done.
//!
//! Only std is used, and only the router is ever asked: the router is found
//! on the home network, and every address it hands back must be the router's
//! own. Nothing goes to any outside service. Everything the router sends is
//! treated as untrusted: answers are size-limited, time-limited and read
//! with a small, careful reader.
//!
//! Some internet providers share one internet address between many homes
//! (carrier-grade NAT). Then no way in can be opened, and [`shared_address`]
//! spots that from the address the router reports.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

/// Where routers listen for "is there a router?" (SSDP).
const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
/// The biggest answer read from a router. Real descriptions are a few KB.
const MAX_ANSWER: usize = 256 * 1024;
/// How long one question to the router may take.
const ASK_TIME: Duration = Duration::from_secs(4);
/// The name the router shows for the way in.
pub const MAPPING_NAME: &str = "Lantern Link";

/// What went wrong, for the window to explain.
#[derive(Debug, Clone, PartialEq)]
pub enum UpnpError {
    /// No router answered (UPnP is off, or the network has none).
    NoRouter,
    /// The router answered but refused. `code` is its UPnP error number.
    Refused { code: u32, what: String },
    /// Another PC at home already uses this port on the router.
    PortTaken,
    /// Talking to the router failed part-way.
    Io(String),
}

impl std::fmt::Display for UpnpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpnpError::NoRouter => write!(f, "no router answered"),
            UpnpError::Refused { code, what } => write!(f, "the router refused ({code} {what})"),
            UpnpError::PortTaken => {
                write!(f, "another PC at home already uses this port on the router")
            }
            UpnpError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for UpnpError {}

fn io(e: impl std::fmt::Display) -> UpnpError {
    UpnpError::Io(e.to_string())
}

/// True when the router's internet address is one the provider shares
/// between homes (or isn't an internet address at all), so nobody outside
/// can reach this PC through it.
pub fn shared_address(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        // 100.64.0.0/10, set aside for providers that share addresses.
        || (o[0] == 100 && (64..128).contains(&o[1]))
        // 192.0.0.0/24 (used by some shared-address setups), 0.0.0.0/8, 240.0.0.0/4.
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || o[0] == 0
        || o[0] >= 240
}

/// A router that can open ways in.
#[derive(Debug, Clone, PartialEq)]
pub struct Router {
    /// The router's own address and port for control questions.
    host: SocketAddr,
    /// Path of the control page on the router.
    control_path: String,
    /// The kind of service, needed in every question.
    service: String,
    /// This PC's address on the home network, as the router sees it.
    pub local_ip: Ipv4Addr,
}

/// Look for the home router, waiting up to `wait`.
pub fn find_router(wait: Duration) -> Result<Router, UpnpError> {
    find_router_at(SocketAddr::V4(SSDP), wait)
}

/// Look for a router by asking `at` (the SSDP group, or one address in tests).
pub fn find_router_at(at: SocketAddr, wait: Duration) -> Result<Router, UpnpError> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(io)?;
    let _ = sock.set_multicast_ttl_v4(2);
    let kinds = [
        "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
        "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
    ];
    for st in kinds {
        let ask = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
        );
        let _ = sock.send_to(ask.as_bytes(), at);
    }
    let until = Instant::now() + wait;
    let mut buf = [0u8; 2048];
    let mut tried = 0;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        if left.is_zero() {
            break;
        }
        sock.set_read_timeout(Some(left.min(Duration::from_millis(500))))
            .map_err(io)?;
        let (n, from) = match sock.recv_from(&mut buf) {
            Ok(x) => x,
            Err(_) => continue,
        };
        let Some(location) = ssdp_location(&buf[..n]) else {
            continue;
        };
        let Some((host, path)) = router_url(&location, from.ip()) else {
            continue;
        };
        // A busy network can hold several routers or a noisy one; don't
        // spend the whole wait on them.
        tried += 1;
        if tried > 8 {
            break;
        }
        if let Ok(r) = describe(host, &path) {
            return Ok(r);
        }
    }
    Err(UpnpError::NoRouter)
}

/// The LOCATION header of an SSDP answer.
fn ssdp_location(answer: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(answer).ok()?;
    let mut lines = text.split("\r\n");
    let first = lines.next()?;
    if !first.starts_with("HTTP/1.") || !first.contains(" 200") {
        return None;
    }
    lines.find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("location")
            .then(|| v.trim().to_string())
    })
}

/// Read `http://a.b.c.d:port/path`. The host must be the address the answer
/// came from, and on this PC or the home network, so a stranger's answer
/// can't send Lantern Audio anywhere else.
fn router_url(url: &str, from: IpAddr) -> Option<(SocketAddr, String)> {
    let rest = url.strip_prefix("http://")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let host: SocketAddr = match hostport.parse() {
        Ok(a) => a,
        Err(_) => SocketAddr::new(hostport.parse().ok()?, 80),
    };
    let IpAddr::V4(v4) = host.ip() else {
        return None;
    };
    let home = v4.is_private() || v4.is_link_local() || v4.is_loopback();
    if !home || host.ip() != from || host.port() == 0 || !path_ok(path) {
        return None;
    }
    Some((host, path.to_string()))
}

/// Paths are sent as-is in a request line, so only plain characters.
fn path_ok(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 512 && p.bytes().all(|b| b.is_ascii_graphic())
}

/// Read the router's description and pick its control page.
fn describe(host: SocketAddr, path: &str) -> Result<Router, UpnpError> {
    let (status, body, local) = http(host, "GET", path, &[], "")?;
    if status != 200 {
        return Err(UpnpError::Io(format!(
            "the router's description answered {status}"
        )));
    }
    let IpAddr::V4(local_ip) = local else {
        return Err(UpnpError::NoRouter);
    };
    // Prefer the plain internet connection, then the dial-up kind (PPP).
    for want in ["WANIPConnection", "WANPPPConnection"] {
        for block in blocks(&body, "service") {
            let Some(service) = tag(block, "serviceType") else {
                continue;
            };
            if !service.starts_with("urn:schemas-upnp-org:service:") || !service.contains(want) {
                continue;
            }
            let Some(control) = tag(block, "controlURL") else {
                continue;
            };
            let control_path = if control.starts_with('/') {
                control
            } else if let Some((h, p)) = control
                .strip_prefix("http://")
                .and_then(|_| router_url(&control, host.ip()))
            {
                if h != host {
                    continue;
                }
                p
            } else if !control.contains(':') {
                // Relative to the description's folder.
                let base = &path[..path.rfind('/').map_or(1, |i| i + 1)];
                format!("{base}{control}")
            } else {
                continue;
            };
            if !path_ok(&control_path)
                || service.len() > 128
                || !service.bytes().all(|b| b.is_ascii_graphic())
            {
                continue;
            }
            return Ok(Router {
                host,
                control_path,
                service,
                local_ip,
            });
        }
    }
    Err(UpnpError::NoRouter)
}

impl Router {
    /// The router's address on the internet.
    pub fn external_ip(&self) -> Result<Ipv4Addr, UpnpError> {
        let body = self.ask("GetExternalIPAddress", &[])?;
        tag(&body, "NewExternalIPAddress")
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(|| UpnpError::Io("the router didn't say its internet address".into()))
    }

    /// Open UDP `port` from the internet to this PC for `lease` seconds.
    /// Returns the time limit the router accepted (0 means "until closed";
    /// some routers only take that).
    pub fn open(&self, port: u16, lease: u32) -> Result<u32, UpnpError> {
        let local = self.local_ip.to_string();
        let port_s = port.to_string();
        let try_lease = |l: u32| {
            let l = l.to_string();
            self.ask(
                "AddPortMapping",
                &[
                    ("NewRemoteHost", ""),
                    ("NewExternalPort", &port_s),
                    ("NewProtocol", "UDP"),
                    ("NewInternalPort", &port_s),
                    ("NewInternalClient", &local),
                    ("NewEnabled", "1"),
                    ("NewPortMappingDescription", MAPPING_NAME),
                    ("NewLeaseDuration", &l),
                ],
            )
        };
        let opened = match try_lease(lease) {
            Ok(_) => Ok(lease),
            // 725: this router only takes ways in without a time limit.
            Err(UpnpError::Refused { code: 725, .. }) if lease != 0 => try_lease(0).map(|_| 0),
            Err(e) => Err(e),
        };
        match opened {
            // 718 on either try: another PC already uses this port.
            Err(UpnpError::Refused { code: 718, .. }) => Err(UpnpError::PortTaken),
            r => r,
        }
    }

    /// Close the way in again.
    pub fn close(&self, port: u16) -> Result<(), UpnpError> {
        let port_s = port.to_string();
        self.ask(
            "DeletePortMapping",
            &[
                ("NewRemoteHost", ""),
                ("NewExternalPort", &port_s),
                ("NewProtocol", "UDP"),
            ],
        )
        .map(|_| ())
    }

    /// One SOAP question. Values are our own (numbers, addresses, a fixed
    /// name), never anything typed or received.
    fn ask(&self, action: &str, args: &[(&str, &str)]) -> Result<String, UpnpError> {
        let mut inner = String::new();
        for (k, v) in args {
            inner.push_str(&format!("<{k}>{}</{k}>", xml_escape(v)));
        }
        let body = format!(
            "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{}\">{inner}</u:{action}></s:Body></s:Envelope>\r\n",
            self.service
        );
        let soap_action = format!("\"{}#{action}\"", self.service);
        let headers = [
            ("Content-Type", "text/xml; charset=\"utf-8\""),
            ("SOAPAction", soap_action.as_str()),
        ];
        let (status, answer, _) = http(self.host, "POST", &self.control_path, &headers, &body)?;
        if status == 200 {
            return Ok(answer);
        }
        let code = tag(&answer, "errorCode")
            .and_then(|c| c.trim().parse().ok())
            .unwrap_or(0);
        let what: String = tag(&answer, "errorDescription")
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        Err(UpnpError::Refused { code, what })
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// One HTTP/1.1 request with `Connection: close`. Returns the status, the
/// body and this PC's address on the connection.
fn http(
    host: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<(u16, String, IpAddr), UpnpError> {
    let mut s = TcpStream::connect_timeout(&host, ASK_TIME).map_err(io)?;
    s.set_read_timeout(Some(ASK_TIME)).map_err(io)?;
    s.set_write_timeout(Some(ASK_TIME)).map_err(io)?;
    let local = s.local_addr().map_err(io)?.ip();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: LanternAudio UPnP/1.1\r\n"
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if method == "POST" {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).map_err(io)?;

    let started = Instant::now();
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if started.elapsed() > ASK_TIME {
            return Err(UpnpError::Io("the router took too long to answer".into()));
        }
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > MAX_ANSWER {
                    return Err(UpnpError::Io("the router's answer was too long".into()));
                }
                // Stop once a sized answer is complete (some routers keep the
                // connection open despite "close").
                if let Some(done) = complete_len(&raw)
                    && raw.len() >= done
                {
                    raw.truncate(done);
                    break;
                }
            }
            Err(e) if raw.is_empty() => return Err(io(e)),
            Err(_) => break,
        }
    }
    let (status, body) = parse_response(&raw)
        .ok_or_else(|| UpnpError::Io("the router's answer couldn't be read".into()))?;
    Ok((status, body, local))
}

/// The full length of a response with a Content-Length, once the headers
/// are in.
fn complete_len(raw: &[u8]) -> Option<usize> {
    let end = find(raw, b"\r\n\r\n")? + 4;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    let len = head.split("\r\n").find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| v.trim().parse::<usize>().ok())?
    })?;
    end.checked_add(len)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Status and body of an HTTP response, with chunked bodies joined.
fn parse_response(raw: &[u8]) -> Option<(u16, String)> {
    let end = find(raw, b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let chunked = lines.any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
        })
    });
    let rest = &raw[end + 4..];
    let body = if chunked {
        dechunk(rest)?
    } else {
        rest.to_vec()
    };
    Some((status, String::from_utf8_lossy(&body).into_owned()))
}

fn dechunk(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = find(rest, b"\r\n")?;
        let size_text = std::str::from_utf8(&rest[..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        if size > MAX_ANSWER || rest.len() < size {
            return None;
        }
        out.extend_from_slice(&rest[..size]);
        rest = rest.get(size + 2..)?;
    }
}

/// The text inside `<name>...</name>`, allowing a namespace prefix such as
/// `<m:name>`. Only the first one; entities decoded.
fn tag(xml: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = xml[from..].find('<').map(|i| i + from) {
        from = i + 1;
        let close = xml[i..].find('>').map(|j| j + i)?;
        let inside = &xml[i + 1..close];
        let bare = inside.split_whitespace().next().unwrap_or("");
        let local = bare.rsplit(':').next().unwrap_or("");
        if local != name || bare.starts_with('/') || inside.ends_with('/') {
            continue;
        }
        let end_tag = format!("</{bare}>");
        let start = close + 1;
        let end = xml[start..].find(&end_tag)? + start;
        let text = xml[start..end].trim();
        return Some(
            text.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&amp;", "&"),
        );
    }
    None
}

/// Every `<name>...</name>` block, without prefixes (device descriptions
/// don't use them). At most 64, so a silly description can't take forever.
fn blocks<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let mut out = vec![];
    let mut from = 0;
    while out.len() < 64 {
        let Some(s) = xml[from..].find(&open).map(|i| i + from + open.len()) else {
            break;
        };
        let Some(e) = xml[s..].find(&close).map(|i| i + s) else {
            break;
        };
        out.push(&xml[s..e]);
        from = e + close.len();
    }
    out
}

/// A pretend router for tests: answers "is there a router?", its
/// description and the control questions, on this PC.
#[cfg(any(test, feature = "test-router"))]
pub mod fake {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// How the pretend router behaves.
    #[derive(Debug, Clone)]
    pub struct Setup {
        pub external_ip: String,
        /// Refuse every new way in with this error number.
        pub refuse: Option<u32>,
        /// Only take ways in without a time limit (error 725 otherwise).
        pub permanent_only: bool,
        /// Send answers in chunks.
        pub chunked: bool,
        /// Use the dial-up (PPP) service name.
        pub ppp: bool,
    }

    impl Default for Setup {
        fn default() -> Self {
            Setup {
                external_ip: "203.0.113.7".into(),
                refuse: None,
                permanent_only: false,
                chunked: false,
                ppp: false,
            }
        }
    }

    /// Ways in the pretend router holds: (port, internal client, lease).
    #[derive(Default)]
    pub struct State {
        pub mappings: Vec<(u16, String, u32)>,
        pub questions: Vec<String>,
    }

    pub struct FakeRouter {
        pub ssdp: SocketAddr,
        pub state: Arc<Mutex<State>>,
    }

    pub fn start(setup: Setup) -> FakeRouter {
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let http_addr = http.local_addr().unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let ssdp = udp.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while let Ok((_, from)) = udp.recv_from(&mut buf) {
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nST: upnp:rootdevice\r\nLOCATION: http://{http_addr}/rootDesc.xml\r\n\r\n"
                );
                let _ = udp.send_to(answer.as_bytes(), from);
            }
        });
        let st = state.clone();
        std::thread::spawn(move || {
            for conn in http.incoming() {
                let Ok(mut c) = conn else { continue };
                let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                // Read the request (headers, then the body by its length).
                while let Ok(n) = c.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(h) = find(&raw, b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..h]).to_string();
                        let len = head
                            .lines()
                            .find_map(|l| {
                                l.strip_prefix("Content-Length: ")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if raw.len() >= h + 4 + len {
                            break;
                        }
                    }
                }
                let req = String::from_utf8_lossy(&raw).to_string();
                let from = c
                    .peer_addr()
                    .map(|a| a.ip().to_string())
                    .unwrap_or_default();
                let (code, body) = answer(&setup, &st, &req, &from);
                let reply = if setup.chunked {
                    let mid = body.len() / 2;
                    format!(
                        "HTTP/1.1 {code} X\r\nTransfer-Encoding: chunked\r\nContent-Type: text/xml\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                        mid,
                        &body[..mid],
                        body.len() - mid,
                        &body[mid..]
                    )
                } else {
                    format!(
                        "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nContent-Type: text/xml\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = c.write_all(reply.as_bytes());
            }
        });
        FakeRouter { ssdp, state }
    }

    /// Like a real router, a PC may only add a way in to itself and only
    /// remove its own ways in (606, "not allowed", otherwise). `from` is the
    /// address the question came from.
    fn answer(setup: &Setup, st: &Arc<Mutex<State>>, req: &str, from: &str) -> (u16, String) {
        let service = if setup.ppp {
            "WANPPPConnection"
        } else {
            "WANIPConnection"
        };
        if req.starts_with("GET /rootDesc.xml") {
            return (
                200,
                format!(
                    "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device><deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType><deviceList><device><serviceList>\
                 <service><serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType><controlURL>/l3f</controlURL></service>\
                 <service><serviceType>urn:schemas-upnp-org:service:{service}:1</serviceType><controlURL>ctl/IPConn</controlURL></service>\
                 </serviceList></device></deviceList></device></root>"
                ),
            );
        }
        if !req.starts_with("POST /ctl/IPConn") {
            return (404, String::new());
        }
        let action = req
            .split("SOAPAction: \"")
            .nth(1)
            .and_then(|s| s.split('#').nth(1))
            .and_then(|s| s.split('"').next())
            .unwrap_or("")
            .to_string();
        let mut s = st.lock().unwrap();
        s.questions.push(action.clone());
        let fault = |code: u32| {
            (
                500,
                format!(
                    "<s:Envelope><s:Body><s:Fault><detail><UPnPError><errorCode>{code}</errorCode><errorDescription>No</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>"
                ),
            )
        };
        let ok = |inner: &str| {
            (
                200,
                format!(
                    "<s:Envelope><s:Body><u:{action}Response>{inner}</u:{action}Response></s:Body></s:Envelope>"
                ),
            )
        };
        match action.as_str() {
            "GetExternalIPAddress" => ok(&format!(
                "<NewExternalIPAddress>{}</NewExternalIPAddress>",
                setup.external_ip
            )),
            "AddPortMapping" => {
                if let Some(code) = setup.refuse {
                    return fault(code);
                }
                let port: u16 = tag(req, "NewExternalPort")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0);
                let client = tag(req, "NewInternalClient").unwrap_or_default();
                let lease: u32 = tag(req, "NewLeaseDuration")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0);
                if client != from {
                    return fault(606);
                }
                if setup.permanent_only && lease != 0 {
                    return fault(725);
                }
                if s.mappings.iter().any(|m| m.0 == port && m.1 != client) {
                    return fault(718);
                }
                s.mappings.retain(|m| m.0 != port);
                s.mappings.push((port, client, lease));
                ok("")
            }
            "DeletePortMapping" => {
                let port: u16 = tag(req, "NewExternalPort")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0);
                match s.mappings.iter().position(|m| m.0 == port) {
                    None => fault(714),
                    Some(i) if s.mappings[i].1 != from => fault(606),
                    Some(i) => {
                        s.mappings.remove(i);
                        ok("")
                    }
                }
            }
            _ => fault(401),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait() -> Duration {
        Duration::from_secs(3)
    }

    #[test]
    fn a_router_is_found_and_opens_and_closes_the_way_in() {
        let r = fake::start(fake::Setup::default());
        let router = find_router_at(r.ssdp, wait()).unwrap();
        assert_eq!(router.local_ip, Ipv4Addr::LOCALHOST);
        assert_eq!(
            router.external_ip().unwrap(),
            "203.0.113.7".parse::<Ipv4Addr>().unwrap()
        );
        assert_eq!(router.open(47800, 3600).unwrap(), 3600);
        assert_eq!(
            r.state.lock().unwrap().mappings,
            vec![(47800, "127.0.0.1".into(), 3600)]
        );
        // Opening again (to renew the time limit) is fine.
        router.open(47800, 3600).unwrap();
        router.close(47800).unwrap();
        assert!(r.state.lock().unwrap().mappings.is_empty());
    }

    #[test]
    fn routers_that_need_no_time_limit_still_work() {
        let r = fake::start(fake::Setup {
            permanent_only: true,
            chunked: true,
            ppp: true,
            ..Default::default()
        });
        let router = find_router_at(r.ssdp, wait()).unwrap();
        assert_eq!(router.open(47800, 3600).unwrap(), 0);
        assert_eq!(r.state.lock().unwrap().mappings[0].2, 0);
    }

    #[test]
    fn refusals_are_reported() {
        let r = fake::start(fake::Setup {
            refuse: Some(606),
            ..Default::default()
        });
        let router = find_router_at(r.ssdp, wait()).unwrap();
        assert!(matches!(
            router.open(47800, 3600),
            Err(UpnpError::Refused { code: 606, .. })
        ));
        let r = fake::start(fake::Setup::default());
        let router = find_router_at(r.ssdp, wait()).unwrap();
        r.state
            .lock()
            .unwrap()
            .mappings
            .push((47800, "192.168.1.99".into(), 0));
        assert_eq!(
            router.open(47800, 3600),
            Err(UpnpError::PortTaken),
            "another PC's way in is left alone"
        );
    }

    /// A router that only takes ways in without a time limit, where another
    /// PC already uses the port: 725 first, then 718 on the second try.
    #[test]
    fn a_taken_port_is_spotted_on_the_try_without_a_time_limit() {
        let r = fake::start(fake::Setup {
            permanent_only: true,
            ..Default::default()
        });
        let router = find_router_at(r.ssdp, wait()).unwrap();
        r.state
            .lock()
            .unwrap()
            .mappings
            .push((47800, "192.168.1.99".into(), 0));
        assert_eq!(router.open(47800, 3600), Err(UpnpError::PortTaken));
        assert_eq!(
            r.state.lock().unwrap().mappings,
            vec![(47800, "192.168.1.99".into(), 0)],
            "left alone"
        );
    }

    /// The pretend router keeps ownership like a real one: closing never
    /// takes away another PC's way in.
    #[test]
    fn another_pcs_way_in_is_never_closed() {
        let r = fake::start(fake::Setup::default());
        let router = find_router_at(r.ssdp, wait()).unwrap();
        r.state
            .lock()
            .unwrap()
            .mappings
            .push((47800, "192.168.1.99".into(), 0));
        assert!(matches!(
            router.close(47800),
            Err(UpnpError::Refused { code: 606, .. })
        ));
        assert_eq!(
            r.state.lock().unwrap().mappings,
            vec![(47800, "192.168.1.99".into(), 0)],
            "still there"
        );
        // Our own one closes as before.
        router.open(47801, 3600).unwrap();
        router.close(47801).unwrap();
        assert_eq!(r.state.lock().unwrap().mappings.len(), 1);
    }

    #[test]
    fn no_router_means_no_router() {
        // Nobody listens here.
        let quiet = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = quiet.local_addr().unwrap();
        drop(quiet);
        let started = Instant::now();
        assert_eq!(
            find_router_at(addr, Duration::from_millis(600)),
            Err(UpnpError::NoRouter)
        );
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn shared_addresses_are_spotted() {
        for shared in [
            "100.64.0.1",
            "100.127.1.1",
            "10.1.2.3",
            "192.168.0.1",
            "172.20.0.1",
            "0.0.0.0",
            "192.0.0.5",
            "169.254.3.3",
        ] {
            assert!(shared_address(shared.parse().unwrap()), "{shared}");
        }
        for open in ["203.0.114.7", "81.2.69.160", "100.128.0.1", "1.1.1.1"] {
            assert!(!shared_address(open.parse().unwrap()), "{open}");
        }
    }

    #[test]
    fn answers_only_from_the_router_itself_are_used() {
        let from: IpAddr = "192.168.1.1".parse().unwrap();
        assert!(router_url("http://192.168.1.1:5000/rootDesc.xml", from).is_some());
        assert!(router_url("http://192.168.1.1/desc", from).is_some());
        // Another address, the open internet, names, other schemes, odd paths.
        for bad in [
            "http://192.168.1.2:5000/x",
            "http://8.8.8.8:80/x",
            "http://router.local/x",
            "https://192.168.1.1/x",
            "file:///etc/passwd",
            "http://192.168.1.1:0/x",
            "http://192.168.1.1/a b",
            "http://192.168.1.1/a\r\nHost: evil",
            "http://[fe80::1]:80/x",
        ] {
            assert!(router_url(bad, from).is_none(), "{bad}");
        }
        assert!(
            router_url("http://8.8.8.8/x", "8.8.8.8".parse().unwrap()).is_none(),
            "a router on the internet is refused"
        );
    }

    #[test]
    fn odd_answers_from_the_router_do_no_harm() {
        let samples: &[&[u8]] = &[
            b"",
            b"HTTP/1.1 200 OK\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nLOCATION\r\n\r\n",
            b"HTTP/1.1 500 OK\r\nLOCATION: http://192.168.1.1/x\r\n\r\n",
            b"NOTIFY * HTTP/1.1\r\nLOCATION: http://192.168.1.1/x\r\n\r\n",
            &[0xff, 0xfe, 0x00, 0x13],
        ];
        for s in samples {
            assert!(ssdp_location(s).is_none(), "{s:?}");
        }
        assert_eq!(
            ssdp_location(b"HTTP/1.1 200 OK\r\nlocation:  http://192.168.1.1/x \r\n\r\n")
                .as_deref(),
            Some("http://192.168.1.1/x")
        );

        // Responses
        assert_eq!(
            parse_response(b"HTTP/1.1 200 OK\r\n\r\nhi"),
            Some((200, "hi".into()))
        );
        assert_eq!(
            parse_response(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n"
            ),
            Some((200, "hi".into()))
        );
        for bad in [
            &b"HTTP/1.1 OK\r\n\r\n"[..],
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nhi\r\n0\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nfffffffffffffffff\r\nhi",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\nhi",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi",
            b"no headers at all",
        ] {
            assert!(
                parse_response(bad).is_none(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        assert_eq!(
            complete_len(b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999999999999999\r\n\r\n"),
            None
        );

        // Tags
        assert_eq!(
            tag(
                "<a><m:NewExternalIPAddress>1.2.3.4</m:NewExternalIPAddress></a>",
                "NewExternalIPAddress"
            )
            .as_deref(),
            Some("1.2.3.4")
        );
        assert_eq!(
            tag("<x>&lt;y&gt; &amp;amp;</x>", "x").as_deref(),
            Some("<y> &amp;")
        );
        for bad in [
            "<x>",
            "<x/>",
            "</x>",
            "<x>unclosed",
            "<<<<",
            "<x attr='>'>1</x>",
            "",
        ] {
            let _ = tag(bad, "x");
        }
        assert_eq!(
            blocks(&"<service>a</service>".repeat(500), "service").len(),
            64
        );

        // Random junk through every reader.
        let mut seed = 0x1234_5678_u64;
        for _ in 0..20_000 {
            let len = (seed % 300) as usize;
            let junk: Vec<u8> = (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    b"<>/:\r\n HTTP0123456789abcdefLOCATIONservicecontrolURL&;"
                        [(seed % 54) as usize]
                })
                .collect();
            let _ = ssdp_location(&junk);
            let _ = parse_response(&junk);
            let _ = complete_len(&junk);
            let text = String::from_utf8_lossy(&junk);
            let _ = tag(&text, "service");
            let _ = blocks(&text, "service");
            let _ = router_url(&text, "192.168.1.1".parse().unwrap());
        }
    }

    #[test]
    fn a_description_without_a_usable_service_is_no_router() {
        use std::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for c in l.incoming().take(1) {
                let mut c = c.unwrap();
                let mut b = [0u8; 1024];
                let _ = c.read(&mut b);
                let body = "<root><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>http://8.8.8.8/ctl</controlURL></service></root>";
                let _ = c.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        assert_eq!(
            describe(addr, "/rootDesc.xml"),
            Err(UpnpError::NoRouter),
            "a control page somewhere else is refused"
        );
    }
}
