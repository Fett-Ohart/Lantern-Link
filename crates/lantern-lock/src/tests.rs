// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
use super::*;
use lantern_link::lock::check::pair_and_talk;

fn ids(a: &NoiseLock, b: &NoiseLock) -> (LinkId, LinkId) {
    (
        LinkId::from_key(&a.public_key()),
        LinkId::from_key(&b.public_key()),
    )
}

#[test]
fn the_real_lock_pairs_and_talks() {
    let (a, b) = (
        NoiseLock::generate().unwrap(),
        NoiseLock::generate().unwrap(),
    );
    assert!(a.real());
    pair_and_talk(&a, &b);
    pair_and_talk(&b, &a);
}

#[test]
fn a_saved_secret_gives_the_same_key() {
    let a = NoiseLock::generate().unwrap();
    let again = NoiseLock::from_secret(a.secret()).unwrap();
    assert_eq!(a.public_key(), again.public_key());
    assert_ne!(a.public_key(), NoiseLock::generate().unwrap().public_key());
    assert!(
        !format!("{a:?}").contains(&format!("{:?}", a.secret())),
        "the secret is never printed"
    );
}

#[test]
fn messages_from_the_wire_are_tiny_and_never_hold_the_code() {
    let (a, b) = (
        NoiseLock::generate().unwrap(),
        NoiseLock::generate().unwrap(),
    );
    let (ia, ib) = ids(&a, &b);
    let (_pa, first) = a.pair_as_shower("314159", ia, ib).unwrap();
    assert_eq!(first.len(), SPAKE_LEN);
    let (_pb, proof) = b.pair_as_typer("314159", ib, ia, &first).unwrap();
    for m in [&first, &proof] {
        assert!(
            !m.windows(6).any(|w| w == b"314159"),
            "the code itself is never sent"
        );
    }
}

#[test]
fn junk_and_a_third_pc_get_nowhere() {
    let (a, b, c) = (
        NoiseLock::generate().unwrap(),
        NoiseLock::generate().unwrap(),
        NoiseLock::generate().unwrap(),
    );
    let (ia, ib) = ids(&a, &b);
    let ic = LinkId::from_key(&c.public_key());
    // Junk instead of a first message or a proof.
    assert!(b.pair_as_typer("111111", ib, ia, &[7; 5]).is_err());
    let (mut pa, first) = a.pair_as_shower("111111", ia, ib).unwrap();
    assert_eq!(pa.read(&[1, 2, 3]).err(), Some(LockError::Bad));
    // A third PC that knows the code but claims to be B: its key doesn't
    // give B's id, so A refuses it at the end.
    let (mut pc, proof) = c.pair_as_typer("111111", ib, ia, &first).unwrap();
    let answer = pa.read(&proof).unwrap().unwrap();
    let last = pc.read(&answer).unwrap().unwrap();
    assert_eq!(pa.read(&last).err(), Some(LockError::Bad));
    assert!(pa.their_key().is_none());
    // A session from C that claims to be A.
    let (_hs, hi) = c.session_start(ia, ib, &b.public_key(), 1).unwrap();
    assert!(b.session_answer(ib, ia, &hi).is_err());
    // A session with C's real id goes through the lock (the transport then
    // refuses it because C isn't paired).
    let (_hs, hi) = c.session_start(ic, ib, &b.public_key(), 1).unwrap();
    let ans = b.session_answer(ib, ic, &hi).unwrap();
    assert_eq!(ans.their_key, c.public_key());
}

/// A junk answer or junk last message, from anyone on the network, is
/// refused but doesn't end the real pairing: the real message that comes
/// after it still finishes it, on both sides.
#[test]
fn junk_mid_pairing_doesnt_end_the_real_one() {
    let (a, b) = (
        NoiseLock::generate().unwrap(),
        NoiseLock::generate().unwrap(),
    );
    let (ia, ib) = ids(&a, &b);
    let (mut pa, first) = a.pair_as_shower("271828", ia, ib).unwrap();
    let (mut pb, proof) = b.pair_as_typer("271828", ib, ia, &first).unwrap();
    let answer = pa.read(&proof).unwrap().unwrap();
    // Junk instead of the answer, then the real answer.
    assert_eq!(pb.read(&[0u8; 80]).err(), Some(LockError::Bad));
    assert_eq!(
        pb.read(&answer[..answer.len() - 1]).err(),
        Some(LockError::Bad)
    );
    let last = pb.read(&answer).unwrap().unwrap();
    // Junk instead of the last message, then the real one.
    assert_eq!(pa.read(&[0u8; 64]).err(), Some(LockError::Bad));
    assert_eq!(pa.read(&last).unwrap(), None);
    assert_eq!(pa.their_key(), Some(b.public_key()));
    assert_eq!(pb.their_key(), Some(a.public_key()));
    // Once done, nothing more is taken.
    assert_eq!(pa.read(&last).err(), Some(LockError::Bad));
}

