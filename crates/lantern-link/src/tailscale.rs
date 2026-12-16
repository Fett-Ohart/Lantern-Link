// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! Finding the other PC through Tailscale, so nobody has to type an address.
//!
//! The Link test app asks this PC's own Tailscale program for its list of
//! PCs (`tailscale status --json`, which only reads) and tries each one.
//! Only Tailscale addresses are kept. The list is never shown, saved or put
//! in the report.

use crate::net::{self, LINK_PORT, NetKind};
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc::channel;
use std::time::Duration;

/// What this PC's Tailscale says.
#[derive(Debug, Clone, PartialEq)]
pub enum Look {
    /// The Tailscale program isn't on this PC (or couldn't be started).
    NotInstalled,
    /// Tailscale is installed but not signed in or not connected.
    NotConnected,
    /// Connected, but no other PCs are in the list.
    NoPeers,
    /// Connected, with these PCs to try (shared ones and online ones first).
    Peers(Vec<SocketAddr>),
    /// Tailscale didn't answer in time; ask again later.
    NoAnswer,
}

/// Read Tailscale's status list (the JSON from `tailscale status --json`).
pub fn read_status(json: &str) -> Look {
    let Some(root) = Json::parse(json) else { return Look::NotConnected };
    if root.get("BackendState").and_then(Json::as_str) != Some("Running") {
        return Look::NotConnected;
    }
    // This PC's own Tailscale account. A PC owned by someone else was shared
    // with this one, so it's most likely the PC running Lantern Audio.
    let me = root.get("Self").and_then(|s| s.get("UserID"));
    let mut shared = Vec::new();
    let mut online = Vec::new();
    let mut offline = Vec::new();
    if let Some(Json::Obj(peers)) = root.get("Peer") {
        for p in peers.values().take(256) {
            let ip = match p.get("TailscaleIPs") {
                Some(Json::Arr(ips)) => ips
                    .iter()
                    .filter_map(|v| v.as_str()?.parse::<IpAddr>().ok())
                    .filter(|ip| net::kind(*ip) == NetKind::Tailscale)
                    // IPv4 first: one address is enough per PC.
                    .min_by_key(|ip| ip.is_ipv6()),
                _ => None,
            };
            if let Some(ip) = ip {
                let a = SocketAddr::new(ip, LINK_PORT);
                if p.get("Online") == Some(&Json::Bool(false)) {
                    offline.push(a)
                } else if me.is_some() && p.get("UserID").is_some() && p.get("UserID") != me {
                    shared.push(a)
                } else {
                    online.push(a)
                }
            }
        }
    }
    shared.extend(online);
    shared.extend(offline);
    shared.truncate(64);
    if shared.is_empty() { Look::NoPeers } else { Look::Peers(shared) }
}

/// Ask this PC's Tailscale program. Gives up after a few seconds (and stops
/// the program), answering `NoAnswer`.
pub fn look() -> Look {
    use std::io::Read;
    use std::process::{Command, Stdio};
    for cmd in programs() {
        let mut cmd = Command::new(&cmd);
        cmd.args(["status", "--json"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            // No extra console window flashing up.
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let Ok(mut child) = cmd.spawn() else { continue };
        let (tx, rx) = channel();
        if let Some(mut out) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut text = Vec::new();
                // At most 16 MB: Tailscale's list is far smaller.
                let _ = (&mut out).take(16 << 20).read_to_end(&mut text);
                let _ = tx.send(text);
            });
        }
        let started = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if started.elapsed() < Duration::from_secs(8) => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Look::NoAnswer;
                }
            }
        }
        let text = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        // Logged out or stopped still prints a list with its state.
        return if text.trim().is_empty() { Look::NotConnected } else { read_status(&text) };
    }
    Look::NotInstalled
}

fn programs() -> Vec<String> {
    // On Windows only the installed copy is used, never one found next to
    // this app (a "tailscale.exe" in Downloads, say).
    let mut v = if cfg!(windows) { Vec::new() } else { vec!["tailscale".to_string()] };
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramW6432"] {
            if let Ok(p) = std::env::var(var) {
                v.push(format!("{p}\\Tailscale\\tailscale.exe"));
            }
        }
        v.push("C:\\Program Files\\Tailscale\\tailscale.exe".into());
    } else {
        v.push("/usr/bin/tailscale".into());
        v.push("/usr/local/bin/tailscale".into());
    }
    v
}

// ------------------------------------------------------- a small JSON reader

/// Just enough JSON to read Tailscale's list. Refuses anything nested more
/// than 32 deep, so odd input can't use up the stack.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    /// A number, kept as written (Tailscale's ids are whole numbers).
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

