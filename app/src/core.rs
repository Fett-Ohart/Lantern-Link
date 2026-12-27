// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The window's way into the working Lantern Link (src/engine.rs).
//!
//! QML sees one object, `LinkCore`, with three plain calls that pass JSON;
//! qml/LanternLink/RealLink.qml turns them into the properties and
//! functions the window uses (docs/APP-WINDOW.md). Keeping the bridge this
//! small means the window, the pretend backend and the real one all share
//! one description.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(bool, started_at_login, READ)]
        type LinkCore = super::LinkCoreRust;

        /// Everything the window shows, as JSON, or "" if nothing changed
        /// since the last call.
        #[qinvokable]
        fn poll(self: Pin<&mut LinkCore>) -> QString;

        /// Sound levels per paired PC, as JSON.
        #[qinvokable]
        fn levels(self: &LinkCore) -> QString;

        /// One of the window's commands, its arguments as a JSON list.
        /// Returns the answer as JSON.
        #[qinvokable]
        fn call(self: Pin<&mut LinkCore>, cmd: &QString, args_json: &QString) -> QString;

        /// Start answering a second copy of the app. Call once.
        #[qinvokable]
        fn listen(self: Pin<&mut LinkCore>);

        /// For checking the window by hand: where to save a picture of it
        /// (LANTERN_LINK_PICTURE), or "" to leave it alone.
        #[qinvokable]
        fn picture_path(self: &LinkCore) -> QString;

        /// "Check for updates" (src/app_update.rs): "check", "install", or
        /// "" to only ask. Answers {step, version, apt} as JSON.
        #[qinvokable]
        fn app_update(self: &LinkCore, what: &QString) -> QString;

        /// Whether the desktop's tray is there now.
        #[qinvokable]
        fn tray_ready(self: &LinkCore) -> bool;

        /// A desktop message about files that wait for an answer. It stays
        /// until it's pressed or put away; "" takes it away.
        #[qinvokable]
        fn tell_waiting(self: &LinkCore, title: &QString, text: &QString);

        /// Open the desktop's window for picking files to send to a PC.
        #[qinvokable]
        fn pick_files(self: &LinkCore, pc: &QString, title: &QString);

        /// The same for a folder to save files in. `what` comes back with it.
        #[qinvokable]
        fn pick_folder(self: &LinkCore, what: &QString, title: &QString);

        /// They were picked: one address on each line.
        #[qsignal]
        fn files_picked(self: Pin<&mut LinkCore>, pc: QString, list: QString);

        /// Lantern Link was opened again: show the window.
        #[qsignal]
        fn show_requested(self: Pin<&mut LinkCore>);
    }

    impl cxx_qt::Threading for LinkCore {}
}

use crate::engine::{Engine, Options, Watched, picture};
use crate::router::RouterLook;
use crate::settings::config_dir;
use crate::sound::SoundSystem;
use crate::{app_instance, autostart};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use lantern_link::net::HOME_PORT;
use lantern_video::live::Shot;
use serde_json::Value;
use std::net::SocketAddr;
use std::pin::Pin;

pub struct LinkCoreRust {
    engine: Engine,
    last: String,
    started_at_login: bool,
    listening: bool,
}

static PROGRAM: crate::app_update::Program = crate::app_update::Program {
    package: "lantern-link",
    repo: "Fett-Ohart/Lantern-Link",
    tag: "v",
    version: env!("CARGO_PKG_VERSION"),
};

/// The real Link: this PC's key in the settings folder, Link's own port,
/// PCs at home found by a broadcast, sound through PipeWire.
pub fn real_options() -> Options {
    let dir = config_dir();
    let key = dir.as_ref().map(|d| d.join("link-key"));
    Options {
        bind: format!("0.0.0.0:{HOME_PORT}"),
        find_at: vec![SocketAddr::from(([255, 255, 255, 255], HOME_PORT))],
        dir,
        make_lock: Box::new(move || {
            let path = key
                .as_ref()
                .ok_or_else(|| "Lantern Link couldn't find your settings folder.".to_string())?;
            lantern_lock::key_file::load_or_make(path)
                .map(|l| Box::new(l) as Box<dyn lantern_link::lock::Lock>)
                .map_err(|e| key_error_text(e.kind()))
        }),
        sound: SoundSystem::pipewire(),
        video: crate::video_linux::system(),
        router: RouterLook::Home,
        router_port: HOME_PORT,
        plat: if cfg!(windows) { "windows" } else { "linux" },
    }
}

