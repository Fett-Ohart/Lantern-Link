// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! The Lantern Link interface: the one boundary that sound between two of
//! the user's PCs goes through.
//!
//! Lantern Link is our own two-PC audio: one PC (with the Beacn gear and
//! Lantern Audio) sends sound to another PC on the same home network, for
//! example a streaming PC. Lantern Link is its own product, made for Lantern
//! Audio but with no ties to Beacn gear, so it can work on its own too. It is
//! original code and connects Lantern apps to each other.
//!
//! Like the device interface in Lantern Audio, the window never talks
//! to the network directly. It asks a [`LinkTransport`] which PCs are there,
//! pairs with one, sends sound blocks and reads what arrived. One transport
//! exists:
//!
//! - `UdpLink` ([`crate::link_udp`]): real network packets, between PCs on
//!   the home network (and copies on one PC for the demo and the tests).
//!   Pairing and sound are locked by a [`crate::lock::Lock`]: with the real
//!   one (SPAKE2 for the six-digit code, then Noise keys that only the
//!   user's own PCs hold), the code never goes over the network and every
//!   packet is locked to those keys. See `docs/LINK.md`.
//!
//! Another transport would keep this same interface, so the window and the
//! shared checks in [`contract`] wouldn't change.
//!
//! Sound travels in small blocks: 48,000 samples a second, two channels
//! (left and right), 240 frames (5 ms) per block, as 16-bit numbers.

use std::fmt;

/// Samples per second.
pub const RATE: u32 = 48_000;
/// Left and right.
pub const CHANNELS: usize = 2;
/// Frames (one sample for each channel) in one block: 5 ms.
pub const BLOCK_FRAMES: usize = 240;
/// Numbers in one block (frames times channels).
pub const BLOCK_SAMPLES: usize = BLOCK_FRAMES * CHANNELS;
/// How long one block lasts, in microseconds.
pub const BLOCK_US: u64 = (BLOCK_FRAMES as u64) * 1_000_000 / (RATE as u64);

/// Which Lantern install this is. Made once per install (and per pretend
/// copy). In the full Link this becomes the fingerprint of the install's own
/// key, so it can't be copied by someone else.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LinkId(pub [u8; 16]);

impl LinkId {
    /// A new random id.
    pub fn random() -> LinkId {
        LinkId(random_bytes())
    }

    /// Short form shown to people, like `3F2A-91C0`.
    pub fn short(&self) -> String {
        format!(
            "{:02X}{:02X}-{:02X}{:02X}",
            self.0[0], self.0[1], self.0[2], self.0[3]
        )
    }
}

impl fmt::Debug for LinkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LinkId({})", self.short())
    }
}

/// Random bytes from the system's own random source only, or `None` when it
/// can't be read. Use this for anything secret, such as the pairing code.
pub fn secret_random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut out = [0u8; N];
    system_random(&mut out).then_some(out)
}

/// Random bytes from the system.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    if !system_random(&mut out) {
        // Never expected on Linux. Fall back to the clock and the process,
        // which is still unique enough for ids (not for keys; the full Link
        // asks the system's own key generator and stops if it can't).
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let mut h = fnv(&t.to_le_bytes()) ^ (std::process::id() as u64);
        for b in out.iter_mut() {
            h = fnv(&h.to_le_bytes());
            *b = h as u8;
        }
    }
    out
}

#[cfg(not(windows))]
fn system_random(out: &mut [u8]) -> bool {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(out))
        .is_ok()
}

#[cfg(windows)]
fn system_random(out: &mut [u8]) -> bool {
    // RtlGenRandom, Windows' own random source (in advapi32, on every Windows).
    #[link(name = "advapi32")]
    unsafe extern "system" {
        #[link_name = "SystemFunction036"]
        fn rtl_gen_random(buf: *mut u8, len: u32) -> u8;
    }
    // SAFETY: the buffer is valid for `len` bytes.
    unsafe { rtl_gen_random(out.as_mut_ptr(), out.len() as u32) != 0 }
}

