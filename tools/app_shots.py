# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# Takes the pictures in assets/app from the real window (the QML in app/qml)
# running on the pretend backend, with no screen. Every name and address in
# them is made up. Needs PySide6 6.5 or newer.
#
#   python3 tools/app_shots.py assets/app
#   python3 tools/app_shots.py --page FOLDER SCREEN.png   # for the itch.io page
#
# --page takes larger pictures with two linked PCs. SCREEN.png is what the
# other PC's screen shows in the video window. assets/app/your-pcs-windows.png
# isn't made here: it's the real Windows program, in Wine.
import os, sys

PAGE = sys.argv[1:2] == ["--page"]
if PAGE:
    os.environ["QT_SCALE_FACTOR"] = "2"
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from qml_harness import Window, wait  # noqa: E402

out = sys.argv[2] if PAGE else sys.argv[1] if len(sys.argv) > 1 else "assets/app"
os.makedirs(out, exist_ok=True)


def save(w, name):
    w.link.setProperty("videoCard", False)   # as it is until someone turns it on
    path = os.path.join(out, name + ".png")
    wait(40)   # let queued focus moves run first
    w.find("root").forceActiveFocus()   # no keyboard focus ring in the pictures
    wait(40)
    w.shot(path)
    if w.warnings:
        raise SystemExit(name + ": Qt warned: " + "; ".join(w.warnings))
    print("wrote", path)


def js(w, text):
    """Run a line of JavaScript with the pretend Link as `L`."""
    w.engine.globalObject().setProperty("L", w.engine.newQObject(w.link))
    r = w.engine.evaluate(text)
    if r.isError():
        raise SystemExit(r.toString())
    wait(80)


# A picture for the video window, and one file on its way.
SCREEN = """import QtQuick
Image { property string pc; property bool awake
        property int pictureWidth: 1920; property int pictureHeight: 1080
        source: "%s"; fillMode: Image.PreserveAspectFit; smooth: true; mipmap: true }"""
ASK = """L.simFile("p1", "into", { state: "asking", title: L.peer("p1").name + ' wants to send you "holiday photos.zip"', detail: "1.4 GB" })"""
GOING = """L.simFile("p1", "into", { state: "going", title: 'Getting "holiday photos.zip" from ' + L.peer("p1").name,
    detail: "912 MB of 1.4 GB \u00b7 38 MB a second \u00b7 about 20 seconds left", part: 0.64 })"""


def for_the_page(screen):
    import tempfile
    from PySide6.QtCore import Qt, QUrl
    from PySide6.QtGui import QColor, QImage, QPainter, QPainterPath
    from qml_harness import app

    def start(**size):
        w = Window(pretend_tray=True, **size)
        w.link.setProperty("name", "Gaming PC")
        js(w, """{ const p = L.peers.slice(), both = p[0]
            p[0] = Object.assign({}, both, { name: "Streaming PC", delayMs: 19 })
            p[1] = Object.assign({}, both, { id: "p2", name: "Living room PC", mode: "send", delayMs: 24 })
            L.peers = p; L.revision++ }""")
        return w

    w = start(height=960)
    save(w, "link-1-your-pcs")
    # What the other PC shows, in its own window in front of the main one.
    with tempfile.NamedTemporaryFile("w", suffix=".qml") as f:
        f.write(SCREEN % QUrl.fromLocalFile(os.path.abspath(screen)).toString())
        f.flush()
        w.link.setProperty("videoSource", QUrl.fromLocalFile(f.name).toString())
        js(w, 'L.simOffer("p1", "screen"); L.videoWatch("p1", true)')
        v = next(x for x in app().topLevelWindows() if x.objectName() == "videowindow:p1")
        v.setWidth(1120)
        v.setHeight(630)
        wait(3200)   # its buttons go away
        front, back = v.grabWindow(), w.win.grabWindow()
        front.setDevicePixelRatio(1)
        back.setDevicePixelRatio(1)
        both = QImage(2960, 2120, QImage.Format.Format_RGB32)
        both.fill(QColor("#070a18"))
        p = QPainter(both)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.drawImage(40, 40, back)
        at, bar = (680, 760), 56
        frame = QPainterPath()
        frame.addRoundedRect(at[0] - 3, at[1] - bar, front.width() + 6, front.height() + bar + 3, 14, 14)
        p.fillPath(frame, QColor("#2a2f45"))
        p.setPen(QColor("#e8e8f0"))
        font = w.win.property("font")
        font.setPixelSize(26)
        p.setFont(font)
        p.drawText(at[0], at[1] - bar, front.width(), bar, Qt.AlignmentFlag.AlignCenter, v.title())
        p.drawImage(at[0], at[1], front)
        p.end()
        both.save(os.path.join(out, "link-2-watching-a-screen.png"))
        js(w, 'L.simOffer("p1", ""); L.videoStart("p1", "screen", "s1"); L.simWatched("p1", true)')
    save(w, "link-3-showing-your-screen")
    js(w, 'L.videoStop("p1");' + ASK)
    save(w, "link-4-a-file-asks")
    js(w, GOING)
    save(w, "link-5-a-file-on-its-way")
    w.close()
    w = start()
    w.page(2)
    w.call(w.link, "setAway", True)
    save(w, "link-6-another-home")
    w.close()
    w = start(height=1080)
    w.page(3)
    save(w, "link-7-settings")
    w.close()


if PAGE:
    for_the_page(sys.argv[3])
    sys.exit()

# Your PCs, in each style (Linux)
for style in ("midnight", "ember", "daylight", "console"):
    w = Window(style=style, pretend_tray=True)
    save(w, "your-pcs-" + style)
    w.close()

# Showing a screen, with the red bar; and a file that asks
w = Window(pretend_tray=True)
js(w, 'L.videoStart("p1", "screen", "s1"); L.simWatched("p1", true)')
save(w, "your-pcs-showing")
js(w, 'L.videoStop("p1");' + ASK)
save(w, "your-pcs-file")
w.close()

# Sending only chosen apps, and the lock switched off (the calm warning)
w = Window(pretend_tray=True)
w.call(w.link, "setSource", "p1", "apps")
w.call(w.link, "setLock", False)
save(w, "your-pcs-apps-unlocked")
w.close()

# Welcome
w = Window(pretend_tray=True)
w.link.setProperty("firstRun", True)
save(w, "welcome")
w.close()

# Add a PC: found at home; Pair shows a code to type on the other PC; and
# when another PC starts pairing, typing the code it shows
w = Window(pretend_tray=True)
w.page(1)
save(w, "add-a-pc")
w.click("add:pair:f1")
save(w, "add-a-pc-show-code")
w.click("add:cancel")
w.call(w.link, "simIncoming", "Media PC")
wait(60)  # the page clears the boxes as it opens
w.find("code:input").setProperty("text", "4829")
save(w, "add-a-pc-code")
w.close()

# Another home: off, open (address hidden), router said no, shared address
w = Window(pretend_tray=True)
w.page(2)
save(w, "another-home-off")
w.call(w.link, "setAway", True)
save(w, "another-home-open")
w.link.setProperty("routerState", "refused")
save(w, "another-home-router-no")
w.link.setProperty("routerState", "shared")
save(w, "another-home-shared")
w.close()

# Settings (a taller window, so the whole page shows)
w = Window(height=1000, pretend_tray=True)
w.page(3)
save(w, "settings")
w.close()
