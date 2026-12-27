// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Builds the Windows app's icon and manifest into the program, with the
//! MinGW resource compiler. Without one the app still works, just with
//! Windows' plain icon and older-style text boxes.

use std::path::PathBuf;
use std::process::Command;

/// The COM parts of video (cpp/), with the MinGW compiler. No C++ library is
/// used, so none has to be shipped. pretend_encoder.cpp is only for tests:
/// it's in the archive, but nothing in the app asks for it.
fn video() {
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let lib = dir.join("liblantern_win_video.a");
    let run = |c: &mut Command, what: &str| {
        let ok = c.status().map(|s| s.success()).unwrap_or(false);
        assert!(
            ok,
            "{what} failed: is the MinGW C++ compiler (g++-mingw-w64-x86-64) installed?"
        );
    };
    let _ = std::fs::remove_file(&lib);
    for name in ["video", "av1", "pretend_encoder", "folder"] {
        let (from, obj) = (format!("cpp/{name}.cpp"), dir.join(format!("{name}.o")));
        println!("cargo:rerun-if-changed={from}");
        run(
            Command::new("x86_64-w64-mingw32-g++")
                .args([
                    "-std=c++17",
                    "-O2",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-fno-exceptions",
                    "-fno-rtti",
                    "-fno-threadsafe-statics",
                    "-fno-devirtualize",
                    "-c",
                    &from,
                    "-o",
                ])
                .arg(&obj),
            &format!("Building {from}"),
        );
        run(
            Command::new("x86_64-w64-mingw32-ar")
                .arg("crs")
                .arg(&lib)
                .arg(&obj),
            &format!("Packing {from}"),
        );
    }
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=lantern_win_video");
    for l in ["ole32", "uuid", "d2d1", "strmiids", "dxguid"] {
        println!("cargo:rustc-link-lib={l}");
    }
}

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
    video();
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
