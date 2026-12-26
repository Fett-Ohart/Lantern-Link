// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The engine's part in sending files: passing the window's presses to the
//! core, and the core's words to the window. The files themselves are all in
//! crates/lantern-link/src/files.rs. See docs/FILES.md.

use super::*;
use lantern_link::files::{self, SaveTo, Side};

/// One direction, as the window reads it. `batch` is text: it's larger than
/// the numbers in the window can hold.
fn side(s: Option<Side>) -> Value {
    s.map_or(Value::Null, |s| {
        json!({
            "state": s.state,
            "title": s.title,
            "detail": s.detail,
            "part": (s.part * 1000.0).floor() / 1000.0,
            "batch": s.batch.to_string(),
            // There's something to show in the file manager.
            "saved": s.state == "done" && s.file.is_some(),
        })
    })
}

/// A file or folder as the desktop names it: an address or a whole path.
fn path_of(v: &Value) -> Option<PathBuf> {
    let t = v.as_str()?;
    files::path_from_url(t).or_else(|| Some(PathBuf::from(t)).filter(|p| p.is_absolute()))
}

/// A folder in words, for a sentence.
fn in_words(folder: &Path) -> String {
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
    // A whole disk has no name of its own.
    let name = name.unwrap_or_else(|| folder.display().to_string());
    format!("the folder \"{name}\"")
}

const USUAL: &str = "the folder \"Lantern Link\" in your Downloads";

impl State {
    /// Where files go when nothing else is picked for them.
    fn files_save_to(&self) -> Option<SaveTo> {
        let own = &self.settings.files_folder;
        if own.is_empty() {
            let folder = self.files_to.clone()?;
            return Some(SaveTo { folder, make: true });
        }
        let folder = own.into();
        Some(SaveTo {
            folder,
            make: false,
        })
    }

    pub(super) fn files_where(&self) -> String {
        match self.settings.files_folder.as_str() {
            "" => USUAL.into(),
            own => in_words(Path::new(own)),
        }
    }

    /// Files from this PC, with no names in the words while this PC shows a
    /// screen, a window or a camera to anyone; and whether that's so.
    fn files_into(&self, id: LinkId) -> (Option<Side>, bool) {
        let Some(l) = self.link.as_ref() else {
            return (None, false);
        };
        let side = l.files(id).1;
        let hide = self.video.shows()
            && (side.as_ref()).is_some_and(|s| !self.files_seen.contains(&(id, s.batch)));
        if !hide {
            return (side, false);
        }
        let plain = l.files_unnamed(id).1;
        let hidden = plain != side;
        (plain, hidden)
    }

    pub(super) fn files_snapshot(&self, pc: &SavedPc) -> Value {
        let l = self.link.as_ref();
        let takes = l.and_then(|l| l.peer_takes_files(pc.id()));
        let out = l.and_then(|l| l.files(pc.id()).0);
        let (into, hidden) = self.files_into(pc.id());
        let folder = into.as_ref().and_then(|s| s.folder.clone());
        let picked = (into.as_ref()).is_some_and(|s| {
            (self.files_other.get(&pc.id())).is_some_and(|o| o.0 == s.batch)
                && matches!(s.state, "going" | "done")
        });
        let mut into = side(into);
        if into.is_object() {
            // Its names aren't said, and Show would say them.
            into["hidden"] = json!(hidden);
            // The person picked a folder just now, which can be kept.
            into["picked"] = json!(picked);
            into["always"] = json!(
                picked
                    && folder.as_deref().and_then(Path::to_str)
                        == Some(self.settings.files_folder.as_str())
            );
            into["where"] = json!(match folder {
                Some(f) if Some(&f) == self.files_to.as_ref() => USUAL.into(),
                Some(_) if hidden => "the folder you picked".into(),
                Some(f) => in_words(&f),
                None => String::new(),
            });
        }
        json!({
            "can": takes == Some(true),
            // It's there, with a Lantern Link from before files.
            "old": takes == Some(false),
            "out": side(out),
            "into": into,
        })
    }

    /// Offer files, as the desktop's addresses for them or as paths. "" when
    /// they're being looked at, else why not.
    pub(super) fn files_send(&mut self, id: LinkId, list: Option<&Value>) -> String {
        let list = list.and_then(Value::as_array).map_or(&[][..], |v| v);
        let paths: Option<Vec<PathBuf>> = list.iter().map(path_of).collect();
        let Some(paths) = paths else {
            return "Only files on this PC can be sent. Save it here first.".into();
        };
        let Some(l) = self.link.as_mut() else {
            return "Lantern Link isn't connected right now.".into();
        };
        l.send_files(id, paths).err().unwrap_or_default()
    }