impl Json {
    fn parse(s: &str) -> Option<Json> {
        let mut r = Reader { b: s.as_bytes(), i: 0 };
        let v = r.value(0)?;
        r.space();
        (r.i == r.b.len()).then_some(v)
    }
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(m) => m.get(key),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.space();
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn word(&mut self, w: &str, v: Json) -> Option<Json> {
        self.b[self.i..].starts_with(w.as_bytes()).then(|| {
            self.i += w.len();
            v
        })
    }
    fn value(&mut self, depth: u32) -> Option<Json> {
        if depth > 32 {
            return None;
        }
        self.space();
        match *self.b.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut m = BTreeMap::new();
                if self.eat(b'}') {
                    return Some(Json::Obj(m));
                }
                loop {
                    self.space();
                    let Json::Str(k) = self.string()? else { return None };
                    if !self.eat(b':') {
                        return None;
                    }
                    let v = self.value(depth + 1)?;
                    m.insert(k, v);
                    if self.eat(b'}') {
                        return Some(Json::Obj(m));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                if self.eat(b']') {
                    return Some(Json::Arr(a));
                }
                loop {
                    a.push(self.value(depth + 1)?);
                    if self.eat(b']') {
                        return Some(Json::Arr(a));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'"' => self.string(),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'n' => self.word("null", Json::Null),
            b'-' | b'0'..=b'9' => {
                let start = self.i;
                while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    self.i += 1;
                }
                (self.i > start).then(|| Json::Num(String::from_utf8_lossy(&self.b[start..self.i]).into_owned()))
            }
            _ => None,
        }
    }
    fn string(&mut self) -> Option<Json> {
        if self.b.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return Some(Json::Str(String::from_utf8_lossy(&out).into_owned())),
                b'\\' => {
                    let e = *self.b.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'u' => {
                            let hex = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
                            let n = u32::from_str_radix(hex, 16).ok()?;
                            self.i += 4;
                            let ch = char::from_u32(n).unwrap_or('\u{FFFD}');
                            out.extend_from_slice(ch.to_string().as_bytes());
                        }
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' | b'f' => {}
                        other => out.push(other),
                    }
                }
                _ => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "Version": "1.78.1",
      "BackendState": "Running",
      "Self": { "HostName": "friends-pc", "TailscaleIPs": ["100.80.1.2", "fd7a:115c:a1e0::2"], "Online": true },
      "Peer": {
        "nodekey:aa": { "HostName": "old-laptop", "TailscaleIPs": ["100.80.1.9"], "Online": false, "Tags": null },
        "nodekey:bb": { "HostName": "GamingPC", "DNSName": "gamingpc.example.ts.net.",
                        "TailscaleIPs": ["fd7a:115c:a1e0::7", "100.101.102.103"], "Online": true,
                        "RxBytes": 1234, "LastSeen": "0001-01-01T00:00:00Z", "Note": "a \"quoted\" \u00e9 word" },
        "nodekey:cc": { "HostName": "odd", "TailscaleIPs": ["8.8.8.8"], "Online": true }
      }
    }"#;

    #[test]
    fn reads_the_pcs_to_try_online_first_and_skips_itself() {
        let Look::Peers(p) = read_status(SAMPLE) else { panic!() };
        let s: Vec<String> = p.iter().map(|a| a.to_string()).collect();
        // GamingPC (online, IPv4 picked), then the offline laptop. Not this
        // PC itself, and not an address outside Tailscale.
        assert_eq!(s, ["100.101.102.103:47800", "100.80.1.9:47800"]);
    }

    #[test]
    fn a_shared_pc_is_tried_first() {
        let j = r#"{"BackendState":"Running","Self":{"UserID":11},"Peer":{
            "a":{"TailscaleIPs":["100.64.0.1"],"Online":true,"UserID":11},
            "b":{"TailscaleIPs":["100.64.0.2"],"Online":true,"UserID":42},
            "c":{"TailscaleIPs":["100.64.0.3"],"Online":false,"UserID":42}}}"#;
        let Look::Peers(p) = read_status(j) else { panic!() };
        let s: Vec<String> = p.iter().map(|a| a.ip().to_string()).collect();
        assert_eq!(s, ["100.64.0.2", "100.64.0.1", "100.64.0.3"]);
    }

    #[test]
    fn says_when_tailscale_is_off_or_alone() {
        assert_eq!(read_status(r#"{"BackendState":"NeedsLogin","Peer":{}}"#), Look::NotConnected);
        assert_eq!(read_status(r#"{"BackendState":"Stopped"}"#), Look::NotConnected);
        assert_eq!(read_status(r#"{"BackendState":"Running","Peer":null}"#), Look::NoPeers);
        assert_eq!(read_status("not json"), Look::NotConnected);
        assert_eq!(read_status(""), Look::NotConnected);
    }

    #[test]
    fn odd_input_does_no_harm() {
        let deep = "[".repeat(100_000);
        assert_eq!(Json::parse(&deep), None);
        for s in ["{", "{\"a\"", "{\"a\":}", "[1,]", "\"\\u12", "tru", "{\"a\":1}}", "\"\\uD800\""] {
            let _ = Json::parse(s);
        }
        // Junk bytes of every kind.
        let mut x: u64 = 7;
        for _ in 0..20_000 {
            let len = (x % 40) as usize;
            let mut s = Vec::with_capacity(len);
            for _ in 0..len {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                const ABC: &[u8] = b"{}[]\":,\\u0aetrfnl1- ";
                s.push(ABC[(x % ABC.len() as u64) as usize]);
            }
            let _ = read_status(&String::from_utf8_lossy(&s));
        }
    }
}
