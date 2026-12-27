// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Add a PC: pick one found at home (or type its address). This PC then
// shows a six-digit code to type on the other PC. When another PC starts
// pairing instead, this page asks for the code it shows. The code never goes
// over the network.
import QtQuick
import LanternLink

Page {
    id: pg
    property var link
    signal finished()
    readonly property string step: link ? link.pairState : "idle"
    title: "Add a PC"
    // Used by "A PC in another home" after Connect: the code shows here.
    function showStep() { if (visible && step === "showing") cancelShow.forceActiveFocus() }
    // Another PC asked to pair: the code it shows is typed here.
    function focusIncoming() { if (visible && step === "code") { code.clear(); code.focusIt() } }
    // Keep keyboard focus on something useful when a step changes.
    function focusStart() {
        var first = foundRep.count > 0 ? foundRep.itemAt(0) : null
        if (first && first.pairButton && first.pairButton.visible) first.pairButton.forceActiveFocus()
        else addr.forceActiveFocus()
    }
    onStepChanged: {
        // Finished while another page showed: the new PC is on Your PCs, so
        // don't leave "Paired with" here for the next time this page opens.
        if (!visible) {
            if (step === "done") Qt.callLater(function() { if (!pg.visible && pg.step === "done") pg.link.cancelPair() })
            return
        }
        if (step === "done" || step === "failed") Qt.callLater(function() { if (pg.visible) nextBtn.forceActiveFocus() })
        // After Not now or Cancel, focus goes back to the start of the page
        // unless it is already somewhere that can be seen.
        else if (step === "idle") Qt.callLater(function() {
            var it = pg.Window.activeFocusItem
            if (pg.visible && (!it || !it.visible || it.objectName === "root")) pg.focusStart()
        })
    }
    // Leaving the page clears what's done: a finished or failed pairing, the
    // address and its error. A code still being typed keeps running.
    function syncFound() {
        var want = pg.link && pg.link.homeOn ? pg.link.found : []
        var keep = want.map(function (f) { return f.id })
        for (var i = foundIds.count - 1; i >= 0; i--) if (keep.indexOf(foundIds.get(i).fid) < 0) foundIds.remove(i)
        for (var j = 0; j < want.length; j++) {
            var at = -1
            for (var k = 0; k < foundIds.count; k++) if (foundIds.get(k).fid === want[j].id) { at = k; break }
            if (at < 0) foundIds.insert(j, { fid: String(want[j].id), fname: String(want[j].name) })
            else {
                if (at !== j) foundIds.move(at, j, 1)
                if (foundIds.get(j).fname !== String(want[j].name)) foundIds.setProperty(j, "fname", String(want[j].name))
            }
        }
    }
    Connections {
        target: pg.link
        ignoreUnknownSignals: true
        function onFoundChanged() { pg.syncFound() }
        function onRevisionChanged() { pg.syncFound() }
        function onHomeOnChanged() { pg.syncFound() }
    }
    onLinkChanged: syncFound()
    Component.onCompleted: syncFound()
    onVisibleChanged: if (!visible) {
        if (link && (step === "done" || step === "failed")) link.cancelPair()
        addr.text = ""; addrError.text = ""
    }
    sub: "Pair once with a six-digit code. After that, your PCs find each other by themselves."

    // This PC started pairing: show the code to type on the other PC.
    Card {
        objectName: "add:showing"
        visible: pg.step === "showing"
        width: pg.contentW
        Column {
            width: parent.width; spacing: 14
            readonly property bool reaching: !pg.link || pg.link.shownCode === ""
            Txt { text: "Pair with " + Theme.pcName(pg.link ? pg.link.pairWith : ""); font.pixelSize: 15; font.weight: Font.Bold; width: parent.width; wrapMode: Text.Wrap }
            Txt {
                objectName: "add:where"
                font.pixelSize: parent.reaching ? 14 : 22; font.weight: parent.reaching ? Font.Normal : Font.Bold
                text: parent.reaching ? "Reaching " + Theme.pcName(pg.link ? pg.link.pairWith : "") + ". Check that Lantern Link is open there, or turned on in Lantern Audio."
                                      : "Go to " + Theme.pcName(pg.link ? pg.link.pairWith : "") + " and type this code there:"
                color: parent.reaching ? pg.t.dim : pg.t.text; width: parent.width; wrapMode: Text.Wrap
            }
            Txt {
                objectName: "add:shown"
                visible: !parent.reaching
                readonly property string c: pg.link ? pg.link.shownCode : ""
                text: c.length === 6 ? c.substring(0, 3) + " " + c.substring(3) : c
                font.pixelSize: 40; font.weight: Font.ExtraBold; font.letterSpacing: 6; color: pg.t.accent
            }
            Note {
                width: parent.width
                visible: !parent.reaching
                text: "The code never travels over the network, so nobody else can listen in. Nothing is paired until it's typed there. It works for "
                      + (pg.link ? Theme.clock(pg.link.secondsLeft) : "5:00") + " more."
            }
            Note { objectName: "add:showerror"; width: parent.width; tone: "warn"; icon: "warn"; text: pg.link ? pg.link.pairError : ""; visible: text !== "" }
            PillButton { id: cancelShow; objectName: "add:cancel"; text: "Cancel"; onClicked: pg.link.cancelPair() }
        }
    }

    // Step 1: find
    Card {
        visible: pg.step === "idle"
        width: pg.contentW
        Column {
            width: parent.width; spacing: 14
            Txt { text: "PCs found at home"; font.pixelSize: 15; font.weight: Font.Bold }
            Note {
                objectName: "add:homeoff"
                visible: pg.link ? !pg.link.homeOn : false
                width: parent.width; tone: "warn"
                text: "Linking with your PCs at home is off, so Lantern Link isn't looking for them. Turn on \"Link with my PCs at home\" in Your PCs."
            }
            // Kept in step in place, so a PC appearing, leaving or being
            // renamed doesn't rebuild every row and lose keyboard focus.
            ListModel { id: foundIds }
            Repeater {
                id: foundRep
                model: foundIds
                Rectangle {
                    id: foundRow
                    required property string fid
                    required property string fname
                    readonly property var modelData: ({ id: fid, name: fname })
                    property alias pairButton: pairIt
                    width: parent.width; height: 62; radius: 12; color: pg.t.well
                    Row {
                        x: 14; spacing: 14; anchors.verticalCenter: parent.verticalCenter
                        Icon { name: "pcs"; width: 26; height: 26; color: pg.t.accent; anchors.verticalCenter: parent.verticalCenter }
                        Column {
                            anchors.verticalCenter: parent.verticalCenter; spacing: 2
                            width: foundRow.width - 14 - 26 - 14 - pairIt.width - 28
                            Txt { objectName: "add:foundname:" + modelData.id; text: Theme.pcName(modelData.name); font.pixelSize: 15; font.weight: Font.Bold; width: parent.width; elide: Text.ElideRight }
                            Txt { text: "Lantern Link is open on it · not paired yet"; font.pixelSize: 12; color: pg.t.dim }
                        }
                    }
                    PillButton {
                        id: pairIt
                        objectName: "add:pair:" + modelData.id
                        anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter
                        text: "Pair"; primary: true
                        about: Theme.pcName(modelData.name)
                        onClicked: { if (pg.link.startPair(modelData.id)) Qt.callLater(pg.showStep) }
                    }
                }
            }
            Note {
                width: parent.width
                visible: pg.link ? pg.link.homeOn : false
                text: (pg.link && pg.link.found.length === 0 ? "No other PCs found yet." : "Don't see it?")
                      + " Open Lantern Link on that PC (or turn on Link in Lantern Audio there) and check it's on the same home network. Or type its address on your home network:"
            }
            Row {
                spacing: 8
                Field { id: addr; objectName: "add:address"; width: 260; placeholderText: "for example 192.168.0.42"; Accessible.name: "Its address on your home network"; onAccepted: if (go.enabled) go.clicked() }
                PillButton {
                    id: go; objectName: "add:connect"; enabled: pg.link ? pg.link.homeOn : false; text: "Connect"; anchors.verticalCenter: parent.verticalCenter
                    onClicked: { addrError.text = pg.link.connectTo(addr.text, false); if (addrError.text === "") Qt.callLater(pg.showStep) }
                }
            }
            Note { id: addrError; objectName: "add:addresserror"; width: parent.width; tone: "warn"; visible: text !== "" }
        }
    }

    // Another PC asked to pair: type the code it shows.
    Card {
        objectName: "add:incoming"
        visible: pg.step === "code"
        width: pg.contentW
        Column {
            width: parent.width; spacing: 14
            Txt { text: (pg.link && pg.link.pairWith !== "the other PC" ? Theme.pcName(pg.link.pairWith) : "The other PC") + " wants to pair with this PC"; font.pixelSize: 15; font.weight: Font.Bold; width: parent.width; wrapMode: Text.Wrap }
            Txt { objectName: "add:here"; text: "Look at " + Theme.pcName(pg.link ? pg.link.pairWith : "") + " and type the code it shows here:"; font.pixelSize: 22; font.weight: Font.Bold; width: parent.width; wrapMode: Text.Wrap }
            CodeBoxes { id: code; onSubmitted: pairBtn.clicked() }
            Note {
                width: parent.width
                text: "If you didn't start pairing on that PC, press Not now. Type only the code Lantern Link shows on your other PC's own screen. It's good for one try and works for "
                      + (pg.link ? Theme.clock(pg.link.secondsLeft) : "5:00") + " more."
            }
            Note { objectName: "add:codeerror"; width: parent.width; tone: "warn"; icon: "warn"; text: pg.link ? pg.link.pairError : ""; visible: text !== "" }
            Row {
                spacing: 8
                PillButton { id: pairBtn; objectName: "add:submit"; text: "Pair"; primary: true; onClicked: { if (code.text === "") return; if (!pg.link.submitCode(code.text) && code.text.length === 6) code.clear() } }
                PillButton { id: notNow; objectName: "add:notnow"; text: "Not now"; onClicked: pg.link.cancelPair() }
            }
        }
    }

    // Step 3: paired, or the code stopped working
    Card {
        visible: pg.step === "done" || pg.step === "failed"
        width: pg.contentW
        Column {
            width: parent.width; spacing: 12
            Row {
                spacing: 12
                Icon { name: pg.step === "done" ? "ok" : "warn"; width: 32; height: 32; color: pg.step === "done" ? pg.t.ok : pg.t.warn; anchors.verticalCenter: parent.verticalCenter }
                Txt {
                    objectName: "add:result"
                    text: pg.step === "done" ? "Paired with " + Theme.pcName(pg.link ? pg.link.pairWith : "") : "Not paired"
                    width: Math.max(0, Math.min(naturalWidth, pg.contentW - 100)); wrapMode: Text.Wrap
                    font.pixelSize: 20; font.weight: Font.ExtraBold; anchors.verticalCenter: parent.verticalCenter
                }
            }
            Note {
                width: Math.min(560, parent.width)
                text: pg.step === "done" ? "Next time, just turn both PCs on. They remember each other and connect by themselves, with no code. Now pick what to send."
                                         : (pg.link ? pg.link.pairError : "")
            }
            PillButton {
                id: nextBtn
                objectName: "add:next"
                text: pg.step === "done" ? "Choose what to send" : "Start again"; primary: true
                onClicked: { var ok = pg.step === "done"; pg.link.cancelPair(); if (ok) pg.finished(); else Qt.callLater(pg.focusStart) }
            }
        }
    }
}
