// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The first thing a new user sees: what Lantern Link does, a name for this
// PC, and two plain choices. Nothing is sent before "Get started".
import QtQuick
import QtQuick.Controls.Basic
import LanternLink

Flickable {
    id: pg
    property var link
    property bool windows: false
    property bool trayWorks: true
    signal done()
    KeepFocusVisible { id: keep; flick: pg }
    Keys.onPressed: (e) => keep.scrollKey(e)
    readonly property var t: Theme.c
    contentWidth: width; contentHeight: col.implicitHeight + 60
    clip: true; boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
    Column {
        id: col
        width: Math.min(620, pg.width - 64); x: (pg.width - width) / 2; y: 36; spacing: 18
        Image {
            source: "images/lantern-link-256.png"; width: 96; height: 96; smooth: true; mipmap: true
            anchors.horizontalCenter: parent.horizontalCenter
        }
        Txt { text: "Welcome to Lantern Link"; font.pixelSize: 30; font.weight: Font.ExtraBold; anchors.horizontalCenter: parent.horizontalCenter }
        Txt {
            width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap
            font.pixelSize: 15; color: pg.t.dim; lineHeight: 1.15
            text: "Send sound, video and files between your PCs, privately and with very little delay. It works with any sound: a game, music, a microphone or a whole PC. You can also show a screen, a window or a camera. No special gear needed."
        }
        Card {
            width: parent.width
            Column {
                width: parent.width; spacing: 16
                Row {
                    spacing: 10
                    Txt { text: "Name this PC"; font.pixelSize: 14; font.weight: Font.Bold; anchors.verticalCenter: parent.verticalCenter }
                    Info { name: "welcome-name"; text: "Your other PCs see this name, so you can tell them apart. Lantern Link never sends your computer's own name, because it can hold your real name."; anchors.verticalCenter: parent.verticalCenter }
                }
                Field {
                    id: nameField; objectName: "welcome:name"; width: parent.width
                    maximumLength: 40
                    Component.onCompleted: text = pg.link ? pg.link.name : ""   // kept up to date below, never while being typed in
                    placeholderText: "Lantern PC"; Accessible.name: "Name this PC"
                    // Only a name the person typed is saved; otherwise show the current one.
                    property bool edited: false
                    onTextEdited: edited = true
                    onEditingFinished: if (pg.link && !leftForAnotherApp()) { if (meantToSave() && edited) pg.link.rename(text.replace(/[\r\n\t\u0085\u2028\u2029]+/g, " ")); edited = false; text = pg.link.name }
                }
                Toggle { objectName: "welcome:home"; label: "Link with my PCs at home"; checked: pg.link ? pg.link.homeOn : true; onToggled: (on) => pg.link.setHome(on) }
                Toggle { objectName: "welcome:login"; label: (pg.windows ? "Start with Windows" : "Start when I log in") + (pg.trayWorks ? ", waiting quietly in the tray" : ""); checked: pg.link ? pg.link.startAtLogin : true; onToggled: (on) => pg.link.startAtLogin = on }
                Rectangle {
                    visible: pg.windows; width: parent.width; height: winNote.implicitHeight + 20; radius: 10; color: pg.t.well
                    Note { id: winNote; x: 12; y: 10; width: parent.width - 24; icon: "shield"; text: "Windows will ask once if Lantern Link may use your network. Tick \"Private networks\" (your home) only, then press Allow access." }
                }
            }
        }
        PillButton {
            objectName: "welcome:start"; text: "Get started"; primary: true; height: 44
            anchors.horizontalCenter: parent.horizontalCenter
            onClicked: { if (pg.link) { if (nameField.edited) pg.link.rename(nameField.text.replace(/[\r\n\t\u0085\u2028\u2029]+/g, " ")); pg.link.firstRun = false } pg.done() }
        }
        Txt { text: "Free and open source. Made for Lantern Audio, works on its own. Not made by or linked to Beacn."; font.pixelSize: 12; color: pg.t.dim; anchors.horizontalCenter: parent.horizontalCenter }
    }
    // A new name from elsewhere shows here, but never over a name being typed.
    onLinkChanged: nameField.text = link ? link.name : ""
    Connections {
        target: pg.link
        function onNameChanged() { if (!nameField.activeFocus) nameField.text = pg.link.name }
    }
}
