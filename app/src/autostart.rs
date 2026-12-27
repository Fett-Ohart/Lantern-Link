// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! "Start Lantern Link when I log in": a desktop entry in the person's own
//! autostart folder (`$XDG_CONFIG_HOME/autostart`, usually
//! `~/.config/autostart`), the standard place KDE, GNOME and the other
//! desktops look. It lives in the person's home folder, so it needs no
//! password and survives SteamOS updates. Started that way, Lantern Link
//! waits in the tray, ready to link with your PCs.
//!
//! On by default once the welcome page is done. The file itself is the setting: turning it off removes
//! the file.

use std::path::{Path, PathBuf};

/// The file's name. Desktops match autostart entries by name, so a
/// system-wide entry of the same name (from a distro package, later) is
/// replaced by the person's own choice here.
pub const FILE_NAME: &str = "lantern-link.desktop";
/// Marks the entry as ours.
const MARK: &str = "X-Lantern-Link-Login=true";

pub mod msg {
    pub const NOT_WRITTEN: &str = "Lantern Link couldn't add itself to your login programs.";
    pub const NOT_REMOVED: &str = "Lantern Link couldn't take itself out of your login programs, so it may still start when you log in.";
    pub const NOT_ALLOWED: &str = "Lantern Link isn't allowed to change your login programs (the autostart folder, inside the .config folder in your home folder). This usually happens after a program was run as administrator (with sudo), because the folder then belongs to the administrator.";
    pub const NOT_WRITTEN_FULL: &str = "Lantern Link couldn't add itself to your login programs because your home folder is full. Free up some space and try again.";
    pub const NO_PROGRAM: &str =
        "Lantern Link couldn't tell where it's installed, so it can't start itself at login.";
}

/// `~/.config/autostart/lantern-link.desktop`.
pub fn autostart_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|h| h.is_absolute())
                .map(|h| h.join(".config"))
        })?;
    Some(base.join("autostart").join(FILE_NAME))
}

/// The program to start at login. An AppImage runs from a folder that is
/// gone after it quits, so its own file (`$APPIMAGE`) is used instead.
pub fn program() -> Option<PathBuf> {
    // Only when this program really runs from inside that AppImage: the
    // value can be passed on from another AppImage that started this one.
    let exe = std::env::current_exe().ok();
    let inside = std::env::var_os("APPDIR")
        .map(PathBuf::from)
        .is_some_and(|d| d.is_absolute() && exe.as_ref().is_some_and(|e| e.starts_with(&d)));
    if inside {
        // Never the program inside the AppImage: that folder is gone after
        // it quits. No AppImage file (moved or deleted while running): no
        // program, and the person is told why.
        return std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file());
    }
    exe.and_then(still_there)
}

/// The running program's file, if it's still there. One replaced by an
/// update while running shows as "... (deleted)": the new one is at the
/// same place.
fn still_there(exe: PathBuf) -> Option<PathBuf> {
    if !exe.is_absolute() {
        return None;
    }
    if exe.is_file() {
        return Some(exe);
    }
    let path = PathBuf::from(exe.to_str()?.strip_suffix(" (deleted)")?);
    path.is_file().then_some(path)
}

/// Quote a path for a desktop entry's `Exec=` line. The quoting rules
/// apply on top of the file's own backslash escapes, so a backslash needs
/// four, and `"`, `` ` `` and `$` need two before them. `%` is doubled.
/// Paths with line breaks or other control characters are refused.
pub fn exec_quote(path: &Path) -> Option<String> {
    let s = path.to_str()?;
    if s.chars().any(char::is_control) {
        return None;
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    Some(out)
}

/// The desktop entry that starts `program` hidden in the tray.
pub fn entry(program: &Path) -> Option<String> {
    let exec = exec_quote(program)?;
    Some(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Lantern Link\n\
         Comment=Starts Lantern Link when you log in\n\
         Exec={exec} login\n\
         Icon=io.github.fett_ohart.LanternLink\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n\
         X-KDE-autostart-phase=2\n\
         {MARK}\n"
    ))
}