/// What to say when this PC's key can't be read or saved.
fn key_error_text(kind: std::io::ErrorKind) -> String {
    use std::io::ErrorKind as K;
    match kind {
        K::InvalidData => "This PC's secret key for locking the sound is damaged, so Lantern Link isn't connecting. Nothing was sent. A new key fixes it, but you'll need to pair your PCs again.".to_string(),
        K::PermissionDenied | K::ReadOnlyFilesystem => "Lantern Link isn't allowed to read or save this PC's key in its settings folder (lantern-link, inside the .config folder in your home folder), so it isn't connecting. Nothing was sent. This usually happens after an app was run as administrator (with sudo).".to_string(),
        K::StorageFull | K::QuotaExceeded => "Lantern Link couldn't save this PC's key because your home folder is full, so it isn't connecting. Nothing was sent. Free up some space and start Lantern Link again.".to_string(),
        _ => "Lantern Link couldn't read or save this PC's key in your settings folder, so it isn't connecting. Nothing was sent.".to_string(),
    }
}

impl Default for LinkCoreRust {
    fn default() -> Self {
        let engine = Engine::start(real_options());
        *WATCHED.lock().unwrap_or_else(|e| e.into_inner()) = Some(engine.watched());
        let _ = sync_login(&engine, false);
        LinkCoreRust {
            engine,
            last: String::new(),
            started_at_login: crate::started_at_login(),
            listening: false,
        }
    }
}

/// "Start Lantern Link when I log in" is a login entry
/// (src/autostart.rs). It's written once the welcome page is done, kept
/// pointing at this copy (an AppImage that moved), and removed when the
/// switch goes off. If it can't be written, the switch goes back off and
/// the reason is returned for the window to show.
///
/// At start-up the login entry itself wins: if it was removed or switched off
/// in the desktop's own startup settings, the switch here follows it.
fn sync_login(engine: &Engine, from_window: bool) -> Result<(), &'static str> {
    let snap = engine.snapshot();
    if snap["firstRun"].as_bool() != Some(false) {
        return Ok(());
    }
    let want = snap["startAtLogin"].as_bool() == Some(true);
    if !from_window {
        let on = autostart::is_on();
        if want != on {
            let _ = engine.call("set", &[Value::from("startAtLogin"), Value::from(on)]);
        }
        if on {
            autostart::refresh();
        }
        return Ok(());
    }
    if want == autostart::is_on() {
        autostart::refresh();
        engine.set_login_trouble("");
        return Ok(());
    }
    let done = autostart::set(want);
    match done {
        Ok(()) => engine.set_login_trouble(""),
        Err(why) => {
            if want {
                let _ = engine.call("set", &[Value::from("startAtLogin"), Value::from(false)]);
            }
            // Shown on Your PCs until it works.
            engine.set_login_trouble(why);
        }
    }
    done
}

impl qobject::LinkCore {
    pub fn poll(mut self: Pin<&mut Self>) -> QString {
        let now = self.rust().engine.snapshot().to_string();
        if now == self.rust().last {
            return QString::default();
        }
        self.as_mut().rust_mut().get_mut().last = now.clone();
        QString::from(&now)
    }

    pub fn levels(&self) -> QString {
        QString::from(&self.rust().engine.levels().to_string())
    }

    pub fn call(mut self: Pin<&mut Self>, cmd: &QString, args_json: &QString) -> QString {
        let cmd = cmd.to_string();
        let args = match serde_json::from_str::<Value>(&args_json.to_string()) {
            Ok(Value::Array(a)) => a,
            _ => Vec::new(),
        };
        let answer = self.rust().engine.call(&cmd, &args);
        let key = args.first().and_then(Value::as_str);
        if cmd == "set"
            && matches!(key, Some("startAtLogin" | "firstRun"))
            && answer == Value::Bool(true)
            && let Err(why) = sync_login(&self.rust().engine, true)
        {
            self.as_mut().rust_mut().get_mut().last.clear();
            return QString::from(&Value::from(why).to_string());
        }
        QString::from(&answer.to_string())
    }

    pub fn tray_ready(&self) -> bool {
        // SAFETY: a plain question to Qt, asked on the window's thread.
        unsafe { lantern_link_tray_available() != 0 }
    }

    pub fn tell_waiting(&self, title: &QString, text: &QString) {
        let c = |t: &QString| std::ffi::CString::new(t.to_string().replace('\0', "")).unwrap_or_default();
        let (title, text) = (c(title), c(text));
        // SAFETY: two C strings, on the window's thread.
        unsafe { lantern_link_ask(title.as_ptr(), text.as_ptr()) }
    }

    pub fn pick_files(&self, pc: &QString, title: &QString) {
        self.pick(pc, title, false);
    }

    pub fn pick_folder(&self, what: &QString, title: &QString) {
        self.pick(what, title, true);
    }

