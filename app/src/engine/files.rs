// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The engine's part in sending files: passing the window's presses to the
//! core, and the core's words to the window. The files themselves are all in
//! crates/lantern-link/src/files.rs. See docs/FILES.md.

use super::*;
use lantern_link::files::{self, Side};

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

impl State {
    pub(super) fn files_snapshot(&self, pc: &SavedPc) -> Value {
        let l = self.link.as_ref();
        let takes = l.and_then(|l| l.peer_takes_files(pc.id()));
        let (out, into) = l.map_or((None, None), |l| l.files(pc.id()));
        json!({
            "can": takes == Some(true),
            // It's there, with a Lantern Link from before files.
            "old": takes == Some(false),
            "out": side(out),
            "into": side(into),
        })
    }

    /// Offer files, as the desktop's addresses for them or as paths. "" when
    /// they're being looked at, else why not.
    pub(super) fn files_send(&mut self, id: LinkId, list: Option<&Value>) -> String {
        let list = list.and_then(Value::as_array).map_or(&[][..], |v| v);
        let paths: Option<Vec<PathBuf>> = list
            .iter()
            .map(|v| {
                let t = v.as_str()?;
                files::path_from_url(t).or_else(|| {
                    let p = PathBuf::from(t);
                    p.is_absolute().then_some(p)
                })
            })
            .collect();
        let Some(paths) = paths else {
            return "Only files on this PC can be sent. Save it here first.".into();
        };
        let Some(l) = self.link.as_mut() else {
            return "Lantern Link isn't connected right now.".into();
        };
        l.send_files(id, paths).err().unwrap_or_default()
    }

    /// Save the files that `batch` asks about, or say no.
    pub(super) fn files_answer(&mut self, id: LinkId, batch: &str, yes: bool) -> bool {
        let (Ok(batch), Some(l)) = (batch.parse(), self.link.as_mut()) else {
            return false;
        };
        if yes && self.files_to.is_none() {
            return false;
        }
        l.answer_files(id, batch, self.files_to.clone().filter(|_| yes))
    }

    pub(super) fn files_show(&self, id: LinkId) -> bool {
        let into = self.link.as_ref().and_then(|l| l.files(id).1);
        into.is_some_and(|s| files::show_saved(&s))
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
    use super::super::tests::{Pc, folder, pair, pc, snap, two, wait_for};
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
