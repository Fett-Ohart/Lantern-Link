// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// One page of the window: a heading, a line under it, and the page's parts
// in a column that scrolls when the window is small.
import QtQuick
import QtQuick.Controls.Basic
import LanternLink

Flickable {
    id: pg
    property string title: ""
    property string sub: ""
    default property alias content: col.data
    readonly property var t: Theme.c
    readonly property int contentW: Math.min(width - 64, 900)
    contentWidth: width
    contentHeight: col.y + col.implicitHeight + 40
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
    KeepFocusVisible { id: keep; flick: pg }
    Keys.onPressed: (e) => keep.scrollKey(e)
    Column {
        id: head
        x: 32; y: 28; width: pg.contentW; spacing: 4
        Txt { text: pg.title; font.pixelSize: 24; font.weight: Font.ExtraBold; visible: pg.title !== "" }
        Txt { text: pg.sub; font.pixelSize: 14; color: pg.t.dim; width: parent.width; wrapMode: Text.WordWrap; visible: pg.sub !== "" }
    }
    Column {
        id: col
        x: 32; y: head.y + head.implicitHeight + 20; width: pg.contentW; spacing: 18
    }
}
