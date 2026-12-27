# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# Loads the Lantern Link window with no screen (Qt's "offscreen" platform),
# for the window tests and for the pictures in assets/app. Uses PySide6.
import os, sys

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
os.environ.setdefault("QT_QUICK_BACKEND", "software")
os.environ.setdefault("QT_SCALE_FACTOR", "1")

from PySide6.QtCore import QEventLoop, QMetaObject, QObject, QTimer, QUrl, Q_ARG, Q_RETURN_ARG, qInstallMessageHandler
from PySide6.QtQml import QQmlApplicationEngine
from PySide6.QtQuick import QQuickWindow
import shiboken6
from PySide6.QtWidgets import QApplication

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
QML = os.path.join(ROOT, "app", "qml")

_app = None
# QML messages that don't come through the engine's warnings signal (for
# example "Injection of parameters into signal handlers is deprecated").
QML_LOG = []


def _log(kind, ctx, msg):
    from PySide6.QtCore import QtMsgType
    cat = ctx.category or ""
    js_warning = cat in ("qml", "js") and kind not in (QtMsgType.QtDebugMsg, QtMsgType.QtInfoMsg)
    if cat.startswith("qt.qml") or "file://" in msg or js_warning:
        QML_LOG.append(msg)
    else:
        sys.stderr.write(msg + "\n")


def app():
    global _app
    if _app is None:
        qInstallMessageHandler(_log)
        _app = QApplication.instance() or QApplication(sys.argv[:1])
        _app.setApplicationName("Lantern Link")
    return _app


def plain(v):
    """A QML value (arrays and objects come back as QJSValue) as plain Python."""
    from PySide6.QtQml import QJSValue
    return v.toVariant() if isinstance(v, QJSValue) else v


def wait(ms):
    loop = QEventLoop()
    done = []
    QTimer.singleShot(ms, lambda: (done.append(1), loop.quit()))
    loop.exec()
    if done:
        return
    # The window quit the app (Qt.exit). No main loop runs here, so Qt would
    # stay in "quitting" and end every later wait at once. Running the main
    # loop once for a moment clears that.
    QTimer.singleShot(0, app().quit)
    app().exec()
    if not done:
        loop.exec()


class Window:
    """The window, its pretend backend and the Theme, plus the warnings Qt printed."""

    def __init__(self, plat="linux", style="midnight", tray=False, width=1200, height=780, pretend_tray=False):
        app()
        self._warn = []
        self._log_from = len(QML_LOG)
        self.engine = QQmlApplicationEngine()
        self.engine.addImportPath(QML)
        self.engine.setOutputWarningsToStandardError(False)   # they come through warnings below, once
        self.engine.warnings.connect(lambda ws: self._warn.extend(w.toString() for w in ws))
        self.engine.setInitialProperties({"trayWanted": tray, "plat": plat, "width": width, "height": height,
                                          "pretendTray": pretend_tray})
        self.engine.load(QUrl.fromLocalFile(os.path.join(QML, "LanternLink", "sim", "SimWindow.qml")))
        roots = self.engine.rootObjects()
        if not roots:
            raise RuntimeError("the window didn't load: " + "; ".join(self.warnings))
        self.win = shiboken6.wrapInstance(shiboken6.getCppPointer(roots[0])[0], QQuickWindow)
        self.theme = self.engine.singletonInstance("LanternLink", "Theme")
        self.style(style)
        self.win.show()
        wait(150)

    @property
    def warnings(self):
        """Every QML warning since this window was made."""
        return self._warn + QML_LOG[self._log_from:]

    @property
    def link(self):
        return self.win.property("link")

    def style(self, name):
        self.theme.setProperty("name", name)

    def page(self, n):
        self.win.setProperty("page", n)
        wait(60)

    def call(self, obj, fn, *args):
        """Call a QML function on obj and return what it returns."""
        qargs = [Q_ARG("QVariant", a) for a in args]
        return plain(QMetaObject.invokeMethod(obj, fn, Q_RETURN_ARG("QVariant"), *qargs))

    def prop(self, obj, name):
        return plain(obj.property(name))

    def find(self, name):
        """The item with this objectName, searching what is on screen and off."""
        todo = [self.win.contentItem()]
        while todo:
            it = todo.pop()
            if it.objectName() == name:
                return it
            todo.extend(it.childItems())
        hit = self.win.findChild(QObject, name)
        if hit is None:
            raise LookupError("nothing named " + name)
        return hit

    def click(self, name):
        """Press a button by its objectName, the way a click would."""
        item = self.find(name)
        if not item.isVisible() or not item.isEnabled():
            raise AssertionError(name + " can't be pressed: it isn't on screen")
        QMetaObject.invokeMethod(item, "clicked")
        wait(40)

    def type(self, name, text):
        """Put text in a text box as if typed (sets it and sends textEdited)."""
        item = self.find(name)
        item.setProperty("text", text)
        QMetaObject.invokeMethod(item, "textEdited")
        wait(20)
        return item

    def pick(self, name):
        """Press one pill of a Choice, e.g. "choice:mode:p1:send"."""
        item = self.find(name)
        if not item.isVisible():
            raise AssertionError(name + " can't be picked: it isn't on screen")
        value = name.rsplit(":", 1)[1]
        # The pill sits in a Repeater inside the Choice (a Flow): tell the Flow.
        QMetaObject.invokeMethod(item.parentItem(), "picked", Q_ARG("QString", value))
        wait(40)

    def shot(self, path):
        wait(250)
        img = self.win.grabWindow()
        if img.isNull():
            raise RuntimeError("couldn't grab the window")
        img.save(path)
        return img

    def close(self):
        self.win.setProperty("quitting", True)
        self.win.close()
        self.engine.deleteLater()
        wait(20)
