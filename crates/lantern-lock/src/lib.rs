// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! The real lock for Lantern Link.
//!
//! Pairing (A shows the six-digit code, B is where it's typed):
//! 1. A starts SPAKE2 with the code and both ids, and sends its message.
//! 2. B does the same with the typed code, finishes SPAKE2 (giving a shared
//!    key only if both codes were the same) and starts a Noise
//!    `XXpsk0` handshake with that key. B sends its SPAKE2 message and the
//!    first Noise message together.
//! 3. A finishes SPAKE2. If the codes differed, the Noise message can't be
//!    read: wrong code. Otherwise A answers with its key, sealed.
//! 4. B reads A's key and answers with its own.
//! 5. A reads B's key.
//!
//! The code never crosses the network, and someone watching can't test
//! guesses offline: each try at the code costs a whole pairing, and Link
//! stops a pairing after three wrong tries.
//!
//! Sessions use Noise `IK` locked to the saved keys, carrying the starter's
//! clock so an old handshake played back isn't taken as new. Packets are
//! sealed with ChaCha20-Poly1305, each with its own counter.
//!
//! Every Noise message carries a prologue naming both PCs, so a message
//! meant for one pair can't be reused with another.

use lantern_link::link_api::LinkId;
use lantern_link::lock::{Handshake, KEY_LEN, Lock, LockError, Pairing, Sealer, SessionAnswer};
use snow::params::DHChoice;
use snow::resolvers::{CryptoResolver, DefaultResolver};
use snow::{Builder, HandshakeState, StatelessTransportState};
use spake2::{Ed25519Group, Identity, Password, Spake2};

const PAIR: &str = "Noise_XXpsk0_25519_ChaChaPoly_BLAKE2s";
const SESSION: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
/// Length of a SPAKE2 message.
const SPAKE_LEN: usize = 33;
/// The largest Noise message.
const MAX_MSG: usize = 65535;

fn prologue(what: &[u8], first: LinkId, second: LinkId) -> Vec<u8> {
    let mut p = what.to_vec();
    p.extend_from_slice(&first.0);
    p.extend_from_slice(&second.0);
    p
}

fn bad<T>(_: T) -> LockError {
    LockError::Bad
}

fn key_of(s: Option<&[u8]>) -> Option<[u8; KEY_LEN]> {
    s.and_then(|k| k.try_into().ok())
}

/// The lock's libraries and versions, for reports. Holds no secret.
pub const ABOUT: &str = "Noise (snow 0.10.3) + SPAKE2 (spake2 0.4.0)";

/// This install's key pair. The secret half never leaves this struct
/// except to be saved in the user's own key file, and is wiped when the
/// lock is dropped.
pub struct NoiseLock {
    secret: [u8; KEY_LEN],
    public: [u8; KEY_LEN],
}

impl std::fmt::Debug for NoiseLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the secret.
        f.debug_struct("NoiseLock")
            .field("id", &LinkId::from_key(&self.public))
            .finish_non_exhaustive()
    }
}

