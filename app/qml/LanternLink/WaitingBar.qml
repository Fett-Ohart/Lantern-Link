// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Across the top of every page but Your PCs while files from another PC wait
// for a yes or no, so the question is never missed.
import QtQuick
import LanternLink

Rectangle {
    id: bar
    property string text: ""
    signal open()
    readonly property var t: Theme.c
    height: visible ? 44 : 0
    color: Theme.tint(t.warn, 0.16)
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Theme.tint(bar.t.warn, 0.5) }
    Rectangle { id: dot; x: 24; width: 10; height: 10; radius: 5; color: bar.t.warn; anchors.verticalCenter: parent.verticalCenter }
    Txt {
        objectName: "waiting:text"
        anchors.left: dot.right; anchors.leftMargin: 12; anchors.right: go.left; anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight
        text: bar.text; font.weight: Font.DemiBold; font.capitalization: Font.MixedCase   // it holds a file's name
    }
    PillButton { id: go; objectName: "waiting:open"; anchors.right: parent.right; anchors.rightMargin: 18; anchors.verticalCenter: parent.verticalCenter; height: 30; text: "Answer"; onClicked: bar.open() }
}
