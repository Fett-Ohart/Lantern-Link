// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Lantern Link for Windows: send live sound between your PCs, with no
//! driver. The window is in src/ui.rs; the Link itself is the shared engine.

#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    std::process::exit(lantern_link_windows::ui::run());
    #[cfg(not(windows))]
    eprintln!("Lantern Link for Windows runs on Windows. On Linux, use the Lantern Link app.");
}
