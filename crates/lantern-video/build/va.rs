// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Builds the C files that ask a graphics card for AV1 (c/va_card.c). Only
//! VA-API's header files are needed: the library is opened while the app
//! runs, so the app starts without it.
use super::run;
use std::path::Path;
use std::process::{Command, Stdio};

pub fn build(here: &Path, out: &Path, cross: &str) {
    for f in ["va_api.h", "va_card.c", "va_pretend.c"] {
        println!("cargo::rerun-if-changed=c/{f}");
    }
    let cc = format!("{cross}gcc");
    let found = Command::new(&cc)
        .args(["-fsyntax-only", "-xc"])
        .arg(here.join("c/va_api.h"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !found {
        println!(
            "cargo::warning=VA-API's development files (2.20 or newer) weren't found, so this \
             build can't pack video on a graphics card. Install libva-dev (Debian, Ubuntu), \
             libva-devel (Fedora) or libva (Arch), then build again."
        );
        // A path that doesn't exist makes Cargo look again on every build.
        println!("cargo::rerun-if-changed=.va-not-found-yet");
        return;
    }
    let _ = std::fs::remove_dir_all(out);
    std::fs::create_dir_all(out).expect("the output folder");
    let mut ar = Command::new(format!("{cross}ar"));
    ar.arg("crs").arg(out.join("liblantern_va.a"));
    for name in ["va_card", "va_pretend"] {
        let obj = out.join(format!("{name}.o"));
        run(
            Command::new(&cc)
                .args([
                    "-O2",
                    "-fPIC",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-D_GNU_SOURCE",
                    "-c",
                ])
                .arg(here.join(format!("c/{name}.c")))
                .arg("-o")
                .arg(&obj),
            &format!("Building {name}.c"),
        );
        ar.arg(obj);
    }
    run(&mut ar, "Packing va_card");
    println!("cargo::rustc-cfg=have_va");
    println!("cargo::rustc-link-search=native={}", out.display());
    println!("cargo::rustc-link-lib=static=lantern_va");
    // dlopen lives in libdl on older C libraries.
    println!("cargo::rustc-link-lib=dl");
}
