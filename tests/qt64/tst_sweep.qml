// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Every page, style, size and system, on the Qt the app is built with
// (run by tests/ui/test_qt64.py; any QML warning fails it).
import QtQuick
import QtTest
import LanternLink
import "Helpers.js" as H
TestCase {
    name: "sweep"
    when: windowShown
    Component { id: wc; SimWindow { trayWanted: false } }
    function states(w, link) {
        for (var p = 0; p < 4; p++) { w.page = p; wait(30) }
        w.page = 1
        link.startPair("f1"); wait(40); link.simOtherTyped(false); wait(30); link.simOtherTyped(true); wait(40)
        link.cancelPair(); wait(30)
        link.simIncoming("Living room PC"); wait(40); link.submitCode("000000"); wait(30); link.submitCode("000000"); wait(30); link.submitCode("000000"); wait(40)
        link.cancelPair(); wait(30)
        w.page = 2; link.setAway(true); wait(40)
        var rs = ["checking", "open", "refused", "shared"]
        for (var i = 0; i < rs.length; i++) { link.routerState = rs[i]; wait(30) }
        link.connectTo("203.0.113.24", true); wait(40); link.cancelPair(); wait(20)
        link.setAway(false); link.setHome(false); wait(40); w.page = 0; wait(40); w.page = 1; wait(40); link.setHome(true); wait(30)
        w.page = 0
        link.setSource("p1", "mic"); wait(30); link.setSource("p1", "lantern"); wait(30); link.setSource("p1", "apps"); wait(30)
        link.setMode("p1", "receive"); wait(30); link.setMode("p1", "off"); wait(30); link.setMode("p1", "both"); wait(30)
        link.setPaused("p1", true); wait(30); link.setPaused("p1", false); wait(30)
        var kinds = ["screen", "window", "camera"]
        for (var k = 0; k < kinds.length; k++) {
            H.find(w.contentItem, "choice:video:p1:" + kinds[k]).parent.picked(kinds[k]); wait(30)
            H.find(w.contentItem, "video:p1:start").clicked(); wait(30)
            link.simWatched("p1", true); wait(30); link.simOffer("p1", kinds[k]); wait(20)
            link.videoWatch("p1", true); wait(60); link.simOffer("p1", ""); wait(30); link.videoStop("p1"); wait(20)
        }
        link.setLock(false); wait(30); link.setLock(true)
        w.page = 3; wait(30)
        H.find(w.contentItem, "settings:report").clicked(); wait(60); H.find(w.contentItem, "settings:report").clicked()
        link.ownTitleBar = false; wait(60); link.ownTitleBar = true; wait(60)
        link.firstRun = true; wait(60); link.firstRun = false; wait(60)
    }
    function test_sweep() {
        var names = ["Desk PC", "A very long name for a PC in the living room!!", "מחשב סלון", ""]
        var styles = ["midnight", "ember", "daylight", "console"]
        var sizes = [[1200, 780], [760, 520]]
        for (var plat = 0; plat < 2; plat++)
        for (var s = 0; s < styles.length; s++)
        for (var z = 0; z < sizes.length; z++) {
            var w = createTemporaryObject(wc, null, { plat: plat ? "windows" : "linux", width: sizes[z][0], height: sizes[z][1] })
            w.show(); wait(100)
            Theme.name = styles[s]
            w.link.rename(names[(s + z) % names.length])
            states(w, w.link)
            w.close(); w.destroy(); wait(30)
        }
        Theme.name = "midnight"
    }
}
