# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# Tests for app/qml/LanternLink/RealLink.qml, the piece between the window
# and the working Link (src/core.rs). The Rust side is stood in for by
# FakeCore below, which answers the way src/engine.rs does; the engine
# itself has its own tests (app/src/engine/tests.rs).
#
#   python3 -m unittest discover -s tests/ui -v
import json, os, sys, unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "tools"))
from PySide6.QtCore import Property, QObject, QUrl, Signal, Slot  # noqa: E402
from PySide6.QtQml import QQmlComponent, QQmlEngine, qmlRegisterSingletonInstance  # noqa: E402
from qml_harness import QML, QML_LOG, app, plain, wait  # noqa: E402

PEER = {"id": "aa" * 16, "name": "Stream PC", "online": True, "paused": False, "mode": "both", "source": "all",
        "mic": 0, "mix": "stream", "output": 0, "delayMs": 12, "away": False}


def snapshot(**over):
    s = {"name": "Desk PC", "homeOn": True, "lockOn": True, "awayOn": False, "firstRun": False, "style": "ember",
         "startAtLogin": True, "closeToTray": True, "minimizeToTray": True, "ownTitleBar": True,
         "lanternAudioRunning": False, "peers": [dict(PEER)], "found": [], "mics": ["USB microphone"], "micIds": ["usb.1"], "outputs": [],
         "pairState": "idle", "shownCode": "", "pairWith": "the other PC", "secondsLeft": 300,
         "pairError": "", "routerState": "checking", "publicAddress": "", "trouble": "", "soundWorks": True}
    s.update(over)
    return s


class FakeCore(QObject):
    """Answers like src/core.rs: poll() gives "" when nothing changed."""
    show_requested = Signal()
    files_picked = Signal(str, str)

    def __init__(self):
        super().__init__()
        self.state = snapshot()
        self.calls = []
        self.answers = {}
        self._last = ""
        self.levels_json = "{}"
        self.damaged = False

    @Slot(result=str)
    def poll(self):
        if self.damaged:
            return "{not json"
        now = json.dumps(self.state)
        if now == self._last:
            return ""
        self._last = now
        return now

    @Slot(result=str)
    def levels(self):
        return self.levels_json

    @Slot(str, str, result=str)
    def call(self, cmd, args):
        args = json.loads(args)
        self.calls.append((cmd, args))
        if cmd == "set":
            self.state[args[0]] = args[1]
        return json.dumps(self.answers.get(cmd, True))

    @Slot()
    def listen(self):
        pass

    @Slot(str, str)
    def pick_files(self, pc, title):
        self.calls.append(("pick_files", [pc, title]))

    @Slot(str, str)
    def pick_folder(self, what, title):
        self.calls.append(("pick_folder", [what, title]))

    @Slot(result=str)
    def picture_path(self):
        return ""

    @Slot(result=bool)
    def tray_ready(self):
        return False

    at_login = False

    def _get_login(self):
        return self.at_login
    started_at_login = Property(bool, _get_login, constant=True)


CORE = None
KEEP = []
ENGINE = None


def make_keep_login(source):
    return make(source, keep_login=True)


def make(source, keep_login=False):
    global CORE
    app()
    if CORE is None:
        CORE = FakeCore()
        qmlRegisterSingletonInstance(FakeCore, "LanternLink", 1, 0, "LinkCore", CORE)
    # Only one RealLink polls at a time, as in the app.
    for _, _, old in KEEP:
        try:
            old.deleteLater()
        except RuntimeError:
            pass
    KEEP.clear()
    wait(10)
    CORE.state = snapshot()
    CORE.calls = []
    CORE.answers = {}
    CORE._last = ""
    CORE.damaged = False
    if not keep_login:
        CORE.at_login = False
    # One engine for every test: a singleton instance belongs to one engine.
    global ENGINE
    if ENGINE is None:
        ENGINE = QQmlEngine()
        ENGINE.addImportPath(QML)
    engine = ENGINE
    comp = QQmlComponent(engine)
    comp.setData(source.encode(), QUrl.fromLocalFile(os.path.join(QML, "LanternLink", "test.qml")))
    obj = comp.create()
    if obj is None:
        raise RuntimeError("didn't load: " + "; ".join(e.toString() for e in comp.errors()))
    QQmlEngine.setObjectOwnership(obj, QQmlEngine.CppOwnership)
    KEEP.append((engine, comp, obj))
    return engine, obj


