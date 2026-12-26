// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! The lock: where Lantern Link's cryptography plugs in.
//!
//! This crate stays plain Rust with no outside libraries, and we never
//! write our own cryptography. So the transport only moves opaque lock
//! messages around, and a [`Lock`] does the real work:
//!
//! - the real one, `lantern_lock::NoiseLock` (crates/lantern-lock), uses
//!   SPAKE2 for the six-digit code and Noise for keys and sealing, from
//!   copied, well-known libraries;
//! - [`PretendLock`] here follows exactly the same steps with plain
//!   checksums, for this crate's own tests only (the Link test app and
//!   Lantern Audio use the real one). It keeps nothing secret, so
//!   [`Lock::real`] is false and Lantern Audio never sends real sound
//!   through it.
//!
//! Pairing (the PC showing the code is A, the PC where it's typed is B):
//! 1. A: [`Lock::pair_as_shower`] gives a first message, sent with the ask.
//! 2. B: [`Lock::pair_as_typer`] with the typed code and that message gives
//!    the proof to send.
//! 3. A: reading the proof either says the code was wrong, or gives an
//!    answer to send (A's key, which only someone with the code can read).
//! 4. B: reading the answer gives the last message and A's key.
//! 5. A: reading the last message gives B's key.
//!
//! After that every session (each time the two copies meet) starts with a
//! two-message handshake locked to those saved keys, and every packet is
//! sealed with the session's keys.

use crate::link_api::LinkId;

/// Length of a public key.
pub const KEY_LEN: usize = 32;

/// Why a lock message wasn't accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockError {
    /// The code typed on the other PC wasn't the one shown here.
    WrongCode,
    /// Not a message this step can take (junk, tampering or a replay).
    Bad,
}

/// One pairing attempt on one PC.
pub trait Pairing: Send {
    /// Read the other PC's next message. Gives the message to send back,
    /// if there is one.
    fn read(&mut self, msg: &[u8]) -> Result<Option<Vec<u8>>, LockError>;

    /// The other PC's public key, once this side has proof that the other
    /// PC knew the code.
    fn their_key(&self) -> Option<[u8; KEY_LEN]>;
}

/// What the PC answering a session handshake gets.
pub struct SessionAnswer {
    /// The other PC's public key (check it's the paired one before sending
    /// the reply).
    pub their_key: [u8; KEY_LEN],
    /// The time the other PC put in its message, so an old message played
    /// back by someone else isn't taken as a new session.
    pub stamp: u64,
    /// The reply to send.
    pub reply: Vec<u8>,
    /// The session's sealer.
    pub sealer: Box<dyn Sealer>,
}

/// A session handshake started on this PC, waiting for the reply.
pub trait Handshake: Send {
    /// Read the reply; gives the session's sealer.
    fn finish(self: Box<Self>, reply: &[u8]) -> Result<Box<dyn Sealer>, LockError>;
}

/// Seals and opens packets for one session. Every packet carries its own
/// counter (packets can arrive out of order or not at all); the transport
/// never uses a counter twice and drops repeats.
pub trait Sealer: Send {
    /// Seal `plain`; `header` is checked but not hidden.
    fn seal(&mut self, counter: u64, header: &[u8], plain: &[u8]) -> Option<Vec<u8>>;
    /// Open a sealed packet; None if it isn't genuine.
    fn open(&mut self, counter: u64, header: &[u8], sealed: &[u8]) -> Option<Vec<u8>>;
}

/// A lock: this install's key, and the steps above.
pub trait Lock: Send {
    /// True for a lock that really keeps sound private. Only then may real
    /// sound be sent.
    fn real(&self) -> bool;

    /// This install's public key.
    fn public_key(&self) -> [u8; KEY_LEN];

    /// Step 1, on the PC showing `code`.
    fn pair_as_shower(
        &self,
        code: &str,
        me: LinkId,
        them: LinkId,
    ) -> Result<(Box<dyn Pairing>, Vec<u8>), LockError>;

    /// Step 2, on the PC where `code` was typed, with the shower's first
    /// message.
    fn pair_as_typer(
        &self,
        code: &str,
        me: LinkId,
        them: LinkId,
        first: &[u8],
    ) -> Result<(Box<dyn Pairing>, Vec<u8>), LockError>;

    /// Start a session with a paired PC. `stamp` should grow every time.
    fn session_start(
        &self,
        me: LinkId,
        them: LinkId,
        their_key: &[u8; KEY_LEN],
        stamp: u64,
    ) -> Result<(Box<dyn Handshake>, Vec<u8>), LockError>;

    /// Answer a session handshake from `them`.
    fn session_answer(
        &self,
        me: LinkId,
        them: LinkId,
        msg: &[u8],
    ) -> Result<SessionAnswer, LockError>;
}

