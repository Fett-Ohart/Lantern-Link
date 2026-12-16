// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The tray icon and its menu. The desktop draws the menu in its own style.
// Closing the window keeps Lantern Link here; Quit really quits.
import QtQuick
import Qt.labs.platform as Platform

Platform.SystemTrayIcon {
    id: tray
    property var win
    property var link
    readonly property string status: {
        if (!link) return ""
        var r = link.revision, online = 0, paused = 0
        for (var i = 0; i < link.peers.length; i++) {
            var p = link.peers[i]
            if (!p.online) continue
            online++
            if (p.paused) { paused++; continue }
            if (p.mode !== "off")
                return (p.mode === "receive" ? "Playing from " : (p.mode === "both" ? "Linked with " : "Sending to ")) + (p.name || "the other PC")
        }
        if (online === 0) return "No PCs connected"
        return paused > 0 ? "Sound paused" : "Connected, no sound set to go"
    }
    // Shown once the icon is set, so the desktop never gets an empty one.
    Component.onCompleted: visible = true
    icon.source: Qt.resolvedUrl("images/lantern-link-64.png")
    tooltip: "Lantern Link: " + status
    onActivated: (reason) => {
        // A double-click also sends a Trigger first, so Trigger alone is enough.
        if (reason === Platform.SystemTrayIcon.Trigger) win.toggleFromTray()
    }
    menu: Platform.Menu {
        Platform.MenuItem { text: tray.status.replace(/&/g, "&&"); enabled: false }   // a lone & would vanish from a menu
        Platform.MenuSeparator {}
        Platform.MenuItem { text: tray.win && tray.win.visible && tray.win.visibility !== Window.Minimized ? "Hide Lantern Link" : "Show Lantern Link"; onTriggered: tray.win.toggleFromTray() }
        Platform.MenuItem { text: "Pause all sound"; enabled: tray.link ? tray.link.peers.length > 0 : false; checkable: true; checked: tray.win ? tray.win.allPaused : false; onTriggered: tray.win.pauseAll(!tray.win.allPaused) }
        Platform.MenuItem { text: "Settings"; onTriggered: { tray.win.page = 3; tray.win.showFromTray() } }
        Platform.MenuSeparator {}
        Platform.MenuItem { text: "Quit Lantern Link"; onTriggered: tray.win.quitApp() }
    }
}
