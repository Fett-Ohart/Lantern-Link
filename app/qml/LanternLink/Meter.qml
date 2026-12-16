// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Two thin level bars (left and right) for a connected PC.
import QtQuick
import LanternLink

Column {
    id: m
    property real levelL: 0
    property real levelR: 0
    readonly property var t: Theme.c
    spacing: 4
    Repeater {
        model: 2
        Rectangle {
            required property int index
            width: m.width; height: 5; radius: 3; color: m.t.track; clip: true
            Rectangle {
                height: parent.height; radius: 3
                width: parent.width * Math.max(0, Math.min(1, index === 0 ? m.levelL : m.levelR))
                gradient: Gradient { orientation: Gradient.Horizontal; GradientStop { position: 0; color: m.t.meterLo } GradientStop { position: 1; color: m.t.meterHi } }
            }
        }
    }
}
