// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
use super::*;

const A: LinkId = LinkId([1; 16]);
const B: LinkId = LinkId([2; 16]);

/// A folder of its own for one test, gone afterwards.
struct Place(PathBuf);
impl Place {
    fn new() -> Place {
        let id: [u8; 8] = random_bytes();
        let p = std::env::temp_dir().join(format!("lantern-files-{:016x}", u64::from_le_bytes(id)));
        std::fs::create_dir_all(p.join("from")).unwrap();
        Place(p)
    }
    fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let p = self.0.join("from").join(name);
        std::fs::write(&p, data).unwrap();
        p
    }
    fn to(&self) -> PathBuf {
        self.0.join("to")
    }
    fn saved(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.to())
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        // Wine keeps Windows' mark for downloads as a file of its own.
        v.retain(|n| !n.ends_with(":Zone.Identifier"));
        v.sort();
        v
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// Two PCs with a line between them that carries so many bytes a second,
/// holds what's too much in a queue, loses some packets and stands still now
/// and then. Time is pretend; only the disks are real.
struct Net {
    a: Files,
    b: Files,
    now: u64,
    /// (arrives, for b, message)
    air: VecDeque<(u64, bool, Vec<u8>)>,
    bytes_a_second: f64,
    free_at: [f64; 2],
    delay: u64,
    lose_every: u32,
    sent: u32,
    /// Stands still for `.1` every `.0`.
    stall: (u64, u64),
    live: bool,
    up: bool,
    /// How long each packet waited in the queue.
    waits: Vec<u64>,
    /// Real time (us) for every 4 ms of pretend time.
    pace: u64,
}

impl Net {
    fn new(mb_a_second: f64) -> Net {
        Net {
            a: Files::default(),
            b: Files::default(),
            now: 1_000_000,
            air: VecDeque::new(),
            bytes_a_second: mb_a_second * 1e6,
            free_at: [0.0; 2],
            delay: 1_000,
            lose_every: 0,
            sent: 0,
            stall: (0, 0),
            live: false,
            up: true,
            waits: Vec::new(),
            pace: 200,
        }
    }

    fn put(&mut self, to_b: bool, m: Vec<u8>) {
        let way = &mut self.free_at[to_b as usize];
        let mut start = way.max(self.now as f64);
        if self.stall.0 > 0 && (start as u64) % self.stall.0 < self.stall.1 {
            start += (self.stall.1 - (start as u64) % self.stall.0) as f64;
        }
        *way = start + (m.len() + 70) as f64 * 1e6 / self.bytes_a_second;
        let at = *way as u64 + self.delay;
        if to_b && m[0] == PIECES {
            self.sent += 1;
            self.waits.push(at - self.now - self.delay);
            if self.lose_every > 0 && self.sent.is_multiple_of(self.lose_every) {
                return;
            }
        }
        self.air.push_back((at, to_b, m));
    }

    fn step(&mut self) {
        self.now += 1_000;
        while self.air.front().is_some_and(|(at, ..)| *at <= self.now) {
            let (_, to_b, m) = self.air.pop_front().unwrap();
            if !self.up {
                continue;
            }
            let ok = if to_b {
                self.b.message(A, self.now, &m, self.live, "Desk PC")
            } else {
                self.a.message(B, self.now, &m, self.live, "Laptop")
            };
            assert!(ok, "a message was refused: {:?}", &m[..m.len().min(40)]);
        }
        self.a.pass_time(self.now, |_| "Laptop".into());
        self.b.pass_time(self.now, |_| "Desk PC".into());
        if !self.up {
            return;
        }
        for m in self.a.tick(B, self.now) {
            self.put(true, m);
        }
        for m in self.b.tick(A, self.now) {
            self.put(false, m);
        }
        self.a.fill(B, self.now);
        while let Some(m) = self.a.next(B, self.now) {
            self.put(true, m);
        }
        // Air is kept in the order things arrive.
        self.air.make_contiguous().sort_by_key(|(at, ..)| *at);
    }

    fn sending(&self) -> Option<Side> {
        self.a.view(B, self.now, "Laptop", false).0
    }
    fn getting(&self) -> Option<Side> {
        self.b.view(A, self.now, "Desk PC", false).1
    }

