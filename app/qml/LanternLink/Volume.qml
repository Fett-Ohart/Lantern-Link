// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// How loud something plays: a slider from 0 to 1. Drag it, click on it, or
// use the arrow keys, Page Up/Down, Home and End.
import QtQuick
import LanternLink

Item {
    id: vol
    property string label: "Volume"
    property real value: 1
    signal moved(real to)
    readonly property var t: Theme.c
    // What it was dragged to, until the value from outside follows.
    property real shown: value
    onValueChanged: if (!drag.pressed && !later.running) shown = value
    implicitWidth: 200; implicitHeight: 34
    activeFocusOnTab: true
    opacity: enabled ? 1 : 0.5
    Accessible.role: Accessible.Slider
    Accessible.name: label + ", " + Math.round(shown * 100) + " percent"
    Accessible.focusable: true
    Accessible.onIncreaseAction: step(0.05)
    Accessible.onDecreaseAction: step(-0.05)
    function set(to) {
        to = Math.round(Math.max(0, Math.min(1, to)) * 100) / 100
        if (to === shown) return
        shown = to
        if (!later.running) later.start()
    }
    function step(by) { set(shown + by) }
    // Each change is saved, so not more than a few a second.
    Timer { id: later; interval: 120; onTriggered: { vol.moved(vol.shown); settle.restart() } }
    Timer { id: settle; interval: 1000; onTriggered: if (!drag.pressed && !later.running) vol.shown = vol.value }
    Keys.onPressed: (e) => {
        var by = { [Qt.Key_Left]: -0.05, [Qt.Key_Down]: -0.05, [Qt.Key_Right]: 0.05, [Qt.Key_Up]: 0.05,
                   [Qt.Key_PageDown]: -0.2, [Qt.Key_PageUp]: 0.2, [Qt.Key_Home]: -1, [Qt.Key_End]: 1 }[e.key]
        if (by !== undefined) { step(by); e.accepted = true }
    }
    Rectangle {
        id: groove
        width: parent.width - 48; height: 6; radius: 3; color: vol.t.track
        anchors.verticalCenter: parent.verticalCenter
        Rectangle { width: knob.x + 8; height: parent.height; radius: 3; color: vol.t.accent }
        Rectangle {
            id: knob
            width: 16; height: 16; radius: 8; anchors.verticalCenter: parent.verticalCenter
            x: vol.shown * (groove.width - width); color: vol.t.accent
            FocusRing { shown: vol.activeFocus }
        }
    }
    Txt { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; font.pixelSize: 12; color: vol.t.dim; text: Math.round(vol.shown * 100) + "%" }
    MouseArea {
        id: drag
        width: groove.width; height: parent.height; cursorShape: Qt.PointingHandCursor; preventStealing: true
        function go(x) { vol.set((x - 8) / (groove.width - 16)) }
        onPressed: (e) => { vol.forceActiveFocus(Qt.MouseFocusReason); go(e.x) }
        onPositionChanged: (e) => { if (pressed) go(e.x) }
    }
}
