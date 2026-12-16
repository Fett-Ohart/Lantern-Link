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
const RENEW: Duration = Duration::from_secs(600);
/// After the router couldn't be found or said no, ask again this often (a
/// PC that started before its network was up, or a router that restarted).
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// What the router said, in the window's words: `checking`, `open`,
/// `refused` (no UPnP, or it said no: the port has to be forwarded by
/// hand) or `shared` (the provider shares one internet address between
/// homes, so nobody outside can reach this one).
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
        let _ = r.close(p);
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
            set(RouterInfo::new("refused"));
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
            set(RouterInfo::new("shared"));
            return None;
        }
        let outside_text = outside.map(|ip| ip.to_string()).unwrap_or_default();
        let mut opened = false;
        // Wall-clock time, so time spent asleep counts toward the lease.
        let mut last_ask: Option<SystemTime> = None;
        let mut moved = false;
        while !stop.load(Ordering::Relaxed) {
            let due = last_ask.is_none_or(|t| t.elapsed().map_or(true, |e| e >= RENEW));
            if due {
                if opened {
                    // Look for the router again: this PC may be on another
                    // network now, or have a new address on this one.
                    let again = match look {
                        RouterLook::At(a) => upnp::find_router_at(a, Duration::from_secs(3)),
                        _ => upnp::find_router(Duration::from_secs(3)),
                    };
                    // No answer this once (a busy router, a dropped packet)
                    // counts as the same router; only a different answer
                    // means this PC moved.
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
                        set(RouterInfo {
                            state: "open",
                            outside: outside_text.clone(),
                        });
                    }
                    // Taken by another PC, or refused: forwarded by hand
                    // (asked again in a while).
                    Err(_) if !opened => {
                        set(RouterInfo::new("refused"));
                        break;
                    }
                    // A renewal that fails leaves the old opening (it lasts an hour).
                    Err(_) => {}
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