    /// Step until it holds; the disks get real time when they need it.
    fn until(&mut self, secs: u64, what: &str, f: impl Fn(&Net) -> bool) {
        let end = self.now + secs * 1_000_000;
        while !f(self) {
            assert!(
                self.now < end,
                "{what} didn't happen: {:?} / {:?}",
                self.sending(),
                self.getting()
            );
            self.step();
            // A disk is much quicker than pretend time runs here.
            if self.now.is_multiple_of(4_000) {
                std::thread::sleep(Duration::from_micros(self.pace));
            }
        }
    }

    fn ask(&mut self, files: Vec<PathBuf>) -> u64 {
        self.a.send(B, self.now, files).unwrap();
        self.until(30, "the question", |n| {
            n.getting().is_some_and(|g| g.state == "asking")
        });
        self.getting().unwrap().batch
    }

    fn state(s: Option<Side>) -> &'static str {
        s.map_or("", |s| s.state)
    }

    fn send_all(&mut self, p: &Place, files: Vec<PathBuf>, secs: u64) {
        let id = self.ask(files);
        assert!(self.b.answer(A, self.now, id, Some(made(p.to()))));
        self.until(secs, "the end", |n| {
            Net::state(n.sending()) == "done" && Net::state(n.getting()) == "done"
        });
    }
}

#[test]
fn files_arrive_whole_with_their_names() {
    let p = Place::new();
    let big = noise(3_000_000, 5);
    let files = vec![
        p.file("a.bin", &big),
        p.file("empty.txt", b""),
        p.file("ünïcode name.txt", b"hello"),
        p.file("exact.bin", &noise(PIECE * 3, 9)),
    ];
    std::fs::File::options()
        .write(true)
        .open(&files[2])
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
    let mut n = Net::new(20.0);
    n.send_all(&p, files, 20);
    assert_eq!(
        p.saved(),
        ["a.bin", "empty.txt", "exact.bin", "ünïcode name.txt"]
    );
    assert_eq!(std::fs::read(p.to().join("a.bin")).unwrap(), big);
    let t = p.to().join("ünïcode name.txt");
    assert_eq!(std::fs::read(&t).unwrap(), b"hello");
    assert_eq!(seconds(t.metadata().unwrap().modified()), 1_000_000_000);
    assert_eq!(n.sending().unwrap().title, "Sent 4 files to Laptop.");
    assert_eq!(n.getting().unwrap().title, "Saved 4 files from Desk PC.");
    assert_eq!(n.getting().unwrap().folder, Some(p.to()));
    // The last word goes once it's read.
    n.a.stop_out(B);
    n.b.stop_in(A);
    assert_eq!((n.sending(), n.getting()), (None, None));
    assert!(!n.a.busy() && !n.b.busy());
}

#[test]
fn nothing_is_saved_without_a_yes() {
    let p = Place::new();
    let mut n = Net::new(20.0);
    let id = n.ask(vec![p.file("secret.txt", b"x")]);
    let q = n.getting().unwrap();
    assert_eq!(q.title, "Desk PC wants to send you \"secret.txt\"");
    assert_eq!(q.detail, "1 byte");
    for _ in 0..5_000 {
        n.step();
    }
    assert!(!p.to().exists());
    assert_eq!(n.sent, 0, "pieces went before the yes");
    // A click on an older question does nothing.
    assert!(!n.b.answer(A, n.now, id ^ 1, Some(made(p.to()))));
    assert!(n.b.answer(A, n.now, id, None));
    n.until(5, "the no", |n| Net::state(n.sending()) == "no");
    assert_eq!(n.getting(), None);
    assert!(!p.to().exists());
}

#[test]
fn an_existing_file_is_never_replaced() {
    let p = Place::new();
    std::fs::create_dir_all(p.to().join("folder.txt")).unwrap();
    std::fs::write(p.to().join("a.txt"), b"mine").unwrap();
    let mut n = Net::new(20.0);
    let files = vec![p.file("a.txt", b"theirs"), p.file("folder.txt", b"f")];
    n.send_all(&p, files, 10);
    assert_eq!(std::fs::read(p.to().join("a.txt")).unwrap(), b"mine");
    assert_eq!(std::fs::read(p.to().join("a (2).txt")).unwrap(), b"theirs");
    assert_eq!(std::fs::read(p.to().join("folder (2).txt")).unwrap(), b"f");
    let one = vec![p.0.join("from/a.txt")];
    n.send_all(&p, one, 10);
    assert_eq!(
        n.getting().unwrap().title,
        "Saved \"a (3).txt\" from Desk PC."
    );
}