impl LinkId {
    /// The id that goes with a public key: its first 16 bytes. Another PC
    /// can only use an id by proving it holds the key.
    pub fn from_key(key: &[u8; KEY_LEN]) -> LinkId {
        let mut id = [0u8; 16];
        id.copy_from_slice(&key[..16]);
        LinkId(id)
    }
}

/// Drops packets seen before, and packets too far behind the newest one.
#[derive(Debug, Clone)]
pub struct ReplayWindow {
    newest: Option<u64>,
    /// One bit for each of the last [`ReplayWindow::SPAN`] counters, at
    /// `counter % SPAN`: set when that packet was seen.
    seen: [u64; WORDS],
}

const WORDS: usize = 64;

impl Default for ReplayWindow {
    fn default() -> ReplayWindow {
        ReplayWindow {
            newest: None,
            seen: [0; WORDS],
        }
    }
}

impl ReplayWindow {
    /// How far behind the newest packet a packet may still arrive. Wide
    /// enough that a sound packet overtaken by a burst of video packets is
    /// still taken.
    pub const SPAN: u64 = 64 * WORDS as u64;

    /// True (and remembered) if `counter` is new.
    pub fn accept(&mut self, counter: u64) -> bool {
        let (word, bit) = ((counter % Self::SPAN / 64) as usize, 1u64 << (counter % 64));
        match self.newest {
            Some(n) if counter <= n => {
                if n - counter >= Self::SPAN || self.seen[word] & bit != 0 {
                    return false;
                }
            }
            newest => {
                // The places of the counters skipped over are free again.
                match newest {
                    Some(n) if counter - n < Self::SPAN => {
                        for c in n + 1..counter {
                            self.seen[(c % Self::SPAN / 64) as usize] &= !(1 << (c % 64));
                        }
                    }
                    _ => self.seen = [0; WORDS],
                }
                self.newest = Some(counter);
            }
        }
        self.seen[word] |= bit;
        true
    }
}

// ---- The pretend lock -------------------------------------------------

/// A lock with the same steps as the real one but no secrets at all: plain
/// checksums instead of cryptography. For this crate's own tests only; the
/// Link test app and Lantern Audio use the real lock. Anyone on the network
/// could read or fake what it protects.
pub struct PretendLock {
    key: [u8; KEY_LEN],
}

impl PretendLock {
    pub fn new() -> PretendLock {
        PretendLock {
            key: crate::link_api::random_bytes(),
        }
    }

    /// The same pretend PC again (a test of a copy starting over).
    pub fn with_key(key: [u8; KEY_LEN]) -> PretendLock {
        PretendLock { key }
    }
}

impl Default for PretendLock {
    fn default() -> Self {
        Self::new()
    }
}

fn sum(parts: &[&[u8]]) -> [u8; 8] {
    let mut d = Vec::new();
    for p in parts {
        d.extend_from_slice(&(p.len() as u32).to_le_bytes());
        d.extend_from_slice(p);
    }
    crate::link_api::fnv(&d).to_le_bytes()
}

enum PretendStep {
    /// A: waiting for the proof.
    Shower {
        code: String,
        an: [u8; 8],
        a: LinkId,
        b: LinkId,
    },
    /// B: waiting for the answer.
    Typer {
        code: String,
        an: [u8; 8],
        bn: [u8; 8],
    },
    /// A: waiting for the last message.
    Confirm {
        check: [u8; 8],
        theirs: [u8; KEY_LEN],
    },
    Done,
}

struct PretendPairing {
    mine: [u8; KEY_LEN],
    step: PretendStep,
    theirs: Option<[u8; KEY_LEN]>,
}

impl Pairing for PretendPairing {
    fn read(&mut self, msg: &[u8]) -> Result<Option<Vec<u8>>, LockError> {
        match std::mem::replace(&mut self.step, PretendStep::Done) {
            PretendStep::Shower { code, an, a, b } => {
                // The proof: B's number (8), a checksum (8), B's key.
                if msg.len() != 8 + 8 + KEY_LEN {
                    self.step = PretendStep::Shower { code, an, a, b };
                    return Err(LockError::Bad);
                }
                let (bn, rest) = msg.split_at(8);
                let (check, key) = rest.split_at(8);
                if check != sum(&[b"proof", code.as_bytes(), &an, bn, &a.0, &b.0, key]) {
                    // Spent, like the real lock: a new try needs a new start.
                    return Err(LockError::WrongCode);
                }
                let theirs: [u8; KEY_LEN] = key.try_into().map_err(|_| LockError::Bad)?;
                self.step = PretendStep::Confirm {
                    check: sum(&[b"last", code.as_bytes(), &an, bn]),
                    theirs,
                };
                let mut out = sum(&[b"answer", code.as_bytes(), &an, bn, &self.mine]).to_vec();
                out.extend_from_slice(&self.mine);
                Ok(Some(out))
            }
            PretendStep::Typer { code, an, bn } => {
                if msg.len() != 8 + KEY_LEN
                    || msg[..8] != sum(&[b"answer", code.as_bytes(), &an, &bn, &msg[8..]])
                {
                    self.step = PretendStep::Typer { code, an, bn };
                    return Err(LockError::Bad);
                }
                self.theirs = Some(msg[8..].try_into().map_err(|_| LockError::Bad)?);
                Ok(Some(sum(&[b"last", code.as_bytes(), &an, &bn]).to_vec()))
            }
            PretendStep::Confirm { check, theirs } => {
                if msg != check {
                    self.step = PretendStep::Confirm { check, theirs };
                    return Err(LockError::Bad);
                }
                self.theirs = Some(theirs);
                Ok(None)
            }
            PretendStep::Done => Err(LockError::Bad),
        }
    }

