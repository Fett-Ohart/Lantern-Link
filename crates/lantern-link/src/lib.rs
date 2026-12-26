// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Audio contributors
//! Lantern Link: sound between two of the user's PCs.
//!
//! Shared by Lantern Audio (Linux) and the small Link test app, which also
//! builds for Windows. It uses only Rust's standard library.

pub mod files;
pub mod link_api;
pub mod link_udp;
pub mod lock;
pub mod loud;
pub mod net;
pub mod report;
pub mod test_sound;
pub mod turns;
pub mod upnp;
pub mod video;
