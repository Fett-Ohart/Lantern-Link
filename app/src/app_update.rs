// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! "Check for updates" for the program itself (not for a device's firmware).
//!
//! Goes online only when the person presses it: it asks GitHub for the list
//! of published versions and sends nothing about the person or the computer.
//! Installed from Lantern's own package source, "Update now" has the system
//! install it: the system's own window asks for the password, and only this
//! one program is updated. Everywhere else the download page opens.
//!
//! The same file is in Lantern Audio and Lantern Link.

use serde_json::{Value, json};
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// Which program this is.
pub struct Program {
    /// Its package, "lantern-audio".
    pub package: &'static str,
    /// "Fett-Ohart/Lantern-Audio".
    pub repo: &'static str,
    /// What stands before the number in its releases' tags.
    pub tag: &'static str,
    pub version: &'static str,
}

/// The file the packages put Lantern's package source in.
const SOURCE: &str = "/etc/apt/sources.list.d/lantern.sources";

#[derive(Clone, Debug, PartialEq)]
enum State {
    Idle,
    Checking,
    /// This one is the newest.
    Newest,
    /// A newer one is out.
    Newer(String),
    /// GitHub didn't answer.
    Unknown,
    Installing(String),
    Installed(String),
    NotInstalled(String),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

fn set(s: State) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

fn get() -> State {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// "1.2.3" as numbers; None for anything else.
fn number(v: &str) -> Option<[u32; 3]> {
    let mut parts = v.split('.');
    let n = [(); 3].map(|_| parts.next().filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).and_then(|p| p.parse().ok()));
    if parts.next().is_some() {
        return None;
    }
    Some([n[0]?, n[1]?, n[2]?])
}

/// The newest finished version in GitHub's list of releases; "0.0.0" when
/// there's none yet. None when it isn't such a list.
fn newest(list: &str, tag: &str) -> Option<String> {
    let list: Value = serde_json::from_str(list).ok()?;
    let out = list
        .as_array()?
        .iter()
        .filter(|r| r["draft"] == json!(false) && r["prerelease"] == json!(false))
        .filter_map(|r| r["tag_name"].as_str()?.strip_prefix(tag))
        .filter_map(|v| Some((number(v)?, v)))
        .max()
        .map_or("0.0.0", |(_, v)| v)
        .to_string();
    Some(out)
}

/// What to say about the newest version out there.
fn compare(ours: &str, out: Option<String>) -> State {
    // A test build ("1.0.0-test") counts as its number.
    let ours = number(ours.split(['-', '+', '~']).next().unwrap_or_default());
    match (ours, out) {
        (Some(ours), Some(v)) => {
            if number(&v).is_some_and(|n| n > ours) { State::Newer(v) } else { State::Newest }
        }
        _ => State::Unknown,
    }
}

/// curl, without a black window on Windows.
fn curl() -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let mut c = Command::new(format!("{root}\\System32\\curl.exe"));
        c.creation_flags(0x0800_0000);
        c
    }
    #[cfg(not(windows))]
    Command::new("curl")
}

fn ask_github(p: &Program) -> Option<String> {
    let out = curl()
        // First, so nobody's own curl settings count.
        .arg("--disable")
        .args(["--proto", "=https", "--tlsv1.2", "--fail", "--silent", "--connect-timeout", "5", "--max-time", "12", "--max-filesize", "4000000"])
        .args(["--user-agent", "Lantern", "--header", "Accept: application/vnd.github+json", "--"])
        .arg(format!("https://api.github.com/repos/{}/releases?per_page=30", p.repo))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    newest(&String::from_utf8_lossy(&out.stdout), p.tag)
}

/// Look for a newer version. The answer comes in `state`.
pub fn check(p: &'static Program) {
    {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*s, State::Checking | State::Installing(_)) {
            return;
        }
        *s = State::Checking;
    }
    let started = std::thread::Builder::new().name("lantern-newer".into()).spawn(move || set(compare(p.version, ask_github(p))));
    if started.is_err() {
        set(State::Unknown);
    }
}

