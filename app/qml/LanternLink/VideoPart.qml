// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The video part of a paired PC's card: watch what that PC shows, and pick
// something here to show it. Nothing is sent until Start showing is pressed
// here and Watch is pressed there.
import QtQuick
import LanternLink

Column {
    id: v
    property var link
    property var peer: ({})
    property int labelW: 84
    property real roomW: 600
    readonly property var t: Theme.c
    readonly property var video: peer.video || ({})
    readonly property string pid: peer.id || ""
    readonly property string pcName: Theme.pcName(peer.name)
    readonly property string out: video.out || ""
    readonly property string offered: video.offered || ""
    // What's being set up: "", "screen", "window" or "camera".
    property string kind: ""
    property string thing: ""
    property var things: null
    readonly property real inX: labelW + 8
    readonly property bool ready: things !== null && things.ready === true
    readonly property bool asks: ready && (kind === "screen" ? things.asksScreen === true : (kind === "window" ? things.asksWindow === true : false))
    readonly property var choices: !ready ? [] : (kind === "screen" ? things.screens : (kind === "window" ? things.windows : (kind === "camera" ? things.cameras : [])))
    spacing: 12

    function what(k, mine) {
        var w = k === "camera" ? "camera" : "screen"
        return k === "window" ? "a window" : (mine ? "your " : "its ") + w
    }
    function look() {
        if (!link || kind === "") return
        var got = link.videoThings()
        if (got && JSON.stringify(got) !== JSON.stringify(things)) things = got
        keepThing()
    }
    // Keep the entry that was picked while the list changes around it.
    function keepThing() {
        for (var i = 0; i < choices.length; i++) if (choices[i].id === thing) return
        thing = choices.length > 0 ? choices[0].id : ""
    }
    function chosenAt() {
        for (var i = 0; i < choices.length; i++) if (choices[i].id === thing) return i
        return 0
    }
    function setUp(k) { kind = k; thing = ""; problem = ""; look() }
    property string problem: ""
    function begin() {
        problem = link.videoStart(pid, kind, asks ? "" : thing)
        if (problem === "") kind = ""
    }
    function quality(rows, rate, sharp) { link.videoQuality(pid, rows, rate, sharp) }
    onVisibleChanged: if (!visible) kind = ""
    Timer { interval: 1000; repeat: true; triggeredOnStart: true; running: v.kind !== "" && v.visible; onTriggered: v.look() }

    // ---- What the other PC shows ----------------------------------------
    Column {
        visible: v.offered !== ""
        width: v.roomW; spacing: 8
        Flow {
            width: parent.width; spacing: 8
            Txt { width: v.labelW; height: 36; verticalAlignment: Text.AlignVCenter; text: "Video"; color: v.t.dim }
            Txt {
                objectName: "video:" + v.pid + ":offer"
                height: 36; verticalAlignment: Text.AlignVCenter; elide: Text.ElideRight
                width: Math.max(0, Math.min(naturalWidth + 4, v.roomW - v.inX))
                text: v.pcName + " is showing " + v.what(v.offered, false)
            }
            PillButton { objectName: "video:" + v.pid + ":watch"; about: v.pcName; visible: v.video.watching !== true; icon: "eye"; text: "Watch"; primary: true; onClicked: v.link.videoWatch(v.pid, true) }
            PillButton { objectName: "video:" + v.pid + ":unwatch"; about: v.pcName; visible: v.video.watching === true; icon: "eye-off"; text: "Stop watching"; onClicked: v.link.videoWatch(v.pid, false) }
        }
        Note {
            objectName: "video:" + v.pid + ":camera"
            visible: v.video.camera === true
            x: v.inX; width: Math.min(600, v.roomW - x); exact: true
            text: "For OBS, add a PipeWire video capture source and pick \"Lantern Link: video from " + v.pcName + "\"."
        }
    }

    // ---- What this PC shows ----------------------------------------------
    Flow {
        visible: v.video.can === true && v.out === ""
        width: v.roomW; spacing: 8
        Txt { width: v.labelW; height: 36; verticalAlignment: Text.AlignVCenter; text: v.offered !== "" ? "" : "Video"; color: v.t.dim }
        Choice {
            name: "video:" + v.pid
            about: v.pcName
            maxWidth: v.roomW - v.labelW - 80
            options: [["screen", "Show a screen"], ["window", "Show a window"], ["camera", "Show a camera"]]
            value: v.kind
            onPicked: (k) => v.setUp(v.kind === k ? "" : k)
        }
        Info { name: "video"; height: 36; text: "Lets someone at " + v.pcName + " see a screen, one window or a camera of this PC, beside the sound. Nothing is sent until you press Start showing here and Watch is pressed there. It goes straight to that PC, always locked." }
    }
    Txt {
        objectName: "video:" + v.pid + ":cant"
        visible: v.peer.online === true && v.peer.paused !== true && v.video.can === false
        x: v.inX; width: Math.min(600, v.roomW - x)
        wrapMode: Text.WordWrap; font.pixelSize: 12; color: v.t.dim
        text: "To show video to " + v.pcName + ", update Lantern Link there."
    }
    Note {
        objectName: "video:" + v.pid + ":note"
        visible: text !== "" && v.out === ""
        x: v.inX; width: Math.min(600, v.roomW - x); tone: "warn"; icon: "warn"
        text: v.problem !== "" ? v.problem : (v.video.note || "")
    }

    // Setting it up
    Column {
        objectName: "video:" + v.pid + ":setup"
        visible: v.kind !== "" && v.out === "" && v.video.can === true
        x: v.inX; width: v.roomW - x; spacing: 12
        Pick {
            objectName: "video:" + v.pid + ":thing"
            visible: !v.asks && v.choices.length > 0
            width: Math.min(420, parent.width)
            label: v.kind === "camera" ? "Camera" : (v.kind === "window" ? "Window" : "Screen")
            Accessible.description: v.pcName
            model: v.choices.map(function (c) { return c.label }); chosen: v.chosenAt()
            onActivated: (i) => { v.thing = v.choices[i].id }
        }
        Note {
            objectName: "video:" + v.pid + ":about"
            width: Math.min(600, parent.width)
            text: !v.ready ? "Looking for what can be shown..."
                : v.asks ? "When you press Start showing, your desktop asks which " + v.kind + " to share."
                : v.choices.length === 0 ? (v.kind === "camera" ? "No camera was found. Plug one in and it shows up here."
                                            : (v.kind === "window" ? "No open window was found. Open one and it shows up here." : "This PC's screens can't be read."))
                : v.kind === "window" ? "Only that window is shown, even when another one covers it."
                : v.kind === "screen" ? "Everything on that screen can be seen there, private messages too, until you stop."
                : "The picture from that camera can be seen there until you stop."
        }
    }

    Row {
        visible: v.kind !== "" && v.out === "" && v.video.can === true
        x: v.inX; spacing: 8
        PillButton { objectName: "video:" + v.pid + ":start"; about: v.pcName; icon: "play"; text: "Start showing"; primary: true; enabled: v.asks || v.thing !== ""; onClicked: v.begin() }
        PillButton { objectName: "video:" + v.pid + ":never"; about: v.pcName; text: "Never mind"; onClicked: v.setUp("") }
    }

    // While it's on
    Flow {
        objectName: "video:" + v.pid + ":showing"
        visible: v.out !== ""
        width: v.roomW; spacing: 8
        Txt { width: v.labelW; height: 36; verticalAlignment: Text.AlignVCenter; text: v.offered !== "" ? "" : "Video"; color: v.t.dim }
        Item { width: 10; height: 36; Rectangle { width: 10; height: 10; radius: 5; color: v.t.danger; anchors.verticalCenter: parent.verticalCenter } }
        Txt {
            objectName: "video:" + v.pid + ":state"
            height: 36; verticalAlignment: Text.AlignVCenter; elide: Text.ElideRight
            width: Math.max(0, Math.min(naturalWidth + 4, v.roomW - v.inX - 18))
            text: (v.out === "opening" ? "Starting to show " : "Showing ") + v.what(v.video.what, true)
                  + (v.out === "waiting" ? " · nobody has pressed Watch there yet"
                     : (v.out === "on" && v.video.w > 0 ? " · " + v.video.w + " x " + v.video.h + ", " + v.video.fps + " a second" + (v.video.card === true ? " · by the graphics card" : "") : ""))
        }
        PillButton { objectName: "video:" + v.pid + ":stop"; about: v.pcName; icon: "eye-off"; text: "Stop showing"; onClicked: v.link.videoStop(v.pid) }
    }
    Txt {
        objectName: "video:" + v.pid + ":less"
        visible: v.out === "on" && v.video.less === true
        x: v.inX; width: Math.min(600, v.roomW - x)
        wrapMode: Text.WordWrap; font.pixelSize: 12; color: v.t.dim
        text: "Made smaller or slower for now, so it keeps up with the network and this PC."
    }

    // How it should look: before and while it's shown
    Column {
        visible: v.video.can === true && (v.out !== "" || v.kind !== "")
        x: v.inX; width: v.roomW - x; spacing: 8
        Row {
            spacing: 8
            Txt { width: 64; text: "Best for"; color: v.t.dim; anchors.verticalCenter: parent.verticalCenter }
            Choice {
                name: "videofor:" + v.pid; about: v.pcName
                maxWidth: v.roomW - v.inX - 110
                options: [["motion", "Games and video"], ["sharp", "Text and desktop"]]
                value: v.video.sharp === true ? "sharp" : "motion"
                onPicked: (k) => v.quality(v.video.rows, v.video.rate, k === "sharp")
            }
            Info { name: "videofor"; anchors.verticalCenter: parent.verticalCenter; text: "When the network is slow, Games and video keeps the movement smooth and lets the picture get softer. Text and desktop keeps small letters sharp and lets it move less smoothly." }
        }
        Row {
            spacing: 8
            Txt { width: 64; text: "Size"; color: v.t.dim; anchors.verticalCenter: parent.verticalCenter }
            Choice {
                name: "videosize:" + v.pid; about: v.pcName
                maxWidth: v.roomW - v.inX - 110
                options: [["720", "720p"], ["1080", "1080p"], ["1440", "1440p"], ["2160", "4K"]]
                value: String(v.video.rows || 1080)
                onPicked: (k) => v.quality(Number(k), v.video.rate, v.video.sharp === true)
            }
            Info { name: "videosize"; anchors.verticalCenter: parent.verticalCenter; text: "The largest picture to send. 1080p suits most PCs. Larger ones look sharper but work both PCs and the network harder. Lantern Link makes it smaller by itself when it has to." }
        }
        Row {
            spacing: 8
            Txt { width: 64; text: "Speed"; color: v.t.dim; anchors.verticalCenter: parent.verticalCenter }
            Choice {
                name: "videorate:" + v.pid; about: v.pcName
                maxWidth: v.roomW - v.inX - 110
                options: [["30", "30 a second"], ["60", "60 a second"]]
                value: String(v.video.rate || 60)
                onPicked: (k) => v.quality(v.video.rows, Number(k), v.video.sharp === true)
            }
            Info { name: "videorate"; anchors.verticalCenter: parent.verticalCenter; text: "How many pictures are sent each second. 60 moves more smoothly, 30 is easier on both PCs." }
        }
    }
}
