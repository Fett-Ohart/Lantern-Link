// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Six boxes for the pairing code. Typing goes into one hidden text box, so
// pasting, backspace and screen readers all work as usual.
import QtQuick
import LanternLink

Item {
    id: cb
    property alias text: input.text
    signal submitted()
    readonly property var t: Theme.c
    implicitWidth: 6 * 44 + 5 * 8 + 12; implicitHeight: 54
    function clear() { input.text = "" }
    function focusIt() { input.forceActiveFocus() }

    TextInput {
        id: input
        objectName: "code:input"
        width: 1; height: 1; opacity: 0
        // Up to 12 so a pasted "482 917" fits; the space is taken out at once.
        maximumLength: 12
        inputMethodHints: Qt.ImhDigitsOnly
        validator: RegularExpressionValidator { regularExpression: /^[ 0-9-]{0,12}$/ }
        onTextEdited: { var d = text.replace(/[^0-9]/g, "").substring(0, 6); if (d !== text) text = d }
        Accessible.name: "Pairing code, six digits"
        activeFocusOnTab: true
        onAccepted: cb.submitted()
    }
    Repeater {
        model: 6
        Rectangle {
            required property int index
            readonly property bool current: input.activeFocus && index === Math.min(input.text.length, 5)
            // A little gap after the third box, to match how codes are shown.
            x: index * 52 + (index >= 3 ? 12 : 0)
            width: 44; height: 54; radius: 10; color: cb.t.well
            border.width: 1.5
            border.color: current ? cb.t.accent : cb.t.border
            Txt { anchors.centerIn: parent; text: input.text.charAt(index); font.pixelSize: 26; font.weight: Font.ExtraBold }
        }
    }
    MouseArea { anchors.fill: parent; cursorShape: Qt.IBeamCursor; onClicked: input.forceActiveFocus() }
}
