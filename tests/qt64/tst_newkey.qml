// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// "Make a new key": only offered for a damaged key, and it always asks first.
import QtQuick
import QtTest
import LanternLink
import "Helpers.js" as H
TestCase {
    name: "newkey"
    when: windowShown
    Component { id: wc; SimWindow { trayWanted: false } }
    function test_a_new_key_asks_first() {
        var w = createTemporaryObject(wc, null, { plat: "linux", width: 760, height: 520 })
        w.show(); wait(100)
        var at = (name) => H.find(w.contentItem, name)
        var before = w.link.peers.length
        verify(before > 0)
        verify(!at("pcs:newkey").visible)
        w.link.trouble = "This PC's secret key is damaged."; w.link.keyDamaged = true; wait(50)
        verify(at("pcs:newkey").visible)
        verify(!at("pcs:newkey:ask").visible)
        at("pcs:newkey").clicked(); wait(50)
        verify(at("pcs:newkey:ask").visible)
        verify(at("pcs:newkey:no").activeFocus, "the safe answer has the focus")
        compare(w.link.peers.length, before)
        at("pcs:newkey:no").clicked(); wait(50)
        verify(!at("pcs:newkey:ask").visible)
        compare(w.link.peers.length, before, "Not now changes nothing")
        at("pcs:newkey").clicked(); wait(30)
        at("pcs:newkey:yes").clicked(); wait(50)
        compare(w.link.peers.length, 0)
        verify(!w.link.keyDamaged)
        verify(!at("pcs:newkey").visible && !at("pcs:newkey:ask").visible)
        // Fixed some other way while the question is up: it goes.
        w.link.keyDamaged = true; at("pcs:newkey").clicked(); wait(30)
        w.link.keyDamaged = false; wait(30); w.link.keyDamaged = true; wait(30)
        verify(!at("pcs:newkey:ask").visible)
        w.close()
    }
}
