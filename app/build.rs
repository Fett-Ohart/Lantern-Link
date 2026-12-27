// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

/// PipeWire's header folders, if its development files are installed. Only
/// the headers are needed: the library itself is opened while the app runs,
/// so the app still starts without PipeWire (and says sound can't move).
fn pipewire_includes() -> Option<Vec<String>> {
    println!("cargo::rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo::rerun-if-changed=cpp/pw_api.h");
    println!("cargo::rerun-if-changed=cpp/pw_watch.h");
    const MISSING: &str = "PipeWire's development files weren't found, so this build can't move sound. Install libpipewire-0.3-dev (Debian, Ubuntu), pipewire-devel (Fedora) or pipewire (Arch), and pkg-config, then build again.";
    let found = std::process::Command::new("pkg-config")
        .args(["--cflags-only-I", "libpipewire-0.3"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok());
    let Some(text) = found else {
        println!("cargo::warning={MISSING}");
        // A path that doesn't exist makes Cargo run this again on every
        // build, so installing PipeWire's files is noticed without a clean.
        println!("cargo::rerun-if-changed=.pipewire-not-found-yet");
        return None;
    };
    Some(
        text.split_whitespace()
            .filter_map(|f| f.strip_prefix("-I"))
            .map(String::from)
            .collect(),
    )
}

/// Every .qml file in a folder, sorted, so a new part of the window is
/// picked up without editing this list.
fn qml_in(dir: &str) -> Vec<String> {
    println!("cargo::rerun-if-changed={dir}");
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .expect("the window's folder")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "qml"))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    files.sort();
    files
}

fn main() {
    // The live sound tests need the PipeWire code this script builds. The
    // Windows app shares sound.rs without it.
    println!("cargo:rustc-check-cfg=cfg(live_sound)");
    println!("cargo:rustc-cfg=live_sound");
    let pipewire = pipewire_includes();
    const DIR: &str = "qml/LanternLink";
    // The pretend Link in sim/ is for the tests and pictures only; the app
    // doesn't carry it.
    let parts = qml_in(DIR);
    let module = QmlModule::new("LanternLink")
        .qml_file(QmlFile::from(format!("{DIR}/style/Theme.qml")).singleton(true))
        .qml_file(QmlFile::from(format!("{DIR}/style/IconPaths.qml")).singleton(true))
        .qml_files(parts);
    let fonts = [
        "Manrope-Bold.ttf",
        "Manrope-Medium.ttf",
        "Manrope-Regular.ttf",
        "Manrope-SemiBold.ttf",
    ];
    let mut resources: Vec<String> = fonts.iter().map(|f| format!("{DIR}/fonts/{f}")).collect();
    resources.push(format!("{DIR}/images/lantern-link-64.png"));
    resources.push(format!("{DIR}/images/lantern-link-showing-64.png"));
    resources.push(format!("{DIR}/images/lantern-link-waiting-64.png"));
    resources.push(format!("{DIR}/images/lantern-link-256.png"));
    let builder = CxxQtBuilder::new_qml_module(module)
        .files(["src/core.rs"])
        .qrc_resources(resources)
        .qt_module("Widgets")
        .cpp_file("cpp/widgets_app.cpp")
        // Link sound in and out through PipeWire (cpp/pw_link_sound.cpp).
        .cpp_file("cpp/pw_link_sound.cpp")
        .cpp_file("cpp/pw_speakers.cpp")
        // Video: the desktop's own dialog for picking a screen or window,
        // pictures through PipeWire, and showing them.
        .qt_module("DBus")
        .qt_module("Quick")
        .cpp_file("cpp/pw_video.cpp")
        // A desktop message that stays, about files that wait.
        .cpp_file("cpp/waiting_notice.h")
        .cpp_file("cpp/waiting_notice.cpp")
        .cpp_file("cpp/portal.h")
        .cpp_file("cpp/portal.cpp")
        .cpp_file("cpp/video_view.h")
        .cpp_file("cpp/video_view.cpp");
    // SAFETY: only adds include folders and one define for our own file.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            if let Some(dirs) = &pipewire {
                for d in dirs {
                    cc.include(d);
                }
                cc.define("LANTERN_HAVE_PIPEWIRE", None);
            }
        })
    };
    builder.build();
    check_compiled_qml();
    if pipewire.is_some() {
        // dlopen lives in libdl on older C libraries.
        println!("cargo::rustc-link-lib=dl");
    }
}

/// Qt 6.4's QML compiler (the Qt on Linux Mint 22) can read a property of
/// an item as if the item were a plain value, for code like
/// `var it = x.activeFocusItem; if (it && !it.visible) ...`, and the app
/// then crashes at start. Stop the build if the compiled QML holds such a
/// read, so it's rewritten (see Main.qml's dropHiddenFocus) before anyone
/// runs it.
fn check_compiled_qml() {
    let Some(out) = std::env::var_os("OUT_DIR") else {
        return;
    };
    let dir = std::path::Path::new(&out).join("qmlcachegen");
    let mut bad = Vec::new();
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "cpp")
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                for line in text.lines() {
                    if line.contains("initGetValueLookup(") && line.contains("*\")") {
                        bad.push(p.display().to_string());
                        break;
                    }
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "This Qt's QML compiler reads an item's property as a plain value in {bad:?}, which crashes \
         the app. Rewrite that check (for example `if (it === null) return` first)."
    );
}
