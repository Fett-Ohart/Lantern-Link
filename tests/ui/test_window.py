# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# Tests for the Lantern Link window, run with no screen against the pretend
# backend in app/qml/LanternLink/sim. Needs PySide6 6.5 or newer.
#
#   python3 -m unittest discover -s tests/ui -v
import os, re, sys, unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "tools"))
from PySide6.QtCore import QMetaObject, QPointF, Qt, QTimer  # noqa: E402
from PySide6.QtTest import QTest  # noqa: E402
import shiboken6  # noqa: E402
from qml_harness import Window, plain, wait  # noqa: E402


def shiboken_same(a, b):
    return shiboken6.getCppPointer(a)[0] == shiboken6.getCppPointer(b)[0]  # noqa: E402

STYLES = ("midnight", "ember", "daylight", "console")


def peer(w, pid):
    for p in plain(w.link.property("peers")):
        if p["id"] == pid:
            return p
    return None


class LoadsCleanly(unittest.TestCase):
    def test_every_page_every_style_both_systems(self):
        for plat in ("linux", "windows"):
            w = Window(plat=plat)
            try:
                for style in STYLES:
                    w.style(style)
                    for page in range(4):
                        w.page(page)
                        self.assertTrue(w.find("page:%d" % page).property("visible"))
                    w.link.setProperty("firstRun", True)
                    wait(40)
                    self.assertTrue(w.find("page:welcome").property("visible"))
                    w.link.setProperty("firstRun", False)
                    wait(40)
                self.assertEqual(w.warnings, [], plat)
            finally:
                w.close()


