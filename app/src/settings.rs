// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! What Lantern Link keeps between starts, in its own folder
//! (`~/.config/lantern-link`), readable by this user only:
//!
//! - `settings.json`: the window's choices, this PC's Link name and the
//!   three switches (home, lock, another home).
//! - `pcs.json`: each paired PC's public key, name, last address and the
//!   choices made for it. No secrets.
//! - `link-key`: this install's own key (made and read by lantern-lock).
//!
//! A damaged or missing file means the defaults; a damaged entry is skipped.

use lantern_link::link_api::LinkId;
use lantern_link::lock::KEY_LEN;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The name other PCs see until it's changed. Never the computer's own name.
pub const DEFAULT_NAME: &str = "Lantern PC";

/// Most PCs kept in the saved list.
pub const MAX_SAVED: usize = 32;

/// Longest PC name kept.
pub const NAME_MAX: usize = 40;

/// Lantern Link's folder for settings and keys.
pub fn config_dir() -> Option<PathBuf> {
    // On Windows: %APPDATA%\Lantern Link, which only this Windows user can
    // open.
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())?
        .join("Lantern Link");
    // Only whole paths: a relative one would put the keys wherever
    // Lantern Link happened to be started.
    #[cfg(not(windows))]
    let base = match std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        Some(d) => d,
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())?
            .join(".config"),
    }
    .join("lantern-link");
    Some(base)
}

/// A PC name as kept and shown: no control or invisible direction
/// characters, trimmed, at most 40 characters; empty means the default.
pub fn clean_name(text: &str) -> String {
    // The core's cleaning (invisible and direction characters out, trimmed,
    // kept short), then the default name for an empty one.
    let t: String = lantern_link::link_api::clean_name(text)
        .chars()
        .take(NAME_MAX)
        .collect();
    let t = t.trim().to_string();
    if t.is_empty() {
        DEFAULT_NAME.to_string()
    } else {
        t
    }
}

/// The window's choices and the switches.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub name: String,
    pub home_on: bool,
    pub lock_on: bool,
    pub away_on: bool,
    pub first_run: bool,
    pub style: String,
    pub start_at_login: bool,
    pub close_to_tray: bool,
    pub minimize_to_tray: bool,
    pub own_title_bar: bool,
    /// Let a graphics card that can pack AV1 make the video.
    pub video_card: bool,
    /// Where files from other PCs go, when the person picked a folder. Empty:
    /// "Lantern Link" in their Downloads.
    pub files_folder: String,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            name: DEFAULT_NAME.into(),
            home_on: true,
            lock_on: true,
            away_on: false,
            first_run: true,
            style: "midnight".into(),
            start_at_login: true,
            close_to_tray: true,
            minimize_to_tray: true,
            own_title_bar: true,
            video_card: false,
            files_folder: String::new(),
        }
    }
}

pub const STYLES: [&str; 4] = ["midnight", "ember", "daylight", "console"];

impl Settings {
    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let b = |k: &str, def: bool| v[k].as_bool().unwrap_or(def);
        Settings {
            name: v["name"].as_str().map(clean_name).unwrap_or(d.name),
            home_on: b("homeOn", d.home_on),
            lock_on: b("lockOn", d.lock_on),
            away_on: b("awayOn", d.away_on),
            first_run: b("firstRun", d.first_run),
            style: v["style"]
                .as_str()
                .filter(|s| STYLES.contains(s))
                .map(String::from)
                .unwrap_or(d.style),
            start_at_login: b("startAtLogin", d.start_at_login),
            close_to_tray: b("closeToTray", d.close_to_tray),
            minimize_to_tray: b("minimizeToTray", d.minimize_to_tray),
            own_title_bar: b("ownTitleBar", d.own_title_bar),
            video_card: b("useVideoCard", d.video_card),
            files_folder: v["filesFolder"]
                .as_str()
                .filter(|f| Path::new(f).is_absolute())
                .map(String::from)
                .unwrap_or_default(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name, "homeOn": self.home_on, "lockOn": self.lock_on, "awayOn": self.away_on,
            "firstRun": self.first_run, "style": self.style, "startAtLogin": self.start_at_login,
            "closeToTray": self.close_to_tray, "minimizeToTray": self.minimize_to_tray, "ownTitleBar": self.own_title_bar,
            "useVideoCard": self.video_card, "filesFolder": self.files_folder,
        })
    }

    /// The saved settings, and whether the file was damaged. A damaged one is
    /// kept beside it before the next save writes over it.
    pub fn load(path: &Path) -> (Settings, bool) {
        let Ok(bytes) = std::fs::read(path) else {
            return (Settings::default(), false);
        };
        if let Ok(v @ Value::Object(_)) = serde_json::from_slice::<Value>(&bytes) {
            return (Settings::from_json(&v), false);
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return (Settings::default(), true);
        }
        let _ = std::fs::copy(path, path.with_extension("json.damaged"));
        (Settings::default(), true)
    }
}

