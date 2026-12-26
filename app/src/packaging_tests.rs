// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The desktop entry, its icons, the AppStream file and the app itself use
//! one name, so the desktop matches the window to its entry and shows the
//! right icon. Also checks that the package scripts point at files that are
//! there.

const ID: &str = "io.github.fett_ohart.LanternLink";
const ENTRY: &str = include_str!("../../packaging/linux/io.github.fett_ohart.LanternLink.desktop");
const META: &str =
    include_str!("../../packaging/linux/io.github.fett_ohart.LanternLink.metainfo.xml");
const CPP: &str = include_str!("../cpp/widgets_app.cpp");

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn key<'a>(entry: &'a str, k: &str) -> Option<&'a str> {
    entry
        .lines()
        .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
}

#[test]
fn the_desktop_entry_names_the_app_and_its_icon() {
    assert!(ENTRY.starts_with("[Desktop Entry]\n"));
    assert_eq!(key(ENTRY, "Type"), Some("Application"));
    assert_eq!(key(ENTRY, "Name"), Some("Lantern Link"));
    assert_eq!(key(ENTRY, "Exec"), Some("lantern-link"));
    assert_eq!(key(ENTRY, "Icon"), Some(ID));
    assert_eq!(key(ENTRY, "StartupWMClass"), Some("lantern-link"));
    for c in key(ENTRY, "Categories").unwrap().split_terminator(';') {
        assert!(
            ["AudioVideo", "Audio", "Network"].contains(&c),
            "unknown category {c}"
        );
    }
    assert!(key(ENTRY, "Categories").unwrap().ends_with(';'));
}

#[test]
fn the_app_the_login_entry_and_appstream_use_the_same_name() {
    assert!(
        CPP.contains(&format!("setDesktopFileName(QStringLiteral(\"{ID}\"))")),
        "widgets_app.cpp"
    );
    assert!(CPP.contains(&format!("QIcon::fromTheme(QStringLiteral(\"{ID}\")")));
    let login = crate::autostart::entry(std::path::Path::new("/usr/bin/lantern-link")).unwrap();
    assert_eq!(key(&login, "Icon"), Some(ID));
    assert!(META.contains(&format!("<id>{ID}</id>")));
    assert!(META.contains(&format!(
        "<launchable type=\"desktop-id\">{ID}.desktop</launchable>"
    )));
    assert!(META.contains("<binary>lantern-link</binary>"));
    assert!(META.contains(&format!(
        "<release version=\"{}\"",
        env!("CARGO_PKG_VERSION")
    )));
}

#[test]
fn every_icon_and_screenshot_the_packages_use_is_there() {
    let r = root();
    for s in [32, 64, 256, 512] {
        let png = std::fs::read(r.join(format!("assets/lantern-link-{s}.png"))).unwrap();
        let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
        assert_eq!((w, h), (s, s), "lantern-link-{s}.png");
    }
    assert!(r.join("assets/lantern-link.svg").is_file());
    let prefix = "https://raw.githubusercontent.com/Fett-Ohart/Lantern-Link/main/";
    let mut shots = 0;
    for l in META.lines() {
        if let Some(rest) = l.trim().strip_prefix("<image>") {
            let url = rest.strip_suffix("</image>").unwrap();
            let path = url.strip_prefix(prefix).expect(url);
            assert!(r.join(path).is_file(), "{path}");
            shots += 1;
        }
    }
    assert!(shots >= 1);
}

#[test]
fn the_license_files_the_packages_copy_are_there() {
    let r = root();
    let script = std::fs::read_to_string(r.join("packaging/licenses/install.sh")).unwrap();
    for l in script.lines().filter(|l| l.starts_with("put ")) {
        let from = l.split_whitespace().nth(1).unwrap();
        assert!(r.join(from).is_file(), "{from}");
    }
    let crates = std::fs::read_to_string(r.join("packaging/licenses/rust-crates.txt")).unwrap();
    for name in ["== cxx-qt ", "== cxx ", "== snow ", "== spake2 "] {
        assert!(crates.contains(name), "{name}");
    }
}
