// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The real app's window: Main.qml on the working Link (RealLink.qml)
// instead of the pretend one. Started at login it waits in the tray.
import QtQuick
import LanternLink

Main {
    id: app
    link: RealLink { }
    Component.onCompleted: {
        LinkCore.listen()
        // At login it waits in the tray, unless the welcome page still has
        // to be done (settings were deleted but the login entry stayed):
        // nothing works until then, so the window comes up. (Read now, so
        // the answer doesn't hang on which start-up runs first.)
        app.link._poll()
        if (!LinkCore.started_at_login || app.link.firstRun) app.show()
        else trayWait.start()
    }
    // At login, wait in the tray. The desktop's tray can come up a few
    // seconds after the apps that start with it, so look for it for up to
    // 10 seconds. With still no tray (and Qt before 6.8 may not notice one
    // that came late) the window goes to the taskbar, minimized, so
    // Lantern Link can still be found without popping up at every login.
    Timer {
        id: trayWait
        property int looks: 0
        interval: 250; repeat: true
        onTriggered: {
            // Opened meanwhile (from the menu, or a PC asking to pair):
            // leave it open.
            if (app.trayWorks || app.visible) { stop(); return }
            if (LinkCore.tray_ready()) { app.reloadTray(); if (app.trayWorks) { stop(); return } }
            if (++looks >= 40) { stop(); app.showMinimized() }
        }
    }
    // A picture of the window, then quit (LANTERN_LINK_PICTURE, for checks).
    Timer {
        running: LinkCore.picture_path() !== ""; interval: 2500
        onTriggered: {
            var kids = app.contentItem.children, big = null
            for (var i = 0; i < kids.length; i++) if (!big || kids[i].width * kids[i].height > big.width * big.height) big = kids[i]
            big.grabToImage(function (r) { r.saveToFile(LinkCore.picture_path()); Qt.quit() })
        }
    }
    Connections {
        target: LinkCore
        function onShow_requested() { app.showFromTray() }
    }
}
