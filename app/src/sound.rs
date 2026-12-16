// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Sound in and out for Lantern Link, behind small traits so the engine's
//! tests run with pretend sound. `SoundSystem::pipewire` is the real one
//! (cpp/pw_link_sound.cpp).

#[cfg(not(windows))]
use lantern_link::link_api::BLOCK_SAMPLES;
#[cfg(not(windows))]
use std::ffi::{CStr, CString, c_char, c_void};

/// What to read for sending.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum InKind {
    /// Everything you hear: the default output's monitor.
    All,
    /// One microphone or other input, by device name.
    Mic(String),
    /// One of Lantern Audio's mixes, by device name.
    Mix(String),
    /// A sound device of our own, "Lantern Link: to <PC>", for apps to play
    /// into: device name and the name shown.
    Apps(String, String),
    /// Windows: one app's sound, by its program file ("Spotify.exe").
    App(String),
}

/// Sound read in Link's 5 ms blocks.
pub trait SoundIn: Send {
    fn take_block(&mut self) -> Option<Vec<i16>>;
    /// False once the device went away (it's opened again later).
    fn alive(&self) -> bool {
        true
    }
}

/// Sound played on this PC.
pub trait SoundOut: Send {
    fn push(&mut self, samples: &[i16]);
    fn alive(&self) -> bool {
        true
    }
}

/// A sound device, as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub label: String,
}

/// The devices on this PC that Link cares about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub mics: Vec<Device>,
    /// Lantern Audio's mixes are there (so it's running).
    pub lantern: bool,
    /// PipeWire has sound devices of its own. Where PulseAudio does the
    /// sound (Linux Mint 21, say), PipeWire runs for video only and has none.
    pub handles_sound: bool,
    /// Windows: the outputs received sound can play on.
    pub outputs: Vec<Device>,
    /// Windows: the apps playing sound now (name: program file).
    pub apps: Vec<Device>,
}

type OpenIn = Box<dyn FnMut(&InKind) -> Option<Box<dyn SoundIn>> + Send>;
type OpenOut = Box<dyn FnMut(&str, &str) -> Option<Box<dyn SoundOut>> + Send>;
pub type List = Box<dyn FnMut() -> Option<Devices> + Send>;

/// Opens sound to send and devices to play into.
pub struct SoundSystem {
    pub open_in: OpenIn,
    /// Device name and the name shown in sound settings.
    pub open_out: OpenOut,
    pub list: List,
    /// True when sound can work at all (PipeWire was found).
    pub works: bool,
}

/// Lantern Audio's mixes, by the window's names.
pub fn lantern_mix_node(mix: &str) -> &'static str {
    match mix {
        "personal" => "lantern_audio.mix.you",
        "chat" => "lantern_audio.mix.voicechat",
        _ => "lantern_audio.mix.stream",
    }
}

#[cfg(not(windows))]
unsafe extern "C" {
    fn ll_capture_new(target: *const c_char, capture_sink: i32) -> *mut c_void;
    fn ll_sink_new(node_name: *const c_char, description: *const c_char) -> *mut c_void;
    fn ll_source_new(node_name: *const c_char, description: *const c_char) -> *mut c_void;
    fn ll_take(handle: *mut c_void, out: *mut i16, samples: usize) -> usize;
    fn ll_push(handle: *mut c_void, samples: *const i16, count: usize);
    fn ll_alive(handle: *mut c_void) -> i32;
    fn ll_free(handle: *mut c_void);
    fn ll_list_devices() -> *mut c_char;
    fn ll_free_text(text: *mut c_char);
    fn ll_sound_works() -> i32;
}

#[cfg(not(windows))]
/// One PipeWire stream, closed when dropped.
struct Pw(*mut c_void);

#[cfg(not(windows))]
// SAFETY: the C++ side guards each stream's store with a mutex and runs
// PipeWire on the stream's own loop thread; the handle is only freed once,
// by Drop.
unsafe impl Send for Pw {}

#[cfg(not(windows))]
impl Drop for Pw {
    fn drop(&mut self) {
        // SAFETY: a live handle from ll_*_new, freed exactly once.
        unsafe { ll_free(self.0) }
    }
}

#[cfg(not(windows))]
impl SoundIn for Pw {
    fn take_block(&mut self) -> Option<Vec<i16>> {
        let mut out = vec![0i16; BLOCK_SAMPLES];
        // SAFETY: `out` holds BLOCK_SAMPLES samples.
        let n = unsafe { ll_take(self.0, out.as_mut_ptr(), BLOCK_SAMPLES) };
        (n == BLOCK_SAMPLES).then_some(out)
    }
    fn alive(&self) -> bool {
        // SAFETY: a live handle.
        unsafe { ll_alive(self.0) != 0 }
    }
}