class Window_(unittest.TestCase):
    def setUp(self):
        self.w = Window()

    def tearDown(self):
        self.assertEqual(self.w.warnings, [])
        self.w.close()

    # ---- the other PC's sound on this one's speakers ---------------------
    def test_received_sound_has_a_switch_and_a_slider(self):
        w = self.w
        w.page(0)
        slider = w.find("level:p1")
        self.assertTrue(slider.property("visible"))
        slider.forceActiveFocus()
        wait(40)
        for key in (Qt.Key_Left, Qt.Key_Left, Qt.Key_PageDown):
            QTest.keyClick(w.win, key)
        wait(300)
        self.assertAlmostEqual(peer(w, "p1")["level"], 0.7, 3)
        self.assertTrue(peer(w, "p1")["hear"])
        QTest.keyClick(w.win, Qt.Key_Home)
        wait(300)
        self.assertEqual(peer(w, "p1")["level"], 0)
        QTest.keyClick(w.win, Qt.Key_End)
        wait(300)
        self.assertEqual(peer(w, "p1")["level"], 1)
        w.find("hear:p1").toggled.emit(False)
        wait(40)
        self.assertFalse(peer(w, "p1")["hear"])
        self.assertFalse(w.find("level:p1").property("visible"))
        w.find("hear:p1").toggled.emit(True)
        wait(40)
        self.assertTrue(w.find("level:p1").property("visible"))

    def test_an_old_pairing_of_the_same_pc_says_so(self):
        w = self.w
        w.page(0)
        self.assertFalse(w.find("peer:p2:twin").property("visible"))
        peers = plain(w.link.property("peers"))
        peers[1]["twin"] = "Stream PC"
        w.link.setProperty("peers", peers)
        wait(40)
        note = w.find("peer:p2:twin")
        self.assertTrue(note.property("visible"))
        self.assertIn("Stream PC", note.property("text"))

    def test_the_video_part_says_where_to_start(self):
        w = self.w
        w.page(0)
        self.assertTrue(w.find("video:p1:nothing").property("visible"))
        w.pick("choice:video:p1:screen")
        wait(60)
        self.assertFalse(w.find("video:p1:nothing").property("visible"))
        self.assertTrue(w.find("video:p1:notyet").property("visible"))

    # ---- files -------------------------------------------------------------
    def f(self, pid="p1"):
        return peer(self.w, pid)["files"]

    def test_files_are_offered_and_can_be_stopped(self):
        w = self.w
        self.assertTrue(w.find("files:p1:send").isVisible())
        self.assertFalse(w.find("files:p2:send").isVisible(), "that PC isn't there")
        w.click("files:p1:send")
        wait(500)
        self.assertEqual(self.f()["out"]["state"], "asking")
        self.assertIn("holiday.zip", w.find("files:p1:out:title").property("text"))
        self.assertFalse(w.find("files:p1:send").isVisible(), "one lot at a time")
        self.assertFalse(w.find("files:p1:out:yes").isVisible())
        w.call(w.link, "simFile", "p1", "out", {"state": "going", "part": 0.4, "title": "Sending", "detail": "x"})
        wait(500)
        self.assertTrue(w.find("files:p1:out:bar").isVisible())
        self.assertEqual(w.find("files:p1:out:no").property("text"), "Stop")
        w.click("files:p1:out:no")
        wait(500)
        self.assertEqual(w.find("files:p1:out:no").property("text"), "OK")
        self.assertTrue(w.find("files:p1:send").isVisible(), "another try right away")
        w.click("files:p1:out:no")
        self.assertIsNone(self.f()["out"])

    def test_a_second_press_on_save_hits_nothing_else(self):
        w = self.w
        other = "choice:mode:p1:receive"

        def on():
            return plain(w.link.property("peers"))[0]["mode"] == "receive"

        self.assertFalse(on())

        def press(name):
            i = w.find(name)
            at = i.mapToScene(QPointF(i.width() / 2, i.height() / 2)).toPoint()
            QTest.mouseClick(w.win, Qt.LeftButton, Qt.NoModifier, at)

        w.call(w.link, "simFile", "p1", "in", {})
        wait(100)
        press(other)
        self.assertFalse(on(), "the card just moved")
        wait(800)
        press("files:p1:in:yes")
        self.assertEqual(self.f()["into"]["state"], "going")
        wait(50)
        press(other)
        self.assertFalse(on(), "a second press")
        wait(800)
        press(other)
        self.assertTrue(on(), "then it counts again")

    def test_files_from_another_pc_wait_for_a_yes(self):
        w = self.w
        w.call(w.link, "simFile", "p1", "in", {})
        yes, no = w.find("files:p1:in:yes"), w.find("files:p1:in:no")
        self.assertEqual((yes.property("text"), no.property("text")), ("Save", "No thanks"))
        self.assertIn("Only save files you expect", w.find("files:p1:in:where").property("text"))
        # A press in the first moment was meant for something else.
        w.click("files:p1:in:yes")
        self.assertEqual(self.f()["into"]["state"], "asking")
        wait(450)
        yes.forceActiveFocus()
        QTest.keyClick(w.win, Qt.Key_Space)
        wait(450)
        self.assertEqual(self.f()["into"]["state"], "going")
        self.assertTrue(no.property("activeFocus"), "the keyboard goes on to Stop")
        w.call(w.link, "simFile", "p1", "in", {"state": "done", "saved": True, "title": "Saved."})
        wait(450)
        self.assertEqual((yes.property("text"), no.property("text")), ("Show in folder", "OK"))
        w.click("files:p1:in:yes")
        self.assertEqual(plain(w.link.property("simShown")), ["p1"])
        w.click("files:p1:in:no")
        self.assertIsNone(self.f()["into"])
        w.call(w.link, "simFile", "p1", "in", {"batch": "8"})
        wait(450)
        w.click("files:p1:in:no")
        self.assertIsNone(self.f()["into"], "No thanks puts the question away")

    def test_waiting_files_are_said_on_every_page(self):
        w = self.w
        bar, dot = w.find("waiting"), w.find("nav:waits")
        self.assertFalse(bar.isVisible() or dot.isVisible())
        for page in (1, 2, 3):
            w.page(page)
            w.call(w.link, "simFile", "p1", "in", {"batch": str(20 + page)})
            wait(60)
            self.assertTrue(bar.isVisible() and dot.isVisible(), page)
            self.assertIn("holiday.zip", w.find("waiting:text").property("text"))
            self.assertIn("holiday.zip", w.link.property("toldWaiting"))
            w.click("waiting:open")
            self.assertEqual(w.win.property("page"), 0)
            self.assertFalse(bar.isVisible(), "the question itself is here")
            self.assertTrue(dot.isVisible() and w.find("files:p1:in:yes").isVisible())
            wait(450)
            w.click("files:p1:in:no")
            wait(60)
            self.assertFalse(dot.isVisible())
            self.assertEqual(w.link.property("toldWaiting"), "", "the message goes too")
            w.win.setProperty("toldAt", {})

    def test_the_waiting_message_never_names_a_question_that_went(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simFile", "p1", "in", {"batch": "31"})
        w.call(w.link, "simFile", "p2", "in", {"batch": "32", "title": "Other PC wants to send you \"b.jpg\""})
        wait(1700)
        self.assertIn("2 PCs", w.link.property("toldWaiting"))
        w.call(w.link, "simFile", "p2", "in", {"state": "gone"})
        wait(1700)
        self.assertIn("holiday.zip", w.link.property("toldWaiting"))
        w.call(w.link, "simFile", "p1", "in", {"state": "gone"})
        wait(60)
        self.assertEqual(w.link.property("toldWaiting"), "")

    def test_files_can_go_somewhere_else_and_stay_there(self):
        w = self.w
        w.call(w.link, "simFile", "p1", "in", {})
        wait(450)
        self.assertIn('"Lantern Link" in your Downloads', w.find("files:p1:in:where").property("text"))
        self.assertFalse(w.find("files:p1:in:always").isVisible())
        w.click("files:p1:in:elsewhere")
        wait(450)
        self.assertEqual(self.f()["into"]["state"], "going")
        self.assertFalse(w.find("files:p1:in:elsewhere").isVisible())
        always = w.find("files:p1:in:always")
        self.assertTrue(always.isVisible())
        self.assertFalse(always.property("checked"), "only kept when asked to")
        self.assertEqual(w.link.property("filesFolder"), "")
        always.toggled.emit(True)
        wait(40)
        self.assertTrue(always.property("checked"))
        self.assertEqual(w.link.property("filesFolder"), "/home/me/Trip")
        w.call(w.link, "simFile", "p1", "in", {"state": "asking", "batch": "9", "picked": False})
        wait(40)
        self.assertIn('the folder "Trip"', w.find("files:p1:in:where").property("text"))
        # Settings tells where, and puts it back.
        w.page(3)
        self.assertEqual(w.find("settings:filesfolder").property("text"), "/home/me/Trip")
        w.click("settings:filesreset")
        wait(40)
        self.assertEqual(w.link.property("filesFolder"), "")
        self.assertFalse(w.find("settings:filesreset").isVisible())
        w.click("settings:filespick")
        wait(40)
        self.assertEqual(w.link.property("filesFolder"), "/home/me/Trip")

    def test_a_folder_picked_for_a_question_that_went_away(self):
        w = self.w
        w.link.setProperty("simFolder", "")
        w.call(w.link, "simFile", "p1", "in", {})
        wait(450)
        w.click("files:p1:in:elsewhere")
        self.assertEqual(self.f()["into"]["state"], "asking", "closed without picking")
        w.link.folderPicked.emit("p1", "5", "/home/me/Trip")
        wait(40)
        self.assertEqual(self.f()["into"]["state"], "asking")
        self.assertIn("isn't there any more", w.find("files:p1:in:problem").property("text"))

    def test_a_hidden_name_is_shown_when_asked(self):
        w = self.w
        w.call(w.link, "simFile", "p1", "in", {"title": "Someone wants to send you a file", "hidden": True})
        show = w.find("files:p1:in:reveal")
        self.assertEqual(show.property("text"), "Show")
        w.click("files:p1:in:reveal")
        self.assertTrue(self.f()["into"]["hidden"], "too soon to be meant")
        wait(450)
        x = w.find("files:p1:in:no").property("x")
        w.click("files:p1:in:reveal")
        wait(40)
        self.assertFalse(show.isVisible())
        self.assertIn("holiday.zip", w.find("files:p1:in:title").property("text"))
        self.assertEqual(self.f()["into"]["state"], "asking", "it only shows")
        self.assertEqual(w.find("files:p1:in:no").property("x"), x, "nothing moves under the pointer")

    def test_files_stay_to_be_seen_while_their_pc_is_away(self):
        w = self.w
        w.call(w.link, "simFile", "p1", "in", {"state": "going", "title": "Trying to reach Stream PC..."})
        w.call(w.link, "_change", "p1", "online", False)
        wait(40)
        self.assertTrue(w.find("files:p1:in:title").isVisible())

    def test_a_pc_that_cant_take_files_is_explained(self):
        w = self.w
        w.call(w.link, "_files", "p1", {"can": False, "old": True})
        wait(40)
        self.assertFalse(w.find("files:p1:send").isVisible())
        self.assertFalse(w.find("files:p1:droparea").property("enabled"))
        self.assertIn("update Lantern Link or Lantern Audio there", w.find("files:p1:cant").property("text"))

    def test_a_size_larger_than_the_screen_says_so(self):
        w = self.w
        w.page(0)
        peers = plain(w.link.property("peers"))
        peers[0]["video"].update(out="on", what="screen", w=1920, h=1080, fps=60, rows=2160, wholeW=1920, wholeH=1080, enough=True)
        w.link.setProperty("peers", peers)
        wait(60)
        note = w.find("video:p1:enough")
        self.assertTrue(note.property("visible"))
        self.assertIn("1920 x 1080", note.property("text"))
        peers[0]["video"].update(rows=1080, enough=False)
        w.link.setProperty("peers", peers)
        wait(60)
        self.assertFalse(w.find("video:p1:enough").property("visible"))

    # ---- the lock --------------------------------------------------------
    def test_lock_is_on_by_default_and_off_shows_a_calm_note(self):
        w = self.w
        self.assertTrue(w.link.property("lockOn"))
        note = w.find("pcs:locknote")
        self.assertIn("always locked", note.property("text"))
        self.assertEqual(note.property("tone"), "plain")
        w.call(w.link, "setLock", False)
        wait(40)
        self.assertEqual(note.property("tone"), "warn")
        self.assertIn("over the internet is always locked", note.property("text"))
        self.assertNotIn("danger", note.property("text").lower())

    # ---- video -------------------------------------------------------------
    def v(self, pid="p1"):
        return peer(self.w, pid)["video"]

    def test_nothing_is_shown_until_start_showing_is_pressed(self):
        w = self.w
        self.assertFalse(w.find("showing").property("visible"))
        self.assertFalse(w.find("video:p1:setup").isVisible())
        w.pick("choice:video:p1:screen")
        self.assertTrue(w.find("video:p1:setup").isVisible())
        self.assertIn("private messages too", w.find("video:p1:about").property("text"))
        self.assertEqual(self.v()["out"], "", "picking a kind shows nothing yet")
        w.click("video:p1:never")
        self.assertFalse(w.find("video:p1:setup").isVisible())
        w.pick("choice:video:p1:window")
        self.assertIn("Only that window", w.find("video:p1:about").property("text"))
        w.click("video:p1:start")
        self.assertEqual((self.v()["out"], self.v()["what"]), ("waiting", "window"))
        self.assertIn("nobody has pressed Watch", w.find("video:p1:state").property("text"))

    def test_the_red_bar_is_on_every_page_while_video_is_shown(self):
        w = self.w
        w.call(w.link, "videoStart", "p1", "screen", "s1")
        for watched in (False, True):
            w.call(w.link, "simWatched", "p1", watched)
            for page in range(4):
                w.page(page)
                self.assertTrue(w.find("showing").isVisible(), page)
                self.assertIn("Showing your screen to", w.find("showing:text").property("text"))
                self.assertGreaterEqual(w.find("area").y(), w.find("showing").y() + w.find("showing").height())
        self.assertIn("Showing your screen", w.win.property("showingText"))
        w.click("showing:stop")
        self.assertEqual(self.v()["out"], "")
        self.assertFalse(w.find("showing").isVisible())
        self.assertEqual(w.win.property("showingText"), "")

    def test_the_desktop_that_asks_itself_gets_no_list(self):
        w = self.w
        w.link.setProperty("simDesktopAsks", True)
        w.pick("choice:video:p1:screen"); wait(40)
        self.assertFalse(w.find("video:p1:thing").isVisible())
        self.assertIn("your desktop asks which screen", w.find("video:p1:about").property("text"))
        w.click("video:p1:start")
        self.assertEqual(self.v()["out"], "waiting")

    def test_no_camera_is_said_and_cant_be_started(self):
        w = self.w
        w.link.setProperty("simCameras", [])
        w.pick("choice:video:p1:camera"); wait(40)
        self.assertIn("No camera was found", w.find("video:p1:about").property("text"))
        self.assertFalse(w.find("video:p1:start").isEnabled())

    def test_something_picked_that_goes_away_isnt_swapped_for_another(self):
        w = self.w
        cams = [{"id": "c1", "label": "Desk camera"}, {"id": "c2", "label": "Laptop camera"}]
        w.link.setProperty("simCameras", cams)
        w.pick("choice:video:p1:camera"); wait(40)
        box, start, lost = w.find("video:p1:thing"), w.find("video:p1:start"), w.find("video:p1:lost")
        self.assertEqual(box.property("displayText"), "Desk camera")
        self.assertFalse(lost.property("visible"))
        w.link.setProperty("simCameras", cams[1:]); wait(1200)
        self.assertEqual(box.property("displayText"), "Pick again")
        self.assertTrue(lost.isVisible())
        self.assertFalse(start.isEnabled())
        # It comes back, or another one is picked: on again.
        w.link.setProperty("simCameras", cams); wait(1200)
        self.assertFalse(start.isEnabled(), "still nothing by itself")
        w.click("video:p1:never"); w.pick("choice:video:p1:camera"); wait(40)
        self.assertTrue(start.isEnabled())

    def test_the_keyboard_stays_with_the_video_buttons(self):
        w = self.w
        def press(name, key=Qt.Key.Key_Return):
            w.find(name).forceActiveFocus(); wait(20)
            QTest.keyClick(w.win, key); wait(60)
        def on():
            return w.win.property("activeFocusItem").objectName()
        w.pick("choice:video:p1:screen"); wait(40)
        press("video:p1:start")
        self.assertEqual(self.v()["out"], "waiting")
        self.assertEqual(on(), "video:p1:stop")
        QTest.keyClick(w.win, Qt.Key.Key_Return); wait(60)
        self.assertEqual(self.v()["out"], "")
        self.assertEqual(on(), "choice:video:p1:screen")
        self.assertTrue(w.link.property("homeOn"))
        w.call(w.link, "simOffer", "p1", "screen"); wait(40)
        press("video:p1:watch")
        w.win.requestActivate(); wait(60)
        self.assertTrue(self.v()["watching"])
        self.assertEqual(w.win.property("activeFocusItem").objectName(), "video:p1:unwatch")

    def test_old_video_warnings_dont_stay_behind(self):
        w = self.w
        w.link.setProperty("simVideoTrouble", "Pick it again.")
        w.pick("choice:video:p1:screen"); w.click("video:p1:start")
        note = w.find("video:p1:note")
        self.assertTrue(note.isVisible())
        w.page(3); w.page(0); wait(40)
        self.assertFalse(note.isVisible())
        w.link.setProperty("simVideoTrouble", "")
        w.call(w.link, "_video", "p1", {"out": "", "note": "That window was closed."}); wait(40)
        self.assertTrue(note.isVisible())
        w.pick("choice:video:p1:window"); wait(40)
        self.assertFalse(note.isVisible())

    def test_why_video_didnt_start_or_stopped_is_shown(self):
        w = self.w
        w.link.setProperty("simVideoTrouble", "That isn't there any more. Pick it again.")
        w.pick("choice:video:p1:screen"); w.click("video:p1:start")
        note = w.find("video:p1:note")
        self.assertTrue(note.isVisible())
        self.assertIn("Pick it again", note.property("text"))
        w.link.setProperty("simVideoTrouble", "")
        w.click("video:p1:start")
        self.assertFalse(note.isVisible())
        w.call(w.link, "_video", "p1", {"out": "", "note": "That window was closed."}); wait(40)
        self.assertTrue(note.isVisible())
        self.assertIn("was closed", note.property("text"))

    def test_quality_is_kept_and_can_change_while_showing(self):
        w = self.w
        w.pick("choice:video:p1:screen")
        w.pick("choice:videosize:p1:1440"); w.pick("choice:videofor:p1:sharp"); w.pick("choice:videorate:p1:30")
        self.assertEqual((self.v()["rows"], self.v()["sharp"], self.v()["rate"]), (1440, True, 30))
        w.click("video:p1:start")
        w.pick("choice:videosize:p1:720")
        self.assertEqual((self.v()["rows"], self.v()["sharp"], self.v()["rate"], self.v()["out"]), (720, True, 30, "waiting"))

    def test_watching_opens_a_window_and_closing_it_stops(self):
        w = self.w
        def windows():
            from qml_harness import app
            return [x for x in app().topLevelWindows() if x.objectName() == "videowindow:p1"]
        self.assertFalse(w.find("video:p1:watch").isVisible(), "nothing to watch yet")
        w.call(w.link, "simOffer", "p1", "camera"); wait(40)
        self.assertIn("is showing its camera", w.find("video:p1:offer").property("text"))
        self.assertEqual(windows(), [], "an offer never opens anything by itself")
        w.click("video:p1:watch"); wait(60)
        self.assertEqual(len(windows()), 1)
        vw = windows()[0]
        self.assertTrue(vw.isVisible())
        self.assertEqual(vw.title(), "Stream PC: camera")
        # The buttons fade, but Tab still finds them.
        wait(2900)
        QTest.keyClick(vw, Qt.Key.Key_Tab); wait(40)
        self.assertEqual(vw.property("activeFocusItem").objectName(), "videowindow:full")
        # Full screen with F, and back with Escape.
        QTest.keyClick(vw, Qt.Key.Key_F); wait(60)
        self.assertTrue(vw.property("full"))
        QTest.keyClick(vw, Qt.Key.Key_Escape); wait(60)
        self.assertFalse(vw.property("full"))
        vw.close(); wait(60)
        self.assertFalse(self.v()["watching"])
        self.assertEqual(windows(), [])
        # The other PC stopping closes it too.
        w.click("video:p1:watch"); wait(60)
        self.assertEqual(len(windows()), 1)
        w.call(w.link, "simOffer", "p1", ""); wait(60)
        self.assertEqual(windows(), [])
        # And so does removing the PC.
        w.call(w.link, "simOffer", "p1", "screen"); w.call(w.link, "videoWatch", "p1", True); wait(60)
        self.assertEqual(len(windows()), 1)
        w.call(w.link, "remove", "p1"); wait(60)
        self.assertEqual(windows(), [])

    def test_ending_the_program_works_while_watching(self):
        # A video window says no to an ordinary close, and that mustn't keep
        # the program running unseen.
        from qml_harness import app
        w = self.w
        # As in the app (cpp/widgets_app.cpp).
        app().setQuitOnLastWindowClosed(False)
        self.addCleanup(app().setQuitOnLastWindowClosed, True)
        for how in ("quitApp", "close"):
            with self.subTest(how):
                w.win.setProperty("quitting", False); w.win.show()
                w.call(w.link, "simOffer", "p1", "screen"); w.call(w.link, "videoWatch", "p1", True); wait(60)
                self.assertTrue(any(x.objectName() == "videowindow:p1" for x in app().topLevelWindows()))
                late = QTimer(); late.setSingleShot(True)
                late.timeout.connect(lambda: app().exit(99)); late.start(3000)
                QTimer.singleShot(50, lambda: QMetaObject.invokeMethod(w.win, how))
                self.assertEqual(app().exec(), 0, "still running after 3 seconds")
                late.stop()

    def test_quitting_keeps_a_name_typed_before_leaving(self):
        w = self.w
        w.page(3)
        box = w.find("settings:name")
        box.setProperty("text", "Den PC"); box.setProperty("edited", True)
        w.call(w.find("page:3"), "saveName")
        self.assertEqual(w.link.property("name"), "Den PC")

    def test_a_paused_or_absent_pc_offers_no_video_buttons(self):
        w = self.w
        w.call(w.link, "videoStart", "p1", "screen", "s1")
        w.call(w.link, "setPaused", "p1", True); wait(40)
        self.assertEqual(self.v()["out"], "")
        self.assertFalse(w.find("choice:video:p1:screen").isVisible())
        w.call(w.link, "setPaused", "p1", False); wait(40)
        self.assertEqual(self.v()["out"], "", "Resume doesn't start it again")
        self.assertFalse(w.find("choice:video:p2:screen").isVisible())

    def test_it_says_which_window_and_when_it_cant_be_seen(self):
        w = self.w
        w.call(w.link, "_video", "p1", {"out": "waiting", "what": "window", "words": 'the window "Budget"'}); wait(40)
        self.assertEqual(w.find("showing:text").property("text"), 'Showing the window "Budget" to \u2068Stream PC\u2069')
        self.assertIn('the window "Budget"', w.find("video:p1:state").property("text"))
        self.assertEqual(w.win.property("showingText"), "Showing a window to \u2068Stream PC\u2069", "no names in the title and tray")
        self.assertFalse(w.find("video:p1:hidden").isVisible())
        w.call(w.link, "_video", "p1", {"out": "on", "hidden": True}); wait(40)
        self.assertTrue(w.find("video:p1:hidden").isVisible())
        self.assertIn("minimized", w.find("video:p1:hidden").property("text"))
        # It doesn't answer for a moment.
        w.call(w.link, "_change", "p1", "quiet", True); wait(40)
        self.assertIn("trying to reach \u2068Stream PC\u2069", w.find("video:p1:state").property("text"))
        self.assertEqual(w.find("peer:p1:state").property("text"), "Trying to reach it...")

    def test_a_pc_that_cant_show_video_is_explained(self):
        w = self.w
        w.call(w.link, "_video", "p1", {"can": False}); wait(40)
        self.assertFalse(w.find("video:p1:cant").isVisible(), "not known yet")
        w.call(w.link, "_video", "p1", {"can": False, "old": True}); wait(40)
        self.assertFalse(w.find("choice:video:p1:screen").isVisible())
        self.assertIn("update Lantern Link or Lantern Audio there", w.find("video:p1:cant").property("text"))
        self.assertTrue(w.find("video:p1:cant").isVisible())

    # ---- another home ------------------------------------------------------
    def test_internet_linking_is_off_by_default_and_address_hidden_until_show(self):
        w = self.w
        w.page(2)
        self.assertFalse(w.link.property("awayOn"))
        self.assertEqual(w.link.property("publicAddress"), "")
        w.call(w.link, "setAway", True)
        wait(40)
        addr = w.find("away:address")
        self.assertNotIn("203", addr.property("text"))
        w.click("away:show")
        self.assertEqual(addr.property("text"), "203.0.113.24:47801")
        w.click("away:show")
        self.assertNotIn("203", addr.property("text"))
        # Showing, then turning it off and on again: hidden again.
        w.click("away:show")
        w.call(w.link, "setAway", False)
        w.call(w.link, "setAway", True)
        wait(40)
        self.assertNotIn("203", addr.property("text"))

    def test_router_states_each_have_their_own_card(self):
        w = self.w
        w.page(2)
        w.call(w.link, "setAway", True)
        for state, card in (("open", "away:open"), ("refused", "away:refused"), ("silent", "away:refused"), ("taken", "away:refused"), ("shared", "away:shared"), ("stopped", "away:stopped")):
            w.link.setProperty("routerState", state)
            wait(40)
            for other in ("away:open", "away:refused", "away:shared", "away:stopped"):
                self.assertEqual(w.find(other).property("visible"), other == card, (state, other))

    def test_another_pc_holding_the_way_in_is_explained(self):
        w = self.w
        w.page(2)
        w.call(w.link, "setAway", True)
        w.link.setProperty("routerState", "taken"); wait(40)
        texts = " ".join(it.property("text") for it in self._all(w.find("away:refused"))
                         if it.isVisible() and isinstance(it.property("text"), str))
        self.assertIn("another PC in your home", texts)
        self.assertNotIn("UPnP", texts)

    def test_an_address_the_router_didnt_say_isnt_shown_empty(self):
        w = self.w
        w.page(2)
        w.call(w.link, "setAway", True)
        w.link.setProperty("routerState", "open")
        w.link.setProperty("routerSaysAddress", False); wait(40)
        self.assertTrue(w.find("away:unknown").isVisible())
        self.assertFalse(w.find("away:show").isVisible())
        self.assertFalse(w.find("away:copy").isVisible())
        w.link.setProperty("routerSaysAddress", True); wait(40)
        self.assertFalse(w.find("away:unknown").isVisible())
        self.assertTrue(w.find("away:show").isVisible())

    # ---- pairing -----------------------------------------------------------
    def test_a_wrong_code_ends_pairing(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        self.assertEqual(w.link.property("pairState"), "code")
        self.assertFalse(w.call(w.link, "submitCode", "111111"))
        self.assertEqual(w.link.property("pairState"), "failed")
        self.assertIn("didn't match", w.link.property("pairError"))
        # The right code no longer helps once it has stopped.
        self.assertFalse(w.call(w.link, "submitCode", "482917"))

    def test_a_wrong_code_typed_there_ends_pairing_here(self):
        w = self.w
        w.page(1)
        w.click("add:pair:f1")
        self.assertEqual(w.link.property("pairState"), "showing")
        w.call(w.link, "simOtherTyped", False); wait(40)
        self.assertEqual(w.link.property("pairState"), "failed")
        self.assertEqual(w.link.property("shownCode"), "")

    def test_pair_shows_a_code_to_type_on_the_other_pc(self):
        # The way round the real Link works: the PC where Pair was pressed
        # shows the code, and the person types it on the other PC.
        w = self.w
        w.page(1)
        w.click("add:pair:f1"); wait(60)
        self.assertEqual(w.link.property("pairState"), "showing")
        self.assertTrue(w.find("add:showing").isVisible())
        self.assertEqual(w.find("add:shown").property("text"), "482 917")
        self.assertTrue(w.find("add:cancel").hasActiveFocus())
        w.call(w.link, "simOtherTyped", True); wait(40)
        self.assertEqual(w.link.property("pairState"), "done")
        self.assertEqual(peer(w, "p3")["name"], "Living room PC")

    def test_while_reaching_a_pc_no_code_shows_yet(self):
        # A real backend may need a moment to reach a PC typed by address.
        w = self.w
        w.page(1)
        w.find("add:address").setProperty("text", "192.168.0.42")
        w.click("add:connect"); wait(40)
        w.link.setProperty("shownCode", ""); wait(40)
        self.assertFalse(w.find("add:shown").isVisible())
        w.link.setProperty("shownCode", "482917"); wait(40)
        self.assertTrue(w.find("add:shown").isVisible())

    def test_right_code_pairs_and_moves_the_pc_to_your_pcs(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simIncoming", "Living room PC"); wait(40)
        w.find("code:input").setProperty("text", "482917")
        w.click("add:submit")
        self.assertEqual(w.link.property("pairState"), "done")
        self.assertEqual(peer(w, "p3")["name"], "Living room PC")
        w.find("peer:p3")                                    # its card is on Your PCs
        self.assertEqual(len(plain(w.link.property("found"))), 0)
        w.click("add:next")
        self.assertEqual(w.win.property("page"), 0)
        self.assertEqual(w.link.property("pairState"), "idle")

    def test_code_must_be_six_numbers(self):
        w = self.w
        w.call(w.link, "startPair", "f1")
        self.assertFalse(w.call(w.link, "submitCode", "48291"))
        self.assertEqual(w.link.property("pairState"), "showing")   # a short code isn't a wrong try
        box = w.find("code:input")
        box.setProperty("text", "12ab")                       # letters never count as a code
        self.assertFalse(box.property("acceptableInput"))
        box.setProperty("text", "123456")
        self.assertTrue(box.property("acceptableInput"))

    def test_code_runs_out(self):
        w = self.w
        w.call(w.link, "startPair", "f1")
        w.link.setProperty("secondsLeft", 1)
        wait(1300)
        self.assertEqual(w.link.property("pairState"), "failed")
        self.assertIn("5 minutes", w.link.property("pairError"))

    def test_typed_addresses_are_checked(self):
        w = self.w
        check = lambda a: w.call(w.link, "checkAddress", a)
        self.assertEqual(check("192.168.0.42"), "")
        self.assertEqual(check("desk-pc.local"), "")
        self.assertIn("255", check("192.168.0.300"))
        self.assertIn("four numbers", check("192.168.0"))
        self.assertNotEqual(check(""), "")
        self.assertNotEqual(check("not an address!"), "")
        self.assertNotEqual(check("a" * 300), "")
        w.page(1)
        w.find("add:address").setProperty("text", "10.0.0.999")
        w.click("add:connect")
        self.assertIn("255", w.find("add:addresserror").property("text"))
        self.assertEqual(w.link.property("pairState"), "idle")

    # ---- this PC's name ------------------------------------------------------
    def test_rename_is_cleaned_up(self):
        w = self.w
        self.assertEqual(w.call(w.link, "rename", "  Studio\u0007 PC \n"), "Studio PC")
        self.assertEqual(len(w.call(w.link, "rename", "x" * 99)), 40)
        self.assertEqual(w.call(w.link, "rename", "   "), "Lantern PC")

    def test_rename_button_opens_settings_on_the_name(self):
        w = self.w
        w.click("pcs:rename"); wait(80)
        self.assertEqual(w.win.property("page"), 3)
        name = w.find("settings:name")
        self.assertEqual(w.win.activeFocusItem().objectName(), "settings:name")
        self.assertEqual(name.property("selectedText"), name.property("text"))

    # ---- what each PC sends and receives -----------------------------------
    def test_direction_shows_only_the_parts_that_apply(self):
        w = self.w
        w.pick("choice:mode:p1:receive")
        self.assertEqual(peer(w, "p1")["mode"], "receive")
        self.assertFalse(w.find("choice:source:p1:all").parentItem().parentItem().property("visible"))
        w.pick("choice:mode:p1:send")
        self.assertEqual(peer(w, "p1")["mode"], "send")
        self.assertTrue(w.find("choice:source:p1:all").property("visible"))

    def test_lantern_audio_mix_only_when_lantern_audio_runs_on_linux(self):
        w = self.w
        w.find("choice:source:p1:lantern")       # offered: Linux, Lantern Audio running
        w.link.setProperty("lanternAudioRunning", False)
        wait(40)
        with self.assertRaises(LookupError):
            w.find("choice:source:p1:lantern")
        self.assertFalse(w.call(w.link, "setSource", "p1", "lantern"))

    def test_bad_values_are_refused(self):
        w = self.w
        self.assertFalse(w.call(w.link, "setMode", "p1", "loud"))
        self.assertFalse(w.call(w.link, "setMix", "p1", "everything"))
        self.assertFalse(w.call(w.link, "setMode", "nobody", "send"))
        self.assertFalse(w.call(w.link, "setMic", "p1", 99))

    def test_remove_asks_first(self):
        w = self.w
        w.click("peer:p1:remove")
        self.assertIsNotNone(peer(w, "p1"))
        w.click("peer:p1:remove-yes")
        self.assertIsNone(peer(w, "p1"))

    def test_pause_and_pause_all(self):
        w = self.w
        w.click("peer:p1:pause")
        self.assertTrue(peer(w, "p1")["paused"])
        self.assertFalse(w.win.property("allPaused"))     # the Laptop isn't paused
        w.call(w.win, "pauseAll", True)
        self.assertTrue(w.win.property("allPaused"))
        w.call(w.win, "pauseAll", False)
        self.assertFalse(peer(w, "p1")["paused"])
        self.assertFalse(peer(w, "p2")["paused"])

    def test_pause_all_can_be_undone_with_only_offline_pcs(self):
        w = self.w
        w.call(w.link, "remove", "p1")
        w.call(w.win, "pauseAll", True)
        self.assertTrue(w.win.property("allPaused"))
        w.call(w.win, "pauseAll", False)
        self.assertFalse(peer(w, "p2")["paused"])

    # ---- found in the release bug check --------------------------------------
    def test_keyboard_focus_leaves_a_hidden_page(self):
        w = self.w
        w.page(3)
        name = w.find("settings:name")
        name.forceActiveFocus()
        self.assertTrue(name.hasActiveFocus())
        w.page(0)
        self.assertFalse(name.hasActiveFocus())
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(60)
        self.assertTrue(w.find("code:input").hasActiveFocus())
        w.page(0)
        self.assertFalse(w.find("code:input").hasActiveFocus())

    def test_connect_from_another_home_shows_the_code(self):
        w = self.w
        w.page(2)
        w.call(w.link, "setAway", True)
        wait(40)
        w.find("away:theirs").setProperty("text", "198.51.100.7")
        w.click("away:connect"); wait(60)
        self.assertEqual(w.win.property("page"), 1)
        self.assertEqual(w.link.property("pairState"), "showing")
        self.assertTrue(w.find("add:shown").isVisible())
        self.assertTrue(w.find("add:cancel").hasActiveFocus())

    def test_leaving_add_a_pc_clears_a_finished_pairing_and_errors(self):
        w = self.w
        w.page(1)
        w.find("add:address").setProperty("text", "10.0.0.999")
        w.click("add:connect")
        self.assertNotEqual(w.find("add:addresserror").property("text"), "")
        w.page(0); w.page(1)
        self.assertEqual(w.find("add:addresserror").property("text"), "")
        self.assertEqual(w.find("add:address").property("text"), "")
        w.click("add:pair:f1")
        w.call(w.link, "simOtherTyped", True)
        w.page(0); w.page(1)
        self.assertEqual(w.link.property("pairState"), "idle")

    def test_a_change_to_one_pc_keeps_the_cards(self):
        w = self.w
        card = w.find("peer:p1")
        w.pick("choice:mode:p1:send")
        self.assertTrue(shiboken_same(card, w.find("peer:p1")))
        w.click("peer:p1:remove")
        w.call(w.link, "setPaused", "p2", True)
        self.assertTrue(w.find("peer:p1:remove-yes").isVisible())

    def test_remove_question_and_help_bubble_close_when_the_page_is_left(self):
        w = self.w
        # Room for the whole page, so the bubble's (?) is on screen.
        w.win.setProperty("height", 1000); wait(60)
        w.click("peer:p1:remove")
        info = w.find("info:lock")
        w.call(info, "toggle")
        wait(40)
        self.assertTrue(info.property("bubbleOpen"))
        w.page(3)
        self.assertFalse(info.property("bubbleOpen"))
        w.page(0)
        self.assertFalse(w.find("peer:p1:remove-yes").isVisible())

    def test_an_offline_pc_can_be_removed(self):
        w = self.w
        w.click("peer:p2:remove")
        w.click("peer:p2:remove-yes")
        self.assertIsNone(peer(w, "p2"))

    def test_lantern_audio_mix_stays_picked_when_lantern_audio_stops(self):
        w = self.w
        w.pick("choice:source:p1:lantern")
        self.assertFalse(w.find("sendNote:p1").property("visible"))
        w.link.setProperty("lanternAudioRunning", False)
        wait(40)
        self.assertEqual(w.find("peer:p1").property("source"), "lantern")
        self.assertTrue(w.find("choice:source:p1:lantern").property("on"))
        self.assertTrue(w.find("sendNote:p1").property("visible"))
        self.assertIn("isn't running", w.find("sendNote:p1").property("text"))

    def test_dash_waves_only_while_he_is_in_view(self):
        w = self.w
        w.page(3)
        page, dash, credit = w.find("page:3"), w.find("settings:dash"), w.find("settings:credit")
        page.setProperty("contentY", 0)
        wait(900)
        self.assertFalse(dash.property("seen"))
        self.assertEqual(dash.property("turn"), 0)
        page.setProperty("contentY", page.property("contentHeight") - page.height())
        wait(60)
        self.assertTrue(dash.property("seen"))
        turns = set()
        for _ in range(12):
            wait(100)
            turns.add(round(dash.property("turn")))
        self.assertGreater(len(turns), 2, "his hand moves")
        self.assertLess(credit.x() + credit.width(), dash.x(), "he stands beside the words")
        page.setProperty("contentY", 0)
        wait(60)
        self.assertEqual(dash.property("turn"), 0, "and rests out of view")

    def test_settings_name_follows_this_pcs_name(self):
        w = self.w
        w.page(3)
        box = w.type("settings:name", "Studio PC")
        QMetaObject.invokeMethod(box, "editingFinished")
        self.assertEqual(w.link.property("name"), "Studio PC")
        w.call(w.link, "rename", "Other Name")
        wait(40)
        self.assertEqual(box.property("text"), "Other Name")

    def test_address_hides_again_when_the_page_is_left_or_the_router_changes(self):
        w = self.w
        w.page(2)
        w.call(w.link, "setAway", True)
        wait(40)
        addr = w.find("away:address")
        w.click("away:show")
        w.page(0); w.page(2)
        self.assertNotIn("203", addr.property("text"))
        w.click("away:show")
        w.link.setProperty("routerState", "refused"); wait(40)
        w.link.setProperty("routerState", "open"); wait(40)
        self.assertNotIn("203", addr.property("text"))

    def test_pasted_code_with_a_space(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        box = w.find("code:input")
        box.selectAll()
        box.insert(0, "482 917")
        wait(20)
        self.assertEqual(box.property("text"), "482917")
        w.click("add:submit")
        self.assertEqual(w.link.property("pairState"), "done")

    def test_a_short_code_keeps_the_digits_typed(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        w.find("code:input").setProperty("text", "4829")
        w.click("add:submit")
        self.assertEqual(w.find("code:input").property("text"), "4829")

    def test_rail_keeps_keyboard_focus_when_it_changes_the_page(self):
        w = self.w
        nav = w.find("nav:3")
        nav.forceActiveFocus()
        w.call(w.win, "dropHiddenFocus")
        w.page(3)
        self.assertTrue(nav.hasActiveFocus())

    def test_focus_leaves_hidden_buttons_on_welcome_and_after_pairing_fails(self):
        w = self.w
        w.link.setProperty("firstRun", True); wait(40)
        start = w.find("welcome:start")
        start.forceActiveFocus()
        w.click("welcome:start"); wait(40)
        self.assertFalse(start.hasActiveFocus())
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        w.find("code:input").setProperty("text", "111111")
        w.click("add:submit")
        wait(40)
        self.assertFalse(w.find("code:input").hasActiveFocus())

    def test_title_bar_buttons_work_from_the_keyboard(self):
        w = self.w
        for n in ("tb:min", "tb:max", "tb:close"):
            self.assertTrue(w.find(n).property("activeFocusOnTab"), n)
        before = w.win.visibility()
        w.find("tb:max").forceActiveFocus(); wait(30)
        QTest.keyClick(w.win, Qt.Key_Space); wait(150)
        self.assertNotEqual(w.win.visibility(), before)
        w.find("tb:max").forceActiveFocus(); wait(30)
        QTest.keyClick(w.win, Qt.Key_Return); wait(150)
        self.assertEqual(w.win.visibility(), before)

    def test_frameless_window_has_resize_edges(self):
        w = self.w
        edges = [w.find("resize:%d" % e) for e in (1, 2, 4, 8)]
        self.assertTrue(all(e.isVisible() for e in edges))
        w.link.setProperty("ownTitleBar", False); wait(40)
        self.assertFalse(any(e.isVisible() for e in edges))

    def test_tab_scrolls_the_page(self):
        w = self.w
        w.win.setWidth(800); w.win.setHeight(560); wait(80)
        w.page(3)
        w.find("settings:report").forceActiveFocus(); wait(80)
        self.assertGreater(w.find("page:3").property("contentY"), 0)

    def test_incoming_pairing_asks_for_the_code_it_shows(self):
        w = self.w
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        self.assertEqual(w.win.property("page"), 1)
        self.assertTrue(w.find("add:incoming").isVisible())
        self.assertFalse(w.find("add:showing").isVisible())
        self.assertTrue(w.find("code:input").hasActiveFocus())
        w.type("code:input", "482917")
        w.click("add:submit")
        self.assertEqual(w.link.property("pairState"), "done")
        w.call(w.link, "cancelPair")
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        w.click("add:notnow")
        self.assertEqual(w.link.property("pairState"), "idle")

    def test_home_linking_off(self):
        w = self.w
        w.call(w.link, "setHome", False); wait(40)
        self.assertFalse(peer(w, "p1")["online"])
        w.page(1)
        self.assertTrue(w.find("add:homeoff").isVisible())
        with self.assertRaises(LookupError):
            w.find("add:pair:f1")
        w.call(w.link, "setHome", True); wait(40)
        self.assertTrue(peer(w, "p1")["online"])

    def test_link_problems_show_in_plain_words(self):
        w = self.w
        trouble, nosound = w.find("pcs:trouble"), w.find("pcs:nosound")
        self.assertFalse(trouble.isVisible())
        self.assertFalse(nosound.isVisible())
        w.link.setProperty("trouble", "Link's network port is already in use.")
        w.link.setProperty("soundWorks", False); wait(40)
        self.assertTrue(trouble.isVisible())
        self.assertEqual(trouble.property("text"), "Link's network port is already in use.")
        self.assertTrue(nosound.isVisible())
        self.assertIn("stay paired", nosound.property("text"))
        w.link.setProperty("trouble", "")
        w.link.setProperty("soundWorks", True); wait(40)
        self.assertFalse(trouble.isVisible())
        self.assertFalse(nosound.isVisible())

    def test_pc_in_another_home_is_always_locked(self):
        w = self.w
        w.call(w.link, "setLock", False)
        w.page(2)
        w.call(w.link, "setAway", True)
        w.link.setProperty("routerState", "shared"); wait(40)
        self.assertTrue(w.find("away:connect").isVisible())    # works whatever the router did
        w.find("away:theirs").setProperty("text", "198.51.100.7")
        w.click("away:connect")
        w.call(w.link, "simOtherTyped", True)
        w.click("add:next")
        lock = w.find("peer:p3:lock").property("text")
        self.assertTrue(lock.startswith("Locked"), lock)
        self.assertIn("Not locked", w.find("peer:p1:lock").property("text"))

    def test_look_is_saved(self):
        w = self.w
        w.page(3)
        w.call(w.find("page:3"), "pickStyle", "ember")
        self.assertEqual(w.link.property("style"), "ember")
        w.style("midnight")

    def test_check_for_updates_says_what_it_found(self):
        w = self.w
        w.page(3)
        says = lambda: w.find("settings:news").property("text")
        button = lambda: w.find("settings:newspress").property("text")
        self.assertEqual(w.find("settings:version").property("text"), "Lantern Link " + w.link.property("version"))
        self.assertIn("only looks online", says())
        w.click("settings:newspress")
        self.assertEqual(says(), "You have the newest version.")
        w.link.setProperty("simUpdate", {"step": "newer", "version": "1.0.1", "apt": False})
        w.click("settings:newspress")
        self.assertIn("1.0.1 is out", says())
        self.assertEqual(button(), "Open the download page")
        w.link.setProperty("simUpdate", {"step": "newer", "version": "1.0.1", "apt": True})
        w.page(0); w.page(3); wait(50)

    def test_problem_report_can_be_copied(self):
        w = self.w
        w.page(3)
        w.click("settings:report")
        self.assertTrue(w.find("settings:copyreport").isVisible())
        self.assertTrue(w.find("settings:copyreport").hasActiveFocus())
        w.page(0); w.page(3)
        self.assertFalse(w.find("settings:copyreport").isVisible())

    def test_the_report_is_made_only_while_shown_and_stays_up_to_date(self):
        from PySide6.QtGui import QGuiApplication
        w = self.w
        w.page(3)
        before = w.link.property("reportMade")
        for _ in range(5):
            w.call(w.link, "rename", "Desk PC " + str(_)); wait(30)
        w.call(w.link, "rename", "Desk PC")
        self.assertEqual(w.link.property("reportMade"), before, "not made while closed")
        w.click("settings:report"); wait(50)
        self.assertIn("Packets: 0 sent", w.find("settings:reporttext").property("text"))
        w.link.setProperty("packetsSent", 42); wait(1200)
        self.assertIn("Packets: 42 sent", w.find("settings:reporttext").property("text"))
        w.link.setProperty("packetsSent", 43)
        w.click("settings:copyreport")
        self.assertIn("Packets: 43 sent", QGuiApplication.clipboard().text(), "Copy takes the newest report")
        w.click("settings:report")
        made = w.link.property("reportMade"); wait(1200)
        self.assertEqual(w.link.property("reportMade"), made, "stops once closed")
        w.link.setProperty("packetsSent", 0)

    def test_long_names_stay_inside_the_window(self):
        w = self.w
        w.win.setWidth(760); wait(80)
        w.style("console")
        w.call(w.link, "rename", "x")
        peers = plain(w.link.property("peers"))
        peers[0]["name"] = "W" * 40
        peers[1]["name"] = "W" * 40
        w.link.setProperty("peers", peers); wait(80)
        w.link.setProperty("revision", w.link.property("revision") + 1); wait(80)
        w.click("peer:p1:remove")
        for n in ("peer:p1:keep", "peer:p1:remove-yes", "peer:p1:name", "peer:p2:state"):
            it = w.find(n)
            right = it.mapToScene(QPointF(it.width(), 0)).x()
            self.assertLessEqual(right, 760, n)
        w.style("midnight")

    # ---- release check, pass 4 ---------------------------------------------
    def test_turning_off_home_or_away_ends_that_kind_of_pairing(self):
        w = self.w
        w.page(1)
        w.click("add:pair:f1")
        w.call(w.link, "setHome", False); wait(40)
        self.assertEqual(w.link.property("pairState"), "failed")
        self.assertIn("turned off", w.link.property("pairError"))
        w.click("add:next")
        w.call(w.link, "setHome", True)
        w.page(2)
        w.call(w.link, "setAway", True); wait(40)
        w.find("away:theirs").setProperty("text", "198.51.100.7")
        w.click("away:connect")
        self.assertEqual(w.link.property("pairState"), "showing")
        w.call(w.link, "setAway", False); wait(40)
        self.assertEqual(w.link.property("pairState"), "failed")
        self.assertIn("another home", w.link.property("pairError"))

    def test_incoming_pairing_raises_the_window_and_only_one_at_a_time(self):
        w = self.w
        w.win.showMinimized(); wait(80)
        self.assertTrue(w.call(w.link, "simIncoming", "Media PC")); wait(80)
        self.assertNotEqual(w.win.visibility(), w.win.Visibility.Minimized)
        self.assertFalse(w.call(w.link, "simIncoming", "Laptop"))
        self.assertIn("Media PC", w.link.property("pairWith"))
        w.click("add:notnow")
        w.link.setProperty("firstRun", True); wait(40)
        self.assertFalse(w.call(w.link, "simIncoming", "Laptop"))
        w.link.setProperty("firstRun", False); wait(40)
        w.click("add:pair:f1")
        self.assertFalse(w.call(w.link, "simIncoming", "Laptop"))
        self.assertIn("Another pairing", w.call(w.link, "connectTo", "192.168.0.42", False))

    def test_focus_stays_on_its_pill_when_lantern_audio_starts_or_stops(self):
        w = self.w
        w.find("choice:source:p1:mic").forceActiveFocus(); wait(40)
        running = w.link.property("lanternAudioRunning")
        w.link.setProperty("lanternAudioRunning", not running); wait(150)
        self.assertEqual(w.win.activeFocusItem().objectName(), "choice:source:p1:mic")
        w.link.setProperty("lanternAudioRunning", running); wait(150)
        self.assertEqual(w.win.activeFocusItem().objectName(), "choice:source:p1:mic")

    def test_a_pill_that_went_away_doesnt_take_focus_later(self):
        w = self.w
        w.link.setProperty("lanternAudioRunning", True); wait(150)
        w.find("choice:source:p1:lantern").forceActiveFocus(); wait(40)
        w.link.setProperty("lanternAudioRunning", False); wait(150)
        w.page(3)
        w.find("settings:name").forceActiveFocus(); wait(40)
        w.link.setProperty("lanternAudioRunning", True); wait(150)
        self.assertEqual(w.win.activeFocusItem().objectName(), "settings:name")

    def test_focus_is_kept_while_another_window_is_in_front(self):
        from PySide6.QtGui import QWindow
        w = self.w
        w.find("choice:source:p1:mic").forceActiveFocus(); wait(40)
        other = QWindow(); other.show(); other.requestActivate(); wait(150)
        try:
            if w.win.isActive():
                self.skipTest("this platform can't put another window in front")
            running = w.link.property("lanternAudioRunning")
            w.link.setProperty("lanternAudioRunning", not running); wait(150)
        finally:
            other.close()
        w.win.requestActivate(); wait(150)
        self.assertEqual(w.win.activeFocusItem().objectName(), "choice:source:p1:mic")

    def test_a_pill_hidden_while_another_window_is_in_front_loses_focus(self):
        from PySide6.QtGui import QWindow
        w = self.w
        w.link.setProperty("lanternAudioRunning", True); wait(150)
        w.find("choice:source:p1:lantern").forceActiveFocus(); wait(40)
        other = QWindow(); other.show(); other.requestActivate(); wait(150)
        try:
            if w.win.isActive():
                self.skipTest("this platform can't put another window in front")
            w.link.setProperty("lanternAudioRunning", False); wait(150)
        finally:
            other.close()
        w.win.requestActivate(); wait(150)
        it = w.win.activeFocusItem()
        self.assertTrue(it is None or it.isVisible(), it and it.objectName())

    def test_a_pc_found_at_home_keeps_focus_when_the_list_changes(self):
        w, L = self.w, self.w.link
        L.setProperty("found", [{"id": "f1", "name": "Living room PC"}, {"id": "f2", "name": "Media PC"}])
        w.page(1); wait(60)
        w.find("add:pair:f2").forceActiveFocus(); wait(30)
        L.setProperty("found", [{"id": "f1", "name": "Living room PC"}, {"id": "f2", "name": "Media PC"},
                                {"id": "f3", "name": "Laptop"}]); wait(150)
        self.assertEqual(w.win.activeFocusItem().objectName(), "add:pair:f2")
        L.setProperty("found", [{"id": "f2", "name": "Desk PC"}, {"id": "f3", "name": "Laptop"}]); wait(150)
        self.assertEqual(w.win.activeFocusItem().objectName(), "add:pair:f2")
        self.assertIn("Desk PC", w.find("add:foundname:f2").property("text"))

    def test_a_half_typed_name_is_saved_only_when_meant(self):
        from PySide6.QtGui import QWindow
        w, L = self.w, self.w.link
        w.page(3); wait(60)
        f = w.find("settings:name")
        f.forceActiveFocus(); wait(20)
        f.setProperty("text", "Half typ"); f.setProperty("edited", True)
        # Switching to another app leaves it unsaved, as typed.
        other = QWindow(); other.resize(100, 100); other.show(); other.requestActivate(); wait(150)
        self.assertFalse(w.win.isActive())
        self.assertEqual(L.property("name"), "Desk PC")
        other.close(); w.win.requestActivate(); wait(150)
        self.assertEqual(f.property("text"), "Half typ")
        # Clicking away with the box emptied doesn't save an empty name...
        f.setProperty("text", ""); f.setProperty("edited", True)
        w.find("nav:0").forceActiveFocus(); wait(60)
        self.assertEqual(L.property("name"), "Desk PC")
        # ...but Enter does, which means "Lantern PC".
        w.page(3); wait(60)
        f.forceActiveFocus(); f.setProperty("text", ""); f.setProperty("edited", True)
        QTest.keyClick(w.win, Qt.Key_Return); wait(60)
        self.assertEqual(L.property("name"), "Lantern PC")

    def test_focus_on_a_found_pc_that_leaves_stays_on_the_page(self):
        w, L = self.w, self.w.link
        L.setProperty("found", [{"id": "f1", "name": "Living room PC"}, {"id": "f2", "name": "Media PC"}])
        w.page(1); wait(60)
        w.find("add:pair:f2").forceActiveFocus(); wait(30)
        L.setProperty("found", [{"id": "f1", "name": "Living room PC"}]); wait(150)
        self.assertEqual(w.win.activeFocusItem().objectName(), "add:pair:f1")
        L.setProperty("found", []); wait(150)
        self.assertEqual(w.win.activeFocusItem().objectName(), "add:address")

    def test_focus_on_a_pc_removed_from_the_other_pc_stays_on_the_page(self):
        w, L = self.w, self.w.link
        w.page(0); wait(60)
        w.find("peer:p1:pause").forceActiveFocus(); wait(30)
        w.call(L, "remove", "p1"); wait(150)
        it = w.win.activeFocusItem()
        self.assertIsNotNone(it.parentItem())
        self.assertTrue(it.isVisible())
        self.assertFalse(str(it.objectName()).startswith("nav:"), it.objectName())

    def test_a_pairing_finished_on_another_page_isnt_shown_later(self):
        w, L = self.w, self.w.link
        L.setProperty("awayOn", True); w.page(2)
        w.type("away:theirs", "198.51.100.7"); w.click("away:connect"); wait(80)
        w.page(0)
        w.call(L, "simOtherTyped", True); wait(150)
        w.page(1); wait(80)
        self.assertEqual(L.property("pairState"), "idle")
        self.assertTrue(w.find("add:pair:f1").isVisible())

    def test_the_scroll_bar_isnt_under_the_resize_edge(self):
        w = Window(width=760, height=520)
        try:
            w.link.setProperty("ownTitleBar", True); wait(100)
            w.page(3); wait(100)
            edge = w.find("resize:" + str(Qt.RightEdge.value))
            self.assertTrue(edge.isVisible())
            area = w.find("area")
            right = area.mapToScene(QPointF(area.width(), 0)).x()
            self.assertLessEqual(right, edge.mapToScene(QPointF(0, 0)).x())
        finally:
            w.close()

    def test_screen_readers_hear_which_pc_and_which_page(self):
        from PySide6.QtGui import QAccessible
        w = self.w
        def acc(name):
            return QAccessible.queryAccessibleInterface(w.find(name))
        for name in ("peer:p1:pause", "peer:p1:remove", "choice:mode:p1:both"):
            self.assertIn("Stream PC", acc(name).text(QAccessible.Description), name)
        w.call(w.link, "setSource", "p1", "mic"); wait(80)
        mic = acc("mic:p1")
        self.assertTrue(mic.text(QAccessible.Name).startswith("Microphone: "))
        self.assertGreater(len(mic.text(QAccessible.Name)), len("Microphone: "))

    def test_text_is_measured_in_the_apps_own_font(self):
        # Measured before Manrope loaded, short texts were cut off or
        # wrapped on PCs whose own font is narrower.
        t = self.w.find("peer:p1:state")
        self.assertAlmostEqual(t.property("naturalWidth"), t.implicitWidth(), delta=1)
        self.assertFalse(t.property("truncated"))

    def test_meters_only_run_on_your_pcs(self):
        w = self.w
        w.page(0)
        self.assertTrue(w.link.property("metering"))
        for page in (1, 2, 3):
            w.page(page)
            self.assertFalse(w.link.property("metering"), page)
        w.page(0)
        self.assertTrue(w.link.property("metering"))
        # Stream PC is the only one online: paused, or set to Off, nothing moves.
        w.call(w.link, "setPaused", "p1", True); wait(40)
        self.assertFalse(w.link.property("metering"))
        w.call(w.link, "setPaused", "p1", False); wait(40)
        w.call(w.link, "setMode", "p1", "off"); wait(40)
        self.assertFalse(w.link.property("metering"))
        w.call(w.link, "setMode", "p1", "both"); wait(40)
        self.assertTrue(w.link.property("metering"))

    def test_the_tray_brings_up_a_window_behind_others_instead_of_hiding_it(self):
        from PySide6.QtGui import QWindow
        w = self.w
        w.win.setProperty("pretendTray", True)
        other = QWindow(); other.show(); other.requestActivate(); wait(150)
        try:
            if w.win.isActive():
                self.skipTest("this platform can't put another window in front")
            w.call(w.win, "toggleFromTray"); wait(150)
            self.assertTrue(w.win.isVisible())
        finally:
            other.close()
        w.win.requestActivate(); wait(150)
        self.assertTrue(w.win.isActive())
        w.call(w.win, "toggleFromTray"); wait(150)
        self.assertFalse(w.win.isVisible())
        w.call(w.win, "toggleFromTray"); wait(150)
        self.assertTrue(w.win.isVisible())

    def test_focus_leaves_controls_hidden_from_outside(self):
        w = self.w
        w.find("peer:p1:pause").forceActiveFocus(); wait(40)
        w.call(w.link, "setHome", False); wait(80)
        focus = w.win.activeFocusItem()
        self.assertTrue(focus is None or focus.isVisible())

    def test_long_found_name_stays_clear_of_pair(self):
        w = self.w
        found = plain(w.link.property("found"))
        found[0]["name"] = "W" * 40
        w.link.setProperty("found", found)
        w.link.setProperty("revision", w.link.property("revision") + 1)
        w.page(1)
        name, pair = w.find("add:foundname:f1"), w.find("add:pair:f1")
        right = name.mapToScene(QPointF(name.width(), 0)).x()
        self.assertLessEqual(right, pair.mapToScene(QPointF(0, 0)).x())

    def test_enter_in_address_box_obeys_home_off(self):
        w = self.w
        w.page(1)
        w.call(w.link, "setHome", False); wait(40)
        box = w.find("add:address")
        box.setProperty("text", "192.168.0.42")
        QMetaObject.invokeMethod(box, "accepted"); wait(40)
        self.assertEqual(w.link.property("pairState"), "idle")
        self.assertEqual(w.find("add:addresserror").property("text"), "")

    def test_info_bubble_closes_from_the_keyboard_and_keeps_focus(self):
        from PySide6.QtCore import Qt
        from PySide6.QtTest import QTest
        w = self.w
        info = w.find("info:lock")
        info.forceActiveFocus(); wait(60)
        self.assertTrue(info.property("bubbleOpen"))
        QTest.keyClick(w.win, Qt.Key_Space); wait(60)
        self.assertFalse(info.property("shown"))
        QTest.keyClick(w.win, Qt.Key_Space); wait(60)
        self.assertTrue(info.property("shown"))
        QTest.keyClick(w.win, Qt.Key_Escape); wait(60)
        self.assertFalse(info.property("shown"))
        self.assertTrue(info.hasActiveFocus())

    def test_focus_lands_somewhere_useful_after_each_step(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        w.find("code:input").setProperty("text", "111111")
        w.click("add:submit")
        wait(60)
        self.assertTrue(w.find("add:next").hasActiveFocus())
        w.click("add:next"); wait(60)
        self.assertTrue(w.find("add:pair:f1").hasActiveFocus())
        w.click("add:pair:f1")
        w.call(w.link, "simOtherTyped", True); wait(60)
        self.assertTrue(w.find("add:next").hasActiveFocus())
        w.call(w.link, "cancelPair"); wait(40)
        w.page(0)
        w.call(w.link, "setHome", False); wait(40)
        w.click("peer:p1:remove")
        w.click("peer:p1:keep")
        self.assertTrue(w.find("peer:p1:remove").hasActiveFocus())
        w.click("peer:p1:remove")
        w.click("peer:p1:remove-yes"); wait(60)
        self.assertTrue(w.find("pcs:home").hasActiveFocus())

    def test_a_new_name_from_elsewhere_doesnt_overwrite_typing(self):
        w = self.w
        w.page(3)
        box = w.find("settings:name")
        for n in ("settings:name", "welcome:name"):
            self.assertEqual(w.find(n).property("placeholderText"), "Lantern PC")
            self.assertEqual(w.find(n).property("maximumLength"), 40)
        box.forceActiveFocus(); wait(40)
        w.type("settings:name", "Typed")
        w.call(w.link, "rename", "Media PC"); wait(40)
        self.assertEqual(box.property("text"), "Typed")
        w.page(0); wait(40)
        self.assertEqual(w.link.property("name"), "Typed")
        w.call(w.link, "rename", "Desk PC"); wait(40)
        self.assertEqual(box.property("text"), "Desk PC")

    # ---- release check, pass 5 ---------------------------------------------
    def test_pc_shows_off_when_its_kind_of_linking_is_off(self):
        w = self.w
        w.call(w.link, "setHome", False); wait(40)
        self.assertIn("linking with my PCs at home is off", w.find("peer:p1:state").property("text"))
        self.assertEqual(w.find("peer:p1").property("opacity"), 1)

    def test_maximized_window_comes_back_maximized(self):
        w = self.w
        V = w.win.Visibility
        w.win.showMaximized(); wait(80)
        w.win.hide(); wait(40)
        w.call(w.win, "showFromTray"); wait(80)
        self.assertEqual(w.win.visibility(), V.Maximized)
        w.win.showMinimized(); wait(80)
        w.call(w.link, "simIncoming", "Media PC"); wait(80)
        self.assertEqual(w.win.visibility(), V.Maximized)
        w.click("add:notnow")
        w.win.showNormal(); wait(80)
        w.win.hide(); wait(40)
        w.call(w.win, "showFromTray"); wait(80)
        self.assertEqual(w.win.visibility(), V.Windowed)

    def test_a_request_to_pair_doesnt_save_a_half_typed_name(self):
        w = self.w
        w.page(3)
        box = w.find("settings:name")
        box.forceActiveFocus(); wait(40)
        w.type("settings:name", "Half typ")
        w.call(w.link, "simIncoming", "Stream PC"); wait(200)
        self.assertEqual(w.win.property("page"), 1)
        self.assertEqual(w.link.property("name"), "Desk PC", "not saved")
        w.click("add:notnow")
        w.page(3); wait(40)
        self.assertEqual(box.property("text"), "Half typ", "still there to finish")

    def test_untouched_name_box_takes_a_rename_from_elsewhere(self):
        w = self.w
        w.page(3)
        box = w.find("settings:name")
        box.forceActiveFocus(); wait(40)
        w.call(w.link, "rename", "Media PC"); wait(40)
        w.page(0); wait(40)
        self.assertEqual(w.link.property("name"), "Media PC")
        self.assertEqual(box.property("text"), "Media PC")

    def test_info_bubble_opens_from_a_click_near_the_circle(self):
        from PySide6.QtCore import Qt, QPoint
        from PySide6.QtTest import QTest
        w = self.w
        # A shorter card, so the bubble's (?) is on screen.
        w.call(w.link, "setMode", "p1", "off"); wait(60)
        info = w.find("info:lock")
        # A busy machine takes a moment to finish opening the page.
        wait(500)
        corner = info.mapToScene(QPointF(1, 1)).toPoint()
        QTest.mouseClick(w.win, Qt.LeftButton, Qt.NoModifier, corner); wait(200)
        self.assertTrue(info.property("bubbleOpen"))
        middle = info.mapToScene(QPointF(12, 12)).toPoint()
        QTest.mouseMove(w.win, QPoint(5, 5)); wait(40)
        QTest.mouseClick(w.win, Qt.LeftButton, Qt.NoModifier, middle); wait(80)
        QTest.mouseMove(w.win, QPoint(5, 5)); wait(80)
        self.assertFalse(info.property("bubbleOpen"))

    def test_info_bubble_near_the_bottom_opens_above_and_stays(self):
        from PySide6.QtCore import QPoint
        from PySide6.QtTest import QTest
        w = self.w
        # A shorter card, so the bubble's (?) is on screen.
        w.call(w.link, "setMode", "p1", "off"); wait(60)
        info = w.find("info:lock")
        wait(500)
        turns = []
        info.bubbleOpenChanged.connect(lambda: turns.append(info.property("bubbleOpen")))
        for height, above in ((760, True), (1100, False)):
            w.win.setProperty("height", height)
            # The test's pointer may still be there from an earlier window.
            QTest.mouseMove(w.win, QPoint(5, 5)); wait(300)
            turns.clear()
            QTest.mouseMove(w.win, info.mapToScene(QPointF(12, 12)).toPoint()); wait(600)
            self.assertEqual(turns, [True], height)
            self.assertEqual(info.property("above"), above, height)
            QTest.mouseMove(w.win, QPoint(5, 5)); wait(300)

    def test_closing_the_report_moves_focus_off_copy(self):
        w = self.w
        w.page(3)
        w.click("settings:report")
        self.assertTrue(w.find("settings:copyreport").hasActiveFocus())
        w.click("settings:report")
        self.assertFalse(w.find("settings:copyreport").isVisible())
        self.assertTrue(w.find("settings:report").hasActiveFocus())

    def test_focus_after_not_now_cancel_and_choose(self):
        w = self.w
        w.page(1)
        w.click("add:pair:f1")
        w.click("add:cancel"); wait(60)
        self.assertTrue(w.find("add:pair:f1").hasActiveFocus())
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        w.find("add:notnow").forceActiveFocus()
        w.click("add:notnow"); wait(60)
        self.assertTrue(w.find("add:pair:f1").hasActiveFocus())
        w.click("add:pair:f1")
        w.call(w.link, "simOtherTyped", True); wait(60)
        w.click("add:next"); wait(80)
        self.assertEqual(w.win.property("page"), 0)
        self.assertTrue(w.find("nav:0").hasActiveFocus())

    def test_incoming_code_running_out_says_to_start_on_the_other_pc(self):
        w = self.w
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        w.link.setProperty("secondsLeft", 1); wait(1300)
        self.assertEqual(w.link.property("pairState"), "failed")
        self.assertIn("on the other PC", w.link.property("pairError"))

    def test_pasted_code_with_spaces_keeps_all_six_digits(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        box = w.type("code:input", " 482 917")
        self.assertEqual(box.property("text"), "482917")
        self.assertGreaterEqual(box.property("maximumLength"), len(" 482 917 "))

    # ---- release check, pass 6 ---------------------------------------------
    def test_small_window_scrolls_to_copy_and_to_the_remove_question(self):
        w = self.w
        w.win.setWidth(760); w.win.setHeight(560); wait(80)

        def on_screen(name, page):
            it, pg = w.find(name), w.find(page)
            y = it.mapToItem(pg, QPointF(0, it.height())).y()
            return 0 <= it.mapToItem(pg, QPointF(0, 0)).y() and y <= pg.height()
        w.page(3)
        w.click("settings:report"); wait(150)
        self.assertTrue(w.find("settings:copyreport").hasActiveFocus())
        self.assertTrue(on_screen("settings:copyreport", "page:3"))
        w.page(0)
        w.click("peer:p2:remove"); wait(150)
        self.assertTrue(w.find("peer:p2:keep").hasActiveFocus())
        self.assertTrue(on_screen("peer:p2:keep", "page:0"))

    def test_device_names_keep_their_case_in_console(self):
        from PySide6.QtGui import QFont
        w = self.w
        w.style("console"); wait(40)
        w.pick("choice:source:p1:apps")
        notes = [n for n in self._all(w.find("peer:p1")) if n.property("exact") is True]
        self.assertTrue(notes)
        w.pick("choice:source:p1:mic"); wait(40)
        pick = w.find("mic:p1")
        cap = pick.property("contentItem").property("font").capitalization()
        self.assertEqual(cap, QFont.Capitalization.MixedCase)
        w.style("midnight")

    def _all(self, item):
        out, todo = [], [item]
        while todo:
            it = todo.pop(); out.append(it); todo.extend(it.childItems())
        return out

    def test_another_home_doesnt_promise_home_linking_when_its_off(self):
        w = self.w
        w.page(2)
        w.call(w.link, "setHome", False)
        w.call(w.link, "setAway", True)
        for state in ("refused", "shared"):
            w.link.setProperty("routerState", state); wait(40)
            texts = [it.property("text") for it in self._all(w.find("away:" + state))
                     if it.isVisible() and isinstance(it.property("text"), str)]
            self.assertFalse(any("still works" in t for t in texts), state)

    def test_get_started_keeps_a_name_that_wasnt_typed_in(self):
        w = self.w
        w.link.setProperty("firstRun", True); wait(40)
        w.find("welcome:name").forceActiveFocus(); wait(20)
        w.call(w.link, "rename", "Stream PC")
        w.click("welcome:start"); wait(60)
        self.assertEqual(w.link.property("name"), "Stream PC")
        self.assertTrue(w.find("nav:0").hasActiveFocus())

    def test_incoming_request_focuses_the_code(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(80)
        self.assertTrue(w.find("code:input").hasActiveFocus())

    def test_copy_says_copied_and_keyboard_bubble_closes_on_tab_away(self):
        from PySide6.QtCore import Qt
        from PySide6.QtTest import QTest
        w = self.w
        w.page(3)
        w.click("settings:report")
        w.click("settings:copyreport")
        self.assertEqual(w.find("settings:copyreport").property("text"), "Copied")
        w.page(0)
        info = w.find("info:lock")
        info.forceActiveFocus(); wait(40)
        QTest.keyClick(w.win, Qt.Key_Space); wait(40)
        QTest.keyClick(w.win, Qt.Key_Space); wait(40)
        self.assertTrue(info.property("pinned"))
        w.find("pcs:lock").forceActiveFocus(); wait(60)
        self.assertFalse(info.property("bubbleOpen"))

    def test_pretend_tray_is_only_for_pictures(self):
        w = Window(pretend_tray=True)
        try:
            self.assertTrue(w.win.property("trayWorks"))
        finally:
            w.close()
        self.assertFalse(self.w.win.property("pretendTray"))

    # ---- release check, pass 7 ---------------------------------------------
    def test_only_the_current_page_rail_button_keeps_focus(self):
        w = self.w
        w.find("nav:0").forceActiveFocus(); wait(20)
        w.page(2); wait(60)
        self.assertFalse(w.find("nav:0").hasActiveFocus())
        self.assertTrue(w.find("nav:2").hasActiveFocus())

    def test_right_to_left_names_dont_turn_lines_around(self):
        from PySide6.QtCore import Qt
        w = self.w
        found = plain(w.link.property("found"))
        found[0]["name"] = "\u05d7\u05d3\u05e8 \u05e1\u05dc\u05d5\u05df"
        w.link.setProperty("found", found)
        w.link.setProperty("revision", w.link.property("revision") + 1)
        w.page(1)
        from PySide6.QtQml import QQmlExpression, QQmlEngine
        name = w.find("add:foundname:f1")
        self.assertTrue(name.property("text").startswith("\u2068"))   # set apart from the line
        e = QQmlExpression(QQmlEngine.contextForObject(name), name,
                           "effectiveHorizontalAlignment === Text.AlignLeft")
        self.assertTrue(e.evaluate()[0])

    def test_odd_values_from_the_backend_read_cleanly(self):
        w = self.w
        peers = plain(w.link.property("peers"))
        peers[0]["delayMs"] = 41.237
        del peers[1]["name"]
        w.link.setProperty("peers", peers)
        w.link.setProperty("revision", w.link.property("revision") + 1); wait(40)
        self.assertIn("delay 41 ms", w.find("peer:p1:lock").property("text"))
        self.assertIn("the other PC", w.find("peer:p2:name").property("text"))
        self.assertEqual(w.call(w.theme, "clock", -5), "0:00")
        self.assertEqual(w.call(w.theme, "clock", 299.5), "4:59")

    def test_enter_on_an_empty_code_does_nothing(self):
        w = self.w
        w.page(1)
        w.call(w.link, "simIncoming", "Media PC"); wait(40)
        w.click("add:submit")
        self.assertEqual(w.link.property("pairError"), "")

    def test_pasted_name_with_a_line_break_keeps_the_space(self):
        w = self.w
        w.page(3)
        box = w.type("settings:name", "Desk\nPC")
        QMetaObject.invokeMethod(box, "editingFinished"); wait(20)
        self.assertEqual(w.link.property("name"), "Desk PC")

    def test_harness_counts_qml_console_warnings(self):
        from PySide6.QtQml import QQmlComponent
        from PySide6.QtCore import QByteArray, QUrl
        w = self.w
        c = QQmlComponent(w.engine)
        c.setData(QByteArray(b"import QtQuick\nItem { Component.onCompleted: console.warn('test warning') }"), QUrl("inline.qml"))
        obj = c.create()
        wait(20)
        self.assertTrue(any("test warning" in m for m in w.warnings))
        obj.deleteLater()
        w._warn.clear()
        import qml_harness
        del qml_harness.QML_LOG[w._log_from:]

    def test_a_second_click_closes_the_bubble_while_hovering(self):
        from PySide6.QtCore import Qt
        from PySide6.QtTest import QTest
        w = self.w
        w.win.setHeight(1300); wait(60)   # tall enough for all of the page
        info = w.find("info:lock")
        mid = info.mapToScene(QPointF(12, 12)).toPoint()
        QTest.mouseMove(w.win, mid); wait(40)
        QTest.mouseClick(w.win, Qt.LeftButton, Qt.NoModifier, mid); wait(60)
        self.assertTrue(info.property("bubbleOpen"))
        QTest.mouseClick(w.win, Qt.LeftButton, Qt.NoModifier, mid); wait(60)
        self.assertFalse(info.property("bubbleOpen"))

    # ---- release check, pass 8 ---------------------------------------------
    def test_focus_leaves_a_title_bar_that_goes_away(self):
        w = self.w
        w.find("tb:max").forceActiveFocus(); wait(20)
        w.link.setProperty("ownTitleBar", False); wait(60)
        self.assertFalse(w.find("tb:max").hasActiveFocus())

    def test_first_rail_click_on_a_fresh_window_focuses_it(self):
        w = self.w
        w.page(2); wait(60)
        self.assertTrue(w.find("nav:2").hasActiveFocus())

    def test_unicode_line_breaks_in_a_name_become_spaces(self):
        w = self.w
        w.page(3)
        box = w.type("settings:name", "Desk\u2028PC")
        QMetaObject.invokeMethod(box, "editingFinished"); wait(20)
        self.assertEqual(w.link.property("name"), "Desk PC")

    # ---- privacy -------------------------------------------------------------
    def test_problem_report_holds_no_names_or_addresses(self):
        w = self.w
        w.call(w.link, "setAway", True)
        text = w.call(w.link, "reportText")
        for name in ("Desk PC", "Stream PC", "Laptop", "203.0.113", "482917"):
            self.assertNotIn(name, text)
        self.assertIsNone(re.search(r"\d+\.\d+\.\d+\.\d+", text))

    # ---- window and tray -----------------------------------------------------
    def test_close_quits_when_there_is_no_tray(self):
        w = self.w
        self.assertFalse(w.win.property("trayWorks"))
        # With no tray the close button must never hide the window for good.
        self.assertEqual(w.call(w.win, "hideToTray"), False)
        # And closing really closes it, even with "close to tray" on.
        other = Window(tray=False)
        try:
            other.link.setProperty("closeToTray", True); wait(30)
            other.win.close(); wait(100)
            self.assertFalse(other.win.isVisible())
        finally:
            other.close()


    # ---- release check, pass 6 ---------------------------------------------
    def test_tints_take_the_style_colour_not_black(self):
        w = self.w
        for style in STYLES:
            w.style(style); wait(20)
            c = w.call(w.theme, "tint", plain(w.theme.property("c"))["accent"], 0.5)
            self.assertGreater(max(c.red(), c.green(), c.blue()), 40, style)
            self.assertAlmostEqual(c.alphaF(), 0.5, places=2)

    def test_the_window_follows_the_saved_style(self):
        w = self.w
        w.link.setProperty("style", "ember"); wait(40)
        self.assertEqual(w.theme.property("name"), "ember")
        w.link.setProperty("style", "daylight"); wait(40)
        self.assertEqual(w.theme.property("name"), "daylight")

    def _pin(self, name):
        # A shorter card, so the bubble's (?) is on screen.
        self.w.call(self.w.link, "setMode", "p1", "send"); wait(60)
        info = w_info = self.w.find(name)
        mid = info.mapToScene(QPointF(12, 12)).toPoint()
        QTest.mouseClick(self.w.win, Qt.LeftButton, Qt.NoModifier, mid); wait(60)
        self.assertTrue(w_info.property("bubbleOpen"))
        return info

    def test_escape_closes_a_clicked_bubble(self):
        info = self._pin("info:lock")
        QTest.keyClick(self.w.win, Qt.Key_Escape); wait(60)
        self.assertFalse(info.property("bubbleOpen"))

    def test_a_clicked_bubble_closes_when_scrolled_out_of_sight(self):
        w = self.w
        w.win.setHeight(420); wait(80)
        page = w.find("page:0")
        page.setProperty("contentY", max(0, page.property("contentHeight") - page.property("height"))); wait(80)
        self.assertGreater(page.property("contentY"), 0)
        # The lowest (?) on the page, clicked while in sight.
        infos = [it for it in self._all(page) if it.objectName().startswith("info:") and it.isVisible()]
        low = max(infos, key=lambda it: it.mapToItem(page, QPointF(0, 0)).y())
        y = low.mapToItem(page, QPointF(0, 0)).y()
        self.assertTrue(0 <= y < page.height() - 20, y)
        mid = low.mapToScene(QPointF(9, 9)).toPoint()
        QTest.mouseClick(w.win, Qt.LeftButton, Qt.NoModifier, mid); wait(60)
        self.assertTrue(low.property("bubbleOpen"))
        info = low
        page.setProperty("contentY", 0); wait(80)
        y = info.mapToItem(page, QPointF(0, 0)).y()
        self.assertTrue(y < 0 or y + info.height() > page.height(), "still in sight: %s" % y)
        self.assertFalse(info.property("bubbleOpen"))

    def test_focus_stays_on_the_page_when_a_card_goes_away_from_outside(self):
        w = self.w
        w.find("peer:p1:remove").forceActiveFocus(); wait(20)
        peers = [p for p in plain(w.link.property("peers")) if p["id"] != "p1"]
        w.link.setProperty("peers", peers)
        w.link.setProperty("revision", w.link.property("revision") + 1); wait(120)
        f = w.win.activeFocusItem()
        self.assertIsNotNone(f)
        self.assertFalse(shiboken_same(f, w.win.contentItem()))
        self.assertTrue(f.isVisible())

    def test_each_found_pc_pair_button_says_which_pc(self):
        w = self.w
        w.page(1)
        self.assertIn("PC", w.find("add:pair:f1").property("about"))

    def test_page_down_and_ctrl_end_scroll_the_page(self):
        w = self.w
        w.win.setHeight(420); wait(80)
        page = w.find("page:0")
        w.find("peer:p1:remove").forceActiveFocus(); wait(20)
        page.setProperty("contentY", 0); wait(20)
        QTest.keyClick(w.win, Qt.Key_PageDown); wait(60)
        self.assertGreater(page.property("contentY"), 0)
        QTest.keyClick(w.win, Qt.Key_Home, Qt.ControlModifier); wait(60)
        self.assertEqual(page.property("contentY"), 0)
        QTest.keyClick(w.win, Qt.Key_End, Qt.ControlModifier); wait(60)
        self.assertAlmostEqual(page.property("contentY"), max(0, page.property("contentHeight") - page.property("height")), delta=2)

    def test_the_report_isnt_remade_while_the_window_is_hidden(self):
        w = self.w
        w.page(3)
        w.click("settings:report")
        pg = w.find("page:3")
        self.assertTrue(pg.property("reportSeen"))
        w.win.hide(); wait(60)
        self.assertFalse(pg.property("reportSeen"))
        w.win.show(); wait(60)
        self.assertTrue(pg.property("reportSeen"))

    def test_a_pc_that_doesnt_play_this_pcs_sound_is_explained(self):
        w = self.w
        note = w.find("peer:p1:notplayed")
        self.assertFalse(note.isVisible())
        peers = plain(w.link.property("peers"))
        peers[0]["theyPlay"] = False
        w.link.setProperty("peers", peers); wait(60)
        self.assertTrue(note.isVisible())
        self.assertIn("Receives from it or Both", note.property("text"))
        peers[0]["mode"] = "receive"
        w.link.setProperty("peers", peers); wait(60)
        self.assertFalse(note.isVisible(), "nothing is sent there, so nothing to say")

    def test_the_graphics_card_switch(self):
        w = self.w
        w.page(3)
        switch, note = w.find("settings:videocard"), w.find("settings:videocardnote")
        self.assertTrue(switch.property("visible"))
        self.assertIn("Experimental", switch.property("label"))
        self.assertTrue(switch.property("checked"))
        self.assertFalse(note.property("visible"))
        w.link.setProperty("videoCard", False)
        w.link.setProperty("videoCardNote", "It closed by itself."); wait(40)
        self.assertFalse(switch.property("checked"))
        self.assertTrue(note.property("visible"))
        # A PC with no such card isn't bothered with it.
        w.link.setProperty("videoCardThere", False); wait(40)
        self.assertFalse(switch.property("visible"))

    def test_the_delay_shows_only_while_sound_moves(self):
        w = self.w
        self.assertIn("delay 41 ms", w.find("peer:p1:lock").property("text"))
        peers = plain(w.link.property("peers"))
        peers[0]["flowing"] = False
        w.link.setProperty("peers", peers); wait(60)
        self.assertNotIn("delay", w.find("peer:p1:lock").property("text"))


class NoTray(unittest.TestCase):
    def test_settings_say_when_there_is_no_tray(self):
        w = Window(tray=False)
        try:
            self.assertFalse(w.win.property("trayWorks"))
            w.page(3)
            self.assertFalse(w.find("settings:close").isEnabled())
            self.assertFalse(w.find("settings:min").isEnabled())
            self.assertFalse(w.find("settings:close").property("checked"))
            self.assertFalse(w.find("settings:min").property("checked"))
            self.assertIn("no tray", w.find("settings:traynote").property("text"))
            self.assertEqual(w.warnings, [])
        finally:
            w.close()


class Tray(unittest.TestCase):
    def test_the_tray_loads_cleanly(self):
        w = Window(tray=True)
        try:
            wait(100)
            self.assertEqual(w.warnings, [])
        finally:
            w.close()


class OnWindows(unittest.TestCase):
    def test_no_apps_choice_and_its_own_output_wording(self):
        w = Window(plat="windows")
        try:
            with self.assertRaises(LookupError):
                w.find("choice:source:p1:apps")
            # Not offered here, and never shown as everything you hear.
            w.call(w.link, "setSource", "p1", "apps"); wait(40)
            self.assertFalse(w.find("choice:source:p1:all").property("on"))
            self.assertEqual(w.warnings, [])
        finally:
            w.close()


class Colours(unittest.TestCase):
    """Text must be easy to read in every style (WCAG AA: 4.5 to 1)."""

    @staticmethod
    def lum(hexc, over=None):
        h = hexc.lstrip("#")
        a = 1.0
        if len(h) == 8:
            a, h = int(h[:2], 16) / 255, h[2:]
        rgb = [int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)]
        if over is not None:
            rgb = [a * c + (1 - a) * o for c, o in zip(rgb, over)]
        return rgb

    @staticmethod
    def rel(rgb):
        f = lambda c: c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4
        r, g, b = (f(c) for c in rgb)
        return 0.2126 * r + 0.7152 * g + 0.0722 * b

    def ratio(self, a, b):
        la, lb = sorted((self.rel(a), self.rel(b)), reverse=True)
        return (la + 0.05) / (lb + 0.05)

    def test_contrast(self):
        w = Window()
        try:
            styles = plain(w.theme.property("styles"))
            for name in STYLES:
                s = styles[name]
                for bgname in ("bg", "bg2"):
                    bg = self.lum(s[bgname])
                    panel = self.lum(s["panel"], bg)
                    for fg in ("text", "dim", "ok", "warn"):
                        for base, label in ((bg, bgname), (panel, "panel on " + bgname)):
                            r = self.ratio(self.lum(s[fg]), base)
                            self.assertGreaterEqual(r, 4.5, f"{name}: {fg} on {label} is {r:.2f}")
                    if s.get("metal"):   # Console cards are a metal gradient: check its lightest stop
                        for fg in ("text", "dim", "ok", "warn"):
                            r = self.ratio(self.lum(s[fg]), self.lum("#44484e"))
                            self.assertGreaterEqual(r, 4.5, f"{name}: {fg} on the metal card is {r:.2f}")
                    r = self.ratio(self.lum(s["onAccent"]), self.lum(s["accent"]))
                    self.assertGreaterEqual(r, 4.5, f"{name}: onAccent on accent is {r:.2f}")
                    # A switch that's off: its knob has to stand out from its track.
                    r = self.ratio(self.lum(s["cap"]), self.lum(s["track"]))
                    self.assertGreaterEqual(r, 3, f"{name}: an off switch's knob on its track is {r:.2f}")
        finally:
            w.close()


if __name__ == "__main__":
    unittest.main()
