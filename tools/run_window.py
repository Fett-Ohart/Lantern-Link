# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# Opens the Lantern Link window with the pretend backend (no network, no
# sound), to look at it and click around. Needs PySide6 6.5 or newer
# (pip install PySide6-Essentials).
#
#   python3 tools/run_window.py [--style midnight|ember|daylight|console] [--windows] [--welcome]
import argparse, os, signal, sys

from PySide6.QtCore import QUrl
from PySide6.QtWidgets import QApplication
from PySide6.QtQml import QQmlApplicationEngine

HERE = os.path.dirname(os.path.abspath(__file__))
QML = os.path.join(HERE, "..", "app", "qml")

ap = argparse.ArgumentParser()
ap.add_argument("--style", default="midnight", choices=["midnight", "ember", "daylight", "console"])
ap.add_argument("--windows", action="store_true", help="show the Windows wording")
ap.add_argument("--welcome", action="store_true", help="start on the welcome page")
args = ap.parse_args()

# Qt Widgets: the tray icon and its menu need it. Our own options (like
# --style) aren't Qt's, so Qt only gets the program name.
app = QApplication(sys.argv[:1])
app.setApplicationName("Lantern Link")
engine = QQmlApplicationEngine()
engine.addImportPath(QML)
engine.load(QUrl.fromLocalFile(os.path.join(QML, "LanternLink", "sim", "SimWindow.qml")))
if not engine.rootObjects():
    sys.exit("The window didn't load; see the messages above.")
win = engine.rootObjects()[0]
if args.windows:  # otherwise the window picks the wording for the system it runs on
    win.setProperty("plat", "windows")
theme = engine.singletonInstance("LanternLink", "Theme")
theme.setProperty("name", args.style)
if args.welcome:
    win.property("link").setProperty("firstRun", True)
win.show()
signal.signal(signal.SIGINT, signal.SIG_DFL)  # Ctrl+C in the terminal stops it
sys.exit(app.exec())