#[test]
fn names_cant_lead_anywhere_else() {
    for (from, to) in [
        ("../../etc/passwd", "passwd"),
        ("C:\\Windows\\evil.exe", "evil.exe"),
        ("..", "file"),
        ("", "file"),
        ("a/..", "file"),
        ("photo.jpg:stream", "photo.jpg_stream"),
        ("NUL", "_NUL"),
        ("com1.txt", "_com1.txt"),
        ("COM¹", "_COM¹"),
        ("common.txt", "common.txt"),
        ("con .txt", "_con .txt"),
        ("Desktop.ini", "_Desktop.ini"),
        ("dots... ", "dots"),
        ("two  spaces.txt", "two  spaces.txt"),
        ("gpj.\u{202e}exe", "gpj.exe"),
        ("a\nb\0c", "abc"),
        (".hidden", ".hidden"),
    ] {
        assert_eq!(safe_name(from), to, "{from:?}");
    }
    let long = safe_name(&format!("{}.jpg", "ä".repeat(400)));
    assert!(long.len() <= MAX_NAME && long.ends_with("ä.jpg"), "{long}");
}

#[test]
fn lost_packets_are_sent_again() {
    let p = Place::new();
    let data = noise(8_000_000, 3);
    let mut n = Net::new(10.0);
    n.lose_every = 23;
    n.send_all(&p, vec![p.file("a.bin", &data)], 30);
    assert_eq!(std::fs::read(p.to().join("a.bin")).unwrap(), data);
    let need = data.len() / PIECE;
    assert!(
        (n.sent as usize) < need * 112 / 100,
        "{} packets for {need} pieces",
        n.sent
    );
}

fn made(folder: PathBuf) -> SaveTo {
    SaveTo { folder, make: true }
}

#[test]
fn a_picked_folder_that_went_away_isnt_made_again() {
    let p = Place::new();
    let mut n = Net::new(10.0);
    let id = n.ask(vec![p.file("a.bin", b"abc")]);
    let to = SaveTo {
        folder: p.to(),
        make: false,
    };
    assert!(n.b.answer(A, n.now, id, Some(to)));
    n.until(10, "the end", |n| {
        n.getting().is_some_and(|g| g.state == "failed")
            && n.sending().is_some_and(|s| s.state == "failed")
    });
    assert!(n.getting().unwrap().title.contains("isn't there right now"));
    assert!(!p.to().exists());
}

#[test]
fn a_hidden_name_is_nowhere() {
    let p = Place::new();
    for files in [vec!["secret one.txt"], vec!["secret one.txt", "secret.b"]] {
        let mut n = Net::new(10.0);
        let hidden = |n: &Net| {
            let s = n.b.view(A, n.now, "Desk PC", true).1.unwrap();
            let t = format!("{} {}", s.title, s.detail);
            assert!(!t.contains("secret") && !t.contains("bytes"), "{t}");
            s
        };
        let id = n.ask(files.iter().map(|f| p.file(f, b"abc")).collect());
        let q = hidden(&n).title;
        assert!(q.starts_with("Someone wants to send you "), "{q}");
        assert!(n.b.answer(A, n.now, id, Some(made(p.to()))));
        hidden(&n);
        n.until(10, "the end", |n| {
            n.getting().is_some_and(|g| g.state == "done")
        });
        assert!(hidden(&n).title.starts_with("Saved "));
    }
}

/// Files that go on for `secs`: how long packets wait in the queue in each
/// quarter of that time (the middle one, and the one of 98 in 100), and how
/// much of the line was used.
fn long(live: bool, mb: f64, delay: u64, secs: u64) -> (Vec<(u64, u64)>, f64) {
    let p = Place::new();
    let mut n = Net::new(mb);
    (n.live, n.delay) = (live, delay);
    // More than fits in that time, without a file as big.
    let size = (mb * 1e6 * (secs + 5) as f64) as usize;
    let id = n.ask(vec![p.file("a.bin", &noise(size, 3))]);
    assert!(n.b.answer(A, n.now, id, Some(made(p.to()))));
    let mut said = Vec::new();
    n.waits.clear();
    let sent = n.sent;
    for _ in 0..4 {
        let end = n.now + secs * 250_000;
        n.until(secs, "a quarter", |n| n.now >= end);
        let mut w = std::mem::take(&mut n.waits);
        w.sort();
        said.push((w[w.len() / 2], w[w.len() * 98 / 100]));
    }
    let used = (n.sent - sent) as f64 * (PIECE + 87) as f64 / (mb * 1e6 * secs as f64);
    (said, used)
}