#[test]
fn a_session_meant_for_another_pc_cant_be_read() {
    let (a, b, c) = (
        NoiseLock::generate().unwrap(),
        NoiseLock::generate().unwrap(),
        NoiseLock::generate().unwrap(),
    );
    let (ia, ib) = ids(&a, &b);
    let ic = LinkId::from_key(&c.public_key());
    let (_hs, hi) = a.session_start(ia, ib, &b.public_key(), 5).unwrap();
    assert!(c.session_answer(ic, ia, &hi).is_err());
}

#[test]
fn sealed_packets_from_another_session_are_refused() {
    let (a, b) = (
        NoiseLock::generate().unwrap(),
        NoiseLock::generate().unwrap(),
    );
    let (ia, ib) = ids(&a, &b);
    let (h1, m1) = a.session_start(ia, ib, &b.public_key(), 1).unwrap();
    let ans1 = b.session_answer(ib, ia, &m1).unwrap();
    let mut s1 = h1.finish(&ans1.reply).unwrap();
    let (h2, m2) = a.session_start(ia, ib, &b.public_key(), 2).unwrap();
    let ans2 = b.session_answer(ib, ia, &m2).unwrap();
    let _s2 = h2.finish(&ans2.reply).unwrap();
    let mut b2 = ans2.sealer;
    let old = s1.seal(9, b"h", b"old session").unwrap();
    assert!(b2.open(9, b"h", &old).is_none());
    // A reply for one handshake doesn't finish another.
    let (h3, _m3) = a.session_start(ia, ib, &b.public_key(), 3).unwrap();
    assert!(h3.finish(&ans2.reply).is_err());
}