/// Whether the entry is there.
pub fn is_on_at(path: &Path) -> bool {
    path.is_file() && !std::fs::read_to_string(path).is_ok_and(|t| turned_off_elsewhere(&t))
}

/// The desktop's own startup settings can switch an entry off without
/// removing it (Linux Mint's Startup Applications, GNOME Tweaks, KDE).
fn turned_off_elsewhere(text: &str) -> bool {
    text.lines().map(str::trim).any(|l| {
        let l = l.replace(' ', "");
        l.eq_ignore_ascii_case("Hidden=true")
            || l.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
    })
}

/// Add or remove the entry.
pub fn set_at(path: &Path, on: bool, program: Option<&Path>) -> Result<(), &'static str> {
    if !on {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(why(&e).unwrap_or(msg::NOT_REMOVED)),
        };
    }
    let text = entry(program.ok_or(msg::NO_PROGRAM)?).ok_or(msg::NO_PROGRAM)?;
    write_whole(path, &text).map_err(|e| why(&e).unwrap_or(msg::NOT_WRITTEN))
}

/// The plain reason for a failed change, when it's one the person can fix.
fn why(e: &std::io::Error) -> Option<&'static str> {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::PermissionDenied | K::ReadOnlyFilesystem => Some(msg::NOT_ALLOWED),
        K::StorageFull | K::QuotaExceeded => Some(msg::NOT_WRITTEN_FULL),
        _ => None,
    }
}

