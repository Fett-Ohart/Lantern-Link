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
}