/// FNV-1a, a simple stable checksum. Used for the pretend pairing code and
/// the demo's sound check only. It is NOT a lock against anyone.
pub fn fnv(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// One block of sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Counts up by one per block from the start of a stream.
    pub seq: u32,
    /// When the sender made it, in microseconds of the sender's clock. On one
    /// PC both copies share the clock; between two PCs the full Link measures
    /// the difference first (see docs/LINK.md).
    pub sent_us: u64,
    /// `BLOCK_SAMPLES` numbers, left and right taking turns.
    pub samples: Vec<i16>,
}

impl Block {
    /// A block of silence, used in place of one that never arrived.
    pub fn silence(seq: u32) -> Block {
        Block {
            seq,
            sent_us: 0,
            samples: vec![0; BLOCK_SAMPLES],
        }
    }

    /// Loudest sample on the left and right, from 0 to 1.
    pub fn peaks(&self) -> (f32, f32) {
        let mut l = 0i32;
        let mut r = 0i32;
        for pair in self.samples.chunks_exact(2) {
            l = l.max((pair[0] as i32).abs());
            r = r.max((pair[1] as i32).abs());
        }
        (l as f32 / 32768.0, r as f32 / 32768.0)
    }
}

/// Where pairing with another PC stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerState {
    /// Seen on the network, not paired. Sound from it is refused.
    Found,
    /// This copy asked to pair and shows `code`; the person types it on the
    /// other PC.
    ShowingCode { code: String },
    /// The other PC shows a code; the person types it here.
    WaitingForCode,
    /// Paired: sound can go both ways.
    Paired,
}

/// Another Lantern copy this one knows about.
#[derive(Debug, Clone, PartialEq)]
pub struct PeerInfo {
    pub id: LinkId,
    /// The name its owner gave the PC.
    pub name: String,
    pub address: String,
    pub state: PeerState,
}

/// What can go wrong.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkError {
    /// No PC with that id is known (it may have gone away).
    UnknownPeer,
    /// Sound and settings only go to paired PCs.
    NotPaired,
    /// The code typed doesn't match the one the other PC shows.
    WrongCode,
    /// What was typed can't be a code: nothing went to the other PC.
    NotSixDigits,
    /// This code was typed here before: each is good for one try.
    CodeUsed,
    /// Typing a code needs the other PC to have asked to pair first.
    NoPairingStarted,
    /// A block must hold exactly `BLOCK_SAMPLES` numbers.
    BadBlock,
    /// The network refused (for example no network at all).
    Io(String),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkError::UnknownPeer => write!(f, "That PC isn't around any more."),
            LinkError::NotPaired => write!(f, "That PC isn't paired yet."),
            LinkError::WrongCode => write!(f, "That code doesn't match the one on the other PC."),
            LinkError::NotSixDigits => write!(f, "The code has six digits."),
            LinkError::CodeUsed => write!(
                f,
                "That code was tried already. Start pairing again on the other PC to get a new one."
            ),
            LinkError::NoPairingStarted => write!(f, "The other PC hasn't asked to pair yet."),
            LinkError::BadBlock => write!(f, "A sound block has the wrong size."),
            LinkError::Io(why) => write!(f, "Network problem: {}", sentence(why)),
        }
    }
}

impl LinkError {
    /// The reason in plain words, without the "network problem:" lead-in,
    /// for showing to people: one whole sentence, starting with a capital
    /// and ending with a full stop.
    pub fn plain(&self) -> String {
        match self {
            LinkError::Io(why) => sentence(why),
            other => sentence(&other.to_string()),
        }
    }
}

/// Longest PC name kept, in characters.
pub const NAME_CHARS: usize = 60;