class RealLinkTests(unittest.TestCase):
    def setUp(self):
        self.log_from = len(QML_LOG)
        self.engine, self.link = make("import LanternLink\nRealLink { }")

    def tearDown(self):
        wait(10)
        self.assertEqual(QML_LOG[self.log_from:], [])

    def p(self, name):
        return plain(self.link.property(name))

    def test_starts_from_the_cores_answer(self):
        self.assertEqual(self.p("name"), "Desk PC")
        self.assertEqual(self.p("style"), "ember")
        self.assertEqual(self.p("peers")[0]["name"], "Stream PC")
        self.assertEqual(self.p("mics"), ["USB microphone"])

    def test_reading_the_cores_answer_sends_nothing_back(self):
        CORE.state["style"] = "console"
        CORE.state["closeToTray"] = False
        wait(250)
        self.assertEqual(self.p("style"), "console")
        self.assertEqual(self.p("closeToTray"), False)
        self.assertEqual(CORE.calls, [], "no echo of the core's own answer")

    def test_settings_the_window_writes_go_to_the_core(self):
        for prop, value in (("style", "daylight"), ("firstRun", True), ("closeToTray", False), ("minimizeToTray", False),
                            ("ownTitleBar", False), ("startAtLogin", False)):
            self.link.setProperty(prop, value)
            self.assertIn(("set", [prop, value]), CORE.calls)

    def test_revision_moves_when_the_report_would_change(self):
        r = self.p("revision")
        CORE.state["lockOn"] = not CORE.state["lockOn"]
        wait(250)
        self.assertEqual(self.p("revision"), r + 1)
        CORE.state["routerState"] = "open"
        wait(250)
        self.assertEqual(self.p("revision"), r + 2)

    def test_revision_moves_only_when_the_lists_change(self):
        r = self.p("revision")
        CORE.state["name"] = "Office PC"
        wait(250)
        self.assertEqual(self.p("revision"), r)
        CORE.state["peers"] = [dict(PEER, mode="send")]
        wait(250)
        self.assertEqual(self.p("revision"), r + 1)
        self.assertEqual(self.p("peers")[0]["mode"], "send")
        CORE.state["found"] = [{"id": "bb" * 16, "name": "Laptop"}]
        wait(250)
        self.assertEqual(self.p("revision"), r + 2)

    def test_commands_pass_their_arguments(self):
        pid = PEER["id"]
        from PySide6.QtCore import QMetaObject, Q_ARG, Q_RETURN_ARG
        def call(name, *args):
            out = QMetaObject.invokeMethod(self.link, name, Q_RETURN_ARG("QVariant"), *[Q_ARG("QVariant", a) for a in args])
            return plain(out)
        self.assertTrue(call("setMode", pid, "send"))
        self.assertTrue(call("setPaused", pid, 1))
        self.assertTrue(call("setMic", pid, 0))
        # An output by what it's known by, not by the name shown.
        CORE.state.update(outputs=["Default speakers", "Headphones"], outputIds=["", "{out-1}"])
        wait(300)
        call("setOutput", pid, 1)
        self.assertIn(("setOutput", [pid, 1, "{out-1}"]), [(c[0], list(c[1])) for c in CORE.calls])
        self.assertTrue(call("startPair", "bb" * 16))
        CORE.answers["connectTo"] = "Linking with your PCs at home is off."
        self.assertEqual(call("connectTo", "192.168.0.42", False), "Linking with your PCs at home is off.")
        CORE.answers["rename"] = "Office PC"
        self.assertEqual(call("rename", "  Office PC "), "Office PC")
        CORE.answers["submitCode"] = False
        self.assertFalse(call("submitCode", "123456"))
        self.assertIn(("setMode", [pid, "send"]), CORE.calls)
        self.assertIn(("setPaused", [pid, True]), CORE.calls)
        self.assertIn(("connectTo", ["192.168.0.42", False]), CORE.calls)
        self.assertIn(("submitCode", ["123456"]), CORE.calls)

    def test_peer_and_level(self):
        from PySide6.QtCore import QMetaObject, Q_ARG, Q_RETURN_ARG
        got = plain(QMetaObject.invokeMethod(self.link, "peer", Q_RETURN_ARG("QVariant"), Q_ARG("QVariant", PEER["id"])))
        self.assertEqual(got["name"], "Stream PC")
        self.assertIsNone(plain(QMetaObject.invokeMethod(self.link, "peer", Q_RETURN_ARG("QVariant"), Q_ARG("QVariant", "nope"))))
        CORE.levels_json = json.dumps({PEER["id"]: [0.5, 0.25]})
        tick = self.p("levelTick")
        wait(200)
        self.assertGreater(self.p("levelTick"), tick)
        lv = lambda ch: plain(QMetaObject.invokeMethod(self.link, "level", Q_RETURN_ARG("QVariant"), Q_ARG("QVariant", PEER["id"]), Q_ARG("QVariant", ch)))
        self.assertEqual((lv(0), lv(1)), (0.5, 0.25))
        self.link.setProperty("metering", False)
        wait(30)
        tick = self.p("levelTick")
        wait(200)
        self.assertEqual(self.p("levelTick"), tick, "meters stop while the window is hidden")

    def test_a_damaged_answer_changes_nothing(self):
        CORE.damaged = True
        CORE.state["name"] = "Office PC"
        wait(250)
        self.assertEqual(self.p("name"), "Desk PC")
        CORE.damaged = False

    def test_an_answer_with_a_piece_missing_is_skipped_and_later_ones_still_show(self):
        name = self.p("name")
        del CORE.state["routerState"]
        CORE.state["name"] = "Half PC"
        wait(250)
        self.assertEqual(self.p("name"), name, "a partial answer changes nothing")
        CORE.state["routerState"] = "checking"
        CORE.state["name"] = "Whole PC"
        wait(250)
        self.assertEqual(self.p("name"), "Whole PC", "the next whole answer still shows")
        before = len(CORE.calls)
        self.link.setProperty("style", "console")
        wait(50)
        self.assertIn(("set", ["style", "console"]), CORE.calls[before:], "settings still go through")