#[test]
fn the_queue_stays_short_for_as_long_as_it_takes() {
    for (live, most) in [(true, 25_000), (false, 60_000)] {
        let (quarters, used) = long(live, 2.0, 5_000, 60);
        println!("live {live}: {quarters:?}, {used:.2} of the line");
        // Finding the speed at the start may take a little more.
        assert!(quarters[0].1 < most * 2, "{quarters:?}");
        assert!(quarters[1..].iter().all(|q| q.1 < most), "{quarters:?}");
        assert!(used > 0.8, "{used:.2} of the line");
    }
}

#[test]
fn a_slow_upload_keeps_room_for_sound() {
    // One packet takes 9.6 ms here, so two in a row are 19.
    let (quarters, used) = long(true, 0.125, 10_000, 60);
    println!("{quarters:?}, {used:.2} of the line");
    assert!(
        quarters.iter().all(|q| q.0 < 30_000 && q.1 < 70_000),
        "{quarters:?}"
    );
    assert!(used > 0.6, "{used:.2} of the line");
}

#[test]
fn a_long_way_gets_going_soon() {
    // Half the world away, with sound.
    let (_, used) = long(true, 5.0, 150_000, 30);
    println!("{used:.2} of the line");
    assert!(used > 0.6, "{used:.2} of the line");
}

#[test]
fn a_longer_way_is_taken_for_what_it_is() {
    let p = Place::new();
    let mut n = Net::new(2.0);
    let id = n.ask(vec![p.file("a.bin", &noise(60_000_000, 3))]);
    assert!(n.b.answer(A, n.now, id, Some(made(p.to()))));
    let end = n.now + 5_000_000;
    n.until(9, "a while", |n| n.now >= end);
    // Another way through the internet, 30 ms longer.
    n.delay += 30_000;
    let end = n.now + 10_000_000;
    n.until(12, "a while", |n| n.now >= end);
    let (sent, begun) = (n.sent, n.now);
    n.until(6, "a while", |n| n.now >= begun + 5_000_000);
    let speed = (n.sent - sent) as f64 * PIECE as f64 / 5.0;
    assert!(speed > 1.5e6, "{speed}");
}

#[test]
fn stopping_reaches_the_other_pc_whatever_gets_lost() {
    for saved in [false, true] {
        let p = Place::new();
        let mut n = Net::new(1.0);
        let id = n.ask(vec![p.file("a.bin", &noise(5_000_000, 1))]);
        if saved {
            assert!(n.b.answer(A, n.now, id, Some(made(p.to()))));
            n.until(10, "the start", |n| n.getting().unwrap().part > 0.1);
        }
        n.a.stop_out(B);
        // Every "stop" gets lost.
        n.a.pcs.get_mut(&B).unwrap().out.as_mut().unwrap().stop_left = 0;
        n.until(5, "the end there", |n| {
            matches!(Net::state(n.getting()), "" | "failed")
        });
    }
    // The sender was closed hard and knows of nothing any more.
    let p = Place::new();
    let mut n = Net::new(1.0);
    let id = n.ask(vec![p.file("a.bin", &noise(5_000_000, 1))]);
    assert!(n.b.answer(A, n.now, id, Some(made(p.to()))));
    n.until(10, "the start", |n| n.getting().unwrap().part > 0.1);
    n.a = Files::default();
    n.until(5, "the end there", |n| Net::state(n.getting()) == "failed");
    n.b.finish();
    assert!(p.saved().is_empty());
}