/// Which way sound goes between this PC and a paired PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Send,
    Receive,
    Both,
    Off,
}

impl Mode {
    pub fn key(self) -> &'static str {
        match self {
            Mode::Send => "send",
            Mode::Receive => "receive",
            Mode::Both => "both",
            Mode::Off => "off",
        }
    }
    pub fn from_key(k: &str) -> Option<Mode> {
        [Mode::Send, Mode::Receive, Mode::Both, Mode::Off]
            .into_iter()
            .find(|m| m.key() == k)
    }
    pub fn sends(self) -> bool {
        matches!(self, Mode::Send | Mode::Both)
    }
    pub fn receives(self) -> bool {
        matches!(self, Mode::Receive | Mode::Both)
    }
}

pub const SOURCES: [&str; 4] = ["all", "apps", "mic", "lantern"];
pub const MIXES: [&str; 3] = ["stream", "personal", "chat"];

/// One paired PC, as saved.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedPc {
    pub key: [u8; KEY_LEN],
    pub name: String,
    pub address: String,
    /// Paired as a PC in another home (its sound is always locked).
    pub away: bool,
    pub mode: Mode,
    pub source: String,
    /// The microphone's device name (not its place in the list, which
    /// changes as devices come and go).
    pub mic: String,
    pub mix: String,
    /// Linux: what it sends plays on this PC's speakers too, and how loud
    /// (the slider's place, 1.0 at the top). Its own sound device, for apps
    /// like OBS, always has it whole.
    pub hear: bool,
    pub level: f32,
    /// Windows only: the output's name.
    pub output: String,
    /// Windows only: the one app to send (the whole path of its file), when the source is "apps".
    pub app: String,
    pub paused: bool,
    /// How video shown to it should look.
    pub video: crate::video::Quality,
}

impl SavedPc {
    pub fn new(key: [u8; KEY_LEN], name: &str, address: &str, away: bool) -> SavedPc {
        SavedPc {
            key,
            name: clean_name(name),
            address: address.into(),
            away,
            mode: Mode::Both,
            source: "all".into(),
            mic: String::new(),
            mix: "stream".into(),
            hear: true,
            level: 1.0,
            output: String::new(),
            app: String::new(),
            paused: false,
            video: crate::video::Quality::default(),
        }
    }