/// A PC name as it's shown: control characters and invisible format
/// characters (zero-width marks, right-to-left and other direction
/// overrides, byte order marks) taken out, spaces trimmed, at most
/// [`NAME_CHARS`] long. Names come from other PCs, so this keeps one from
/// showing reversed, hidden or spilling into the text around it.
pub fn clean_name(name: &str) -> String {
    fn invisible(c: char) -> bool {
        c.is_control()
            || matches!(c,
                '\u{00AD}' | '\u{061C}' | '\u{180E}'
                | '\u{115F}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{FFA0}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}')
    }
    let kept: String = name.chars().filter(|c| !invisible(*c)).collect();
    kept.trim()
        .chars()
        .take(NAME_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// `text` as a sentence for the window: a capital first letter and one
/// full stop at the end (none added after `.`, `?`, `!` or `…`).
pub fn sentence(text: &str) -> String {
    let t = text.trim();
    let mut chars = t.chars();
    let Some(first) = chars.next() else {
        return "Something went wrong on the network.".into();
    };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with(['.', '?', '!', '…']) {
        out.push('.');
    }
    out
}

impl std::error::Error for LinkError {}

/// Something that happened, for the window to react to.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkEvent {
    Found(PeerInfo),
    /// Another PC asked to pair; it shows a code to type here.
    PairingAsked(LinkId),
    Paired(LinkId),
    /// Pairing with this PC failed or was cancelled. A code that was shown
    /// or typed is used up: trying again takes a new one.
    PairingFailed(LinkId),
    Forgotten(LinkId),
}

/// Counts for one PC sending to this one. Everything here is measured, never
/// guessed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkStats {
    /// Blocks that arrived from this PC and were accepted.
    pub received: u64,
    /// Blocks handed on to be played, in order.
    pub played: u64,
    /// Blocks that never arrived; silence was played in their place.
    pub lost: u64,
    /// Blocks that arrived after their turn had passed (dropped).
    pub late: u64,
    /// The same block arriving twice (the second is dropped).
    pub duplicates: u64,
    /// Times the buffer ran dry and sound paused.
    pub underruns: u64,
    /// Blocks dropped on purpose because too much sound had piled up (the
    /// two PCs' clocks run at very slightly different speeds).
    pub trimmed: u64,
    /// Average and worst time from sending a block to playing it, in ms.
    /// Between two PCs this uses the measured clock difference.
    pub delay_ms_avg: f64,
    pub delay_ms_max: f64,
    /// Time for a message to go to the other PC and back, in ms (0 until
    /// measured).
    pub round_trip_ms: f64,
    /// How much sound is held back before playing, in ms. It grows when the
    /// connection is uneven and shrinks again when it settles.
    pub buffer_ms: f64,
    /// Seconds of the last two minutes in which sound came unevenly, and the
    /// longest it was ever held up on the way, in ms. Not in the other PC's
    /// reports.
    pub stalls: u64,
    pub stall_ms_max: f64,
}

/// Counts for the whole copy, not one PC.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkTotals {
    pub sent: u64,
    /// Sound packets from PCs that aren't paired, dropped unheard.
    pub refused: u64,
    /// Packets that aren't Lantern Link packets at all, dropped.
    pub malformed: u64,
    /// Packets from addresses Link doesn't talk to (the open internet,
    /// unless Link with a PC somewhere else is on), dropped unread.
    pub outside: u64,
    /// Lantern Link packets from a copy that speaks another version of
    /// Link (an older or newer app), dropped unread.
    pub other_version: u64,
    /// Hellos that came in from the open internet (another home), answered
    /// or not: shows whether a PC there gets through to this one at all.
    pub far_hellos: u64,
}

/// The interface every Link transport implements.
///
/// Rules every transport must follow (checked by [`contract`]):
/// - sound only goes to, and is only accepted from, paired PCs;
/// - pairing needs the code the other PC shows, typed here; a wrong code
///   pairs nothing, and each code is good for one try;
/// - blocks are played in order; a missing block becomes silence and is
///   counted, never skipped silently;
/// - junk and stray packets are dropped and counted, and never stop the
///   copy;
/// - forgetting a PC stops sound from it at once.
pub trait LinkTransport: Send {
    /// Short name for logs.
    #[allow(dead_code)] // used by the shared checks and, later, the logs
    fn name(&self) -> &'static str;

