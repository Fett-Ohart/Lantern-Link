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
        // On the page's last control, show the rest of the page under it too
        // (a warning, the credits), which Tab can't reach.
        if (!inPage(it.nextItemInFocusChain(true))) k.flick.contentY = maxY
    }
    function inPage(it) {
        var p = it
        while (p && p !== k.flick.contentItem) p = p.parent
        return p !== null && p !== undefined
    }
    // Page Up, Page Down, Ctrl+Home and Ctrl+End scroll the page, for reading
    // what's between the controls without a mouse. The page's Keys handler
    // calls this; it gets the keys a control didn't use.
    function scrollKey(e) {
        var maxY = Math.max(0, k.flick.contentHeight - k.flick.height)
        var step = Math.max(40, k.flick.height - 60)
        var y = k.flick.contentY
        if (e.key === Qt.Key_PageDown) y += step
        else if (e.key === Qt.Key_PageUp) y -= step
        else if (e.key === Qt.Key_End && (e.modifiers & Qt.ControlModifier)) y = maxY
        else if (e.key === Qt.Key_Home && (e.modifiers & Qt.ControlModifier)) y = 0
        else return
        k.flick.contentY = Math.max(0, Math.min(maxY, y))
        e.accepted = true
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
