// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// An on/off switch with its label and an optional (?) explanation.
// Click, Space or Enter flips it.
import QtQuick
import LanternLink

Item {
    id: sw
    property string label: ""
    property string help: ""           // a plain explanation behind a small (?)
    property string helpName: ""
    property bool checked: false
    signal toggled(bool on)
    readonly property var t: Theme.c
    implicitWidth: track.width + (label ? labelText.implicitWidth + 10 : 0) + (help ? helpIcon.width + 10 : 0)
    implicitHeight: 24
    activeFocusOnTab: true
    Accessible.role: Accessible.CheckBox
    Accessible.name: label
    Accessible.checked: checked
    Accessible.onToggleAction: if (sw.enabled) sw.toggled(!sw.checked)
    Accessible.onPressAction: if (sw.enabled) sw.toggled(!sw.checked)
    opacity: enabled ? 1 : 0.5
    // A held key presses once: what it pressed may be gone by the next one.
    Keys.onPressed: (e) => { if (e.isAutoRepeat && (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter)) { e.accepted = true; return }; if (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter) { sw.toggled(!sw.checked); e.accepted = true } }

    Rectangle {
        id: track
        width: 40; height: 22; radius: 11; anchors.verticalCenter: parent.verticalCenter
        color: sw.checked ? sw.t.accent : sw.t.track
        border.color: sw.activeFocus ? sw.t.accent : sw.t.border
        Rectangle {
            width: 16; height: 16; radius: 8; y: 3; x: sw.checked ? 21 : 3
            color: sw.checked ? sw.t.onAccent : sw.t.cap
            Behavior on x { NumberAnimation { duration: 110 } }
        }
        FocusRing { shown: sw.activeFocus }
    }
    Txt { id: labelText; visible: sw.label !== ""; text: sw.label; x: track.width + 10; anchors.verticalCenter: parent.verticalCenter; font.pixelSize: 14 }
    MouseArea { anchors.fill: parent; anchors.rightMargin: sw.help ? helpIcon.width + 10 : 0; cursorShape: Qt.PointingHandCursor; onClicked: sw.toggled(!sw.checked) }
    Info {
        id: helpIcon
        text: sw.help; name: sw.helpName
        x: (sw.label !== "" ? labelText.x + labelText.implicitWidth : track.width) + 10
        anchors.verticalCenter: parent.verticalCenter
    }
}