/// The installed version of our package, if it's installed.
#[cfg(target_os = "linux")]
fn installed(package: &str) -> Option<String> {
    let out = Command::new("dpkg-query").args(["-W", "-f", "${db:Status-Status} ${Version}", package]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.strip_prefix("installed ").map(|v| v.trim().to_string())
}

/// Whether the system's package manager brings updates: this very program is
/// from the .deb, and Lantern's package source is still there.
#[cfg(target_os = "linux")]
fn by_apt(p: &Program) -> bool {
    std::path::Path::new(SOURCE).is_file()
        && std::env::current_exe().is_ok_and(|e| e.starts_with("/usr/bin"))
        && std::path::Path::new("/usr/bin/pkexec").is_file()
        && installed(p.package).is_some()
}

#[cfg(not(target_os = "linux"))]
fn by_apt(_: &Program) -> bool {
    let _ = SOURCE;
    false
}

/// What runs with the person's password: the lists are read anew, and this
/// one program is updated. Nothing in it comes from outside.
#[cfg(target_os = "linux")]
fn script(package: &str) -> String {
    format!("export DEBIAN_FRONTEND=noninteractive; apt-get -q update; apt-get -q -y -o DPkg::Lock::Timeout=60 --only-upgrade install {package}")
}

/// Have the system install the newer version.
#[cfg(target_os = "linux")]
pub fn install(p: &'static Program) {
    let State::Newer(want) = get() else { return };
    if !by_apt(p) {
        return;
    }
    set(State::Installing(want.clone()));
    let wanted = want.clone();
    let started = std::thread::Builder::new().name("lantern-update".into()).spawn(move || {
        let ran = Command::new("/usr/bin/pkexec").args(["/bin/sh", "-c", &script(p.package)]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let there = installed(p.package).unwrap_or_default();
        set(match ran {
            Ok(_) if arrived(&there, &want) => State::Installed(want),
            // The password window was closed.
            Ok(s) if s.code() == Some(126) => State::Newer(want),
            _ => State::NotInstalled(want),
        });
    });
    if started.is_err() {
        set(State::NotInstalled(wanted));
    }
}

#[cfg(not(target_os = "linux"))]
pub fn install(_: &'static Program) {}

/// The package's version ("1.0.1-1") is the wanted one or newer.
#[cfg(target_os = "linux")]
fn arrived(there: &str, want: &str) -> bool {
    let n = |v: &str| number(v.split(['-', '+', '~']).next().unwrap_or_default());
    n(there).is_some() && n(there) >= n(want)
}

/// For the window: {step, version, apt}.
pub fn state(p: &Program) -> String {
    let (step, version) = match get() {
        State::Idle => ("", String::new()),
        State::Checking => ("checking", String::new()),
        State::Newest => ("newest", String::new()),
        State::Newer(v) => ("newer", v),
        State::Unknown => ("unknown", String::new()),
        State::Installing(v) => ("installing", v),
        State::Installed(v) => ("installed", v),
        State::NotInstalled(v) => ("notinstalled", v),
    };
    // Asked often by the window, so it's looked up once.
    static APT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    json!({ "step": step, "version": version, "apt": *APT.get_or_init(|| by_apt(p)) }).to_string()
}

/// Self-test only: as if GitHub had answered with `out` ("" for no answer).
pub fn pretend(p: &Program, out: &str) {
    set(compare(p.version, (!out.is_empty()).then(|| out.to_string())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        let out = |v: &str| Some(v.to_string());
        assert_eq!(compare("1.0.0", out("1.0.1")), State::Newer("1.0.1".into()));
        assert_eq!(compare("1.9.0", out("1.10.0")), State::Newer("1.10.0".into()));
        assert_eq!(compare("1.0.0", out("1.0.0")), State::Newest);
        assert_eq!(compare("1.1.0", out("1.0.9")), State::Newest, "newer than what's out");
        assert_eq!(compare("1.0.0-test", out("1.0.0")), State::Newest);
        assert_eq!(compare("1.0.0~test3", out("1.0.1")), State::Newer("1.0.1".into()));
        assert_eq!(compare("1.0.0", None), State::Unknown, "no internet");
        assert_eq!(compare("?", out("1.0.1")), State::Unknown);
        for odd in ["", "1", "1.0", "1.0.0.0", "1.0.x", "1..0", "-1.0.0", "1.0.99999999999"] {
            assert_eq!(number(odd), None, "{odd}");
        }
    }

    #[test]
    fn only_finished_releases_of_this_program_count() {
        let list = r#"[
            {"tag_name":"windows-v1.2.0","draft":false,"prerelease":false},
            {"tag_name":"v1.0.9","draft":false,"prerelease":false},
            {"tag_name":"v1.0.10","draft":false,"prerelease":false},
            {"tag_name":"v1.1.0","draft":false,"prerelease":true},
            {"tag_name":"v3.0.0","draft":true,"prerelease":false},
            {"tag_name":"v0.1.1-early","draft":false,"prerelease":false},
            {"tag_name":"helper-1","draft":false,"prerelease":true},
            {"tag_name":7}]"#;
        assert_eq!(newest(list, "v").as_deref(), Some("1.0.10"));
        assert_eq!(newest(list, "windows-v").as_deref(), Some("1.2.0"));
        assert_eq!(compare("1.0.0", newest("[]", "v")), State::Newest, "nothing finished is out yet");
        for none in ["{}", "", "<html>", r#"{"message":"rate limit"}"#] {
            assert_eq!(newest(none, "v"), None, "{none}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_this_one_program_is_updated() {
        let s = script("lantern-audio");
        assert!(s.ends_with("--only-upgrade install lantern-audio") && !s.contains("upgrade ;") && !s.contains("dist-upgrade"));
        assert!(arrived("1.0.1", "1.0.1") && arrived("1.0.2-1", "1.0.1") && !arrived("1.0.0", "1.0.1") && !arrived("", "1.0.1"));
    }
}
