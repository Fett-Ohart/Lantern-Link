// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A rounded button, optionally with a small icon in front. Click, Space or
// Enter presses it.
import QtQuick
import LanternLink

Rectangle {
    id: b
    property string text: ""
    property string icon: ""
    property bool primary: false
    // Read out after the name, to say what the button is for (which PC).
    property string about: ""
    signal clicked()
    readonly property var t: Theme.c
    width: label.width + 32 + (icon ? 24 : 0); height: 36; radius: Math.min(t.radius, 18)
    color: primary ? t.accent : (area.containsMouse ? Theme.tint(t.text, 0.16) : t.panel)
    border.color: activeFocus ? (primary ? t.text : t.accent) : (primary ? t.accent : t.border)
    border.width: activeFocus ? 2 : 1
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.description: about
    Accessible.onPressAction: if (b.enabled) b.clicked()
    opacity: enabled ? 1 : 0.5
    FocusRing { }
    // A held key presses once: what it pressed may be gone by the next one.
    Keys.onPressed: (e) => { if (e.isAutoRepeat && (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter)) { e.accepted = true; return }; if (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter) { b.clicked(); e.accepted = true } }
    Row {
        anchors.centerIn: parent; spacing: 8
        Icon { visible: b.icon !== ""; name: b.icon; width: 16; height: 16; color: b.primary ? b.t.onAccent : b.t.text; anchors.verticalCenter: parent.verticalCenter }
        Txt { id: label; text: b.text; font.weight: Font.DemiBold; color: b.primary ? b.t.onAccent : b.t.text; anchors.verticalCenter: parent.verticalCenter }
    }
    MouseArea { id: area; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: b.clicked() }
}