    /// This copy's id.
    fn id(&self) -> LinkId;

    /// The name shown to other PCs.
    fn pc_name(&self) -> String;

    /// Where other copies reach this one.
    fn address(&self) -> String;

    /// Tell this copy about another one at `address` (the full Link finds
    /// them on the home network by itself).
    fn introduce(&mut self, address: &str) -> Result<(), LinkError>;

    /// PCs this copy knows about.
    fn peers(&self) -> Vec<PeerInfo>;

    /// Ask a found PC to pair. Returns the code this copy shows; the person
    /// types it on the other PC.
    fn start_pairing(&mut self, peer: LinkId) -> Result<String, LinkError>;

    /// Type the code that the other PC shows. Each code is good for one try,
    /// here and there; typed again while its answer is on the way, nothing
    /// more is sent.
    fn enter_code(&mut self, peer: LinkId, code: &str) -> Result<(), LinkError>;

    /// Unpair a PC. Sound from it is refused from now on.
    fn forget(&mut self, peer: LinkId) -> Result<(), LinkError>;

    /// Send one block to a paired PC. Nothing goes (and it isn't an
    /// error) while that PC hasn't said it plays this PC's sound (see
    /// [`LinkTransport::peer_wants_sound`]).
    fn send(&mut self, peer: LinkId, block: &Block) -> Result<(), LinkError>;

    /// Say whether this copy plays the sound `peer` sends (its way for that
    /// PC is Receive or Both, or it's a test receiver). The other PC hears
    /// it in the next ping and sends sound only while it's on, so a PC set
    /// to Off or Send only gets no sound at all. Privacy first: once this
    /// has been called (or `UdpLink::only_wanted_sound`), every PC not set
    /// to on gets told "send nothing". A copy that never calls either takes
    /// sound from every paired PC. Call it again whenever the choice
    /// changes, after pairing, and after loading saved PCs; it's cheap, so
    /// calling it on every tick is fine.
    fn set_wants_sound(&mut self, _peer: LinkId, _on: bool) {}

    /// True while `peer` is paired and its last ping said it plays this
    /// copy's sound, so `send` really sends.
    fn peer_wants_sound(&self, _peer: LinkId) -> bool {
        true
    }

    /// Read everything that arrived and return what happened.
    fn poll(&mut self) -> Vec<LinkEvent>;

    /// The next block to play from this PC, in order, or `None` while the
    /// buffer is still filling (or ran dry). Call once per block time.
    fn play(&mut self, peer: LinkId, now_us: u64) -> Option<Block>;

    /// Like `play`, but it keeps the time itself: ask as often as you like,
    /// until it says `None`, and each block comes when it's due.
    fn play_due(&mut self, peer: LinkId, now_us: u64) -> Option<Block>;

    /// Counts for sound from this PC.
    fn stats(&self, peer: LinkId) -> LinkStats;

    /// Counts for the whole copy.
    fn totals(&self) -> LinkTotals;

    /// What a paired PC last reported about the sound this copy sends it,
    /// if it has said anything yet.
    fn remote_stats(&self, _peer: LinkId) -> Option<LinkStats> {
        None
    }

    /// Find one PC by id.
    fn peer(&self, id: LinkId) -> Option<PeerInfo> {
        self.peers().into_iter().find(|p| p.id == id)
    }
}

/// The demo sound: a soft tone on the left and a different one on the right,
/// worked out from the block number alone, so the receiver can check every
/// sample arrived exactly as sent.
pub fn demo_block(seq: u32, sent_us: u64) -> Block {
    let mut samples = Vec::with_capacity(BLOCK_SAMPLES);
    let start = seq as u64 * BLOCK_FRAMES as u64;
    for i in 0..BLOCK_FRAMES as u64 {
        let n = (start + i) as f64 / RATE as f64;
        let l = sine((n * 440.0).fract()) * 0.25;
        let r = sine((n * 660.0).fract()) * 0.20;
        samples.push((l * 32767.0) as i16);
        samples.push((r * 32767.0) as i16);
    }
    Block {
        seq,
        sent_us,
        samples,
    }
}