#[test]
fn only_what_was_said_yes_to_is_saved() {
    let p = Place::new();
    let mut n = Net::new(20.0);
    let id = n.ask(vec![p.file("setup.exe", b"MZ")]);
    // As if a changed copy had asked about something else.
    n.b.pcs.get_mut(&A).unwrap().into.as_mut().unwrap().names[0].0 = "photo.jpg".into();
    assert!(n.b.answer(A, n.now, id, Some(made(p.to()))));
    n.until(5, "the end", |n| Net::state(n.getting()) == "failed");
    assert!(n.getting().unwrap().title.contains("said yes to"));
    assert!(p.saved().is_empty());
}

#[test]
fn stop_stops_what_waits_to_be_saved_too() {
    let p = Place::new();
    let (to, from) = channel();
    let asked = Asked {
        names: vec![("a.bin".into(), 3)],
        count: 1,
        total: 3,
        stream: 1000,
    };
    let stopped = Arc::new(AtomicBool::new(false));
    to.send(vec![0; 500]).unwrap();
    drop(Stopper(stopped.clone()));
    let end = save_all(&made(p.to()), asked, &from, &AtomicU64::new(0), stopped);
    assert!(end.is_none());
    assert!(p.saved().is_empty());
}

#[test]
fn only_our_own_old_halves_are_cleared() {
    let p = Place::new();
    let dir = p.to();
    std::fs::create_dir_all(&dir).unwrap();
    let old = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
    let names = [
        ("lantern-link-0123456789ab.part", true),
        ("lantern-link-0123456789ac.part", false),
        ("lantern-link-holiday.part", true),
        ("movie.part", true),
    ];
    for (n, is_old) in names {
        let f = File::create(dir.join(n)).unwrap();
        if is_old {
            f.set_modified(old).unwrap();
        }
    }
    // One that's being written stays, however old it looks.
    let used = File::options()
        .write(true)
        .create_new(true)
        .open(dir.join("lantern-link-0123456789ad.part"))
        .unwrap();
    used.set_modified(old).unwrap();
    used.try_lock().unwrap();
    clear_old_parts(&dir);
    let mut left = p.saved();
    left.sort();
    assert_eq!(
        left,
        [
            "lantern-link-0123456789ac.part",
            "lantern-link-0123456789ad.part",
            "lantern-link-holiday.part",
            "movie.part"
        ]
    );
    // Its program was killed.
    drop(used);
    clear_old_parts(&dir);
    assert_eq!(p.saved().len(), 3);
}

#[test]
fn it_uses_the_line_without_filling_it() {
    for (live, most) in [(false, 60_000), (true, 25_000)] {
        // A quick line only in an optimized build: a plain one can't make
        // the pieces that fast.
        let lines: &[f64] = if cfg!(debug_assertions) {
            &[2.0, 10.0]
        } else {
            &[2.0, 10.0, 60.0]
        };
        for &mb in lines {
            // Four seconds at best, plus what each packet carries besides.
            // Time is pretend here, but the disk and its threads are real:
            // on a busy computer they fall behind, so there are two more tries
            // with more real time for the same pretend time (4 ms a turn).
            let limit = if mb > 50.0 { 10.0 } else { 6.0 };
            let mut tries = Vec::new();
            let good = [200, 1_500, 4_000].into_iter().any(|pace| {
                let p = Place::new();
                let size = (mb * 4e6) as usize;
                let mut n = Net::new(mb);
                n.live = live;
                n.pace = pace;
                let begun = n.now;
                n.send_all(&p, vec![p.file("a.bin", &noise(size, 3))], 60);
                let took = (n.now - begun) as f64 / 1e6;
                let mut w = n.waits.split_off(n.waits.len() / 4);
                w.sort();
                let (mid, high) = (w[w.len() / 2], w[w.len() * 98 / 100]);
                tries.push(format!("{took:.1} s, {mid} / {high} us"));
                took < limit && high < most
            });
            assert!(good, "{mb} MB/s, live {live}: {tries:?}");
        }
    }
}

#[test]
fn a_wifi_that_stands_still_now_and_then_doesnt_stop_it() {
    let p = Place::new();
    let data = noise(30_000_000, 3);
    let mut n = Net::new(5.0);
    n.live = true;
    n.stall = (4_000_000, 1_000_000);
    let begun = n.now;
    n.send_all(&p, vec![p.file("a.bin", &data)], 60);
    assert_eq!(std::fs::read(p.to().join("a.bin")).unwrap(), data);
    let took = (n.now - begun) as f64 / 1e6;
    // Six seconds at best, and the line stands still a quarter of the time.
    assert!(took < 12.0, "{took:.1} s");
}

