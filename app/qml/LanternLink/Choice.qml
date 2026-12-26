// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A row of pill buttons where one is picked, like "Sends to it / Both / Off".
// options: [[value, label], ...]
import QtQuick
import QtQuick.Window
import LanternLink

Flow {
    id: ch
    property var options: []
    property string value: ""
    property string name: ""
    // Read out after each pill's name, to say what it's for (which PC).
    property string about: ""
    // Never wider than this; narrower when the pills fit in less.
    property real maxWidth: 10000
    signal picked(string value)
    readonly property var t: Theme.c
    spacing: 8
    readonly property real naturalWidth: {
        var w = 0
        for (var i = 0; i < pills.count; i++) { var it = pills.itemAt(i); if (it === null) continue; w += it.width + (i ? spacing : 0) }
        return w
    }
    width: Math.min(maxWidth, naturalWidth)
    // The pill that had keyboard focus. A new list of options (Lantern Audio
    // starting or stopping) makes new pills: focus goes to the same one.
    // Kept while another window is in front (the pill keeps its focus
    // there), cleared when focus moves elsewhere in this window or the pill
    // is gone for good.
    property string held: ""
    // Give the keyboard to one of the pills.
    function focusOn(value) {
        for (var i = 0; i < pills.count; i++) {
            var it = pills.itemAt(i)
            if (it !== null && it.modelData[0] === value) it.forceActiveFocus()
        }
    }
    function checkHeld() {
        for (var i = 0; i < pills.count; i++) {
            var it = pills.itemAt(i)
            if (it === null) continue
            if (it.activeFocus || (it.focus && !ch.Window.active)) return
        }
        held = ""
    }
    onOptionsChanged: Qt.callLater(ch.checkHeld)
    Repeater {
        id: pills
        model: ch.options
        onItemAdded: (i, it) => { if (ch.held !== "" && it.modelData[0] === ch.held) it.forceActiveFocus() }
        Rectangle {
            id: pillItem
            required property var modelData
            readonly property bool on: modelData[0] === ch.value
            objectName: "choice:" + ch.name + ":" + modelData[0]
            width: lbl.implicitWidth + 32; height: 36; radius: Math.min(ch.t.radius, 18)
            color: on ? ch.t.accent : (area.containsMouse ? Theme.tint(ch.t.text, 0.10) : ch.t.well)
            border.color: on ? ch.t.accent : (activeFocus ? ch.t.accent : ch.t.border)
            activeFocusOnTab: true
            onActiveFocusChanged: { if (activeFocus) ch.held = modelData[0]; else Qt.callLater(ch.checkHeld) }
            Accessible.role: Accessible.RadioButton
            Accessible.name: modelData[1]
            Accessible.description: ch.about
            Accessible.checked: on
            Accessible.onPressAction: ch.picked(pillItem.modelData[0])
            Accessible.onToggleAction: ch.picked(pillItem.modelData[0])
            FocusRing { }
            // A held key presses once: what it pressed may be gone by the next one.
    Keys.onPressed: (e) => { if (e.isAutoRepeat && (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter)) { e.accepted = true; return }; if (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter) { ch.picked(pillItem.modelData[0]); e.accepted = true } }
            Txt { id: lbl; anchors.centerIn: parent; text: pillItem.modelData[1]; font.weight: Font.DemiBold; color: pillItem.on ? ch.t.onAccent : ch.t.text }
            MouseArea { id: area; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: ch.picked(pillItem.modelData[0]) }
        }
    }
}