    /// Save the files that `batch` asks about, in `folder` when one was
    /// picked for them, or say no.
    pub(super) fn files_answer(
        &mut self,
        id: LinkId,
        batch: &str,
        yes: bool,
        folder: Option<&Value>,
    ) -> bool {
        let folder = folder.filter(|f| !f.is_null());
        let to = match folder {
            Some(f) => path_of(f).map(|folder| SaveTo {
                folder,
                make: false,
            }),
            None => self.files_save_to(),
        };
        let (Ok(batch), Some(l)) = (batch.parse(), self.link.as_mut()) else {
            return false;
        };
        if yes && to.is_none() {
            return false;
        }
        let picked = to.clone().filter(|_| folder.is_some());
        let done = l.answer_files(id, batch, to.filter(|_| yes));
        if done {
            self.files_other.remove(&id);
            if let Some(p) = picked {
                let before = self.settings.files_folder.clone();
                self.files_other.insert(id, (batch, p.folder, before));
            }
        }
        done
    }

    /// Put files in the folder just picked from now on, or not after all.
    pub(super) fn files_always(&mut self, id: LinkId, on: bool) -> bool {
        let now = self.settings.files_folder.clone();
        let Some((_, folder, before)) = self.files_other.get_mut(&id) else {
            return false;
        };
        // A folder whose name isn't text can't be kept.
        let Some(folder) = folder.to_str() else {
            return false;
        };
        // Another one may have been picked in Settings meanwhile.
        if now != folder {
            *before = now;
        }
        let to = match on {
            true => folder,
            false if before == folder => "",
            false => before.as_str(),
        };
        self.settings.files_folder = to.into();
        self.save_settings();
        true
    }

    /// The folder for files from other PCs, or "" for the usual one.
    pub(super) fn files_folder(&mut self, folder: &str) -> bool {
        let to = match folder {
            "" => Some(String::new()),
            f => path_of(&json!(f)).and_then(|p| p.to_str().map(String::from)),
        };
        let Some(to) = to else { return false };
        self.settings.files_folder = to;
        self.save_settings();
        true
    }

    /// Say the names of these files, though something is being shown.
    pub(super) fn files_reveal(&mut self, id: LinkId, batch: &str) -> bool {
        let is = self.link.as_ref().and_then(|l| l.files(id).1);
        match is.filter(|s| s.batch.to_string() == batch) {
            Some(s) => self.files_seen.insert((id, s.batch)) || true,
            None => false,
        }
    }

    /// What to open in the file manager. Not opened here: a disk may sleep,
    /// and sound waits for this lock.
    pub(super) fn files_to_show(&self, id: LinkId) -> Option<Side> {
        self.link.as_ref().and_then(|l| l.files(id).1)
    }

