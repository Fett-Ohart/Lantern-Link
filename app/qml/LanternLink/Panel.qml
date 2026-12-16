// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A surface whose look follows the art style.
import QtQuick
import LanternLink

Rectangle {
    property bool inset: false
    readonly property var t: Theme.c
    radius: t.radius
    color: inset ? t.panel2 : t.panel
    border.color: t.border
    border.width: 1
    gradient: t.metal && !inset ? metalGrad : null
    Gradient {
        id: metalGrad
        GradientStop { position: 0; color: "#44484e" }
        GradientStop { position: 0.08; color: "#3a3d42" }
        GradientStop { position: 0.92; color: "#2e3034" }
        GradientStop { position: 1; color: "#26282b" }
    }
    Rectangle { // top highlight line on glass and metal
        visible: (parent.t.glow || parent.t.metal) && !parent.inset
        anchors.top: parent.top; anchors.left: parent.left; anchors.right: parent.right; anchors.margins: 1
        height: 1; radius: 1
        color: parent.t.metal ? "#30ffffff" : "#26ffffff"
    }
}