    fn their_key(&self) -> Option<[u8; KEY_LEN]> {
        self.theirs
    }
}

struct PretendHandshake {
    check: [u8; 8],
}

impl Handshake for PretendHandshake {
    fn finish(self: Box<Self>, reply: &[u8]) -> Result<Box<dyn Sealer>, LockError> {
        if reply != self.check {
            return Err(LockError::Bad);
        }
        Ok(Box::new(PretendSealer))
    }
}

/// Adds a checksum, hides nothing.
struct PretendSealer;

impl Sealer for PretendSealer {
    fn seal(&mut self, counter: u64, header: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
        let mut out = plain.to_vec();
        out.extend_from_slice(&sum(&[b"seal", &counter.to_le_bytes(), header, plain]));
        Some(out)
    }
    fn open(&mut self, counter: u64, header: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
        if sealed.len() < 8 {
            return None;
        }
        let (plain, check) = sealed.split_at(sealed.len() - 8);
        (check == sum(&[b"seal", &counter.to_le_bytes(), header, plain])).then(|| plain.to_vec())
    }
}

impl Lock for PretendLock {
    fn real(&self) -> bool {
        false
    }

    fn public_key(&self) -> [u8; KEY_LEN] {
        self.key
    }

    fn pair_as_shower(
        &self,
        code: &str,
        me: LinkId,
        them: LinkId,
    ) -> Result<(Box<dyn Pairing>, Vec<u8>), LockError> {
        let an: [u8; 8] = crate::link_api::random_bytes();
        let p = PretendPairing {
            mine: self.key,
            step: PretendStep::Shower {
                code: code.into(),
                an,
                a: me,
                b: them,
            },
            theirs: None,
        };
        Ok((Box::new(p), an.to_vec()))
    }

    fn pair_as_typer(
        &self,
        code: &str,
        me: LinkId,
        them: LinkId,
        first: &[u8],
    ) -> Result<(Box<dyn Pairing>, Vec<u8>), LockError> {
        let an: [u8; 8] = first.try_into().map_err(|_| LockError::Bad)?;
        let bn: [u8; 8] = crate::link_api::random_bytes();
        let mut proof = bn.to_vec();
        proof.extend_from_slice(&sum(&[
            b"proof",
            code.as_bytes(),
            &an,
            &bn,
            &them.0,
            &me.0,
            &self.key,
        ]));
        proof.extend_from_slice(&self.key);
        let p = PretendPairing {
            mine: self.key,
            step: PretendStep::Typer {
                code: code.into(),
                an,
                bn,
            },
            theirs: None,
        };
        Ok((Box::new(p), proof))
    }

    fn session_start(
        &self,
        me: LinkId,
        them: LinkId,
        their_key: &[u8; KEY_LEN],
        stamp: u64,
    ) -> Result<(Box<dyn Handshake>, Vec<u8>), LockError> {
        let mut msg = stamp.to_le_bytes().to_vec();
        msg.extend_from_slice(&self.key);
        msg.extend_from_slice(&sum(&[
            b"hi",
            &me.0,
            &them.0,
            &stamp.to_le_bytes(),
            &self.key,
            their_key,
        ]));
        let check = sum(&[b"hi back", &me.0, &them.0, &stamp.to_le_bytes()]);
        Ok((Box::new(PretendHandshake { check }), msg))
    }