class Questions(unittest.TestCase):
    def test_questions_change_nothing(self):
        from PySide6.QtCore import QMetaObject, Q_ARG, Q_RETURN_ARG
        engine, link = make("import LanternLink\nRealLink { }")
        CORE.state["name"] = "Office PC"
        CORE.answers["reportText"] = "Lantern Link 0.1.0"
        out = plain(QMetaObject.invokeMethod(link, "reportText", Q_RETURN_ARG("QVariant")))
        self.assertEqual(out, "Lantern Link 0.1.0")
        self.assertEqual(plain(link.property("name")), "Desk PC", "asking for the report doesn't read new state, so a binding can call it")


class WholeWindowOnRealLink(unittest.TestCase):
    def test_the_window_loads_on_the_real_link_without_warnings(self):
        log_from = len(QML_LOG)
        engine, win = make("import LanternLink\nMain {\n link: RealLink { }\n trayWanted: false\n visible: true\n}")
        wait(300)
        self.assertEqual(plain(win.property("link").property("style")), "ember")
        # Every page shows.
        for page in range(4):
            win.setProperty("page", page)
            wait(40)
        CORE.state["pairState"] = "code"
        CORE.state["pairWith"] = "Stream PC"
        wait(300)
        self.assertEqual(win.property("page"), 1, "a PC asking for the code brings up Add a PC")
        win.close()
        win.deleteLater()
        wait(20)
        self.assertEqual(QML_LOG[log_from:], [])


def find(win, name):
    from PySide6.QtCore import QObject
    hit = win.findChild(QObject, name)
    if hit is None:
        raise LookupError(name)
    return hit


def find_item(item, name):
    todo = [item]
    while todo:
        it = todo.pop()
        if it.objectName() == name:
            return it
        todo.extend(it.childItems())
    raise LookupError(name)


def visible_texts(item):
    out, todo = [], [item]
    while todo:
        it = todo.pop()
        t = it.property("text")
        if isinstance(t, str) and t and it.isVisible():
            out.append(t)
        todo.extend(it.childItems())
    return out


