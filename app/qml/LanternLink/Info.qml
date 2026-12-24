// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A small (?) beside a setting most people won't know. It shows one or two
// plain sentences when you point at it, click or tap it, or reach it with
// Tab (tooltips alone don't work on touch screens or in Gaming Mode).
// Space, Escape, a click anywhere else, or scrolling it out of sight,
// closes it again.
import QtQuick
import QtQuick.Controls.Basic
import LanternLink

Item {
    id: info
    property string text: ""
    property string name: ""
    property bool pinned: false
    // Set when the bubble is closed from the keyboard while the (?) keeps
    // focus, so Space and Escape really close it. Cleared on focus change.
    property bool dismissed: false
    readonly property var t: Theme.c
    readonly property bool shown: text !== "" && (pinned || ((area.containsMouse || activeFocus) && !dismissed))
    readonly property bool bubbleOpen: bubble.visible
    objectName: name !== "" ? "info:" + name : ""
    visible: text !== ""
    // The whole 24 px square takes clicks (a little larger than the 18 px
    // circle), so a click near the circle counts as on it, not outside.
    width: 24; height: 24
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: "What's this?"
    Accessible.description: text
    Accessible.onPressAction: toggle()

    function toggle() { if (pinned) { pinned = false; dismissed = true } else { pinned = true; dismissed = false } }
    // A bubble opened from the keyboard closes when Tab moves on.
    onActiveFocusChanged: { dismissed = false; if (!activeFocus) { pinned = false; byMouse = false } }

    onShownChanged: if (shown) { place(); bubble.open() } else bubble.close()
    // Above the (?) where there's no room below. Pushed over it, the bubble
    // would take the pointer away, close, and open again without end.
    property bool above: false
    function place() {
        above = info.mapToItem(null, 0, info.height + 3).y + bubble.height + bubble.margins > info.Window.height
    }
    // A click gives the (?) the keyboard too, so Escape closes a bubble
    // opened by a click (the bubble itself never takes the keyboard). The
    // focus ring shows only when the keyboard brought it there.
    property bool byMouse: false
    // ...and when its (?) is scrolled out of sight, so it never floats over
    // the title bar or the rest of the window on its own.
    property Item scroller: null
    Component.onCompleted: {
        for (var p = parent; p; p = p.parent) if (p instanceof Flickable) { scroller = p; break }
    }
    function closeIfOutOfSight() {
        if (!shown || scroller === null) return
        var y = info.mapToItem(scroller, 0, 0).y
        if (y < 0 || y + info.height > scroller.height) { pinned = false; dismissed = true }
    }
    Connections { target: info.scroller; enabled: info.shown; function onContentYChanged() { info.closeIfOutOfSight(); info.place() } }
    Connections { target: info.Window.window; enabled: info.shown; function onHeightChanged() { info.place() } }
    // A pinned bubble closes when its page is left.
    onVisibleChanged: if (!visible) { pinned = false; bubble.close() }
    Keys.onPressed: (e) => {
        if (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter) {
            if (shown) { pinned = false; dismissed = true } else { pinned = true; dismissed = false }
            e.accepted = true
        }
        else if (e.key === Qt.Key_Escape && shown) { pinned = false; dismissed = true; e.accepted = true }
    }

    Rectangle {
        anchors.centerIn: parent; width: 18; height: 18; radius: width / 2; color: "transparent"
        border.width: 1.5; border.color: info.shown ? info.t.accent : info.t.faint
        Text {
            anchors.centerIn: parent; text: "?"; textFormat: Text.PlainText
            font.family: Theme.font; font.pixelSize: 11; font.weight: Font.Bold
            // The ring shows it's open; the "?" stays readable on every style.
            color: info.shown ? info.t.text : info.t.dim
        }
    }
    Rectangle {
        visible: info.activeFocus && !info.byMouse; anchors.centerIn: parent; width: 24; height: 24; radius: width / 2
        color: "transparent"; border.width: 1; border.color: info.t.accent
    }
    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true; cursorShape: Qt.PointingHandCursor
        onExited: if (!info.activeFocus) info.dismissed = false
        onClicked: {
            if (!info.activeFocus) { info.byMouse = true; info.forceActiveFocus(Qt.MouseFocusReason) }
            info.toggle()
        }
    }

    TextMetrics { id: tm; font.family: Theme.font; font.pixelSize: 12; text: info.text }
    Popup {
        id: bubble
        objectName: info.name !== "" ? "infotext:" + info.name : ""
        y: info.above ? -height - 3 : info.height + 3; x: -5
        onHeightChanged: if (visible) info.place()
        margins: 8
        padding: 10
        width: Math.min(300, tm.advanceWidth + 2 * padding + 2)
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent
        onClosed: { info.pinned = false; if (info.activeFocus) info.dismissed = true }
        background: Rectangle { color: info.t.bg; border.color: info.t.border; radius: 8 }
        contentItem: Txt {
            text: info.text; wrapMode: Text.Wrap; font.pixelSize: 12; color: info.t.text
            font.capitalization: Font.MixedCase; font.letterSpacing: 0
        }
    }
}