#[cfg(not(windows))]
impl SoundOut for Pw {
    fn push(&mut self, samples: &[i16]) {
        // SAFETY: the slice is valid for its length.
        unsafe { ll_push(self.0, samples.as_ptr(), samples.len()) }
    }
    fn alive(&self) -> bool {
        // SAFETY: a live handle.
        unsafe { ll_alive(self.0) != 0 }
    }
}

#[cfg(not(windows))]
fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

#[cfg(not(windows))]
fn wrap(h: *mut c_void) -> Option<Pw> {
    (!h.is_null()).then_some(Pw(h))
}

#[cfg(not(windows))]
/// Read PipeWire's device list (one "class, name, label" line each).
fn pipewire_devices() -> Option<Devices> {
    // SAFETY: returns a C string we own, or null.
    let p = unsafe { ll_list_devices() };
    if p.is_null() {
        return None;
    }
    // SAFETY: a valid C string from ll_list_devices.
    let text = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    // SAFETY: freed once, with the matching function.
    unsafe { ll_free_text(p) };
    Some(parse_devices(&text))
}

/// Turn the device list into microphones and whether Lantern Audio's mixes
/// are there. Lantern Link's own devices are never offered as microphones.
pub fn parse_devices(text: &str) -> Devices {
    let mut d = Devices::default();
    for line in text.lines() {
        let mut f = line.split('\t');
        let (Some(class), Some(name), Some(label)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        if name.starts_with("lantern_audio.mix.") {
            d.lantern = true;
        }
        if (class.starts_with("Audio/Sink") || class.starts_with("Audio/Source"))
            && !name.starts_with("lantern_link.")
        {
            d.handles_sound = true;
        }
        if class.starts_with("Audio/Source")
            && !name.starts_with("lantern_link.")
            && !name.starts_with("lantern_audio.link")
            && !d.mics.iter().any(|m| m.name == name)
        {
            let label = if label.trim().is_empty() {
                name
            } else {
                label.trim()
            };
            d.mics.push(Device {
                name: name.into(),
                label: label.into(),
            });
        }
    }
    d.mics.sort_by_key(|a| a.label.to_lowercase());
    d
}

#[cfg(not(windows))]
impl SoundSystem {
    /// The real one: PipeWire.
    pub fn pipewire() -> SoundSystem {
        SoundSystem {
            open_in: Box::new(|kind| {
                // SAFETY: the strings live until the call returns.
                let h = unsafe {
                    match kind {
                        InKind::All => ll_capture_new(c("").as_ptr(), 1),
                        InKind::Mic(name) => ll_capture_new(c(name).as_ptr(), 0),
                        InKind::Mix(name) => ll_capture_new(c(name).as_ptr(), 1),
                        InKind::Apps(name, label) => {
                            ll_sink_new(c(name).as_ptr(), c(label).as_ptr())
                        }
                        // Only on Windows.
                        InKind::App(_) => std::ptr::null_mut(),
                    }
                };
                wrap(h).map(|s| Box::new(s) as Box<dyn SoundIn>)
            }),
            open_out: Box::new(|name, label| {
                // SAFETY: the strings live until the call returns.
                let h = unsafe { ll_source_new(c(name).as_ptr(), c(label).as_ptr()) };
                wrap(h).map(|s| Box::new(s) as Box<dyn SoundOut>)
            }),
            list: Box::new(pipewire_devices),
            // SAFETY: no arguments; only reports whether PipeWire was opened.
            works: unsafe { ll_sound_works() != 0 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_list_offers_inputs_but_never_our_own() {
        let d = parse_devices(
            "Audio/Sink\talsa_output.pci\tSpeakers\n\
             Audio/Source\talsa_input.usb\tUSB microphone\n\
             Audio/Source\tlantern_link.from.0a0b0c0d\tLantern Link: from Desk PC\n\
             Audio/Source/Virtual\tcapture.card\t\n\
             Audio/Sink\tlantern_audio.mix.stream\tLantern Stream mix\n\
             junk line\n",
        );
        assert!(d.lantern);
        assert_eq!(
            d.mics,
            vec![
                Device {
                    name: "capture.card".into(),
                    label: "capture.card".into()
                },
                Device {
                    name: "alsa_input.usb".into(),
                    label: "USB microphone".into()
                }
            ]
        );
        assert!(!parse_devices("Audio/Sink\tx\ty\n").lantern);
        assert!(d.handles_sound);
        // PipeWire with only Lantern Link's own devices isn't doing the sound.
        assert!(
            !parse_devices(
                "Audio/Source\tlantern_link.from.0a0b0c0d\tLantern Link: from Desk PC\n"
            )
            .handles_sound
        );
        assert!(!parse_devices("").handles_sound);
    }
}
