// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Lantern Link for Windows. The working Link is the Linux app's own engine
//! (app/src/engine.rs and the parts it uses), shared as is; Windows adds
//! its sound (WASAPI, no driver) and a window of its own drawn in the
//! Midnight look, since Qt isn't used here.

#[path = "../../../app/src/app_update.rs"]
pub mod app_update;
#[cfg(windows)]
mod av1_win;
pub mod convert;
#[path = "../../../app/src/engine.rs"]
pub mod engine;
#[cfg(windows)]
pub mod gdip;
pub mod icons;
#[path = "../../../app/src/router.rs"]
pub mod router;
#[path = "../../../app/src/settings.rs"]
pub mod settings;
#[path = "../../../app/src/sound.rs"]
pub mod sound;
#[cfg(windows)]
pub mod ui;
#[path = "../../../app/src/video.rs"]
pub mod video;
#[cfg(windows)]
pub mod video_win;
#[cfg(windows)]
pub mod video_window;
#[cfg(windows)]
pub mod wasapi;
#[cfg(windows)]
pub mod winsound;
