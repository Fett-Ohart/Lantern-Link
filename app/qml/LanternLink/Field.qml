// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A one-line text box in the app's style.
import QtQuick
import QtQuick.Controls.Basic
import LanternLink

TextField {
    id: f
    readonly property var t: Theme.c
    implicitWidth: 260; implicitHeight: 40
    font.family: Theme.font; font.pixelSize: 14
    color: t.text
    placeholderTextColor: t.dim
    selectionColor: t.accent; selectedTextColor: t.onAccent
    leftPadding: 12; rightPadding: 12
    background: Rectangle { radius: 10; color: f.t.well; border.color: f.activeFocus ? f.t.accent : f.t.border }
    // For boxes that save when you're done typing: Enter saves, and so does
    // clicking away with something typed; switching to another app (the
    // window stops being the active one) leaves the text unsaved, as typed.
    // (Seen as the key goes down: Qt reports the end of editing before it
    // reports Enter.)
    property bool enterPressed: false
    Keys.onPressed: (e) => { if (e.key === Qt.Key_Return || e.key === Qt.Key_Enter) f.enterPressed = true; e.accepted = false }
    function leftForAnotherApp() { return !f.Window.active }
    function meantToSave() { var e = enterPressed; enterPressed = false; return e || f.text.trim() !== "" }
}