    fn pick(&self, what: &QString, title: &QString, folder: bool) {
        *PICKING.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.qt_thread());
        let text = |t: &QString| std::ffi::CString::new(t.to_string().replace('\0', ""));
        if let (Ok(pc), Ok(title)) = (text(what), text(title)) {
            // SAFETY: two C strings, on the window's thread.
            unsafe { lantern_link_pick_files(pc.as_ptr(), title.as_ptr(), folder.into()) };
        }
    }

    pub fn app_update(&self, what: &QString) -> QString {
        use crate::app_update;
        match what.to_string().as_str() {
            "check" => app_update::check(&PROGRAM),
            "install" => app_update::install(&PROGRAM),
            _ => {}
        }
        QString::from(&app_update::state(&PROGRAM))
    }

    pub fn picture_path(&self) -> QString {
        QString::from(&std::env::var("LANTERN_LINK_PICTURE").unwrap_or_default())
    }

    pub fn listen(mut self: Pin<&mut Self>) {
        if self.rust().listening {
            return;
        }
        let taken = crate::CLAIMED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(listener) = taken {
            self.as_mut().rust_mut().get_mut().listening = true;
            let qt = self.qt_thread();
            app_instance::serve(listener, move || qt.queue(|me| me.show_requested()).is_ok());
        }
    }
}

/// Where the picked files go.
static PICKING: std::sync::Mutex<Option<cxx_qt::CxxQtThread<qobject::LinkCore>>> =
    std::sync::Mutex::new(None);

/// For cpp/widgets_app.cpp: the files picked. The window hears of it a moment
/// later, when nothing else is using it.
///
/// # Safety
/// Both are C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn lantern_link_files_picked(
    pc: *const std::ffi::c_char,
    list: *const std::ffi::c_char,
) {
    // SAFETY: the caller's promise.
    let text = |p| {
        unsafe { std::ffi::CStr::from_ptr(p) }
            .to_string_lossy()
            .into_owned()
    };
    let (pc, list) = (text(pc), text(list));
    if let Some(qt) = &*PICKING.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = qt.queue(move |me| me.files_picked(QString::from(&pc), QString::from(&list)));
    }
}

/// The pictures being watched, for the part of the window that shows them.
static WATCHED: std::sync::Mutex<Option<Watched>> = std::sync::Mutex::new(None);

/// For cpp/video_view.cpp: the picture due now from the PC `pc`, if it's a
/// newer one than `n`. Kept until `lantern_link_picture_done`.
///
/// # Safety
/// `pc` is a C string and the other pointers can be written to.
#[unsafe(no_mangle)]
unsafe extern "C" fn lantern_link_picture(
    pc: *const std::ffi::c_char,
    n: *mut u64,
    pixels: *mut *const u8,
    w: *mut u32,
    h: *mut u32,
) -> *const Shot {
    // SAFETY: the caller's promise.
    let (id, have) = unsafe { (std::ffi::CStr::from_ptr(pc).to_string_lossy(), *n) };
    let watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(shot) = watched.and_then(|w| picture(&w, &id, have)) else {
        return std::ptr::null();
    };
    // SAFETY: the caller's promise; the pixels live as long as the shot.
    unsafe {
        (*n, *pixels, *w, *h) = (shot.n, shot.pixels.as_ptr(), shot.w as u32, shot.h as u32);
    }
    std::sync::Arc::into_raw(shot)
}

/// Gives a picture back.
///
/// # Safety
/// `shot` came from `lantern_link_picture` and is given back once.
#[unsafe(no_mangle)]
unsafe extern "C" fn lantern_link_picture_done(shot: *const Shot) {
    // SAFETY: the caller's promise.
    drop(unsafe { std::sync::Arc::from_raw(shot) });
}

unsafe extern "C" {
    /// cpp/widgets_app.cpp
    fn lantern_link_tray_available() -> i32;
    /// cpp/waiting_notice.cpp
    fn lantern_link_ask(title: *const std::ffi::c_char, text: *const std::ffi::c_char);
    fn lantern_link_pick_files(
        what: *const std::ffi::c_char,
        title: *const std::ffi::c_char,
        folder: std::ffi::c_int,
    );
}

#[cfg(test)]
mod key_text_tests {
    use super::key_error_text;
    use std::io::ErrorKind as K;

    #[test]
    fn a_key_problem_is_explained_by_its_cause() {
        assert!(key_error_text(K::InvalidData).contains("damaged"));
        assert!(key_error_text(K::PermissionDenied).contains("with sudo"));
        assert!(key_error_text(K::ReadOnlyFilesystem).contains("isn't allowed"));
        assert!(key_error_text(K::StorageFull).contains("full"));
        let other = key_error_text(K::Other);
        assert!(!other.contains("damaged") && !other.contains("sudo") && !other.contains("full"));
        for k in [
            K::InvalidData,
            K::PermissionDenied,
            K::StorageFull,
            K::Other,
        ] {
            assert!(key_error_text(k).contains("Nothing was sent."));
        }
    }
}