    pub fn id(&self) -> LinkId {
        LinkId::from_key(&self.key)
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn device_name(v: &Value) -> String {
    v.as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        // Enough for the whole path of a program (Windows).
        .take(1000)
        .collect()
}

/// Read the saved list, and whether something in it was damaged, so that a
/// PC may be missing.
pub fn load_pcs(path: &Path) -> (Vec<SavedPc>, bool) {
    // Damaged or unreadable: keep a copy before the next save writes over
    // it, so the pairings could still be got back by hand.
    let keep_aside = || {
        let _ = std::fs::copy(path, path.with_extension("json.damaged"));
    };
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), false),
        Err(_) => {
            keep_aside();
            return (Vec::new(), true);
        }
    };
    let parsed = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t).ok());
    let Some(Value::Array(items)) = parsed else {
        // An empty file is damaged too, but holds nothing to keep.
        if !bytes.iter().all(u8::is_ascii_whitespace) {
            keep_aside();
        }
        return (Vec::new(), true);
    };
    let (mut out, mut damaged) = (Vec::<SavedPc>::new(), false);
    for it in &items {
        if out.len() >= MAX_SAVED {
            break;
        }
        let Some(key) = it["key"].as_str().and_then(unhex::<KEY_LEN>) else {
            damaged = true;
            continue;
        };
        let said_away = it["away"].as_bool();
        let address = device_name(&it["address"]);
        let pc_address;
        let away;
        match address.parse::<std::net::SocketAddr>() {
            Ok(mut addr) => {
                // Copies before this one linked at home on port 47800; every
                // copy now uses Lantern Audio's home port.
                let home = !said_away.unwrap_or(false) && lantern_link::net::allowed(addr.ip());
                if home && addr.port() == lantern_link::net::LINK_PORT {
                    addr.set_port(lantern_link::net::HOME_PORT);
                }
                // A PC at home is only saved with a home or private address
                // now. An older copy could save one it last heard over the
                // internet: keep its pairing, as a PC in another home
                // (always locked).
                away = said_away.unwrap_or(false) || !lantern_link::net::allowed(addr.ip());
                pc_address = addr.to_string();
            }
            // An address this copy can't read (a newer version's, say):
            // keep the pairing, so the next save doesn't drop it. This copy
            // can't reach that PC (it shows as not on); a newer one can.
            Err(_) => {
                away = said_away.unwrap_or(true);
                pc_address = address;
            }
        }
        let mut pc = SavedPc::new(key, it["name"].as_str().unwrap_or(""), &pc_address, away);
        // A choice a newer version saved, which this one doesn't know, falls
        // back to sharing less, never more: no sound, or no sound sent.
        pc.mode = match &it["mode"] {
            Value::Null => Mode::Both,
            v => v.as_str().and_then(Mode::from_key).unwrap_or(Mode::Off),
        };
        let mut send_less = false;
        match &it["source"] {
            Value::Null => {}
            v => match v.as_str().filter(|s| SOURCES.contains(s)) {
                Some(s) => pc.source = s.into(),
                None => send_less = true,
            },
        }
        match &it["mix"] {
            Value::Null => {}
            v => match v.as_str().filter(|s| MIXES.contains(s)) {
                Some(m) => pc.mix = m.into(),
                // Only matters when Lantern Audio's mix is what's sent.
                None => send_less |= pc.source == "lantern",
            },
        }
        if send_less {
            pc.mode = match pc.mode {
                Mode::Both => Mode::Receive,
                Mode::Send => Mode::Off,
                m => m,
            };
        }
        pc.mic = device_name(&it["mic"]);
        pc.hear = it["hear"].as_bool().unwrap_or(true);
        pc.level = match it["level"].as_f64() {
            Some(l) if (0.0..=1.0).contains(&l) => l as f32,
            _ => 1.0,
        };
        pc.output = device_name(&it["output"]);
        pc.app = device_name(&it["app"]);
        pc.paused = match &it["paused"] {
            Value::Null => false,
            v => v.as_bool().unwrap_or(true),
        };
        let n = |k: &str| it["video"][k].as_u64().unwrap_or(0) as usize;
        pc.video = crate::video::Quality {
            rows: n("rows"),
            fps: n("fps") as u32,
            sharp: it["video"]["sharp"].as_bool().unwrap_or(false),
        }
        .sane();
        if !out.iter().any(|o| o.key == pc.key) {
            out.push(pc);
        }
    }
    if damaged {
        keep_aside();
    }
    (out, damaged)
}

