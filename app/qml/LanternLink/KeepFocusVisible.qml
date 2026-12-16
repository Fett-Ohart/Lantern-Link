// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Scrolls a page so whatever has keyboard focus is on screen, for people who
// move around with Tab in a small window.
import QtQuick
import LanternLink

Item {
    id: k
    required property Flickable flick
    visible: false
    function bringIn() {
        var w = k.flick.Window.window
        if (!w || !k.flick.visible) return
        var it = w.activeFocusItem
        var p = it
        while (p && p !== k.flick.contentItem) p = p.parent
        if (!p) return
        var top = it.mapToItem(k.flick.contentItem, 0, 0).y
        var bottom = top + Math.max(it.height, 1)
        var maxY = Math.max(0, k.flick.contentHeight - k.flick.height)
        if (top < k.flick.contentY + 8) k.flick.contentY = Math.max(0, top - 24)
        else if (bottom > k.flick.contentY + k.flick.height - 8) k.flick.contentY = Math.min(maxY, bottom - k.flick.height + 24)
    }
    Connections {
        target: k.flick.Window.window
        ignoreUnknownSignals: true
        function onActiveFocusItemChanged() { Qt.callLater(k.bringIn); again.restart() }
    }
    // Once more after the page has laid itself out again (a box that just
    // opened can push the focused item down).
    Timer { id: again; interval: 50; onTriggered: k.bringIn() }
}