#[test]
fn the_key_file_is_private_and_kept() {
    let dir = std::env::temp_dir().join(format!("lantern-lock-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("link.key");
    let a = key_file::load_or_make(&path).unwrap();
    let b = key_file::load_or_make(&path).unwrap();
    assert_eq!(a.public_key(), b.public_key(), "the same key every start");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        key_file::load_or_make(&path).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600,
            "made private again"
        );
    }
    std::fs::write(&path, b"lantern-link key v1\nshort").unwrap();
    assert!(
        key_file::load_or_make(&path).is_err(),
        "a damaged key is never replaced quietly"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_new_key_only_ever_replaces_a_damaged_one() {
    let dir = std::env::temp_dir().join(format!("lantern-lock-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("link.key");
    assert!(
        !key_file::is_damaged(&path),
        "a missing key isn't a damaged one"
    );
    assert!(key_file::replace_damaged(&path).is_err());
    assert!(!path.exists(), "asking makes no key");
    let old = key_file::load_or_make(&path).unwrap();
    assert!(!key_file::is_damaged(&path));
    assert!(
        key_file::replace_damaged(&path).is_err(),
        "a key that works stays"
    );
    assert_eq!(
        key_file::load_or_make(&path).unwrap().public_key(),
        old.public_key()
    );
    for bad in [&b""[..], b"lantern-link key v1\nshort", b"nonsense"] {
        std::fs::write(&path, bad).unwrap();
        assert!(key_file::is_damaged(&path));
        key_file::replace_damaged(&path).unwrap();
        assert!(!key_file::is_damaged(&path));
        assert_ne!(
            key_file::load_or_make(&path).unwrap().public_key(),
            old.public_key()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "nothing left beside it"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_key_that_couldnt_be_saved_leaves_nothing_behind() {
    let dir = std::env::temp_dir().join(format!("lantern-lock-fail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Something that can't be replaced (a folder) where the key belongs:
    // the last step of saving fails.
    let path = dir.join("link.key");
    std::fs::create_dir_all(path.join("in-the-way")).unwrap();
    let lock = NoiseLock::generate().unwrap();
    assert!(key_file::save(&path, &lock).is_err());
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        left,
        vec![std::ffi::OsString::from("link.key")],
        "no half-saved copy of the secret is left"
    );
    // A good save swaps the whole key in, private, with nothing beside it.
    std::fs::remove_dir_all(&path).unwrap();
    key_file::save(&path, &lock).unwrap();
    assert_eq!(
        key_file::load_or_make(&path).unwrap().public_key(),
        lock.public_key()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

use lantern_link::link_api::{LinkTransport, PeerState, contract, demo_block, now_us};
use lantern_link::link_udp::UdpLink;

fn noise_link(name: &str) -> UdpLink {
    UdpLink::with_lock(
        name,
        "127.0.0.1:0",
        Box::new(NoiseLock::generate().unwrap()),
    )
    .unwrap()
}

#[test]
fn two_copies_with_the_real_lock_pass_the_shared_link_checks() {
    let mut a = noise_link("This PC");
    let mut b = noise_link("Streaming PC");
    assert!(a.lock_is_real());
    contract::check_all(&mut a, &mut b);
}

#[test]
fn the_real_lock_refuses_a_pretend_copy() {
    // A copy with the pretend lock (like an old test app) can find this
    // one but never pair with it, even with the right code.
    let mut a = noise_link("This PC");
    let mut b = UdpLink::new("Pretend", "127.0.0.1:0").unwrap();
    contract::find_each_other(&mut a, &mut b);
    let (ai, bi) = (a.id(), b.id());
    let code = a.start_pairing(bi).unwrap();
    assert!(contract::settle(&mut a, &mut b, |_, b| b
        .peer(ai)
        .unwrap()
        .state
        == PeerState::WaitingForCode));
    let _ = b.enter_code(ai, &code);
    contract::pump(&mut a, &mut b, 300);
    assert_ne!(a.peer(bi).unwrap().state, PeerState::Paired);
    assert_ne!(b.peer(ai).unwrap().state, PeerState::Paired);
    assert!(a.send(bi, &demo_block(0, now_us())).is_err());
}

#[test]
fn a_saved_key_and_pairing_reconnect_with_the_real_lock() {
    let dir = std::env::temp_dir().join(format!("lantern-lock-relink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("link.key");
    let mut a = UdpLink::with_lock(
        "This PC",
        "127.0.0.1:0",
        Box::new(key_file::load_or_make(&path).unwrap()),
    )
    .unwrap();
    let mut b = noise_link("Streaming PC");
    contract::find_each_other(&mut a, &mut b);
    contract::pair_with_code(&mut a, &mut b);
    let saved = a.pairings();
    let ai = a.id();
    drop(a);
    let mut a = UdpLink::with_lock(
        "This PC",
        "127.0.0.1:0",
        Box::new(key_file::load_or_make(&path).unwrap()),
    )
    .unwrap();
    assert_eq!(a.id(), ai);
    a.remember(saved[0].0, saved[0].1, &saved[0].2, &b.address())
        .unwrap();
    let bi = b.id();
    assert!(contract::settle(&mut a, &mut b, |a, _| a
        .peer(bi)
        .unwrap()
        .state
        == PeerState::Paired));
    contract::sound_arrives_exactly(&mut a, &mut b, 40);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A Link packet as it travels: header, the sender's id, then the body.
fn raw_packet(id: LinkId, kind: u8, body: &[u8]) -> Vec<u8> {
    let mut v = b"LLNK".to_vec();
    v.push(2);
    v.push(kind);
    v.extend_from_slice(&id.0);
    v.extend_from_slice(body);
    v
}

/// Kind number of a session start on the wire.
const SESSION_INIT: u8 = 13;

/// Two copies with the real lock, paired; then `a` starts over with its
/// saved key and pairing and starts the session itself. Returns both, and
/// `b`'s secret key (to make old session starts as `b` would have).
fn paired_then_restarted() -> (UdpLink, UdpLink, [u8; KEY_LEN]) {
    let la = NoiseLock::generate().unwrap();
    let lb = NoiseLock::generate().unwrap();
    let (sa, sb) = (*la.secret(), *lb.secret());
    let mut a = UdpLink::with_lock("This PC", "127.0.0.1:0", Box::new(la)).unwrap();
    let mut b = UdpLink::with_lock("Streaming PC", "127.0.0.1:0", Box::new(lb)).unwrap();
    contract::find_each_other(&mut a, &mut b);
    contract::pair_with_code(&mut a, &mut b);
    let saved = a.pairings();
    drop(a);
    let mut a = UdpLink::with_lock(
        "This PC",
        "127.0.0.1:0",
        Box::new(NoiseLock::from_secret(&sa).unwrap()),
    )
    .unwrap();
    a.remember(saved[0].0, saved[0].1, &saved[0].2, &b.address())
        .unwrap();
    let bi = b.id();
    assert!(
        contract::settle(&mut a, &mut b, |a, _| a.peer(bi).unwrap().state
            == PeerState::Paired),
        "back in touch"
    );
    (a, b, sb)
}

/// An old session start, recorded and played back from another address,
/// doesn't take over a working session: the address stays and sound
/// keeps coming.
#[test]
fn a_replayed_session_start_doesnt_break_a_working_session() {
    let (mut a, mut b, sb) = paired_then_restarted();
    let (ai, bi) = (a.id(), b.id());
    contract::sound_arrives_exactly(&mut b, &mut a, 40);
    let b_addr = a.peer_addr(bi).unwrap();
    let a_key = b.pairings()[0].1;
    let (_hs, old) = NoiseLock::from_secret(&sb)
        .unwrap()
        .session_start(bi, ai, &a_key, 1)
        .unwrap();
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.send_to(&raw_packet(bi, SESSION_INIT, &old), a.address())
        .unwrap();
    contract::pump(&mut a, &mut b, 300);
    assert_eq!(a.peer_addr(bi), Some(b_addr), "the address didn't move");
    contract::sound_arrives_exactly(&mut b, &mut a, 40);
}

/// If an old start does get in (here while `b` was quiet for a moment), the
/// broken session goes quiet, both PCs start a new one, and the real
/// address and the sound come back on their own.
#[test]
fn a_broken_session_mends_itself() {
    let (mut a, mut b, sb) = paired_then_restarted();
    let (ai, bi) = (a.id(), b.id());
    let b_addr = a.peer_addr(bi).unwrap();
    let a_key = b.pairings()[0].1;
    // b says nothing for over a second.
    let quiet = std::time::Instant::now();
    while quiet.elapsed() < std::time::Duration::from_millis(1300) {
        a.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let (_hs, old) = NoiseLock::from_secret(&sb)
        .unwrap()
        .session_start(bi, ai, &a_key, 1)
        .unwrap();
    let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    raw.send_to(&raw_packet(bi, SESSION_INIT, &old), a.address())
        .unwrap();
    contract::pump(&mut a, &mut b, 200);
    assert_eq!(
        a.peer_addr(bi),
        Some(raw.local_addr().unwrap()),
        "the old start got in"
    );
    let start = std::time::Instant::now();
    let mut mended = false;
    while start.elapsed() < std::time::Duration::from_secs(10) {
        a.poll();
        b.poll();
        if a.peer_addr(bi) == Some(b_addr) && a.pairings().len() == 1 && b.pairings().len() == 1 {
            mended = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(mended, "back at the real address within 10 s");
    assert_eq!(a.peer(bi).unwrap().state, PeerState::Paired);
    contract::sound_arrives_exactly(&mut b, &mut a, 40);
}

/// A stream of junk session starts claiming to be `a`, from another
/// address, doesn't keep the real session from starting.
#[test]
fn junk_session_starts_dont_block_the_real_one() {
    let la = NoiseLock::generate().unwrap();
    let sa = *la.secret();
    let mut a = UdpLink::with_lock("This PC", "127.0.0.1:0", Box::new(la)).unwrap();
    let mut b = noise_link("Streaming PC");
    contract::find_each_other(&mut a, &mut b);
    contract::pair_with_code(&mut a, &mut b);
    let saved = a.pairings();
    let ai = a.id();
    let bi = b.id();
    drop(a);
    let target = b.address();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flooding = stop.clone();
    let th = std::thread::spawn(move || {
        let raw = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let junk = raw_packet(ai, SESSION_INIT, &[0u8; 96]);
        while !flooding.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = raw.send_to(&junk, &target);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    let mut a = UdpLink::with_lock(
        "This PC",
        "127.0.0.1:0",
        Box::new(NoiseLock::from_secret(&sa).unwrap()),
    )
    .unwrap();
    a.remember(saved[0].0, saved[0].1, &saved[0].2, &b.address())
        .unwrap();
    let start = std::time::Instant::now();
    let mut paired = false;
    while start.elapsed() < std::time::Duration::from_secs(6) {
        a.poll();
        b.poll();
        if a.peer(bi).unwrap().state == PeerState::Paired {
            paired = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    th.join().unwrap();
    assert!(paired, "the real session started during the junk");
    assert!(b.totals().refused > 0, "the junk was refused");
}
