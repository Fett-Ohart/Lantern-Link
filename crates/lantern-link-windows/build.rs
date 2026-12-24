// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Builds the Windows app's icon and manifest into the program, with the
//! MinGW resource compiler. Without one the app still works, just with
//! Windows' plain icon and older-style text boxes.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Only the Linux app builds what the live sound tests use.
    println!("cargo:rustc-check-cfg=cfg(live_sound)");
    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=res/app.manifest");
    println!("cargo:rerun-if-changed=res/lantern-link.ico");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" || env != "gnu" {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("lantern-link-res.o");
    let tools = [
        std::env::var("WINDRES").unwrap_or_default(),
        "x86_64-w64-mingw32-windres".into(),
        "windres".into(),
    ];
    for tool in tools.iter().filter(|t| !t.is_empty()) {
        let ok = Command::new(tool)
            .current_dir("res")
            .args(["-O", "coff", "-i", "app.rc", "-o"])
            .arg(&out)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            println!(
                "cargo:rustc-link-arg-bin=lantern-link-windows={}",
                out.display()
            );
            return;
        }
    }
    println!(
        "cargo:warning=No resource compiler found: the app builds without its icon and manifest."
    );
}
