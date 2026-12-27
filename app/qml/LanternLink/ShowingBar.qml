// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Across the top of every page while this PC shows video to another one, so
// it's never on without being seen.
import QtQuick
import LanternLink

Rectangle {
    id: bar
    property var link
    readonly property var t: Theme.c
    readonly property var showing: link ? (link.revision, link.peers.filter(function (p) { return p.video && p.video.out })) : []
    readonly property string text: words(showing, false)
    // Without its name, for the window's title and the tray.
    readonly property string plain: words(showing, true)
    visible: showing.length > 0
    height: visible ? 44 : 0
    color: Theme.tint(t.danger, 0.16)
    function words(list, plain) {
        if (list.length === 0) return ""
        if (list.length > 1) return "Showing video to " + list.length + " PCs"
        var p = list[0]
        var what = p.video.what === "camera" ? "your camera" : (p.video.what === "window" ? "a window" : "your screen")
        if (!plain && p.video.words) what = p.video.words
        return (p.video.out === "opening" ? "Starting to show " : "Showing ") + what + " to " + Theme.pcName(p.name)
    }
    function stopAll() { for (var i = 0, list = showing; i < list.length; i++) link.videoStop(list[i].id) }
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Theme.tint(bar.t.danger, 0.5) }
    Rectangle { id: dot; x: 24; width: 10; height: 10; radius: 5; color: bar.t.danger; anchors.verticalCenter: parent.verticalCenter }
    Txt {
        objectName: "showing:text"
        anchors.left: dot.right; anchors.leftMargin: 12; anchors.right: stop.left; anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight
        text: bar.text; font.weight: Font.DemiBold
    }
    PillButton { id: stop; objectName: "showing:stop"; anchors.right: parent.right; anchors.rightMargin: 18; anchors.verticalCenter: parent.verticalCenter; height: 30; text: bar.showing.length > 1 ? "Stop all" : "Stop showing"; onClicked: bar.stopAll() }
}
