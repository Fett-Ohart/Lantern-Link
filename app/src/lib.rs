// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The Lantern Link app: the window, and the working Link behind it on top
//! of the shared Link core (crates/lantern-link).
pub mod app_instance;
pub mod autostart;
pub mod core;
pub mod engine;
pub mod router;
pub mod settings;
pub mod sound;

/// This copy's socket, taken at start (see app_instance.rs).
pub(crate) static CLAIMED: std::sync::Mutex<Option<std::os::unix::net::UnixListener>> =
    std::sync::Mutex::new(None);

/// Started by the login entry (`lantern-link login`): wait in the tray.
pub fn started_at_login() -> bool {
    std::env::args().nth(1).as_deref() == Some("login")
}

/// Open the window (or, at login, wait in the tray). Returns the exit code.
pub fn run() -> i32 {
    use cxx_qt_lib::{QQmlApplicationEngine, QString, QUrl};

    if std::env::args()
        .nth(1)
        .as_deref()
        .is_some_and(|a| a == "--version" || a == "-V")
    {
        println!("Lantern Link {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    // Only one copy at a time. Started at login while a copy is already
    // running: nothing to do. Opened again from the app menu: the running
    // copy shows its window instead.
    let path = app_instance::socket_path();
    if started_at_login() && app_instance::is_running(&path) {
        return 0;
    }
    if app_instance::ask_running_copy_to_show(&path) {
        println!("Lantern Link is already running, so its window was brought up.");
        return 0;
    }

    // Take the socket now, before Link starts, so two copies started at the
    // same moment can't both run. The window serves it once it's up.
    match app_instance::claim(&path) {
        Ok(listener) => *CLAIMED.lock().unwrap_or_else(|e| e.into_inner()) = Some(listener),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if !started_at_login() {
                app_instance::ask_running_copy_to_show(&path);
            }
            return 0;
        }
        // The socket can't be made (no runtime folder): run without it.
        Err(_) => {}
    }

    // A Qt Widgets app object, because the tray menu needs Widgets on KDE
    // (see cpp/widgets_app.cpp).
    let name = std::ffi::CString::new("Lantern Link").expect("no zero bytes");
    // SAFETY: made once, on the main thread, before any other Qt object.
    let app = unsafe { lantern_link_app_new(name.as_ptr()) };
    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine) = engine.as_mut() {
        // Qt 6.5 and later look here by default; Qt 6.4 needs telling.
        engine
            .as_mut()
            .add_import_path(&QString::from("qrc:/qt/qml"));
        engine.load(&QUrl::from(
            "qrc:/qt/qml/LanternLink/qml/LanternLink/App.qml",
        ));
    }
    // SAFETY: `app` is the live app object made above, on this thread.
    let code = if app.is_null() {
        1
    } else {
        unsafe { lantern_link_app_exec(app) }
    };
    // Close the window and Link properly, but leave Qt's own last clean-up
    // to the system: Qt 6.4 can crash in it when fonts were loaded from
    // inside the app. The app object is never deleted, for the same reason.
    drop(engine);
    code
}

unsafe extern "C" {
    fn lantern_link_app_new(name_utf8: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    fn lantern_link_app_exec(app: *mut std::ffi::c_void) -> i32;
}