#[test]
fn it_goes_on_after_a_break() {
    let p = Place::new();
    let data = noise(20_000_000, 3);
    let mut n = Net::new(5.0);
    let id = n.ask(vec![p.file("a.bin", &data)]);
    n.b.answer(A, n.now, id, Some(made(p.to())));
    n.until(10, "half of it", |n| n.getting().unwrap().part > 0.5);
    n.up = false;
    for _ in 0..90_000 {
        n.step();
    }
    assert!(
        n.sending()
            .unwrap()
            .title
            .starts_with("Trying to reach Laptop")
    );
    assert!(
        n.getting()
            .unwrap()
            .title
            .starts_with("Trying to reach Desk PC")
    );
    n.up = true;
    n.until(20, "the end", |n| Net::state(n.sending()) == "done");
    assert_eq!(std::fs::read(p.to().join("a.bin")).unwrap(), data);
}

#[test]
fn a_break_that_never_ends_leaves_nothing_behind() {
    let p = Place::new();
    let mut n = Net::new(5.0);
    let id = n.ask(vec![p.file("a.bin", &noise(9_000_000, 3))]);
    n.b.answer(A, n.now, id, Some(made(p.to())));
    n.until(10, "half of it", |n| n.getting().unwrap().part > 0.5);
    n.up = false;
    n.now += BREAK_US;
    for _ in 0..3_000 {
        n.step();
    }
    assert_eq!(Net::state(n.sending()), "failed");
    assert_eq!(Net::state(n.getting()), "failed");
    n.b.finish();
    assert!(p.saved().is_empty(), "{:?}", p.saved());
}

#[test]
#[cfg(unix)]
fn a_folder_renamed_halfway_keeps_nothing_big() {
    let p = Place::new();
    let mut n = Net::new(5.0);
    let id = n.ask(vec![p.file("a.bin", &noise(9_000_000, 3))]);
    n.b.answer(A, n.now, id, Some(made(p.to())));
    n.until(10, "half of it", |n| n.getting().unwrap().part > 0.5);
    let moved = p.to().with_extension("moved");
    std::fs::rename(p.to(), &moved).unwrap();
    n.b.stop_in(A);
    n.b.finish();
    let left = std::fs::read_dir(&moved).unwrap();
    assert!(left.flatten().all(|f| f.metadata().unwrap().len() == 0));
    std::fs::rename(&moved, p.to()).unwrap();
}

#[test]
fn either_side_can_stop_it() {
    for sender in [true, false] {
        let p = Place::new();
        let mut n = Net::new(5.0);
        let id = n.ask(vec![p.file("a.bin", &noise(9_000_000, 3))]);
        n.b.answer(A, n.now, id, Some(made(p.to())));
        n.until(10, "some of it", |n| n.getting().unwrap().part > 0.2);
        if sender {
            n.a.stop_out(B);
        } else {
            n.b.stop_in(A);
        }
        n.until(5, "the stop", |n| {
            Net::state(n.sending()) == "failed" && Net::state(n.getting()) == "failed"
        });
        let (s, g) = (n.sending().unwrap().title, n.getting().unwrap().title);
        if sender {
            assert_eq!(
                (&s[..], &g[..]),
                ("You stopped it.", "Desk PC stopped sending.")
            );
        } else {
            assert_eq!(
                (&s[..], &g[..]),
                ("It was stopped on Laptop.", "You stopped it.")
            );
        }
        // The next one works.
        let next = vec![p.file("b.txt", b"b")];
        n.send_all(&p, next, 10);
        n.b.finish();
        assert_eq!(p.saved(), ["b.txt"]);
    }
}

#[test]
fn a_question_taken_back_goes_away() {
    let p = Place::new();
    let mut n = Net::new(5.0);
    n.ask(vec![p.file("a.bin", b"a")]);
    n.a.stop_out(B);
    n.until(5, "the question going", |n| n.getting().is_none());
    // And one whose PC just isn't there any more.
    n.a.stop_out(B);
    n.ask(vec![p.file("a.bin", b"a")]);
    n.up = false;
    n.until(20, "the question going", |n| n.getting().is_none());
}