    pub(super) fn files_busy(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.files_busy())
    }

    /// For the report: how files stand, with no names.
    pub(super) fn files_report(&self, pc: &SavedPc) -> String {
        let link = self.link.as_ref();
        let (out, into) = link.map_or((None, None), |l| l.files(pc.id()));
        let line = |what: &str, s: Option<Side>| {
            s.map_or(String::new(), |s| {
                format!("  {what}: {}, {:.0}% done\n", s.state, s.part * 100.0)
            })
        };
        line("Files to it", out) + &line("Files from it", into)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Pc, folder, pair, pc, snap, start, two, two_with_video, wait_for};
    use super::*;

    fn part(p: &Pc, way: &str) -> Value {
        snap(p)["peers"][0]["files"][way].clone()
    }

    /// Two paired PCs, and a file of `size` bytes at the first.
    fn with_file(tag: &str, size: usize) -> (Pc, Pc, Value, Value, PathBuf) {
        let (a, b) = two(tag);
        let to_b = json!(pair(&a, &b));
        let to_a = snap(&b)["peers"][0]["id"].clone();
        for p in [&a, &b] {
            let d = p.dir.join("got");
            p.e.with(|s| s.files_to = Some(d));
        }
        wait_for("files to be possible", 10, || {
            snap(&a)["peers"][0]["files"]["can"] == true
        });
        let f = folder(&format!("{tag}-from")).join("a photo.jpg");
        let data: Vec<u8> = (0..size as u32).map(|i| (i ^ (i >> 9)) as u8).collect();
        std::fs::write(&f, data).unwrap();
        (a, b, to_b, to_a, f)
    }

    #[test]
    fn a_file_goes_over_once_the_other_pc_says_yes() {
        let (a, b, to_b, to_a, f) = with_file("files", 5_000_000);
        let path = f.display().to_string().replace('\\', "/");
        let url = format!("file:///{}", path.trim_start_matches('/')).replace(' ', "%20");
        assert_eq!(a.e.call("filesSend", &[to_b, json!([url])]), json!(""));
        wait_for("the question", 5, || part(&b, "into")["state"] == "asking");
        let q = part(&b, "into");
        assert_eq!(q["title"], "Desk PC wants to send you \"a photo.jpg\"");
        // Another question's answer isn't this one's.
        for other in ["1", "", "x"] {
            let r = (b.e).call("filesAnswer", &[to_a.clone(), json!(other), json!(true)]);
            assert_eq!(r, json!(false));
        }
        assert!(!b.dir.join("got").exists(), "nothing before the yes");
        assert_eq!(
            (b.e).call(
                "filesAnswer",
                &[to_a.clone(), q["batch"].clone(), json!(true)]
            ),
            json!(true)
        );
        wait_for("the file", 20, || {
            part(&a, "out")["state"] == "done" && part(&b, "into")["state"] == "done"
        });
        assert_eq!(part(&b, "into")["saved"], true);
        assert_eq!(
            std::fs::read(b.dir.join("got/a photo.jpg")).unwrap(),
            std::fs::read(&f).unwrap()
        );
        let report = b.e.call("reportText", &[]);
        let report = report.as_str().unwrap();
        assert!(report.contains("Files from it: done"), "{report}");
        assert!(!report.contains("photo"), "{report}");
        // OK puts it away.
        assert_eq!(b.e.call("filesStop", &[to_a, json!("in")]), json!(true));
        assert_eq!(part(&b, "into"), Value::Null);
    }

    #[test]
    fn a_new_name_halfway_doesnt_stop_it_and_closing_leaves_nothing_half() {
        let (a, mut b, to_b, to_a, f) = with_file("files-again", 60_000_000);
        (a.e).call("filesSend", &[to_b, json!([f.to_str().unwrap()])]);
        wait_for("the question", 5, || part(&b, "into")["state"] == "asking");
        let batch = part(&b, "into")["batch"].clone();
        b.e.call("filesAnswer", &[to_a, batch, json!(true)]);
        wait_for("the start", 10, || {
            part(&b, "into")["part"].as_f64().is_some_and(|p| p > 0.02)
        });
        let before = part(&b, "into")["part"].as_f64().unwrap();
        b.e.call("rename", &[json!("Other name")]);
        wait_for("it to go on", 20, || {
            part(&b, "into")["part"]
                .as_f64()
                .is_some_and(|p| p > before + 0.1)
        });
        assert_eq!(part(&b, "into")["state"], "going");
        b.e.close();
        let left: Vec<_> = std::fs::read_dir(b.dir.join("got"))
            .unwrap()
            .flatten()
            .collect();
        assert!(left.is_empty(), "{left:?}");
        wait_for("the sender to know", 5, || {
            part(&a, "out")["state"] == "failed"
        });
    }

    /// Offer `f` and wait for the question there. Gives its batch.
    fn ask(a: &Pc, b: &Pc, to_b: &Value, f: &Path) -> Value {
        let list = json!([f.to_str().unwrap()]);
        assert_eq!(a.e.call("filesSend", &[to_b.clone(), list]), json!(""));
        wait_for("the question", 5, || part(b, "into")["state"] == "asking");
        part(b, "into")["batch"].clone()
    }

    #[test]
    fn a_picked_folder_is_used_once_or_kept() {
        let (a, b, to_b, to_a, f) = with_file("files-where", 1000);
        let own = folder("files-where-own");
        let own_text = own.to_str().unwrap();
        let done = || part(&b, "into")["state"] == "done" && part(&a, "out")["state"] == "done";
        assert_eq!(snap(&b)["filesWhere"], USUAL);
        let no_switch = b.e.call("filesAlways", &[to_a.clone(), json!(true)]);
        assert_eq!(no_switch, json!(false), "nothing was picked");
        // Just these files go there.
        let q = ask(&a, &b, &to_b, &f);
        let bad = json!("somewhere");
        let r = (b.e).call("filesAnswer", &[to_a.clone(), q.clone(), json!(true), bad]);
        assert_eq!(r, json!(false));
        let to = json!(own_text);
        let r = (b.e).call("filesAnswer", &[to_a.clone(), q, json!(true), to]);
        assert_eq!(r, json!(true));
        wait_for("the file", 20, done);
        assert!(own.join("a photo.jpg").exists());
        let i = part(&b, "into");
        assert_eq!((&i["picked"], &i["always"]), (&json!(true), &json!(false)));
        assert!(i["where"].as_str().unwrap().contains("files-where-own"));
        assert_eq!(snap(&b)["filesFolder"], "");
        // The switch keeps it, and gives it up again.
        for on in [true, false, true] {
            b.e.call("filesAlways", &[to_a.clone(), json!(on)]);
            assert_eq!(part(&b, "into")["always"], on);
            assert_eq!(snap(&b)["filesFolder"], if on { own_text } else { "" });
        }
        // Off goes back to what Settings said meanwhile.
        let other = json!(b.dir.to_str().unwrap());
        assert_eq!(b.e.call("filesFolder", std::slice::from_ref(&other)), json!(true));
        for (on, want) in [(true, json!(own_text)), (false, other), (true, json!(own_text))] {
            b.e.call("filesAlways", &[to_a.clone(), json!(on)]);
            assert_eq!(snap(&b)["filesFolder"], want);
        }
        // The next ones go there without asking where.
        let q = ask(&a, &b, &to_b, &f);
        b.e.call("filesAnswer", &[to_a.clone(), q, json!(true)]);
        wait_for("the second file", 20, done);
        assert!(own.join("a photo (2).jpg").exists());
        assert_eq!(part(&b, "into")["picked"], false);
        // Settings puts it back.
        assert_eq!(b.e.call("filesFolder", &[json!("x")]), json!(false));
        assert_eq!(b.e.call("filesFolder", &[json!("")]), json!(true));
        assert_eq!(snap(&b)["filesWhere"], USUAL);
    }

    #[test]
    fn names_are_hidden_while_something_is_shown() {
        let (a, b, to_b, to_a) = two_with_video("files-hidden");
        let f = folder("files-hidden-from").join("a secret.txt");
        std::fs::write(&f, b"abc").unwrap();
        b.e.with(|s| s.files_to = Some(b.dir.join("got")));
        let secret = |p: &Pc| part(p, "into").to_string().contains("secret");
        let to_b = json!(to_b);
        let batch = ask(&a, &b, &to_b, &f);
        assert!(secret(&b));
        assert_eq!(part(&b, "into")["hidden"], false);
        wait_for("the list of cameras", 5, || {
            b.e.call("videoThings", &[])["ready"] == true
        });
        assert_eq!(start(&b, &to_a, "camera", "c1"), "");
        assert!(!secret(&b), "{}", part(&b, "into"));
        assert_eq!(part(&b, "into")["hidden"], true);
        // Show is for exactly these files.
        let r = b.e.call("filesReveal", &[json!(to_a), json!("1")]);
        assert_eq!(r, json!(false));
        assert!(!secret(&b));
        b.e.call("filesReveal", &[json!(to_a), batch.clone()]);
        assert!(secret(&b));
        // Shown anew, it's hidden anew, until the end and after it.
        assert_eq!(start(&b, &to_a, "camera", "c1"), "");
        assert!(!secret(&b));
        b.e.call("filesAnswer", &[json!(to_a), batch, json!(true)]);
        wait_for("the file", 20, || {
            assert!(!secret(&b));
            part(&b, "into")["state"] == "done"
        });
        b.e.call("videoStop", &[json!(to_a)]);
        assert!(secret(&b));
    }

    #[test]
    fn only_files_on_this_pc_can_be_sent() {
        let (a, _b, to_b, _, f) = with_file("files-no", 10);
        let send = |v: Value| {
            let r = a.e.call("filesSend", &[to_b.clone(), v]);
            r.as_str().unwrap().to_string()
        };
        assert!(send(json!(["https://example.com/a.jpg"])).contains("Save it here first"));
        assert!(send(json!(["a.jpg"])).contains("Save it here first"));
        assert!(send(json!([])).contains("Pick at least one"));
        // A folder is said a moment later, once it was looked at.
        assert_eq!(send(json!([f.parent().unwrap()])), "");
        wait_for("why not", 5, || {
            (part(&a, "out")["title"].as_str()).is_some_and(|t| t.contains(".zip"))
        });
        let stranger = pc("files-stranger", "Stranger");
        assert_ne!(stranger.e.call("filesSend", &[to_b, json!([])]), json!(""));
    }
}
