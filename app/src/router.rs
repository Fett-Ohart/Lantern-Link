// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The home router, for "Link with a PC in another home": ask it (UPnP) to
//! let Link's port in while that switch is on, and close it again when the
//! switch goes off. Adapted from Lantern Audio's src/link_net.rs.
//!
//! The router is asked on its own thread, so a slow router never holds up
//! the window.

use lantern_link::upnp;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Where to look for the home router.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RouterLook {
    /// Ask the routers on the home network (the normal case).
    Home,
    /// Ask this address only (a pretend router in tests).
    At(SocketAddr),
    /// Don't ask any router (it counts as refusing).
    Off,
}

/// How long the router keeps the port open before it needs asking again. If
/// Lantern Link stops without closing it, the router closes it by itself.
const LEASE_S: u32 = 3600;
/// How often the port is asked for again while the switch is on. Short
/// enough that a new Wi-Fi network or a new address is noticed soon.
#[cfg(not(test))]
const RENEW: Duration = Duration::from_secs(600);
#[cfg(test)]
const RENEW: Duration = Duration::from_secs(2);
/// After a renewal failed, ask again this soon (a network that is still
/// coming back after sleep).
#[cfg(not(test))]
const RETRY: Duration = Duration::from_secs(30);
#[cfg(test)]
const RETRY: Duration = Duration::from_secs(1);
/// After the router couldn't be found or said no, ask again this often (a
/// PC that started before its network was up, or a router that restarted).
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// What the router said, in the window's words: `checking`, `open`,
/// `refused` (no UPnP, or it said no: the port has to be forwarded by
/// hand), `taken` (another PC in this home already has the way in) or
/// `shared` (the provider shares one internet address between homes, so
/// nobody outside can reach this one).
#[derive(Debug, Clone, PartialEq)]
pub struct RouterInfo {
    pub state: &'static str,
    /// This home's internet address, when the router said it.
    pub outside: String,
}

impl RouterInfo {
    fn new(state: &'static str) -> RouterInfo {
        RouterInfo {
            state,
            outside: String::new(),
        }
    }
}

/// The runs for each port that haven't ended yet, with their stop flags. A
/// run that was turned off leaves the port open only while a newer run that
/// is still on wants it (turning the switch off and on quickly mustn't shut
/// the new one out); the last run to end closes it.
struct Live {
    port: u16,
    turn: u64,
    stop: Arc<AtomicBool>,
}
static LIVE: Mutex<Vec<Live>> = Mutex::new(Vec::new());
/// Routers with the port left open for a newer run, closed by the last run.
static LEFT_OPEN: Mutex<Vec<(u16, upnp::Router)>> = Mutex::new(Vec::new());
static NEXT_TURN: AtomicU64 = AtomicU64::new(1);

/// This run is done with `router`'s opening (it ended, or this PC moved to
/// another network). It stays open for a newer run that is still on, else
/// it's closed with any that were left for this run.
fn release(port: u16, turn: u64, router: Option<upnp::Router>, ending: bool) {
    let to_close = {
        let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        if ending {
            live.retain(|l| l.turn != turn);
        }
        let wanted = live
            .iter()
            .any(|l| l.port == port && l.turn != turn && !l.stop.load(Ordering::Relaxed));
        let mut left = LEFT_OPEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = router {
            left.push((port, r));
        }
        if wanted {
            Vec::new()
        } else {
            let (mine, rest): (Vec<_>, Vec<_>) = left.drain(..).partition(|(p, _)| *p == port);
            *left = rest;
            mine
        }
    };
    for (p, r) in to_close {
        close_if_mine(&r, p);
    }
}

/// Close the way in only if it still leads to this PC. Closing names just
/// the port, so after a router restart it could remove another home PC's
/// way in; asking for it again first tells the two apart (the router says
/// "taken" when it's another PC's, and then it's left alone).
fn close_if_mine(router: &upnp::Router, port: u16) {
    if !matches!(router.open(port, 60), Err(upnp::UpnpError::PortTaken)) {
        let _ = router.close(port);
    }
}

