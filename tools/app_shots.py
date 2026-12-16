# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# Takes the pictures in assets/app from the real window (the QML in app/qml)
# running on the pretend backend, with no screen. Every name and address in
# them is made up. Needs PySide6 6.5 or newer.
#
#   python3 tools/app_shots.py assets/app
import os, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from qml_harness import Window, wait  # noqa: E402

out = sys.argv[1] if len(sys.argv) > 1 else "assets/app"
os.makedirs(out, exist_ok=True)


def save(w, name):
    path = os.path.join(out, name + ".png")
    wait(40)   # let queued focus moves run first
    w.find("root").forceActiveFocus()   # no keyboard focus ring in the pictures
    wait(40)
    w.shot(path)
    if w.warnings:
        raise SystemExit(name + ": Qt warned: " + "; ".join(w.warnings))
    print("wrote", path)


# Your PCs, in each style (Linux)
for style in ("midnight", "ember", "daylight", "console"):
    w = Window(style=style, pretend_tray=True)
    save(w, "your-pcs-" + style)
    w.close()

# Your PCs on Windows: received sound plays on a device you pick
w = Window(plat="windows", pretend_tray=True)
w.link.setProperty("lanternAudioRunning", False)
save(w, "your-pcs-windows")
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
