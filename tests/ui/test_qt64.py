# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# The other window tests run on PySide6's newer Qt. The app is built with the
# system's Qt (6.4 on Ubuntu 24.04 and Mint 22), so this runs the window
# there too, through Qt's own qmltestrunner. Skipped when it isn't installed
# (apt install qml6-module-qttest qt6-declarative-dev-tools).
import os, shutil, subprocess, unittest

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
RUNNER = next((p for p in ("/usr/lib/qt6/bin/qmltestrunner", shutil.which("qmltestrunner6") or "", shutil.which("qmltestrunner") or "")
               if p and os.path.exists(p)), None)


@unittest.skipIf(RUNNER is None, "qmltestrunner (Qt 6) isn't installed")
class OnTheSystemsQt(unittest.TestCase):
    def test_the_window_runs_without_warnings(self):
        env = dict(os.environ, QT_QPA_PLATFORM="offscreen")
        out = subprocess.run([RUNNER, "-import", os.path.join(ROOT, "app", "qml"), "-input", os.path.join(ROOT, "tests", "qt64")],
                             env=env, capture_output=True, text=True, timeout=600)
        text = out.stdout + out.stderr
        if "module \"QtTest\" is not installed" in text:
            self.skipTest("Qt's QtTest QML module isn't installed")
        self.assertEqual(out.returncode, 0, text[-3000:])
        # Closing the window ends the app with Qt.exit, which this runner
        # has nothing connected to.
        warned = [x for x in text.splitlines() if "QWARN" in x and "Signal QQmlEngine::exit() emitted" not in x]
        self.assertEqual(warned, [])
        self.assertIn("0 failed", text)
