// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A paired PC's video in its own window. Closing it stops watching.
// Double-click, F or F11 fills the screen; Escape goes back.
import QtQuick
import QtQuick.Window
import LanternLink

Window {
    id: vw
    property var link
    property string pid: ""
    readonly property var peer: link ? (link.revision, link.peer(pid) || ({})) : ({})
    readonly property bool gone: peer.online !== true || peer.quiet === true
    readonly property bool full: visibility === Window.FullScreen
    readonly property int pictureW: view.item ? view.item.pictureWidth : 0
    readonly property int pictureH: view.item ? view.item.pictureHeight : 0
    signal stopped()
    // Its own window, not one that hides or stays on top with the main one.
    transientParent: null
    width: 1280; height: 720
    minimumWidth: 320; minimumHeight: 180
    color: "#000000"
    title: (peer.name || "The other PC") + (offered === "camera" ? ": camera" : (offered === "window" ? ": window" : ": screen"))
    property string offered: ""
    onPeerChanged: if (peer.video && peer.video.offered) offered = peer.video.offered
    // The window is taken away by whoever made it, once watching has ended.
    onClosing: (close) => { close.accepted = false; vw.stopped() }
    function flip() { if (full) vw.showNormal(); else vw.showFullScreen() }

    // The window takes the picture's shape once, at its first picture.
    property bool shaped: false
    onPictureHChanged: Qt.callLater(shape)
    function shape() {
        if (shaped || pictureH <= 0 || pictureW <= 0 || visibility !== Window.Windowed) return
        shaped = true
        var s = Math.min(1, vw.screen.desktopAvailableWidth * 0.8 / pictureW, vw.screen.desktopAvailableHeight * 0.8 / pictureH)
        vw.width = Math.max(vw.minimumWidth, Math.round(pictureW * s)); vw.height = Math.max(vw.minimumHeight, Math.round(pictureH * s))
    }

    Item {
        id: all
        anchors.fill: parent; focus: true
        Keys.onPressed: (e) => {
            vw.poke()
            if (e.key === Qt.Key_F || e.key === Qt.Key_F11) { vw.flip(); e.accepted = true }
            else if (e.key === Qt.Key_Escape && vw.full) { vw.showNormal(); e.accepted = true }
        }
        // The picture itself needs the app; the pretend window has none.
        Loader {
            id: view
            anchors.fill: parent
            source: vw.link && vw.link.videoSource ? vw.link.videoSource : ""
            onLoaded: {
                item.pc = Qt.binding(function () { return vw.pid })
                // A film in full screen: the screen doesn't go dark.
                item.awake = Qt.binding(function () { return vw.full && !vw.gone })
            }
        }
        Text {
            objectName: "videowindow:wait"
            visible: vw.pictureH <= 0 || vw.gone
            anchors.centerIn: parent; width: parent.width - 40
            horizontalAlignment: Text.AlignHCenter; wrapMode: Text.Wrap; textFormat: Text.PlainText
            color: "#e8e8f0"; style: Text.Outline; styleColor: "#000000"
            font.family: Theme.font; font.pixelSize: 16
            text: vw.gone ? "Lost touch with " + Theme.pcName(vw.peer.name) + ". If only the network dropped out, the picture comes back by itself. If that PC slept or was turned off, someone has to show it again there."
                          : "Waiting for the picture from " + Theme.pcName(vw.peer.name) + "..."
        }
        HoverHandler {
            id: hover
            property point last
            onPointChanged: if (point.position !== last) { last = point.position; vw.poke() }
        }
        TapHandler { onTapped: vw.poke(); onDoubleTapped: vw.flip() }
        Rectangle {
            id: tools
            objectName: "videowindow:tools"
            anchors.horizontalCenter: parent.horizontalCenter; anchors.bottom: parent.bottom; anchors.bottomMargin: 18
            width: row.width + 20; height: 56; radius: 18; color: Theme.c.bg; border.color: Theme.c.border
            opacity: hide.running || fullBtn.activeFocus || stopBtn.activeFocus ? 1 : 0
            // Never quite gone, so Tab and screen readers always find the
            // buttons; the first touch or click only brings them back.
            Behavior on opacity { NumberAnimation { duration: 160 } }
            Row {
                id: row; anchors.centerIn: parent; spacing: 8
                PillButton { id: fullBtn; objectName: "videowindow:full"; text: vw.full ? "Leave full screen" : "Full screen"; onClicked: vw.flip() }
                PillButton { id: stopBtn; objectName: "videowindow:stop"; icon: "eye-off"; text: "Stop watching"; onClicked: vw.stopped() }
            }
            MouseArea { anchors.fill: parent; enabled: tools.opacity < 0.2; onPressed: vw.poke() }
        }
    }
    // The buttons show for a moment whenever the mouse moves, and so does
    // the mouse itself in full screen.
    function poke() { hide.restart() }
    Timer { id: hide; interval: 2500; running: true }
    MouseArea { anchors.fill: parent; acceptedButtons: Qt.NoButton; cursorShape: vw.full && !hide.running ? Qt.BlankCursor : Qt.ArrowCursor; z: -1 }
}