impl Drop for NoiseLock {
    fn drop(&mut self) {
        for b in self.secret.iter_mut() {
            // Volatile so the wipe isn't optimised away.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

impl NoiseLock {
    /// A new key pair from the system's random source.
    pub fn generate() -> Result<NoiseLock, LockError> {
        let mut kp = Builder::new(PAIR.parse().map_err(bad)?)
            .generate_keypair()
            .map_err(bad)?;
        let made = kp
            .private
            .as_slice()
            .try_into()
            .map_err(bad)
            .and_then(|s: [u8; KEY_LEN]| Self::from_secret(&s));
        // snow's key pair doesn't wipe itself; wipe its copy of the secret.
        for b in kp.private.iter_mut() {
            // SAFETY: a plain write to a byte we own, kept from being optimized away.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        made
    }

    /// The lock for a saved secret key.
    pub fn from_secret(secret: &[u8; KEY_LEN]) -> Result<NoiseLock, LockError> {
        let mut dh = DefaultResolver
            .resolve_dh(&DHChoice::Curve25519)
            .ok_or(LockError::Bad)?;
        dh.set(secret);
        let public = dh.pubkey().try_into().map_err(bad)?;
        Ok(NoiseLock {
            secret: *secret,
            public,
        })
    }

    /// The secret key, for saving in the key file only.
    pub fn secret(&self) -> &[u8; KEY_LEN] {
        &self.secret
    }

    fn builder<'a>(&'a self, pattern: &str, prologue: &'a [u8]) -> Result<Builder<'a>, LockError> {
        Builder::new(pattern.parse().map_err(bad)?)
            .local_private_key(&self.secret)
            .map_err(bad)?
            .prologue(prologue)
            .map_err(bad)
    }
}

fn write(hs: &mut HandshakeState, payload: &[u8]) -> Result<Vec<u8>, LockError> {
    let mut buf = vec![0u8; MAX_MSG];
    let n = hs.write_message(payload, &mut buf).map_err(bad)?;
    buf.truncate(n);
    Ok(buf)
}

fn read(hs: &mut HandshakeState, msg: &[u8]) -> Result<Vec<u8>, LockError> {
    let mut buf = vec![0u8; MAX_MSG];
    let n = hs.read_message(msg, &mut buf).map_err(bad)?;
    buf.truncate(n);
    Ok(buf)
}

enum Step {
    /// A: SPAKE2 started, waiting for the proof.
    Shower {
        spake: Box<Spake2<Ed25519Group>>,
        prologue: Vec<u8>,
        secret: [u8; KEY_LEN],
    },
    /// A: answer sent, waiting for the last message. B: proof sent,
    /// waiting for the answer.
    Noise(Box<HandshakeState>),
    Done,
    /// A wrong code or a broken message: this attempt is over.
    Spent,
}

struct NoisePairing {
    step: Step,
    /// The id the other PC said it has; its key has to give that id.
    them: LinkId,
    theirs: Option<[u8; KEY_LEN]>,
}

impl Drop for NoisePairing {
    fn drop(&mut self) {
        if let Step::Shower { secret, .. } = &mut self.step {
            for b in secret.iter_mut() {
                unsafe { std::ptr::write_volatile(b, 0) };
            }
        }
    }
}

impl Pairing for NoisePairing {
    fn read(&mut self, msg: &[u8]) -> Result<Option<Vec<u8>>, LockError> {
        match std::mem::replace(&mut self.step, Step::Spent) {
            Step::Shower {
                spake,
                prologue,
                secret,
            } => {
                if msg.len() <= SPAKE_LEN {
                    // Not a proof at all: keep waiting for a real one.
                    self.step = Step::Shower {
                        spake,
                        prologue,
                        secret,
                    };
                    return Err(LockError::Bad);
                }
                let (theirs, noise) = msg.split_at(SPAKE_LEN);
                let Ok(shared) = spake.finish(theirs) else {
                    return Err(LockError::Bad);
                };
                let psk: [u8; 32] = shared.as_slice().try_into().map_err(bad)?;
                let mut hs = Builder::new(PAIR.parse().map_err(bad)?)
                    .local_private_key(&secret)
                    .and_then(|b| b.prologue(&prologue))
                    .and_then(|b| b.psk(0, &psk))
                    .and_then(|b| b.build_responder())
                    .map_err(bad)?;
                // Only someone who typed the same code can make this
                // message readable.
                if read(&mut hs, noise).is_err() {
                    return Err(LockError::WrongCode);
                }
                let answer = write(&mut hs, &[])?;
                self.step = Step::Noise(Box::new(hs));
                Ok(Some(answer))
            }
            Step::Noise(mut hs) => {
                if read(&mut hs, msg).is_err() {
                    // A broken or made-up message. The Noise library undoes
                    // a read that fails, so the handshake is as it was:
                    // keep waiting for the real message.
                    self.step = Step::Noise(hs);
                    return Err(LockError::Bad);
                }
                let reply = if hs.is_handshake_finished() {
                    None
                } else {
                    Some(write(&mut hs, &[])?)
                };
                if !hs.is_handshake_finished() {
                    return Err(LockError::Bad);
                }
                let key = key_of(hs.get_remote_static()).ok_or(LockError::Bad)?;
                if LinkId::from_key(&key) != self.them {
                    return Err(LockError::Bad);
                }
                self.theirs = Some(key);
                self.step = Step::Done;
                Ok(reply)
            }
            Step::Done | Step::Spent => Err(LockError::Bad),
        }
    }

    fn their_key(&self) -> Option<[u8; KEY_LEN]> {
        self.theirs
    }
}

struct NoiseHandshake {
    hs: HandshakeState,
}

impl Handshake for NoiseHandshake {
    fn finish(mut self: Box<Self>, reply: &[u8]) -> Result<Box<dyn Sealer>, LockError> {
        read(&mut self.hs, reply)?;
        let t = self.hs.into_stateless_transport_mode().map_err(bad)?;
        Ok(Box::new(NoiseSealer { t }))
    }
}

struct NoiseSealer {
    t: StatelessTransportState,
}

/// Room the seal adds to a packet.
const TAG: usize = 16;

impl Sealer for NoiseSealer {
    fn seal(&mut self, counter: u64, header: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
        let mut out = vec![0u8; plain.len() + TAG];
        let n = self
            .t
            .write_message_with_additional_data(counter, header, plain, &mut out)
            .ok()?;
        out.truncate(n);
        Some(out)
    }

    fn open(&mut self, counter: u64, header: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
        let mut out = vec![0u8; sealed.len()];
        let n = self
            .t
            .read_message_with_additional_data(counter, header, sealed, &mut out)
            .ok()?;
        out.truncate(n);
        Some(out)
    }
}

impl Lock for NoiseLock {
    fn real(&self) -> bool {
        true
    }

    fn public_key(&self) -> [u8; KEY_LEN] {
        self.public
    }

    fn pair_as_shower(
        &self,
        code: &str,
        me: LinkId,
        them: LinkId,
    ) -> Result<(Box<dyn Pairing>, Vec<u8>), LockError> {
        let (spake, first) = Spake2::<Ed25519Group>::start_a(
            &Password::new(code.as_bytes()),
            &Identity::new(&me.0),
            &Identity::new(&them.0),
        );
        let step = Step::Shower {
            spake: Box::new(spake),
            prologue: prologue(b"lantern-link pair v1", me, them),
            secret: self.secret,
        };
        Ok((
            Box::new(NoisePairing {
                step,
                them,
                theirs: None,
            }),
            first,
        ))
    }

    fn pair_as_typer(
        &self,
        code: &str,
        me: LinkId,
        them: LinkId,
        first: &[u8],
    ) -> Result<(Box<dyn Pairing>, Vec<u8>), LockError> {
        if first.len() != SPAKE_LEN {
            return Err(LockError::Bad);
        }
        let (spake, mine) = Spake2::<Ed25519Group>::start_b(
            &Password::new(code.as_bytes()),
            &Identity::new(&them.0),
            &Identity::new(&me.0),
        );
        let shared = spake.finish(first).map_err(bad)?;
        let psk: [u8; 32] = shared.as_slice().try_into().map_err(bad)?;
        let pro = prologue(b"lantern-link pair v1", them, me);
        let mut hs = self
            .builder(PAIR, &pro)?
            .psk(0, &psk)
            .and_then(|b| b.build_initiator())
            .map_err(bad)?;
        let mut proof = mine;
        proof.extend_from_slice(&write(&mut hs, &[])?);
        Ok((
            Box::new(NoisePairing {
                step: Step::Noise(Box::new(hs)),
                them,
                theirs: None,
            }),
            proof,
        ))
    }

    fn session_start(
        &self,
        me: LinkId,
        them: LinkId,
        their_key: &[u8; KEY_LEN],
        stamp: u64,
    ) -> Result<(Box<dyn Handshake>, Vec<u8>), LockError> {
        let pro = prologue(b"lantern-link session v1", me, them);
        let mut hs = self
            .builder(SESSION, &pro)?
            .remote_public_key(their_key)
            .and_then(|b| b.build_initiator())
            .map_err(bad)?;
        let msg = write(&mut hs, &stamp.to_le_bytes())?;
        Ok((Box::new(NoiseHandshake { hs }), msg))
    }

    fn session_answer(
        &self,
        me: LinkId,
        them: LinkId,
        msg: &[u8],
    ) -> Result<SessionAnswer, LockError> {
        let pro = prologue(b"lantern-link session v1", them, me);
        let mut hs = self
            .builder(SESSION, &pro)?
            .build_responder()
            .map_err(bad)?;
        let payload = read(&mut hs, msg)?;
        let stamp = u64::from_le_bytes(payload.as_slice().try_into().map_err(bad)?);
        let their_key = key_of(hs.get_remote_static()).ok_or(LockError::Bad)?;
        // The id a PC uses has to be the one its key gives.
        if LinkId::from_key(&their_key) != them {
            return Err(LockError::Bad);
        }
        let reply = write(&mut hs, &[])?;
        let t = hs.into_stateless_transport_mode().map_err(bad)?;
        Ok(SessionAnswer {
            their_key,
            stamp,
            reply,
            sealer: Box::new(NoiseSealer { t }),
        })
    }
}

pub mod key_file;

#[cfg(test)]
mod tests;
