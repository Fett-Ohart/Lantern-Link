// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! The key file: this install's secret key, readable by the user only.
//!
//! Losing it only means pairing the PCs again; copying it lets someone
//! pretend to be this PC, so it never goes in logs, bug reports or backups.

use crate::NoiseLock;
use lantern_link::lock::KEY_LEN;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

const MAGIC: &[u8] = b"lantern-link key v1\n";

/// Read the key at `path`, or make one and save it there if there isn't
/// one yet. A damaged file is an error, never silently replaced, because a
/// new key would undo every pairing.
pub fn load_or_make(path: &Path) -> io::Result<NoiseLock> {
    match fs::read(path) {
        Ok(mut data) => {
            let damaged =
                || io::Error::new(io::ErrorKind::InvalidData, "the Link key file is damaged");
            let made = keep_private(path).and_then(|_| {
                let mut secret = data
                    .strip_prefix(MAGIC)
                    .and_then(|k| <[u8; KEY_LEN]>::try_from(k).ok())
                    .ok_or_else(damaged)?;
                let lock = NoiseLock::from_secret(&secret).map_err(|_| damaged());
                wipe(&mut secret);
                lock
            });
            wipe(&mut data);
            made
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let lock =
                NoiseLock::generate().map_err(|_| io::Error::other("couldn't make a Link key"))?;
            save(path, &lock)?;
            Ok(lock)
        }
        Err(e) => Err(e),
    }
}

/// Whether there's a key file at `path` that can be read but isn't a whole
/// key. False when it's fine, missing, or can't be opened.
pub fn is_damaged(path: &Path) -> bool {
    path.exists() && load_or_make(path).is_err_and(|e| e.kind() == io::ErrorKind::InvalidData)
}

/// Put a new key in place of a damaged one. Only for when the person asked
/// for it: every PC paired before has to be paired again. A key that works
/// is never replaced.
pub fn replace_damaged(path: &Path) -> io::Result<()> {
    if !is_damaged(path) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the Link key isn't damaged",
        ));
    }
    let lock = NoiseLock::generate().map_err(|_| io::Error::other("couldn't make a Link key"))?;
    save(path, &lock)
}

/// Save the key, readable by the user only. Writes a new private file next
/// to it and swaps it in, so a crash or a full disk never leaves half a key
/// where the key belongs. If saving fails, the new file is removed again,
/// so no copy of the secret is left lying around.
pub fn save(path: &Path, lock: &NoiseLock) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("new");
    let _ = fs::remove_file(&tmp);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    let mut data = MAGIC.to_vec();
    data.extend_from_slice(lock.secret());
    let written = f.write_all(&data).and_then(|_| f.sync_all());
    wipe(&mut data);
    drop(f);
    let done = written
        .and_then(|_| keep_private(&tmp))
        .and_then(|_| fs::rename(&tmp, path));
    match done {
        Ok(()) => {
            // Make the swap itself last through a power cut.
            #[cfg(unix)]
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                let _ = fs::File::open(dir).and_then(|d| d.sync_all());
            }
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Make sure only the user can read the key file.
fn keep_private(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path)?.permissions().mode();
        if mode & 0o077 != 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Overwrite a copy of the secret, in a way the compiler can't skip.
fn wipe(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        // SAFETY: a plain write to a byte we own.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
}
