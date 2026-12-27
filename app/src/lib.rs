// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The Lantern Link app: the window, and the working Link behind it on top
//! of the shared Link core (crates/lantern-link).
pub mod app_instance;
pub mod app_update;
pub mod autostart;
pub mod camera;
pub mod core;
pub mod engine;
#[cfg(test)]
mod packaging_tests;
pub mod router;
pub mod settings;
pub mod sound;
pub mod video;
pub mod video_linux;
pub mod x11;

/// This copy's socket, taken at start (see app_instance.rs).
pub(crate) static CLAIMED: std::sync::Mutex<Option<app_instance::Claimed>> =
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
    if std::env::args().nth(1).as_deref() == Some(video_linux::LOOK_FOR_CARD) {
        return video_linux::look_for_card();
    }
    // Only one copy at a time. Started at login while a copy is already
    // running: nothing to do. Opened again from the app menu: the running
    // copy shows its window instead.
    let paths = app_instance::socket_paths();
    let ask_any = || {
        paths
            .iter()
            .any(|p| app_instance::ask_running_copy_to_show(p))
    };
    if started_at_login() && paths.iter().any(|p| app_instance::is_running(p)) {
        return 0;
    }
    if ask_any() {
        println!("Lantern Link is already running, so its window was brought up.");
        return 0;
    }

    // Take the socket now, before Link starts, so two copies started at the
    // same moment can't both run. The window serves it once it's up. The
    // first place that works is used; a place in use means another copy.
    // A copy that is closing doesn't answer: wait a few seconds for it to
    // finish, then start. One that never answers (stuck) isn't waited for
    // long.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    'claim: loop {
        let mut busy = false;
        for path in &paths {
            match app_instance::claim(path) {
                Ok(claimed) => {
                    *CLAIMED.lock().unwrap_or_else(|e| e.into_inner()) = Some(claimed);
                    break 'claim;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    busy = true;
                    break;
                }
                // This place can't hold the socket (its folder isn't private
                // or can't be made): try the next.
                Err(_) => {}
            }
        }
        // No place could hold it: run without it.
        if !busy {
            break;
        }
        if started_at_login() {
            return 0;
        }
        if ask_any() {
            println!("Lantern Link is already running, so its window was brought up.");
            return 0;
        }
        if std::time::Instant::now() >= until {
            eprintln!(
                "Another Lantern Link is running but isn't answering, so this one won't start. If it doesn't close by itself in a moment, end it in your system monitor and try again."
            );
            return 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }

    // Before anything opens a connection to an X11 desktop.
    x11::prepare();
    // A Qt Widgets app object, because the tray menu needs Widgets on KDE
    // (see cpp/widgets_app.cpp).
    let name = std::ffi::CString::new("Lantern Link").expect("no zero bytes");
    // SAFETY: made once, on the main thread, before any other Qt object.
    let app = unsafe { lantern_link_app_new(name.as_ptr()) };
    // SAFETY: tells QML about one more kind of item, before any is made.
    unsafe { lantern_link_register_video() };
    let mut engine = QQmlApplicationEngine::new();
    let mut loaded = false;
    if let Some(mut engine) = engine.as_mut() {
        // Qt 6.5 and later look here by default; Qt 6.4 needs telling.
        engine
            .as_mut()
            .add_import_path(&QString::from("qrc:/qt/qml"));
        engine.as_mut().load(&QUrl::from(
            "qrc:/qt/qml/LanternLink/qml/LanternLink/App.qml",
        ));
        let ptr: *const QQmlApplicationEngine = &*engine;
        // SAFETY: a live engine, asked on the thread that made it.
        loaded = unsafe { lantern_link_engine_loaded(ptr.cast()) } == 1;
    }
    let code = if app.is_null() {
        1
    } else if !loaded {
        // Running on with no window would leave an invisible copy that
        // every later start quietly hands over to.
        eprintln!(
            "Lantern Link couldn't open its window. A part of Qt it needs may be missing \
             (Qt Quick Controls). The messages above say which."
        );
        1
    } else {
        // SAFETY: `app` is the live app object made above, on this thread.
        unsafe { lantern_link_app_exec(app) }
    };
    app_instance::QUITTING.store(true, std::sync::atomic::Ordering::SeqCst);
    // Close the window and Link properly, but leave Qt's own last clean-up
    // to the system: Qt 6.4 can crash in it when fonts were loaded from
    // inside the app. The app object is never deleted, for the same reason.
    drop(engine);
    code
}

unsafe extern "C" {
    fn lantern_link_register_video();
    fn lantern_link_app_new(name_utf8: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    fn lantern_link_app_exec(app: *mut std::ffi::c_void) -> i32;
    fn lantern_link_engine_loaded(engine: *const std::ffi::c_void) -> i32;
}
