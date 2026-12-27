// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Whose turn it is when a PC is busy: sound before everything, video after
//! the person's other programs. A late picture is hardly noticed, late sound
//! is a stutter. Asked for by each thread about itself; not getting it is no
//! problem.

/// How much a thread is in a hurry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// Hands sound to a device or takes it from one: hardly any work, but on
    /// time.
    Sound,
    /// Sends and takes what goes between the PCs.
    Link,
    /// Packs and unpacks pictures: a lot of work.
    Video,
}

/// Set it for the thread that calls this. On Linux only `Video` does
/// something (threads it starts later get the same), because a program may
/// always go later there but not sooner.
pub fn take(turn: Turn) {
    #[cfg(target_os = "linux")]
    if turn == Turn::Video {
        unsafe extern "C" {
            fn setpriority(which: i32, who: u32, nice: i32) -> i32;
        }
        // SAFETY: a plain call. 0, 0 is this thread alone on Linux.
        unsafe { setpriority(0, 0, 5) };
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        let priority = match turn {
            Turn::Sound => 15, // THREAD_PRIORITY_TIME_CRITICAL
            Turn::Link => 2,   // THREAD_PRIORITY_HIGHEST
            Turn::Video => -1, // THREAD_PRIORITY_BELOW_NORMAL
        };
        // SAFETY: plain calls about this thread.
        unsafe { SetThreadPriority(GetCurrentThread(), priority) };
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = turn;
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn nice() -> String {
        let s = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
        // After the name in brackets, the 17th value.
        let rest = s.rsplit(')').next().unwrap();
        rest.split_whitespace().nth(16).unwrap().into()
    }

    #[test]
    fn video_and_the_threads_it_starts_stand_back() {
        let before = nice();
        // Tests started further back than 5 (nice 19, say) stay there: coming
        // forward needs a right that ordinary programs don't have.
        let further_back = before.parse::<i32>().unwrap() > 5;
        let from = before.clone();
        std::thread::spawn(move || {
            take(Turn::Video);
            let now = nice();
            assert!(now == "5" || (further_back && now == from), "{from} became {now}");
            std::thread::spawn(move || assert_eq!(nice(), now)).join().unwrap();
        })
        .join()
        .unwrap();
        take(Turn::Sound);
        assert_eq!(nice(), before, "nobody else does");
    }
}