#[test]
fn a_receiver_started_again_says_so() {
    let p = Place::new();
    let mut n = Net::new(5.0);
    let id = n.ask(vec![p.file("a.bin", &noise(9_000_000, 3))]);
    n.b.answer(A, n.now, id, Some(made(p.to())));
    n.until(10, "some of it", |n| n.getting().unwrap().part > 0.2);
    n.b.finish();
    n.until(5, "the end", |n| Net::state(n.sending()) == "failed");
    assert!(n.sending().unwrap().title.contains("started again"));
    assert_eq!(n.getting(), None);
    assert!(p.saved().is_empty());
}

#[test]
fn what_cant_be_sent_or_saved_is_said() {
    let p = Place::new();
    let mut n = Net::new(5.0);
    for (paths, says) in [
        (vec![p.0.join("from")], "is a folder"),
        (vec![p.0.join("nothing.txt")], "isn't there any more"),
    ] {
        n.a.send(B, n.now, paths).unwrap();
        n.until(5, "the reason", |n| Net::state(n.sending()) == "failed");
        assert!(n.sending().unwrap().title.contains(says));
    }
    assert!(n.a.send(B, n.now, vec![]).is_err());
    // The place to save is no folder.
    std::fs::write(p.to(), b"a file").unwrap();
    let id = n.ask(vec![p.file("a.bin", b"a")]);
    assert!(
        n.a.send(B, n.now, vec![p.file("b", b"b")])
            .is_err_and(|e| e.contains("already on their way"))
    );
    n.b.answer(A, n.now, id, Some(made(p.to())));
    n.until(5, "the failure", |n| {
        Net::state(n.sending()) == "failed" && Net::state(n.getting()) == "failed"
    });
    assert!(n.sending().unwrap().title.contains("couldn't save"));
}

#[test]
fn a_file_that_changes_meanwhile_isnt_sent_half() {
    let p = Place::new();
    let f = p.file("a.bin", &noise(9_000_000, 3));
    let mut n = Net::new(5.0);
    let id = n.ask(vec![f.clone()]);
    std::fs::write(&f, b"short now").unwrap();
    n.b.answer(A, n.now, id, Some(made(p.to())));
    n.until(20, "the stop", |n| {
        Net::state(n.sending()) == "failed" && Net::state(n.getting()) == "failed"
    });
    assert!(n.sending().unwrap().title.contains("changed while"));
    n.b.finish();
    assert!(p.saved().is_empty());
}

#[test]
fn a_full_disk_is_found_out_before_anything_comes() {
    let Some(free) = free_room(&std::env::temp_dir()) else {
        return;
    };
    assert!(free > 1 << 20 && free < 1 << 60, "{free}");
    let e = Saver::new(&made(std::env::temp_dir()), 1, free + 1)
        .err()
        .unwrap();
    assert!(e.0 == Say::Full && e.1.contains("34 MB has to stay free"));
}

