// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The files part of a paired PC's card: send files to it, or (`incoming`, at
// the top of the card) say yes or no to files from it. All the words about a transfer come from the core, so
// every Link says the same.
import QtQuick
import LanternLink

Column {
    id: f
    property var link
    property var peer: ({})
    property bool incoming: false
    property int labelW: 84
    property real roomW: 600
    readonly property var t: Theme.c
    readonly property var files: peer.files || ({})
    readonly property string pid: peer.id || ""
    readonly property string pcName: Theme.pcName(peer.name)
    readonly property real inX: labelW + 8
    readonly property bool sendingNow: !!files.out && ["looking", "asking", "going"].indexOf(files.out.state) >= 0
    // The card just moved, because files came, went or ended: a second press
    // meant for a button that went would hit another one, so for a moment
    // none on the card count.
    readonly property bool settling: settle.running
    Timer { id: settle; interval: 700 }
    // Files can go to it now.
    readonly property bool ready: files.can === true && !sendingNow
    readonly property bool there: incoming ? !!files.into : peer.files !== undefined && (peer.online === true || !!files.out)
    property string problem: ""
    // What went wrong stays to be read a while when the rest has gone.
    readonly property bool some: there || problem !== ""
    onProblemChanged: if (gone.running) gone.restart()
    Timer { id: gone; interval: 15000; running: f.problem !== "" && !f.there; onTriggered: f.problem = "" }
    spacing: 12
    onVisibleChanged: if (!visible) problem = ""

    function send(urls) {
        var list = []
        for (var i = 0; i < urls.length; i++) list.push(String(urls[i]))
        if (list.length === 0) return
        problem = link.filesSend(pid, list)
    }

    function saveIn(batch, folder) { problem = link.filesAnswer(pid, batch, true, folder) ? "" : "That question isn't there any more." }

    // One direction: what it's about, how far it is, and its two buttons.
    component Way: Column {
        id: way
        property var side: null
        property string name: ""        // "in" or "out"
        property string label: ""
        property bool mine: false       // these are files from the other PC
        readonly property var s: side || ({})
        readonly property bool asks: mine && s.state === "asking"
        readonly property bool runs: s.state === "looking" || s.state === "asking" || s.state === "going"
        // A press meant for what was here a moment ago does nothing.
        property bool fresh: false
        readonly property string key: (s.batch || "") + ":" + (s.state || "") + (s.hidden === true ? ":hidden" : "")
        property string was: ":"
        onKeyChanged: {
            if (key === was) return
            was = key
            fresh = true; freshTimer.restart()
            settle.restart()
            // They've arrived: "already on their way" is over too.
            if (name === "out" && s.state && !runs) f.problem = ""
        }
        Timer { id: freshTimer; interval: 400; onTriggered: way.fresh = false }
        visible: side !== null && side !== undefined
        width: f.roomW; spacing: 8

        Row {
            width: parent.width; spacing: 8
            Txt { width: f.labelW; text: way.label; color: f.t.dim }
            Column {
                width: Math.min(600, f.roomW - f.inX); spacing: 4
                Txt {
                    objectName: "files:" + f.pid + ":" + way.name + ":title"
                    width: parent.width; wrapMode: Text.Wrap
                    font.weight: way.asks ? Font.Bold : Font.Normal
                    font.capitalization: Font.MixedCase   // it holds a file's name
                    color: way.s.state === "done" ? f.t.ok : (way.s.state === "failed" || way.s.state === "no" ? f.t.warn : f.t.text)
                    text: way.s.title || ""
                }
                Txt {
                    objectName: "files:" + f.pid + ":" + way.name + ":detail"
                    visible: text !== ""
                    width: parent.width; wrapMode: Text.Wrap; font.pixelSize: 12; color: f.t.dim
                    font.capitalization: Font.MixedCase
                    text: way.s.detail || ""
                }
                Rectangle {
                    objectName: "files:" + f.pid + ":" + way.name + ":bar"
                    visible: way.s.state === "going"
                    width: Math.min(420, parent.width); height: 8; radius: 4
                    color: f.t.track
                    Accessible.role: Accessible.ProgressBar
                    Accessible.name: (way.s.title || "") + ", " + Math.floor((way.s.part || 0) * 100) + "%"
                    Rectangle { width: Math.max(8, parent.width * (way.s.part || 0)); height: 8; radius: 4; color: f.t.accent }
                }
                Txt {
                    objectName: "files:" + f.pid + ":" + way.name + ":where"
                    visible: way.asks
                    width: parent.width; wrapMode: Text.WordWrap; font.pixelSize: 12; color: f.t.dim
                    text: "Only save files you expect. They go into " + (f.link.filesWhere || "your Downloads") + "."
                }
            }
        }
        // Just picked: it can be the place for all that come later too.
        Toggle {
            x: f.inX
            objectName: "files:" + f.pid + ":" + way.name + ":always"
            visible: way.mine && way.s.picked === true
            label: "Always put them there"
            checked: way.s.always === true
            onToggled: (on) => { f.problem = f.link.filesAlways(f.pid, on) ? "" : "That folder can't be kept. Pick another one in Settings." }
        }
        Flow {
            x: f.inX; width: f.roomW - f.inX; spacing: 8
            PillButton {
                visible: way.asks || way.s.saved === true
                objectName: "files:" + f.pid + ":" + way.name + ":yes"; about: f.pcName
                primary: way.asks
                text: way.asks ? "Save" : "Show in folder"
                onClicked: {
                    if (way.fresh) return
                    if (!way.asks) { f.problem = f.link.filesShow(f.pid) ? "" : "The folder couldn't be opened. Look in " + (way.s.where || "your Downloads") + "."; return }
                    if (activeFocus) no.forceActiveFocus()
                    if (!f.link.filesAnswer(f.pid, way.s.batch, true)) f.problem = "That question isn't there any more."
                }
            }
            PillButton {
                visible: way.asks
                objectName: "files:" + f.pid + ":" + way.name + ":elsewhere"; about: f.pcName
                text: "Save somewhere else..."
                onClicked: if (!way.fresh) { f.problem = ""; f.link.filesPickFolder(f.pid, way.s.batch) }
            }
            PillButton {
                id: no
                objectName: "files:" + f.pid + ":" + way.name + ":no"; about: f.pcName
                text: way.asks ? "No thanks" : (way.runs ? "Stop" : "OK")
                onClicked: {
                    if (way.fresh) return
                    f.problem = ""
                    var leaves = activeFocus && !(way.runs && !way.asks)
                    if (way.asks) f.link.filesAnswer(f.pid, way.s.batch, false)
                    else f.link.filesStop(f.pid, way.name)
                    if (leaves && sendBtn.visible) sendBtn.forceActiveFocus()
                }
            }
            // Last, so nothing moves when it goes.
            PillButton {
                visible: way.s.hidden === true
                objectName: "files:" + f.pid + ":" + way.name + ":reveal"; about: f.pcName
                text: way.asks ? "Show" : "Show name"
                onClicked: { if (way.fresh) return; if (activeFocus) no.forceActiveFocus(); f.link.filesReveal(f.pid, way.s.batch) }
            }
        }
    }

    Way { side: f.incoming ? (f.files.into || null) : (f.files.out || null); name: f.incoming ? "in" : "out"; mine: f.incoming; label: "Files" }

    Flow {
        visible: f.ready && !f.incoming
        width: f.roomW; spacing: 8
        Txt { width: f.labelW; height: 36; verticalAlignment: Text.AlignVCenter; text: f.files.out ? "" : "Files"; color: f.t.dim }
        PillButton { id: sendBtn; objectName: "files:" + f.pid + (f.incoming ? ":in" : "") + ":send"; about: f.pcName; text: "Send files..."; onClicked: { f.problem = ""; f.link.filesPick(f.pid) } }
        Txt { objectName: "files:" + f.pid + (f.incoming ? ":in" : "") + ":drop"; height: 36; verticalAlignment: Text.AlignVCenter; font.pixelSize: 12; color: f.t.dim; text: "or drop them on this card" }
        Info { name: "files"; height: 36; text: "Sends files of any size straight to " + f.pcName + ", always locked. The names and sizes go first, for the question there. The files themselves are only sent once someone there presses Save. Sound and video go first, so a big file waits a little for them. To send a folder, pack it into a .zip file." }
    }
    Txt {
        objectName: "files:" + f.pid + (f.incoming ? ":in" : "") + ":cant"
        visible: !f.incoming && f.peer.online === true && f.files.old === true
        x: f.inX; width: Math.min(600, f.roomW - x)
        wrapMode: Text.WordWrap; font.pixelSize: 12; color: f.t.dim
        text: "To send files to " + f.pcName + ", update Lantern Link or Lantern Audio there."
    }
    Note {
        objectName: "files:" + f.pid + (f.incoming ? ":in" : "") + ":problem"
        visible: text !== ""
        x: f.inX; width: Math.min(600, f.roomW - x); tone: "warn"; icon: "warn"
        text: f.problem
    }
}