pub fn pcs_json(pcs: &[SavedPc]) -> Value {
    Value::Array(
        pcs.iter()
            .take(MAX_SAVED)
            .map(|p| {
                json!({ "key": hex(&p.key), "name": p.name, "address": p.address, "away": p.away, "mode": p.mode.key(),
                        "source": p.source, "mic": p.mic, "mix": p.mix, "hear": p.hear, "level": p.level, "output": p.output, "app": p.app, "paused": p.paused,
                        "video": { "rows": p.video.rows, "fps": p.video.fps, "sharp": p.video.sharp } })
            })
            .collect(),
    )
}

/// Write a file readable by this user only, through a side file so a crash
/// never leaves half a file.
pub fn write_private(path: &Path, value: &Value) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".into());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    // Its own side file, so two copies saving at once can't mix their files.
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        let written = f.write_all(text.as_bytes()).and_then(|_| f.sync_all());
        if let Err(e) = written {
            // A half-written side file isn't left behind (a full disk, say).
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_pc_list_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("lantern-link-damaged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pcs.json");
        std::fs::write(&path, "[{\"key\": half").unwrap();
        assert_eq!(load_pcs(&path), (Vec::new(), true));
        assert_eq!(
            std::fs::read_to_string(dir.join("pcs.json.damaged")).unwrap(),
            "[{\"key\": half"
        );
        // Not text at all (a bad disk, a crash mid-write) is kept too.
        std::fs::write(&path, b"[{\"name\": \"\xff\xfe\"}]").unwrap();
        assert_eq!(load_pcs(&path), (Vec::new(), true));
        assert_eq!(
            std::fs::read(dir.join("pcs.json.damaged")).unwrap(),
            b"[{\"name\": \"\xff\xfe\"}]"
        );
        // One entry that can't be read: the others stay, and a copy is kept.
        let good = SavedPc::new([7; KEY_LEN], "Desk", "192.168.1.5:47811", false);
        let mut two = pcs_json(std::slice::from_ref(&good));
        two.as_array_mut()
            .unwrap()
            .push(serde_json::json!({ "key": "zz", "name": "Laptop" }));
        let two = two.to_string();
        std::fs::write(&path, &two).unwrap();
        assert_eq!(load_pcs(&path), (vec![good.clone()], true));
        assert_eq!(
            std::fs::read_to_string(dir.join("pcs.json.damaged")).unwrap(),
            two
        );
        // Emptied: nothing to keep, so the last copy stays.
        std::fs::write(&path, "").unwrap();
        assert_eq!(load_pcs(&path), (Vec::new(), true));
        assert_eq!(
            std::fs::read_to_string(dir.join("pcs.json.damaged")).unwrap(),
            two
        );
        // An empty list and no list at all are fine.
        std::fs::write(&path, "[]").unwrap();
        assert_eq!(load_pcs(&path), (Vec::new(), false));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(load_pcs(&path), (Vec::new(), false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Desk\u{7}PC \n"), "DeskPC");
        assert_eq!(clean_name("   "), DEFAULT_NAME);
        assert_eq!(clean_name("\u{202e}Desk"), "Desk");
        assert_eq!(clean_name(&"x".repeat(80)).chars().count(), NAME_MAX);
    }

    #[test]
    fn damaged_settings_are_the_defaults() {
        let d = std::env::temp_dir().join(format!("ll-set-{}", std::process::id()));
        let p = d.join("settings.json");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&p, "{not json").unwrap();
        assert_eq!(Settings::load(&p), (Settings::default(), true));
        assert_eq!(std::fs::read_to_string(d.join("settings.json.damaged")).unwrap(), "{not json", "kept beside it");
        std::fs::write(
            &p,
            r#"{"style":"neon","homeOn":"yes","name":"Den PC","awayOn":true}"#,
        )
        .unwrap();
        let (s, damaged) = Settings::load(&p);
        assert!(!damaged);
        assert_eq!(s.style, "midnight");
        assert!(s.home_on);
        assert!(s.away_on);
        assert_eq!(s.name, "Den PC");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn saved_pcs_round_trip_and_bad_entries_are_skipped() {
        let d = std::env::temp_dir().join(format!("ll-pcs-{}", std::process::id()));
        let p = d.join("pcs.json");
        let mut a = SavedPc::new([7; KEY_LEN], "Stream PC", "192.168.0.42:47801", false);
        a.mode = Mode::Send;
        a.source = "mic".into();
        a.mic = "USB microphone".into();
        let b = SavedPc::new([9; KEY_LEN], "Friend", "203.0.113.24:47800", true);
        write_private(&p, &pcs_json(&[a.clone(), b.clone()])).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(load_pcs(&p).0, vec![a.clone(), b]);
        // A bad key and junk are skipped; a home PC last heard over the
        // internet (saved by an older copy) is kept as a PC in another home.
        std::fs::write(
            &p,
            format!(
                r#"[{{"key":"{}","address":"203.0.113.24:47800","away":false}},{{"key":"zz"}},7,{}]"#,
                hex(&[1; KEY_LEN]),
                pcs_json(&[a.clone()])[0]
            ),
        )
        .unwrap();
        let mut moved = SavedPc::new([1; KEY_LEN], "", "203.0.113.24:47800", true);
        moved.mode = Mode::Both;
        assert_eq!(load_pcs(&p).0, vec![moved, a]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn choices_a_newer_version_saved_share_less_not_more() {
        let d = std::env::temp_dir().join(format!("ll-newer-{}", std::process::id()));
        let p = d.join("pcs.json");
        std::fs::create_dir_all(&d).unwrap();
        let entry = |n: u8, extra: &str| {
            format!(
                r#"{{"key":"{}","address":"192.168.0.42:47800"{extra}}}"#,
                hex(&[n; KEY_LEN])
            )
        };
        std::fs::write(
            &p,
            format!(
                "[{},{},{},{},{},{},{},{},{},{}]",
                entry(1, r#","mode":"broadcast""#),
                entry(2, r#","source":"game""#),
                entry(3, r#","mode":"send","source":"game""#),
                entry(4, r#","mode":"receive","source":"game""#),
                entry(5, ""),
                entry(6, r#","mode":["both"],"source":{"all":true}"#),
                entry(7, r#","source":"lantern","mix":"party""#),
                entry(8, r#","mix":"party""#),
                entry(9, r#","paused":"yes""#),
                entry(10, r#","mode":7"#)
            ),
        )
        .unwrap();
        let loaded = load_pcs(&p).0;
        // Saved by a copy that linked at home on 47800: moved to the home
        // port every copy uses now.
        assert_eq!(loaded[0].address, "192.168.0.42:47801");
        let modes: Vec<Mode> = loaded.iter().map(|p| p.mode).collect();
        assert_eq!(
            modes,
            [
                Mode::Off,
                Mode::Receive,
                Mode::Off,
                Mode::Receive,
                Mode::Both,
                Mode::Off,
                Mode::Receive,
                Mode::Both,
                Mode::Both,
                Mode::Off
            ]
        );
        assert!(loaded[8].paused && !loaded[7].paused);
        // An address this copy can't read keeps the pairing, as a PC in
        // another home (always locked).
        std::fs::write(
            &p,
            format!(
                r#"[{{"key":"{}","address":"desk-pc.local:47801"}}]"#,
                hex(&[1; KEY_LEN])
            ),
        )
        .unwrap();
        let kept = load_pcs(&p).0;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].address, "desk-pc.local:47801");
        assert!(kept[0].away);
        assert_eq!(load_pcs(&p).0, kept);
        // Bad entries don't use up room meant for good ones.
        let mut many: Vec<String> = (0..MAX_SAVED)
            .map(|_| r#"{"key":"zz"}"#.to_string())
            .collect();
        many.push(entry(1, ""));
        std::fs::write(&p, format!("[{}]", many.join(","))).unwrap();
        assert_eq!(load_pcs(&p).0.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