/// The router being asked, while the switch is on.
pub struct RouterRun {
    pub info: Arc<Mutex<RouterInfo>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RouterRun {
    pub fn start(look: RouterLook, port: u16) -> RouterRun {
        let info = Arc::new(Mutex::new(RouterInfo::new("checking")));
        let stop = Arc::new(AtomicBool::new(false));
        let (i, s) = (info.clone(), stop.clone());
        let started = std::thread::Builder::new()
            .name("lantern-link-router".into())
            .spawn(move || run(look, port, i, s));
        if started.is_err() {
            *info.lock().unwrap_or_else(|e| e.into_inner()) = RouterInfo::new("refused");
        }
        RouterRun {
            info,
            stop,
            thread: started.ok(),
        }
    }

    /// Start closing, without waiting.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// The thread has ended (the port is closed, or was never opened).
    pub fn done(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// Stop and wait until the router has closed the port: used when Lantern
    /// Link quits, since the thread can't finish after the app has ended.
    pub fn finish(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // A router that stopped answering mustn't hold quitting up for
        // long: after 3 seconds it's left to close the port itself when
        // the lease ends.
        let until = Instant::now() + Duration::from_secs(3);
        if let Some(t) = self.thread.take() {
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }

    pub fn info(&self) -> RouterInfo {
        self.info.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for RouterRun {
    /// Turning off returns at once; the thread closes the port by itself.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run(look: RouterLook, port: u16, info: Arc<Mutex<RouterInfo>>, stop: Arc<AtomicBool>) {
    let turn = NEXT_TURN.fetch_add(1, Ordering::Relaxed);
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).push(Live {
        port,
        turn,
        stop: stop.clone(),
    });
    let open = ask(look, port, turn, info, stop);
    release(port, turn, open, true);
}

/// Asks the router until turned off; returns the router if the port is
/// still open on it.
fn ask(
    look: RouterLook,
    port: u16,
    turn: u64,
    info: Arc<Mutex<RouterInfo>>,
    stop: Arc<AtomicBool>,
) -> Option<upnp::Router> {
    let set = |v: RouterInfo| *info.lock().unwrap_or_else(|e| e.into_inner()) = v;
    // Sleep in small steps so turning off is noticed quickly; false when
    // turned off meanwhile.
    let wait = |d: Duration| {
        let t = Instant::now();
        while t.elapsed() < d {
            if stop.load(Ordering::Relaxed) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    };
    while !stop.load(Ordering::Relaxed) {
        let found = match look {
            RouterLook::Off => {
                set(RouterInfo::new("refused"));
                return None;
            }
            RouterLook::Home => upnp::find_router(Duration::from_secs(3)),
            RouterLook::At(a) => upnp::find_router_at(a, Duration::from_secs(3)),
        };
        let Ok(router) = found else {
            // Not a "no": nothing answered at all, which a VPN on this PC
            // does too, however the router is set.
            set(RouterInfo::new("silent"));
            if !wait(ASK_AGAIN) {
                return None;
            }
            continue;
        };
        let outside = router.external_ip().ok();
        if let Some(ip) = outside
            && upnp::shared_address(ip)
        {
            // Nobody outside can reach this address, so nothing is opened.
            // Asked again in a while: a router says so too while its
            // internet is out.
            set(RouterInfo::new("shared"));
            if !wait(ASK_AGAIN) {
                return None;
            }
            continue;
        }
        let outside_text = outside.map(|ip| ip.to_string()).unwrap_or_default();
        let mut opened = false;
        // Wall-clock time, so time spent asleep counts toward the lease.
        let mut last_ask: Option<SystemTime> = None;
        let mut moved = false;
        // Renewals that failed in a row.
        let mut failed = 0u32;
        while !stop.load(Ordering::Relaxed) {
            let every = if failed > 0 { RETRY } else { RENEW };
            let due = last_ask.is_none_or(|t| t.elapsed().map_or(true, |e| e >= every));
            if due {
                let mut no_answer = false;
                if opened {
                    // Look for the router again: this PC may be on another
                    // network now, or have a new address on this one.
                    let again = match look {
                        RouterLook::At(a) => upnp::find_router_at(a, Duration::from_secs(3)),
                        _ => upnp::find_router(Duration::from_secs(3)),
                    };
                    // No answer this once (a busy router, a dropped packet)
                    // counts as the same router if the renewal still works;
                    // a different answer means this PC moved.
                    no_answer = again.is_err();
                    let same = again.as_ref().map_or(true, |r| {
                        r.local_ip == router.local_ip
                            && r.external_ip().map_or(true, |ip| Some(ip) == outside)
                    });
                    if !same {
                        moved = true;
                        break;
                    }
                }
                last_ask = Some(SystemTime::now());
                match router.open(port, LEASE_S) {
                    Ok(_) => {
                        opened = true;
                        failed = 0;
                        set(RouterInfo {
                            state: "open",
                            outside: outside_text.clone(),
                        });
                    }
                    // Already opened to another PC in this home.
                    Err(upnp::UpnpError::PortTaken) if !opened => {
                        set(RouterInfo::new("taken"));
                        break;
                    }
                    // Refused: forwarded by hand (asked again in a while).
                    Err(_) if !opened => {
                        set(RouterInfo::new("refused"));
                        break;
                    }
                    // Another PC in this home has the way in now (it got
                    // there first after the router restarted, say): say so,
                    // and leave its opening alone. Asked again in a while.
                    Err(upnp::UpnpError::PortTaken) => {
                        set(RouterInfo::new("taken"));
                        opened = false;
                        break;
                    }
                    // No router answers and the old one can't be reached,
                    // twice in a row: this PC is on another network (a
                    // hotspot, a café), so the old address no longer reaches
                    // it. Once may be Wi-Fi still coming back after sleep.
                    // Several failed renewals in a row mean the opening ran
                    // out too.
                    Err(_) if (no_answer && failed >= 1) || failed >= 3 => {
                        moved = true;
                        break;
                    }
                    // A failed renewal leaves the old opening (it lasts an
                    // hour); ask again soon.
                    Err(_) => failed += 1,
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if opened {
            if !moved {
                return Some(router);
            }
            // On another network (or a new address): start again there.
            release(port, turn, Some(router), false);
            set(RouterInfo::new("checking"));
            continue;
        }
        if !wait(ASK_AGAIN) {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream, UdpSocket};

    /// The pretend router behind a switch: turned off, nothing answers, like
    /// a laptop taken from home to a café.
    fn router_behind_a_switch(alive: Arc<AtomicBool>) -> SocketAddr {
        let fake = lantern_link::upnp::fake::start(Default::default());
        let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
        probe
            .send_to(b"M-SEARCH * HTTP/1.1\r\n\r\n", fake.ssdp)
            .unwrap();
        let mut b = [0u8; 2048];
        let (n, _) = probe.recv_from(&mut b).unwrap();
        let text = String::from_utf8_lossy(&b[..n]).to_string();
        let loc = text.lines().find(|l| l.starts_with("LOCATION")).unwrap();
        let http: SocketAddr = loc
            .trim_start_matches("LOCATION: http://")
            .split('/')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let paddr = proxy.local_addr().unwrap();
        let on = alive.clone();
        std::thread::spawn(move || {
            let _keep = fake;
            for c in proxy.incoming() {
                let Ok(mut c) = c else { continue };
                if !on.load(Ordering::SeqCst) {
                    continue;
                }
                let Ok(mut up) = TcpStream::connect(http) else {
                    continue;
                };
                let (mut c2, mut up2) = (c.try_clone().unwrap(), up.try_clone().unwrap());
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut c2, &mut up2);
                });
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut up, &mut c);
                });
            }
        });
        let relay = UdpSocket::bind("127.0.0.1:0").unwrap();
        let raddr = relay.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while let Ok((_, from)) = relay.recv_from(&mut buf) {
                if !alive.load(Ordering::SeqCst) {
                    continue;
                }
                let ans = format!(
                    "HTTP/1.1 200 OK\r\nST: upnp:rootdevice\r\nLOCATION: http://{paddr}/rootDesc.xml\r\n\r\n"
                );
                let _ = relay.send_to(ans.as_bytes(), from);
            }
        });
        raddr
    }

    fn wait_until(run: &RouterRun, secs: u64, f: impl Fn(&RouterInfo) -> bool) -> RouterInfo {
        let t0 = Instant::now();
        loop {
            let i = run.info();
            if f(&i) || t0.elapsed() > Duration::from_secs(secs) {
                return i;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_short_drop_at_a_renewal_keeps_the_way_in_open() {
        // Waking from sleep: the renewal is due at once and Wi-Fi isn't back
        // yet, for one try.
        let alive = Arc::new(AtomicBool::new(true));
        let at = router_behind_a_switch(alive.clone());
        let run = RouterRun::start(RouterLook::At(at), 47978);
        assert_eq!(wait_until(&run, 10, |i| i.state == "open").state, "open");
        let t0 = Instant::now();
        let mut left = None;
        while t0.elapsed() < Duration::from_secs(10) {
            let e = t0.elapsed();
            alive.store(
                !(Duration::from_millis(1000)..Duration::from_millis(5800)).contains(&e),
                Ordering::SeqCst,
            );
            let i = run.info();
            if i.state != "open" && left.is_none() {
                left = Some((i, e));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(left, None);
        run.finish();
    }

    #[test]
    fn on_a_network_with_no_router_the_way_in_stops_showing_as_open() {
        let alive = Arc::new(AtomicBool::new(true));
        let at = router_behind_a_switch(alive.clone());
        let run = RouterRun::start(RouterLook::At(at), 47977);
        assert_eq!(wait_until(&run, 10, |i| i.state == "open").state, "open");
        alive.store(false, Ordering::SeqCst);
        let after = wait_until(&run, 20, |i| i.state != "open");
        assert_ne!(after.state, "open", "{after:?}");
        assert!(
            after.outside.is_empty(),
            "the old address isn't shown: {after:?}"
        );
        run.finish();
    }

    /// After a router restart another PC in this home got the port first,
    /// and this PC quits before its next renewal notices: the other PC's
    /// way in stays.
    #[test]
    fn quitting_leaves_a_way_in_that_another_pc_took_after_a_router_restart() {
        let fake = upnp::fake::start(Default::default());
        let run = RouterRun::start(RouterLook::At(fake.ssdp), 47919);
        assert_eq!(wait_until(&run, 10, |i| i.state == "open").state, "open");
        {
            let mut s = fake.state.lock().unwrap();
            s.mappings.clear();
            s.mappings.push((47919, "192.168.0.42".into(), 3600));
        }
        run.finish();
        let m = fake.state.lock().unwrap().mappings.clone();
        assert!(m.iter().any(|x| x.1 == "192.168.0.42"), "{m:?}");
    }
}