    fn session_answer(
        &self,
        me: LinkId,
        them: LinkId,
        msg: &[u8],
    ) -> Result<SessionAnswer, LockError> {
        if msg.len() != 8 + KEY_LEN + 8 {
            return Err(LockError::Bad);
        }
        let stamp = u64::from_le_bytes(msg[..8].try_into().unwrap());
        let their_key: [u8; KEY_LEN] = msg[8..8 + KEY_LEN].try_into().unwrap();
        if msg[8 + KEY_LEN..]
            != sum(&[
                b"hi",
                &them.0,
                &me.0,
                &stamp.to_le_bytes(),
                &their_key,
                &self.key,
            ])
        {
            return Err(LockError::Bad);
        }
        let reply = sum(&[b"hi back", &them.0, &me.0, &stamp.to_le_bytes()]).to_vec();
        Ok(SessionAnswer {
            their_key,
            stamp,
            reply,
            sealer: Box::new(PretendSealer),
        })
    }
}

/// Checks every lock must pass. Used by this crate's tests and by
/// crates/lantern-lock on the real lock; they panic on a failure.
pub mod check {
    use super::*;

    /// Run the whole pairing and a session between two locks. Shared with
    /// crates/lantern-lock, which runs it on the real lock.
    pub fn pair_and_talk(a: &dyn Lock, b: &dyn Lock) {
        let ia = LinkId::from_key(&a.public_key());
        let ib = LinkId::from_key(&b.public_key());
        // A wrong code first.
        let (mut pa, first) = a.pair_as_shower("123456", ia, ib).unwrap();
        let (_pb, proof) = b.pair_as_typer("654321", ib, ia, &first).unwrap();
        assert_eq!(pa.read(&proof).err(), Some(LockError::WrongCode));
        // Then the right one, with a fresh start.
        let (mut pa, first) = a.pair_as_shower("123456", ia, ib).unwrap();
        let (mut pb, proof) = b.pair_as_typer("123456", ib, ia, &first).unwrap();
        let answer = pa.read(&proof).unwrap().expect("an answer");
        assert!(
            pa.their_key().is_none(),
            "A only trusts B after the last message"
        );
        let last = pb.read(&answer).unwrap().expect("a last message");
        assert_eq!(pb.their_key(), Some(a.public_key()));
        assert_eq!(pa.read(&last).unwrap(), None);
        assert_eq!(pa.their_key(), Some(b.public_key()));
        // A session, and packets both ways.
        let (hs, hi) = a.session_start(ia, ib, &b.public_key(), 7).unwrap();
        let ans = b.session_answer(ib, ia, &hi).unwrap();
        assert_eq!(ans.their_key, a.public_key());
        assert_eq!(ans.stamp, 7);
        let mut sb = ans.sealer;
        let mut sa = hs.finish(&ans.reply).unwrap();
        let sealed = sa.seal(1, b"head", b"hello").unwrap();
        assert_eq!(sb.open(1, b"head", &sealed).as_deref(), Some(&b"hello"[..]));
        assert!(
            sb.open(2, b"head", &sealed).is_none(),
            "the counter is checked"
        );
        assert!(
            sb.open(1, b"heap", &sealed).is_none(),
            "the header is checked"
        );
        let back = sb.seal(1, b"h", b"hi").unwrap();
        assert_eq!(sa.open(1, b"h", &back).as_deref(), Some(&b"hi"[..]));
        let mut bent = sealed.clone();
        bent[0] ^= 1;
        assert!(
            sb.open(1, b"head", &bent).is_none(),
            "a changed packet is refused"
        );
        // A handshake made for someone else is refused.
        let ic = LinkId([9; 16]);
        assert!(b.session_answer(ib, ic, &hi).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::check::pair_and_talk;
    use super::*;

    #[test]
    fn the_pretend_lock_takes_the_same_steps() {
        pair_and_talk(&PretendLock::new(), &PretendLock::new());
        assert!(!PretendLock::new().real());
    }

    #[test]
    fn the_replay_window_drops_repeats_and_old_packets() {
        let mut w = ReplayWindow::default();
        assert!(w.accept(5));
        assert!(!w.accept(5));
        assert!(w.accept(7));
        assert!(w.accept(6), "a little out of order is fine");
        assert!(!w.accept(6));
        assert!(w.accept(10_000));
        assert!(!w.accept(10_000 - ReplayWindow::SPAN), "too far behind");
        assert!(w.accept(10_000 - ReplayWindow::SPAN + 1));
        assert!(w.accept(50_000));
        assert!(!w.accept(10_000));
        // The same as simply remembering every counter, for a long run of
        // jumps ahead and back.
        let (mut w, mut all, mut top) = (
            ReplayWindow::default(),
            std::collections::HashSet::new(),
            0u64,
        );
        let mut x = 7u64;
        for i in 0..200_000u64 {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let r = x >> 33;
            let c = match i % 500 {
                0 => top + r % 9000,
                _ if r.is_multiple_of(3) => top + 1 + r % 4,
                _ => top.saturating_sub(r % 5000),
            };
            let new = c + ReplayWindow::SPAN > top && all.insert(c);
            assert_eq!(w.accept(c), new, "{c} with {top} the newest");
            top = top.max(c);
        }
    }
}
