// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! One copy of Lantern Link at a time.
//!
//! With close and minimize going to the tray, the app keeps running with no
//! window showing. If you then open it again from the app menu, a second
//! copy would start next to the hidden one. Instead the new copy asks the
//! running one to show its window, then exits.
//!
//! The two copies talk over a small socket file in the user's runtime
//! folder (`$XDG_RUNTIME_DIR/lantern-link.sock`, or the next place that
//! works, see socket_paths), readable only by them.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Set once the window has closed for good: a copy started now isn't told
/// "ok", so it waits for this one to finish instead of giving up.
pub static QUITTING: AtomicBool = AtomicBool::new(false);

/// Where the socket can live, best first. LANTERN_LINK_INSTANCE_SOCKET
/// overrides it (the tests and the self-test use their own so they never
/// touch a real running copy).
///
/// A path too long for a socket is left out, and a place whose folder
/// can't be made is skipped when claiming (see lib.rs), so the next copy
/// finds the running one at the next place instead of starting beside it.
pub fn socket_paths() -> Vec<PathBuf> {
    if let Some(p) = std::env::var_os("LANTERN_LINK_INSTANCE_SOCKET") {
        return vec![PathBuf::from(p)];
    }
    paths_in(
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
        std::env::temp_dir(),
    )
}

/// socket_paths for a given runtime folder, home folder and temp folder.
fn paths_in(runtime: Option<PathBuf>, home: Option<PathBuf>, temp: PathBuf) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    // A runtime folder that isn't private (XDG_RUNTIME_DIR=/tmp on some
    // small setups) can't hold the socket safely: use the next place.
    if let Some(d) = runtime.filter(|p| p.is_absolute() && private_or_missing(p)) {
        dirs.push(d);
    }
    // A folder of the person's own, not /tmp, where someone else could make
    // the folder first.
    if let Some(home) = home.filter(|h| h.is_absolute()) {
        dirs.push(home.join(".cache").join("lantern-link"));
    }
    // Last, a folder of this user's own in the temp folder, made private
    // (see claim).
    dirs.push(temp.join(format!("lantern-link-{}", uid())));
    let all: Vec<PathBuf> = dirs
        .into_iter()
        .map(|d| d.join("lantern-link.sock"))
        .collect();
    let fit: Vec<PathBuf> = all.iter().filter(|p| fits(p)).cloned().collect();
    if fit.is_empty() { all } else { fit }
}

/// The socket's whole path fits in the 108 bytes a socket address holds.
fn fits(p: &Path) -> bool {
    p.as_os_str().len() < 108
}

/// The folder is this user's own and only they can open it, or it isn't
/// there yet (claim makes it private).
fn private_or_missing(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(dir).map_or(true, |m| m.uid() == uid() && m.mode() & 0o077 == 0)
}

/// This user's id (the owner of this process's own /proc entry).
fn uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").map_or(u32::MAX, |m| m.uid())
}

/// This copy's socket, and the lock file held for as long as it runs, so
/// two copies started at the same moment can't both clear a leftover
/// socket and take it.
pub struct Claimed {
    listener: UnixListener,
    _lock: std::fs::File,
}

/// Whether another copy is running (without asking it to do anything).
pub fn is_running(path: &Path) -> bool {
    UnixStream::connect(path).is_ok()
}

/// Ask a running copy to show its window. True if one answered.
pub fn ask_running_copy_to_show(path: &Path) -> bool {
    let Ok(mut s) = UnixStream::connect(path) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    if s.write_all(b"show\n").is_err() {
        return false;
    }
    let mut answer = String::new();
    BufReader::new(s).read_line(&mut answer).is_ok() && answer.trim() == "ok"
}

/// Take the socket for this copy. A file left behind by a copy that crashed
/// is cleared first; a live copy's socket is never taken over.
pub fn claim(path: &Path) -> std::io::Result<Claimed> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    let in_use = || Error::new(ErrorKind::AddrInUse, "another copy is running");
    // The folder must be this user's own and private, or someone else could
    // swap the socket.
    if let Some(dir) = path.parent() {
        if !dir.exists() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        let m = std::fs::metadata(dir)?;
        if m.uid() != uid() || m.mode() & 0o077 != 0 {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "the socket's folder isn't private",
            ));
        }
    }
    // Only one copy at a time gets past here.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(in_use()),
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
            return Err(in_use());
        }
        std::fs::remove_file(path)?;
    }
    let l = UnixListener::bind(path)?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(Claimed {
        listener: l,
        _lock: lock,
    })
}