/// Sine of a whole turn's `phase` (0 to 1), worked out with plain adding and
/// multiplying so it gives the very same numbers on Linux and Windows. (The
/// system's own `sin` may differ in the last digit between the two, which
/// would make the exact-sound check fail for no real reason.)
pub fn sine(phase: f64) -> f64 {
    // Fold onto -1/4..1/4 of a turn, where the series below is accurate.
    let mut p = phase - phase.floor();
    if p > 0.5 {
        p -= 1.0;
    }
    if p > 0.25 {
        p = 0.5 - p;
    } else if p < -0.25 {
        p = -0.5 - p;
    }
    let x = p * std::f64::consts::TAU;
    let x2 = x * x;
    // Taylor series to x^11: error under 1e-9 on this range.
    x * (1.0
        - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0 * (1.0 - x2 / 110.0)))))
}

/// Microseconds on this PC's clock, for block times and timeouts.
///
/// It starts at the wall-clock time when first asked, then only moves
/// forward at a steady pace, so the PC's clock being corrected (common on
/// PCs that also run Windows) can't freeze the sound or end a test early.
/// The two PCs' clocks are compared with pings, so they needn't agree.
pub fn now_us() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<(Instant, u64)> = OnceLock::new();
    let (at, wall) = START.get_or_init(|| (Instant::now(), wall_us()));
    wall.saturating_add(at.elapsed().as_micros() as u64)
}

/// The wall-clock time in microseconds since 1970, for dates in reports.
pub fn wall_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

/// Shared checks that every transport must pass. `UdpLink` runs them in its
/// tests with the pretend lock, and crates/lantern-lock with the real one.
#[cfg(any(test, feature = "checks"))]
pub mod contract {
    use super::*;