/// If the entry is on but points at an old place (an AppImage that was
/// moved, say), point it at this copy. Only the Exec line changes, so the
/// person's own changes (a start delay set in Linux Mint's Startup
/// Applications, say) stay. Entries that aren't ours are left alone.
pub fn refresh_at(path: &Path, program: Option<&Path>) {
    let Ok(old) = std::fs::read_to_string(path) else {
        return;
    };
    if !old.contains(MARK) || turned_off_elsewhere(&old) {
        return;
    }
    let Some(new) = program.and_then(entry) else {
        return;
    };
    let Some(exec) = new.lines().find(|l| l.starts_with("Exec=")) else {
        return;
    };
    let mut fixed: String = old
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("Exec=") {
                exec
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !old.lines().any(|l| l.trim_start().starts_with("Exec=")) {
        fixed = new.clone();
    } else if old.ends_with('\n') {
        fixed.push('\n');
    }
    if old != fixed && write_whole(path, &fixed).is_err() {
        eprintln!("Lantern Link couldn't update its login entry.");
    }
}

fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("no folder"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("desktop.tmp");
    let done = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// The same, for the person's own autostart folder.
pub fn is_on() -> bool {
    autostart_path().is_some_and(|p| is_on_at(&p))
}

pub fn set(on: bool) -> Result<(), &'static str> {
    let path = autostart_path().ok_or(if on {
        msg::NOT_WRITTEN
    } else {
        msg::NOT_REMOVED
    })?;
    set_at(&path, on, program().as_deref())
}

pub fn refresh() {
    if let Some(path) = autostart_path() {
        refresh_at(&path, program().as_deref());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_replaced_by_an_update_is_found_at_its_place() {
        let d = std::env::temp_dir().join(format!("ll-exe-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let prog = d.join("lantern-link");
        std::fs::write(&prog, "new").unwrap();
        let shown = d.join("lantern-link (deleted)");
        assert_eq!(super::still_there(shown), Some(prog.clone()));
        assert_eq!(super::still_there(prog.clone()), Some(prog.clone()));
        std::fs::remove_file(&prog).unwrap();
        assert_eq!(super::still_there(d.join("lantern-link (deleted)")), None);
        assert_eq!(super::still_there(PathBuf::from("lantern-link")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("lantern-autostart-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("autostart").join(FILE_NAME)
    }

    #[test]
    fn quoting_follows_the_desktop_entry_rules() {
        assert_eq!(
            exec_quote(Path::new("/usr/bin/lantern-link")).unwrap(),
            "\"/usr/bin/lantern-link\""
        );
        assert_eq!(
            exec_quote(Path::new("/home/a b/Lantern Link.AppImage")).unwrap(),
            "\"/home/a b/Lantern Link.AppImage\""
        );
        assert_eq!(
            exec_quote(Path::new("/x/$HOME/`a`/\"q\"")).unwrap(),
            "\"/x/\\\\$HOME/\\\\`a\\\\`/\\\\\"q\\\\\"\""
        );
        assert_eq!(
            exec_quote(Path::new("/x/back\\slash")).unwrap(),
            "\"/x/back\\\\\\\\slash\""
        );
        assert_eq!(exec_quote(Path::new("/x/100%")).unwrap(), "\"/x/100%%\"");
        assert!(exec_quote(Path::new("/x/line\nbreak")).is_none());
        assert!(exec_quote(Path::new("/x/tab\there")).is_none());
    }

    #[test]
    fn the_entry_starts_hidden_and_is_marked_as_ours() {
        let e = entry(Path::new("/opt/Lantern Link.AppImage")).unwrap();
        assert!(e.starts_with("[Desktop Entry]\n"));
        assert!(e.contains("\nExec=\"/opt/Lantern Link.AppImage\" login\n"));
        assert!(e.contains("\nTerminal=false\n"));
        assert!(e.contains(MARK));
        assert_eq!(e.lines().filter(|l| l.starts_with("Exec=")).count(), 1);
    }

    #[test]
    fn turning_it_on_and_off() {
        let p = tmp("onoff");
        assert!(!is_on_at(&p));
        set_at(&p, true, Some(Path::new("/usr/bin/lantern-link"))).unwrap();
        assert!(is_on_at(&p));
        assert!(
            std::fs::read_to_string(&p)
                .unwrap()
                .contains("Exec=\"/usr/bin/lantern-link\" login")
        );
        assert!(!p.with_extension("desktop.tmp").exists());
        set_at(&p, false, None).unwrap();
        assert!(!is_on_at(&p));
        // Off twice is fine.
        set_at(&p, false, None).unwrap();
        // No program known: says so, writes nothing.
        assert_eq!(set_at(&p, true, None), Err(msg::NO_PROGRAM));
        // Switched off in the desktop's own startup settings: off here too,
        // and left as the desktop wrote it.
        set_at(&p, true, Some(Path::new("/usr/bin/lantern-link"))).unwrap();
        let off = std::fs::read_to_string(&p).unwrap() + "X-GNOME-Autostart-enabled=false\n";
        std::fs::write(&p, &off).unwrap();
        assert!(!is_on_at(&p));
        refresh_at(&p, Some(Path::new("/opt/other/lantern-link")));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), off);
        assert!(!is_on_at(&p));
    }

    #[test]
    fn a_moved_program_is_followed_but_other_entries_are_left_alone() {
        let p = tmp("refresh");
        set_at(&p, true, Some(Path::new("/old/Lantern.AppImage"))).unwrap();
        refresh_at(&p, Some(Path::new("/new/Lantern.AppImage")));
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.contains("/new/Lantern.AppImage") && !t.contains("/old/"));
        // A start delay the person added (Linux Mint's Startup
        // Applications) stays when the program moves again.
        std::fs::write(&p, t + "X-GNOME-Autostart-Delay=10\n").unwrap();
        refresh_at(&p, Some(Path::new("/newer/Lantern.AppImage")));
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(
            t.contains("/newer/Lantern.AppImage") && !t.contains("/new/"),
            "{t}"
        );
        assert!(t.contains("X-GNOME-Autostart-Delay=10\n"), "{t}");
        assert!(!p.with_extension("desktop.tmp").exists());
        std::fs::write(&p, "[Desktop Entry]\nExec=something-else\n").unwrap();
        refresh_at(&p, Some(Path::new("/new/Lantern.AppImage")));
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "[Desktop Entry]\nExec=something-else\n"
        );
        // Nothing there: nothing is made.
        let q = tmp("none");
        refresh_at(&q, Some(Path::new("/new/Lantern.AppImage")));
        assert!(!q.exists());
    }
}
