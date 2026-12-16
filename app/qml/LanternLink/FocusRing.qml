// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The keyboard focus ring: a line just outside its parent, in the text
// colour, so it shows even on a picked or switched-on control.
import QtQuick
import LanternLink

Rectangle {
    property bool shown: parent ? parent.activeFocus : false
    property real gap: 3
    anchors.fill: parent; anchors.margins: -gap - 2
    radius: parent && parent.radius !== undefined ? parent.radius + gap + 2 : 6
    color: "transparent"
    border.width: 2; border.color: Theme.c.text
    visible: shown
}
