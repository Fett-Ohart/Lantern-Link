// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Your PCs: everything paired, what each one sends and receives, and the
// lock. The page most people live on.
import QtQuick
import LanternLink

Page {
    id: pg
    property var link
    property bool windows: false
    signal rename()
    signal addPc()
    title: "Your PCs"
    sub: "Send sound, video and files between your PCs. You pair each PC once with a code."

    Flow {
        width: pg.contentW; spacing: 18
        Toggle { id: homeToggle; objectName: "pcs:home"; label: "Link with my PCs at home"; checked: pg.link ? pg.link.homeOn : false; onToggled: (on) => pg.link.setHome(on) }
        Row {
            spacing: 10
            Txt { objectName: "pcs:thispc"; text: "This PC: " + Theme.pcName(pg.link ? pg.link.name : ""); anchors.verticalCenter: parent.verticalCenter; color: pg.t.dim; width: Math.max(0, Math.min(naturalWidth, pg.contentW - 130)); elide: Text.ElideRight }
            PillButton { objectName: "pcs:rename"; text: "Rename"; height: 32; onClicked: pg.rename() }
        }
    }

    // Only when something stops Link working: what, and what to do.
    Note { objectName: "pcs:trouble"; width: pg.contentW; tone: "warn"; icon: "warn"; text: pg.link && pg.link.trouble ? pg.link.trouble : ""; visible: text !== "" }
    // The key file is damaged: a new key is the way out, and it always asks
    // first, because every pairing goes with the old one.
    readonly property bool keyDamaged: pg.link ? pg.link.keyDamaged === true : false
    onKeyDamagedChanged: if (!keyDamaged) keyAsk.open = false
    Row {
        visible: pg.keyDamaged && !keyAsk.open
        spacing: 10
        PillButton { objectName: "pcs:newkey"; text: "Make a new key"; onClicked: { keyAsk.open = true; Qt.callLater(keyNo.forceActiveFocus) } }
        Info { name: "newkey"; anchors.verticalCenter: parent.verticalCenter; text: "Each PC has its own secret key, made the first time Lantern Link starts. Your other PCs know this PC by it, and it locks the sound between you." }
    }
    Card {
        id: keyAsk
        property bool open: false
        objectName: "pcs:newkey:ask"
        visible: pg.keyDamaged && open
        width: pg.contentW
        Column {
            width: parent.width; spacing: 12
            Txt { text: "Make a new key?"; font.pixelSize: 16; font.weight: Font.Bold }
            Note { width: parent.width; text: "Your paired PCs won't know this PC any more. This list is cleared, and you pair each one again with a six-digit code. On those PCs, remove the old entry for this PC." }
            Flow {
                width: parent.width; spacing: 10
                PillButton { objectName: "pcs:newkey:yes"; text: "Make a new key"; primary: true; onClicked: { if (pg.link.newKey()) Qt.callLater(pg.focusAfterRemove); keyAsk.open = false } }
                PillButton { id: keyNo; objectName: "pcs:newkey:no"; text: "Not now"; onClicked: keyAsk.open = false }
            }
        }
    }
    Note {
        objectName: "pcs:nosound"; width: pg.contentW; tone: "warn"; icon: "warn"
        visible: pg.link ? pg.link.soundWorks === false : false
        text: (pg.windows ? "Lantern Link can't reach this PC's sound, so no sound can move."
                          : "Lantern Link can't reach this PC's sound system (PipeWire), so no sound can move.")
              + (pg.link && pg.link.peers.length > 0 ? " Your PCs stay paired." : "")
    }

    // One card per paired PC. The list is updated in place, so a change to one
    // PC doesn't rebuild the cards (keyboard focus and an open "Remove?" stay).
    ListModel { id: ids }
    function syncIds() {
        var want = pg.link ? pg.link.peers.map(function (p) { return p.id }) : []
        for (var i = ids.count - 1; i >= 0; i--) if (want.indexOf(ids.get(i).pid) < 0) ids.remove(i)
        for (var j = 0; j < want.length; j++) {
            var at = -1
            for (var k = 0; k < ids.count; k++) if (ids.get(k).pid === want[j]) { at = k; break }
            if (at < 0) ids.insert(j, { pid: want[j] })
            else if (at !== j) ids.move(at, j, 1)
        }
    }
    Connections { target: pg.link; function onRevisionChanged() { pg.syncIds() } function onPeersChanged() { pg.syncIds() } }
    onLinkChanged: syncIds()
    // After a PC is removed, keep focus on the page: "Add a PC" when none are
    // left, otherwise the first control at the top.
    function focusAfterRemove() {
        if (!visible) return
        if (addBtn.visible) addBtn.forceActiveFocus(); else homeToggle.forceActiveFocus()
    }
    Component.onCompleted: syncIds()
    // The card with files that wait for an answer, into view.
    function showAsking() {
        for (var i = 0; i < cards.count; i++) {
            var c = cards.itemAt(i)
            if (!c || !c.peer.files || !c.peer.files.into || c.peer.files.into.state !== "asking") continue
            var top = c.mapToItem(pg.contentItem, 0, 0).y
            pg.contentY = Math.max(0, Math.min(top - 24, pg.contentHeight - pg.height))
            return
        }
    }
    Repeater {
        id: cards
        model: ids
        PeerCard {
            required property string pid
            width: pg.contentW; link: pg.link; windows: pg.windows
            peer: pg.link ? (pg.link.revision, pg.link.peer(pid) || ({})) : ({})
            onRemoved: Qt.callLater(pg.focusAfterRemove)
        }
    }

    Card {
        visible: pg.link ? pg.link.peers.length === 0 : false
        width: pg.contentW
        Column {
            width: parent.width; spacing: 12
            Txt { text: "No PCs paired yet"; font.pixelSize: 16; font.weight: Font.Bold }
            Note { width: parent.width; text: "Open Lantern Link on your other PC (or turn on Link in Lantern Audio there), then pair the two with a six-digit code." }
            PillButton { id: addBtn; objectName: "pcs:add"; text: "Add a PC"; primary: true; icon: "add"; onClicked: pg.addPc() }
        }
    }

    Column {
        width: pg.contentW; spacing: 8
        Toggle {
            objectName: "pcs:lock"
            label: "Lock the sound (recommended)"
            checked: pg.link ? pg.link.lockOn : true
            helpName: "lock"
            help: "Locked sound can only be heard by the PCs you paired with. Leave it on unless you're asked to turn it off to find a problem."
            onToggled: (on) => pg.link.setLock(on)
        }
        Note {
            objectName: "pcs:locknote"
            width: Math.min(640, pg.contentW)
            tone: pg.link && !pg.link.lockOn ? "warn" : "plain"
            text: pg.link && !pg.link.lockOn
                  ? "Sound to a PC at home goes unlocked once that PC turns this off too. Pairing and keys are still locked, and sound over the internet is always locked, and so is all video. Turn this back on when you're done."
                  : "Only the PCs you paired with can hear the sound. Pairing and keys are always locked."
        }
    }
}