/// Answer other copies until the app exits. Calls `on_show` for each
/// "show" request and answers "ok" only if the window will come up;
/// anything else is ignored.
pub fn serve(claimed: Claimed, on_show: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let Claimed { listener, _lock } = claimed;
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            let ok = BufReader::new(&conn).read_line(&mut line).is_ok();
            if ok && line.trim() == "show" && !QUITTING.load(Ordering::SeqCst) && on_show() {
                let _ = conn.write_all(b"ok\n");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn sock(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("lantern-link-inst-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("lantern-link.sock")
    }

    #[test]
    fn nobody_answers_when_no_copy_runs() {
        assert!(!ask_running_copy_to_show(&sock("none")));
    }

    #[test]
    fn a_second_copy_asks_the_first_to_show() {
        let p = sock("show");
        let (tx, rx) = mpsc::channel();
        serve(claim(&p).unwrap(), move || tx.send(()).is_ok());
        assert!(ask_running_copy_to_show(&p));
        rx.recv_timeout(Duration::from_secs(2))
            .expect("first copy was asked to show");
        assert!(ask_running_copy_to_show(&p), "works more than once");
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn a_live_copy_is_never_taken_over() {
        let p = sock("live");
        let _first = claim(&p).unwrap();
        let e = claim(&p).err().unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::AddrInUse);
    }

    #[test]
    fn two_copies_starting_at_once_over_a_leftover_socket_dont_both_run() {
        let p = sock("race");
        drop(claim(&p).unwrap()); // a crashed copy's file
        let won: Vec<bool> = (0..8)
            .map(|_| {
                let p = p.clone();
                std::thread::spawn(move || claim(&p).ok())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .map(|c| {
                let ok = c.is_some();
                std::mem::forget(c); // keep the winner's lock while the others try
                ok
            })
            .collect();
        assert_eq!(won.iter().filter(|w| **w).count(), 1, "{won:?}");
    }

    #[test]
    fn a_shared_folder_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let p = sock("shared");
        let dir = p.parent().unwrap();
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        let e = claim(&p).err().unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_file_left_by_a_crashed_copy_is_cleared() {
        let p = sock("stale");
        drop(claim(&p).unwrap()); // the listener goes, the file stays
        assert!(p.exists());
        assert!(!ask_running_copy_to_show(&p));
        let (tx, rx) = mpsc::channel();
        serve(claim(&p).unwrap(), move || tx.send(()).is_ok());
        assert!(ask_running_copy_to_show(&p));
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn the_socket_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let p = sock("perm");
        let _l = claim(&p).unwrap();
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn a_shared_runtime_folder_or_a_long_path_is_skipped() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir();
        // A private runtime folder comes first.
        let own = sock("rt-own");
        let own = own.parent().unwrap();
        std::fs::create_dir_all(own).unwrap();
        std::fs::set_permissions(own, std::fs::Permissions::from_mode(0o700)).unwrap();
        let p = paths_in(Some(own.into()), Some("/home/x".into()), tmp.clone());
        assert_eq!(p[0], own.join("lantern-link.sock"));
        assert_eq!(
            p[1],
            PathBuf::from("/home/x/.cache/lantern-link/lantern-link.sock")
        );
        assert_eq!(p.len(), 3);
        // A shared one (like /tmp) is left out.
        let shared = sock("rt-shared");
        let shared = shared.parent().unwrap();
        std::fs::create_dir_all(shared).unwrap();
        std::fs::set_permissions(shared, std::fs::Permissions::from_mode(0o777)).unwrap();
        let p = paths_in(Some(shared.into()), Some("/home/x".into()), tmp.clone());
        assert_eq!(
            p[0],
            PathBuf::from("/home/x/.cache/lantern-link/lantern-link.sock")
        );
        // A home folder too deep for a socket path is left out too.
        let deep = format!("/home/{}", "d".repeat(120));
        let p = paths_in(None, Some(deep.into()), tmp.clone());
        assert_eq!(p.len(), 1);
        assert!(p[0].starts_with(&tmp));
        // With no place that fits, all are kept (one may still work).
        let deep_tmp = PathBuf::from(format!("/{}", "t".repeat(120)));
        let p = paths_in(None, Some(format!("/{}", "h".repeat(120)).into()), deep_tmp);
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn junk_requests_are_ignored() {
        let p = sock("junk");
        let (tx, rx) = mpsc::channel();
        serve(claim(&p).unwrap(), move || tx.send(()).is_ok());
        let mut s = UnixStream::connect(&p).unwrap();
        s.write_all(b"rm -rf /\n").unwrap();
        drop(s);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }
}