#[test]
fn hostile_messages_do_no_harm() {
    let p = Place::new();
    let mut f = Files::default();
    let msg = |kind: u8, id: u64, rest: &[u8]| {
        let mut b = vec![kind];
        b.extend_from_slice(&id.to_le_bytes());
        b.extend_from_slice(rest);
        b
    };
    let offer = |count: u32, total: u64, stream: u64| {
        let mut r = vec![0];
        r.extend_from_slice(&count.to_le_bytes());
        r.extend_from_slice(&total.to_le_bytes());
        r.extend_from_slice(&stream.to_le_bytes());
        r.extend_from_slice(&[1, 0, b'a']);
        r.extend_from_slice(&total.to_le_bytes());
        r
    };
    // Junk of every kind and length.
    for kind in 0..8u8 {
        for len in 0..60 {
            f.message(A, 1, &msg(kind, 7, &noise(len, len as u64 + 1)), false, "x");
        }
    }
    f = Files::default();
    for (c, t, s) in [
        (0, 0, 100),
        (u32::MAX, 0, u64::MAX),
        (1, u64::MAX, 100),
        (1, 100, 100),
        (1, 0, u64::MAX),
    ] {
        assert!(!f.message(A, 1, &msg(OFFER, 7, &offer(c, t, s)), false, "x"));
    }
    // More bytes than promised, and pieces far ahead.
    assert!(f.message(A, 1, &msg(OFFER, 7, &offer(1, 5000, 5027)), false, "x"));
    assert!(f.answer(A, 1, 7, Some(made(p.to()))));
    let piece = |no: u32, i: u32, d: &[u8]| {
        let mut r = no.to_le_bytes().to_vec();
        r.extend_from_slice(&i.to_le_bytes());
        r.extend_from_slice(d);
        msg(PIECES, 7, &r)
    };
    assert!(!f.message(A, 1, &piece(0, 9, &[0; PIECE]), false, "x"));
    assert!(!f.message(A, 1, &piece(0, 0, &[0; 10]), false, "x"));
    assert!(!f.message(A, 1, &piece(u32::MAX, u32::MAX, &[0; PIECE]), false, "x"));
    f.tick(A, 10_000);
    // A stream that says its file is bigger than the question did.
    let mut d = vec![1, 0, b'a'];
    d.extend_from_slice(&u64::MAX.to_le_bytes());
    d.resize(5027, 0);
    for (i, c) in d.chunks(PIECE).enumerate() {
        assert!(f.message(A, 1, &piece(i as u32, i as u32, c), false, "x"));
    }
    for _ in 0..500 {
        f.pass_time(1, |_| "x".into());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(f.view(A, 1, "x", false).1.unwrap().state, "failed");
    f.finish();
    assert!(p.saved().is_empty(), "{:?}", p.saved());
}

#[test]
fn sizes_and_times_read_well() {
    for (n, s) in [
        (0, "0 bytes"),
        (1, "1 byte"),
        (999, "999 bytes"),
        (1000, "1 KB"),
        (1_250_000, "1.2 MB"),
        (24_000_000, "24 MB"),
        (999_900_000, "1.0 GB"),
        (1_200_000_000, "1.2 GB"),
    ] {
        assert_eq!(size_words(n), s);
    }
    for (t, s) in [
        (0.0, "a few seconds left"),
        (31.0, "about 40 seconds left"),
        (61.0, "about 1 minute left"),
        (7000.0, "about 2 hours left"),
    ] {
        assert_eq!(time_words(t), s);
    }
}

#[cfg(unix)]
#[test]
fn the_downloads_folder_is_the_desktops_own() {
    let home = Path::new("/home/me");
    let is = |t: &str| downloads_in(t, home).map(|p| p.to_string_lossy().into_owned());
    assert_eq!(
        is("# x\nXDG_DESKTOP_DIR=\"$HOME/Skrivebord\"\nXDG_DOWNLOAD_DIR=\"$HOME/Hentede filer\"\n"),
        Some("/home/me/Hentede filer".into())
    );
    assert_eq!(is("XDG_DOWNLOAD_DIR=\"/big/dl\""), Some("/big/dl".into()));
    assert_eq!(is("#XDG_DOWNLOAD_DIR=\"/big/dl\""), None);
    assert_eq!(is("XDG_DOWNLOAD_DIR=\"dl\""), None);
}

#[cfg(unix)]
#[test]
fn dropped_files_become_paths() {
    let is = |t: &str| path_from_url(t).map(|p| p.to_string_lossy().into_owned());
    assert_eq!(is("file:///a/b%20c%23.txt"), Some("/a/b c#.txt".into()));
    assert_eq!(is("file://localhost/a%C3%A9"), Some("/aé".into()));
    for no in [
        "https://x/a",
        "file://other/a",
        "/a",
        "file:///a%2",
        "file:///a%00b",
        "",
    ] {
        assert_eq!(is(no), None, "{no}");
    }
}

#[test]
fn it_starts_gently_beside_sound() {
    for mb in [2.0, 10.0, 25.0] {
        let p = Place::new();
        let mut n = Net::new(mb);
        n.live = true;
        n.pace = 1_500;
        let id = n.ask(vec![p.file("a.bin", &noise((mb * 3e6) as usize, 3))]);
        assert!(n.b.answer(A, n.now, id, Some(made(p.to()))));
        let end = n.now + 1_500_000;
        n.until(9, "a while", |n| n.now >= end);
        let most = n.waits.iter().max().copied().unwrap_or(0);
        // The sound beside it is only 15 to 30 ms ahead.
        assert!(most < 25_000, "{mb} MB/s: {most} us, {} packets", n.sent);
    }
}
