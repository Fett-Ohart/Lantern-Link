// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Lantern Link's video work that has nothing to do with the network or the
//! screen: packing pictures (VP9, or AV1 on a graphics card) and unpacking
//! them, and changing their colors and size.
//!
//! The network part is `lantern_link::video`; how a picture gets here from a
//! screen, window or camera, and how it's shown, is each app's own.

pub mod av1;
pub mod av1_head;
pub mod card;
pub mod live;
pub mod pixels;
pub mod plan;
#[cfg(have_va)]
pub mod va;
/// This copy was built without VA-API's development files.
#[cfg(all(target_os = "linux", not(have_va)))]
pub mod va {
    pub struct LinuxCard;
    impl crate::card::Card for LinuxCard {
        fn there(&self) -> bool {
            false
        }
        fn packer(
            &self,
            _: usize,
            _: usize,
            _: u32,
            _: u32,
            _: bool,
        ) -> Result<Box<dyn crate::Packer>, String> {
            Err("this copy was built without it".into())
        }
    }
}
pub mod vp9;

use pixels::Picture;

/// Packs pictures of one size.
pub trait Packer: Send {
    /// `lantern_link::video::VP9` or `AV1`.
    fn codec(&self) -> u8;
    /// Pack one picture; `ticks` is how many frame times passed since the
    /// last. Gives the bytes and whether it's a key frame, or `None` when it
    /// couldn't.
    fn pack(&mut self, p: &Picture, ticks: u32, want_key: bool) -> Option<(Vec<u8>, bool)>;
    /// Aim for another speed (bits a second) or another number of frames a
    /// second.
    fn set_speed(&mut self, bps: u32, fps: u32) -> bool;
}

/// Unpacks pictures.
pub trait Unpacker: Send {
    /// `Ok(true)` when `out` holds a new picture. An error means it can't go
    /// on without a key frame.
    fn unpack(&mut self, data: &[u8], out: &mut Picture) -> Result<bool, Damaged>;
}

/// A packed picture that couldn't be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damaged;

/// How many threads to give video work on this PC: enough to keep up, but
/// always leaving some for the game or program being shown.
pub fn threads() -> usize {
    let n = std::thread::available_parallelism().map_or(2, |n| n.get());
    (n / 2).clamp(1, 4)
}
