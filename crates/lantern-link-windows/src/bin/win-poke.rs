// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! A test helper for developers: sends Lantern Link's window the messages a
//! person's clicks would (Close, Minimize, a click on the tray icon) and
//! says whether the window shows, for checks under Wine. Not shipped.

#[cfg(windows)]
fn main() {
    type H = *mut std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> H;
        fn PostMessageW(h: H, m: u32, w: usize, l: isize) -> i32;
        fn IsWindowVisible(h: H) -> i32;
        fn IsIconic(h: H) -> i32;
    }
    let class: Vec<u16> = "LanternLinkWindow".encode_utf16().chain(Some(0)).collect();
    // SAFETY: plain calls on another program's window.
    unsafe {
        let h = FindWindowW(class.as_ptr(), std::ptr::null());
        if h.is_null() {
            println!("no window");
            std::process::exit(1);
        }
        match std::env::args().nth(1).as_deref() {
            Some("close") => drop(PostMessageW(h, 0x10, 0, 0)),
            Some("minimize") => drop(PostMessageW(h, 0x112, 0xF020, 0)),
            Some("tray-click") => drop(PostMessageW(h, 0x8002, 1, 0x202)),
            Some("tray-menu") => drop(PostMessageW(h, 0x8002, 1, 0x205)),
            Some("message-click") => drop(PostMessageW(h, 0x8002, 1, 0x405)),
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
        println!("visible={} minimized={}", IsWindowVisible(h), IsIconic(h));
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("win-poke is a Windows test helper.");
}
