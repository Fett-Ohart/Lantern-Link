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
//! folder (`$XDG_RUNTIME_DIR/lantern-link.sock`), readable only by them.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the socket lives. LANTERN_LINK_INSTANCE_SOCKET overrides it (the tests
/// and the self-test use their own so they never touch a real running copy).
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("LANTERN_LINK_INSTANCE_SOCKET") {
        return PathBuf::from(p);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            // No runtime folder (rare): a folder of the person's own, not /tmp,
            // where someone else could make the folder first.
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            home.join(".cache").join("lantern-link")
        });
    dir.join("lantern-link.sock")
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
pub fn claim(path: &Path) -> std::io::Result<UnixListener> {
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "another copy is running",
            ));
        }
        std::fs::remove_file(path)?;
    }
    if let Some(dir) = path.parent()
        && !dir.exists()
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let l = UnixListener::bind(path)?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(l)
}

/// Answer other copies until the app exits. Calls `on_show` for each
/// "show" request; anything else is ignored.
pub fn serve(listener: UnixListener, on_show: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            let ok = BufReader::new(&conn).read_line(&mut line).is_ok();
            if ok && line.trim() == "show" {
                on_show();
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
        serve(claim(&p).unwrap(), move || tx.send(()).unwrap());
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
        let e = claim(&p).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AddrInUse);
    }

    #[test]
    fn a_file_left_by_a_crashed_copy_is_cleared() {
        let p = sock("stale");
        drop(claim(&p).unwrap()); // the listener goes, the file stays
        assert!(p.exists());
        assert!(!ask_running_copy_to_show(&p));
        let (tx, rx) = mpsc::channel();
        serve(claim(&p).unwrap(), move || tx.send(()).unwrap());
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
    fn junk_requests_are_ignored() {
        let p = sock("junk");
        let (tx, rx) = mpsc::channel();
        serve(claim(&p).unwrap(), move || tx.send(()).unwrap());
        let mut s = UnixStream::connect(&p).unwrap();
        s.write_all(b"rm -rf /\n").unwrap();
        drop(s);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }
}