    /// Wait (up to 2 seconds) until `cond` holds, polling both copies.
    pub fn settle(
        a: &mut dyn LinkTransport,
        b: &mut dyn LinkTransport,
        mut cond: impl FnMut(&dyn LinkTransport, &dyn LinkTransport) -> bool,
    ) -> bool {
        for _ in 0..400 {
            a.poll();
            b.poll();
            if cond(&*a, &*b) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        false
    }

    /// Let both copies read their packets for `ms` milliseconds; returns
    /// what happened on `a`.
    pub fn pump(a: &mut dyn LinkTransport, b: &mut dyn LinkTransport, ms: u64) -> Vec<LinkEvent> {
        let mut ev = Vec::new();
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            ev.extend(a.poll());
            b.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        ev
    }

    /// Two fresh copies find each other.
    pub fn find_each_other(a: &mut dyn LinkTransport, b: &mut dyn LinkTransport) {
        let addr = b.address();
        a.introduce(&addr).unwrap();
        let (ai, bi) = (a.id(), b.id());
        assert!(
            settle(a, b, |a, b| a.peer(bi).is_some() && b.peer(ai).is_some()),
            "{}: the two copies didn't find each other",
            a.name()
        );
        assert_eq!(a.peer(bi).unwrap().state, PeerState::Found);
        assert_eq!(a.peer(bi).unwrap().name, b.pc_name());
    }

    /// Before pairing, nothing can be sent.
    pub fn unpaired_cannot_send(a: &mut dyn LinkTransport, b: &mut dyn LinkTransport) {
        assert_eq!(
            a.send(b.id(), &demo_block(0, now_us())),
            Err(LinkError::NotPaired)
        );
        assert_eq!(
            a.enter_code(b.id(), "123456"),
            Err(LinkError::NoPairingStarted)
        );
    }

    /// A wrong code pairs nothing; the right one pairs both sides.
    pub fn pair_with_code(a: &mut dyn LinkTransport, b: &mut dyn LinkTransport) {
        let (ai, bi) = (a.id(), b.id());
        // `b` (the other PC) shows the code; it's typed on `a`.
        let code = b.start_pairing(ai).unwrap();
        assert_eq!(code.len(), 6, "codes are six digits");
        assert!(code.chars().all(|c| c.is_ascii_digit()));
        assert!(settle(a, b, |a, _| a
            .peer(bi)
            .is_some_and(|p| p.state == PeerState::WaitingForCode)));
        let wrong = if code == "000000" { "111111" } else { "000000" };
        a.enter_code(bi, wrong).unwrap();
        // Wait for the answer (a slow lock in a debug build, with other
        // tests running, can take a while), then a little longer to see
        // that nothing else comes.
        let mut events = Vec::new();
        for _ in 0..20 {
            events.extend(pump(a, b, 100));
            if !events.is_empty() {
                break;
            }
        }
        events.extend(pump(a, b, 150));
        assert_eq!(
            events,
            vec![LinkEvent::PairingFailed(bi)],
            "{}: a wrong code must end the pairing",
            a.name()
        );
        assert_ne!(
            a.peer(bi).unwrap().state,
            PeerState::Paired,
            "a wrong code must not pair"
        );
        assert_ne!(
            b.peer(ai).unwrap().state,
            PeerState::Paired,
            "a wrong code must not pair"
        );
        assert_eq!(
            a.enter_code(bi, &code),
            Err(LinkError::NoPairingStarted),
            "a code is good for one try"
        );
        let code = b.start_pairing(ai).unwrap();
        assert!(settle(a, b, |a, _| a
            .peer(bi)
            .is_some_and(|p| p.state == PeerState::WaitingForCode)));
        a.enter_code(bi, &code).unwrap();
        assert!(
            settle(a, b, |a, b| a.peer(bi).unwrap().state == PeerState::Paired
                && b.peer(ai).unwrap().state == PeerState::Paired),
            "{}: the right code must pair both copies",
            a.name()
        );
    }

    /// Sound arrives exactly as sent, in order.
    pub fn sound_arrives_exactly(
        a: &mut dyn LinkTransport,
        b: &mut dyn LinkTransport,
        blocks: u32,
    ) {
        let (ai, bi) = (a.id(), b.id());
        // `b` plays `a`'s sound; `a` sends once it has heard so.
        b.set_wants_sound(ai, true);
        assert!(
            settle(a, b, |a, _| a.peer_wants_sound(bi)),
            "{}: the sender must hear that the other PC wants its sound",
            a.name()
        );
        let start = b.stats(ai).played as u32;
        let mut got = Vec::new();
        let mut seq = start;
        for _ in 0..800 {
            // Ten blocks (50 ms) at a time, then read and play them.
            for _ in 0..10 {
                if seq < start + blocks {
                    a.send(bi, &demo_block(seq, now_us())).unwrap();
                    seq += 1;
                }
            }
            b.poll();
            while let Some(blk) = b.play(ai, now_us()) {
                got.push(blk);
            }
            if got.len() as u32 >= blocks - 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        // The buffer keeps the last couple of blocks back until more come.
        assert!(
            got.len() as u32 >= blocks - 2,
            "{}: only {} of {blocks} blocks played",
            a.name(),
            got.len()
        );
        for (i, blk) in got.iter().enumerate() {
            assert_eq!(blk.seq, start + i as u32, "blocks must play in order");
            assert_eq!(
                blk.samples,
                demo_block(blk.seq, 0).samples,
                "block {} changed on the way",
                blk.seq
            );
        }
        assert_eq!(b.stats(ai).lost, 0);
    }

    /// A PC that says it doesn't play the sound gets none; once it says it
    /// does, sound flows.
    pub fn sound_only_when_wanted(a: &mut dyn LinkTransport, b: &mut dyn LinkTransport) {
        let (ai, bi) = (a.id(), b.id());
        b.set_wants_sound(ai, false);
        assert!(
            settle(a, b, |a, _| !a.peer_wants_sound(bi)),
            "{}: the sender must hear that the other PC doesn't want its sound",
            a.name()
        );
        let before = b.stats(ai).received;
        for seq in 0..20 {
            a.send(bi, &demo_block(seq, now_us())).unwrap();
        }
        pump(a, b, 100);
        assert_eq!(
            b.stats(ai).received,
            before,
            "{}: sound went to a PC that doesn't play it",
            a.name()
        );
        sound_arrives_exactly(a, b, 20);
    }

    /// Forgetting stops sound at once, on both sides.
    pub fn forget_stops_sound(a: &mut dyn LinkTransport, b: &mut dyn LinkTransport) {
        let (ai, bi) = (a.id(), b.id());
        b.forget(ai).unwrap();
        assert_eq!(b.peer(ai).map(|p| p.state), Some(PeerState::Found));
        assert!(
            settle(a, b, |a, _| a
                .peer(bi)
                .is_some_and(|p| p.state == PeerState::Found)),
            "the other side must hear it was forgotten"
        );
        assert_eq!(
            a.send(bi, &demo_block(0, now_us())),
            Err(LinkError::NotPaired)
        );
        assert_eq!(
            b.send(ai, &demo_block(0, now_us())),
            Err(LinkError::NotPaired)
        );
    }

    /// Run every check on two fresh copies.
    pub fn check_all(a: &mut dyn LinkTransport, b: &mut dyn LinkTransport) {
        find_each_other(a, b);
        unpaired_cannot_send(a, b);
        pair_with_code(a, b);
        sound_arrives_exactly(a, b, 60);
        sound_only_when_wanted(a, b);
        forget_stops_sound(a, b);
        assert_eq!(
            a.send(
                b.id(),
                &Block {
                    seq: 0,
                    sent_us: 0,
                    samples: vec![0; 3]
                }
            ),
            Err(LinkError::NotPaired)
        );
    }
}

#[cfg(test)]
mod plain_tests {
    use super::*;

    /// Every text for the window is one whole sentence: a capital first
    /// letter and a single full stop at the end.
    #[test]
    fn plain_texts_are_whole_sentences() {
        assert_eq!(
            LinkError::Io("the router said no".into()).plain(),
            "The router said no."
        );
        assert_eq!(
            LinkError::Io("Type all 6 digits of the code.".into()).plain(),
            "Type all 6 digits of the code."
        );
        assert_eq!(
            LinkError::Io("Is another copy open?".into()).plain(),
            "Is another copy open?"
        );
        assert_eq!(
            LinkError::Io(String::new()).plain(),
            "Something went wrong on the network."
        );
        for e in [
            LinkError::UnknownPeer,
            LinkError::NotPaired,
            LinkError::WrongCode,
            LinkError::NotSixDigits,
            LinkError::CodeUsed,
            LinkError::NoPairingStarted,
            LinkError::BadBlock,
        ] {
            let t = e.plain();
            assert!(
                t.starts_with(char::is_uppercase) && t.ends_with('.') && !t.ends_with(".."),
                "{t}"
            );
        }
        assert_eq!(
            LinkError::Io("no route".into()).to_string(),
            "Network problem: No route."
        );
    }

    /// Names can't hide or reverse themselves with invisible characters,
    /// and stay short.
    #[test]
    fn names_lose_invisible_characters() {
        assert_eq!(
            clean_name("Stream\u{202E}CP gnimaerts"),
            "StreamCP gnimaerts"
        );
        assert_eq!(
            clean_name("\u{200B}\u{2066}Studio\u{2069}\u{FEFF} PC\u{200F}\u{7}\n"),
            "Studio PC"
        );
        assert_eq!(clean_name("  Living room  "), "Living room");
        assert_eq!(clean_name("Büro-PC 日本"), "Büro-PC 日本");
        assert_eq!(clean_name(&"é".repeat(200)).chars().count(), NAME_CHARS);
        assert_eq!(clean_name("\u{202E}\u{200B}"), "");
    }
}