class PairingOnRealLink(unittest.TestCase):
    def setUp(self):
        self.engine, self.win = make("import LanternLink\nMain {\n link: RealLink { }\n trayWanted: false\n visible: true\n}")
        wait(300)

    def tearDown(self):
        CORE.state = snapshot()
        wait(250)
        self.win.close()
        self.win.deleteLater()
        wait(20)

    def test_a_wrong_code_told_later_empties_the_boxes(self):
        from PySide6.QtCore import QMetaObject
        CORE.state.update(pairState="code", pairWith="Stream PC")
        wait(300)
        box = find(self.win, "code:input")
        box.setProperty("text", "123456")
        QMetaObject.invokeMethod(find(self.win, "add:submit"), "clicked")
        wait(50)
        self.assertEqual(box.property("text"), "123456", "kept while the other PC checks it")
        CORE.state.update(pairState="failed", pairError="That code didn't match, or the other PC stopped pairing, so it no longer works.")
        wait(300)
        CORE.state.update(pairState="code", pairError="")
        wait(300)
        self.assertEqual(box.property("text"), "", "emptied for the next code")

    def test_no_timer_while_still_reaching_the_other_pc(self):
        self.win.setProperty("page", 1)
        CORE.state.update(pairState="showing", shownCode="", secondsLeft=300, pairWith="Stream PC")
        wait(300)
        texts = " ".join(visible_texts(find(self.win, "add:showing")))
        self.assertIn("Reaching", texts)
        self.assertNotIn("5:00", texts)
        CORE.state.update(shownCode="482917", secondsLeft=299)
        wait(300)
        self.assertIn("4:59", " ".join(visible_texts(find(self.win, "add:showing"))))

    def test_card_shows_the_lock_the_backend_reports(self):
        peer = dict(PEER, online=True, locked=True)
        CORE.state.update(lockOn=False, peers=[peer])
        wait(300)
        lock = find_item(self.win.contentItem(), "peer:" + PEER["id"] + ":lock")
        self.assertTrue(lock.property("text").startswith("Locked"), "the other PC still has its lock on")
        CORE.state.update(peers=[dict(peer, locked=False)])
        wait(300)
        self.assertTrue(lock.property("text").startswith("Not locked"))

    def test_login_problem_shows_under_its_switch(self):
        self.win.setProperty("page", 3)
        CORE.state.update(loginTrouble="Lantern Link couldn't add itself to your login programs.")
        wait(300)
        note = find(self.win, "settings:logintrouble")
        self.assertTrue(note.isVisible())

    def test_settings_shows_the_version_the_app_reports(self):
        self.win.setProperty("page", 3)
        CORE.state.update(version="0.1.0")
        wait(300)
        texts = visible_texts(self.win.contentItem())
        self.assertTrue(any(t.startswith("Lantern Link 0.1.0 · free") for t in texts), texts[-5:])


    def test_the_microphone_list_keeps_showing_the_chosen_one_when_a_device_comes(self):
        CORE.state.update(peers=[dict(PEER, source="mic", mic=1)], mics=["USB microphone", "Headset microphone"])
        wait(300)
        pick = find_item(self.win.contentItem(), "mic:" + PEER["id"])
        self.assertEqual(pick.property("displayText"), "Headset microphone")
        CORE.state["mics"] = ["USB microphone", "Headset microphone", "Capture card"]
        wait(300)
        self.assertEqual(pick.property("displayText"), "Headset microphone")

    def test_an_unplugged_microphone_is_never_shown_as_another_one(self):
        gone = "The microphone you picked isn't there right now, so no sound is sent."
        CORE.state.update(peers=[dict(PEER, source="mic", mic=-1, sendNote=gone)], mics=["USB microphone", "Headset microphone"], micIds=["usb.1", "headset.2"])
        wait(300)
        pick = find_item(self.win.contentItem(), "mic:" + PEER["id"])
        self.assertEqual(pick.property("displayText"), "Pick a microphone")
        self.assertIn(gone, visible_texts(self.win.contentItem()))
        # A pick says which one the window showed there.
        pick.activated.emit(1)
        self.assertIn(("setMic", [PEER["id"], 1, "headset.2"]), [(c[0], list(c[1])) for c in CORE.calls])
        # The same for what comes in.
        silent = "An app uses this sound as its microphone without being pointed at it, so it's kept silent."
        CORE.state["peers"] = [dict(PEER, source="mic", mic=-1, playNote=silent)]
        wait(300)
        self.assertIn(silent, visible_texts(self.win.contentItem()))
        self.assertNotIn(gone, visible_texts(self.win.contentItem()))
        CORE.state["mics"] = []
        wait(300)
        self.assertEqual(pick.property("displayText"), "No microphones found")


class StartedAtLogin(unittest.TestCase):
    def test_a_window_opened_while_waiting_for_the_tray_stays_open(self):
        from PySide6.QtGui import QWindow
        make("import LanternLink\nRealLink { }")  # resets the stand-in core
        CORE.at_login = True
        engine, win = make_keep_login("import LanternLink\nApp { trayWanted: false }")
        wait(500)
        self.assertFalse(win.property("visible"), "waits in the tray at login")
        CORE.show_requested.emit()  # opened from the app menu
        wait(10800)
        self.assertTrue(win.property("visible"))
        self.assertNotEqual(win.property("visibility"), QWindow.Visibility.Minimized)
        win.close()
        win.deleteLater()
        wait(20)

if __name__ == "__main__":
    unittest.main()
