// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
use super::*;
use lantern_link::lock::check::pair_and_talk;

fn ids(a: &NoiseLock, b: &NoiseLock) -> (LinkId, LinkId) {
    (LinkId::from_key(&a.public_key()), LinkId::from_key(&b.public_key()))
}

#[test]
fn the_real_lock_pairs_and_talks() {
    let (a, b) = (NoiseLock::generate().unwrap(), NoiseLock::generate().unwrap());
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
    assert!(!format!("{a:?}").contains(&format!("{:?}", a.secret())), "the secret is never printed");
}

#[test]
fn messages_from_the_wire_are_tiny_and_never_hold_the_code() {
    let (a, b) = (NoiseLock::generate().unwrap(), NoiseLock::generate().unwrap());
    let (ia, ib) = ids(&a, &b);
    let (_pa, first) = a.pair_as_shower("314159", ia, ib).unwrap();
    assert_eq!(first.len(), SPAKE_LEN);
    let (_pb, proof) = b.pair_as_typer("314159", ib, ia, &first).unwrap();
    for m in [&first, &proof] {
        assert!(!m.windows(6).any(|w| w == b"314159"), "the code itself is never sent");
    }
}

#[test]
fn junk_and_a_third_pc_get_nowhere() {
    let (a, b, c) = (NoiseLock::generate().unwrap(), NoiseLock::generate().unwrap(), NoiseLock::generate().unwrap());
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

#[test]
fn a_session_meant_for_another_pc_cant_be_read() {
    let (a, b, c) = (NoiseLock::generate().unwrap(), NoiseLock::generate().unwrap(), NoiseLock::generate().unwrap());
    let (ia, ib) = ids(&a, &b);
    let ic = LinkId::from_key(&c.public_key());
    let (_hs, hi) = a.session_start(ia, ib, &b.public_key(), 5).unwrap();
    assert!(c.session_answer(ic, ia, &hi).is_err());
}

#[test]
fn sealed_packets_from_another_session_are_refused() {
    let (a, b) = (NoiseLock::generate().unwrap(), NoiseLock::generate().unwrap());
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
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        key_file::load_or_make(&path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "made private again");
    }
    std::fs::write(&path, b"lantern-link key v1\nshort").unwrap();
    assert!(key_file::load_or_make(&path).is_err(), "a damaged key is never replaced quietly");
    std::fs::remove_dir_all(&dir).unwrap();
}

use lantern_link::link_api::{LinkTransport, PeerState, contract, demo_block, now_us};
use lantern_link::link_udp::UdpLink;

fn noise_link(name: &str) -> UdpLink {
    UdpLink::with_lock(name, "127.0.0.1:0", Box::new(NoiseLock::generate().unwrap())).unwrap()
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
    assert!(contract::settle(&mut a, &mut b, |_, b| b.peer(ai).unwrap().state == PeerState::WaitingForCode));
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
    let mut a = UdpLink::with_lock("This PC", "127.0.0.1:0", Box::new(key_file::load_or_make(&path).unwrap())).unwrap();
    let mut b = noise_link("Streaming PC");
    contract::find_each_other(&mut a, &mut b);
    contract::pair_with_code(&mut a, &mut b);
    let saved = a.pairings();
    let ai = a.id();
    drop(a);
    let mut a = UdpLink::with_lock("This PC", "127.0.0.1:0", Box::new(key_file::load_or_make(&path).unwrap())).unwrap();
    assert_eq!(a.id(), ai);
    a.remember(saved[0].0, saved[0].1, &saved[0].2, &b.address()).unwrap();
    let bi = b.id();
    assert!(contract::settle(&mut a, &mut b, |a, _| a.peer(bi).unwrap().state == PeerState::Paired));
    contract::sound_arrives_exactly(&mut a, &mut b, 40);
    std::fs::remove_dir_all(&dir).unwrap();
}
