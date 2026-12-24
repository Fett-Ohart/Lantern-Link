// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Builds our copy of libvpx (crates/libvpx) with its own configure and
//! make, our copy of dav1d (dav1d.rs), and the small C files that join them
//! to Rust. All stay in Cargo's output folder and are only built again when
//! their files change.
mod dav1d;
mod va;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(cmd: &mut Command, what: &str) {
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("{what}: couldn't start {cmd:?}: {e}"));
    if !out.status.success() {
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text);
        let tail: Vec<&str> = text.lines().rev().take(30).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        panic!("{what} failed:\n{}", tail.join("\n"));
    }
}

fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").output().is_ok()
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

fn main() {
    let here = PathBuf::from(env("CARGO_MANIFEST_DIR"));
    let vpx = here
        .join("../libvpx")
        .canonicalize()
        .expect("crates/libvpx");
    println!("cargo::rerun-if-changed=build");
    println!("cargo::rerun-if-changed=c/vpx_join.c");
    println!("cargo::rerun-if-changed={}", vpx.display());
    let (arch, os) = (env("CARGO_CFG_TARGET_ARCH"), env("CARGO_CFG_TARGET_OS"));
    let (target, cross) = match (arch.as_str(), os.as_str()) {
        ("x86_64", "linux") => ("x86_64-linux-gcc", ""),
        ("aarch64", "linux") => ("arm64-linux-gcc", ""),
        ("x86_64", "windows") => ("x86_64-win64-gcc", "x86_64-w64-mingw32-"),
        _ => panic!("Lantern Link's video isn't set up for {arch} {os} yet"),
    };
    for tool in ["make", "perl"] {
        assert!(
            have(tool),
            "Building Lantern Link's video needs {tool}. Install it, then build again."
        );
    }
    assert!(
        arch != "x86_64" || have("nasm"),
        "Building Lantern Link's video needs nasm. Install the nasm package, then build again."
    );
    if os == "linux" {
        va::build(&here, &PathBuf::from(env("OUT_DIR")).join("va"), cross);
    }
    println!("cargo::rustc-check-cfg=cfg(have_va)");
    dav1d::build(&here, &PathBuf::from(env("OUT_DIR")).join("dav1d"), cross);
    let out = PathBuf::from(env("OUT_DIR")).join("vpx");
    // From nothing each time: its make doesn't notice changed files when
    // `libvpx.a` is there already. This only runs when something changed.
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("the output folder");
    let mut conf = Command::new(vpx.join("configure"));
    conf.current_dir(&out).env("CROSS", cross).args([
        &format!("--target={target}"),
        "--enable-vp9",
        "--disable-vp8",
        "--enable-static",
        "--disable-shared",
        "--enable-pic",
        "--enable-realtime-only",
        "--enable-runtime-cpu-detect",
        // Bigger pictures than 8K are refused before any memory is taken.
        "--size-limit=7680x4320",
        // Never used here, and where most of its past security bugs were.
        "--disable-postproc",
        "--disable-vp9-postproc",
        "--disable-examples",
        "--disable-tools",
        "--disable-docs",
        "--disable-unit-tests",
        "--disable-webm-io",
        "--disable-libyuv",
    ]);
    if arch == "x86_64" {
        conf.arg("--as=nasm");
    }
    run(&mut conf, "Setting up libvpx");
    let jobs = std::env::var("NUM_JOBS").unwrap_or_else(|_| "2".into());
    run(
        Command::new("make")
            .current_dir(&out)
            // Cargo's own job server isn't meant for it.
            .env_remove("MAKEFLAGS")
            .env_remove("MFLAGS")
            .args(["-j", &jobs, "libvpx.a"]),
        "Building libvpx",
    );
    let cc = format!("{cross}gcc");
    let obj = out.join("vpx_join.o");
    run(
        Command::new(&cc)
            .args(["-O2", "-fPIC", "-Wall", "-Wextra", "-Werror", "-c"])
            .arg(here.join("c/vpx_join.c"))
            .arg("-I")
            .arg(&vpx)
            .arg("-I")
            .arg(&out)
            .arg("-o")
            .arg(&obj),
        "Building vpx_join.c",
    );
    let lib = out.join("liblantern_vpx_join.a");
    let _ = std::fs::remove_file(&lib);
    run(
        Command::new(format!("{cross}ar"))
            .arg("crs")
            .arg(&lib)
            .arg(&obj),
        "Packing vpx_join",
    );
    link(&out);
}

fn link(out: &Path) {
    println!("cargo::rustc-link-search=native={}", out.display());
    println!("cargo::rustc-link-lib=static=lantern_vpx_join");
    println!("cargo::rustc-link-lib=static=vpx");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // mingw's threads, inside the program: no extra file to ship.
        let at = Command::new("x86_64-w64-mingw32-gcc")
            .arg("-print-file-name=libwinpthread.a")
            .output()
            .expect("mingw's gcc");
        let at = String::from_utf8_lossy(&at.stdout).trim().to_string();
        let dir = Path::new(&at).parent().expect("libwinpthread.a's folder");
        println!("cargo::rustc-link-search=native={}", dir.display());
        println!("cargo::rustc-link-lib=static=winpthread");
    }
}
