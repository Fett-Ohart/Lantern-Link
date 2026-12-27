// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// One paired PC: is it there, is the sound locked, and what this PC sends
// to it or plays from it.
import QtQuick
import LanternLink

Card {
    id: pc
    property var link
    property var peer: ({})
    property bool windows: false
    readonly property var t: Theme.c
    readonly property bool sending: peer.mode === "send" || peer.mode === "both"
    readonly property bool receiving: peer.mode === "receive" || peer.mode === "both"
    // It was there a moment ago and doesn't answer right now.
    readonly property bool quiet: peer.quiet === true
    readonly property string pid: peer.id || ""
    // "A Lantern Audio mix" is only offered while Lantern Audio runs here (Linux).
    readonly property bool lanternOffered: link ? (link.lanternAudioRunning && !windows) : false
    // "Apps you choose" needs Lantern Link's own sound device, which Windows
    // doesn't have yet (it needs a signed driver), so Windows doesn't offer it.
    readonly property bool appsOffered: !windows
    // What was picked stays picked while it isn't there: nothing is sent
    // then, and `sendNote` says why.
    readonly property real level: peer.level === undefined ? 1 : Number(peer.level)
    readonly property string source: peer.source || "all"
    readonly property bool lanternShown: lanternOffered || (source === "lantern" && !windows)
    // A "Remove?" left open closes when the page is left.
    onVisibleChanged: if (!visible) confirm.visible = false
    signal removed()
    readonly property int labelW: 84
    objectName: "peer:" + pid
    // Off because linking of its kind is switched off here, not because it's off.
    readonly property bool kindOff: link ? (peer.away ? !link.awayOn : !link.homeOn) : false

    // What was picked in the desktop's file window.
    Connections {
        target: pc.link; ignoreUnknownSignals: true
        function onFilesPicked(id, urls) { if (id === pc.pid) filesPart.send(urls) }
        function onFolderPicked(id, batch, folder) { if (id === pc.pid) filesIn.saveIn(batch, folder) }
    }
    // Files dropped anywhere on the card go to this PC.
    overlay: [
        MouseArea { objectName: "files:" + pc.pid + ":settling"; anchors.fill: parent; visible: filesPart.settling || filesIn.settling },
        DropArea {
            id: drop
            objectName: "files:" + pc.pid + ":droparea"
            anchors.fill: parent
            enabled: filesPart.visible && pc.peer.online === true && (pc.peer.files || ({})).can === true   // when some are on their way, it says so
            keys: ["text/uri-list"]
            onDropped: (d) => { if (d.hasUrls) { d.accept(Qt.CopyAction); filesPart.send(d.urls) } }
        },
        Rectangle {
            anchors.fill: parent; visible: drop.containsDrag; radius: pc.radius
            color: Theme.tint(pc.t.accent, 0.16); border.color: pc.t.accent; border.width: 2
            Rectangle {
                anchors.centerIn: parent; width: dropText.width + 32; height: 44; radius: 10; color: pc.t.accent
                Txt { id: dropText; anchors.centerIn: parent; font.pixelSize: 16; font.weight: Font.Bold; color: pc.t.onAccent; text: "Drop to send to " + Theme.pcName(pc.peer.name); width: Math.min(naturalWidth + 2, pc.width - 80); elide: Text.ElideRight }
            }
        }
    ]

    Column {
        width: parent.width; spacing: 14

        // Name, state and meters. The left part wraps onto a second line when
        // the name is long or the window is narrow.
        Item {
            width: parent.width; height: Math.max(30, headRow.height)
            Flow {
                id: headRow; spacing: 12
                width: parent.width - (meter.visible ? meter.width + 20 : 0)
                Icon { name: "pcs"; width: 26; height: 26; color: pc.peer.online ? pc.t.accent : pc.t.dim; opacity: pc.peer.online ? 1 : 0.7 }
                Txt {
                    objectName: "peer:" + pc.pid + ":name"
                    text: Theme.pcName(pc.peer.name); font.pixelSize: 16; font.weight: Font.Bold
                    height: 26; verticalAlignment: Text.AlignVCenter
                    width: Math.max(0, Math.min(naturalWidth, headRow.width - 38)); elide: Text.ElideRight
                }
                Txt {
                    objectName: "peer:" + pc.pid + ":state"
                    height: 26; verticalAlignment: Text.AlignVCenter; font.pixelSize: 13
                    width: Math.max(0, Math.min(naturalWidth, headRow.width)); elide: Text.ElideRight
                    color: pc.peer.online && !pc.peer.paused && !pc.quiet ? pc.t.ok : pc.t.dim
                    text: !pc.peer.online ? (pc.kindOff ? (pc.peer.away ? "Off · linking with a PC in another home is off"
                                                                      : "Off · linking with my PCs at home is off")
                                                        : pc.peer.mode === "off" ? "Not connected · switched off here"
                                                        : pc.peer.offThere === true ? "Not connected · closed or switched off on that PC"
                                                        : "Not on, or switched off there · reconnects by itself")
                          : pc.peer.paused ? "Paused"
                          : pc.quiet ? "Trying to reach it..."
                          : "● Connected"
                }
                Txt {
                    visible: pc.peer.online === true && !pc.peer.paused && !pc.quiet
                    height: 26; verticalAlignment: Text.AlignVCenter; font.pixelSize: 13; color: pc.t.dim
                    width: Math.max(0, Math.min(naturalWidth, headRow.width)); elide: Text.ElideRight
                    objectName: "peer:" + pc.pid + ":lock"
                    // Over the internet the sound is always locked.
                    // The backend says when it knows (both PCs must turn
                    // the lock off before sound goes unlocked).
                    text: (pc.peer.locked === true || pc.peer.locked === false
                           ? (pc.peer.locked ? "Locked" : "Not locked")
                           : (pc.link && (pc.link.lockOn || pc.peer.away === true) ? "Locked" : "Not locked"))
                          + (pc.peer.away === true ? " · over the internet" : "")
                          // The delay only while sound moves between them.
                          + (pc.peer.flowing === false ? "" : " · delay " + Math.round(Number(pc.peer.delayMs) || 0) + " ms")
                }
            }
            Meter {
                id: meter
                visible: pc.peer.online === true && !pc.peer.paused && pc.peer.mode !== "off"
                anchors.right: parent.right; y: 6
                width: Math.max(80, Math.min(200, parent.width / 4))
                levelL: pc.link ? (pc.link.levelTick, pc.link.level(pc.pid, 0)) : 0
                levelR: pc.link ? (pc.link.levelTick, pc.link.level(pc.pid, 1)) : 0
            }
        }

        // Files from it: a question has to be seen, so it's up here.
        FilesPart {
            id: filesIn
            incoming: true
            visible: some
            width: parent.width; roomW: pc.width - 40; labelW: pc.labelW
            link: pc.link; peer: pc.peer
        }

        // Lantern Audio and Lantern Link on one PC each pair by themselves,
        // and so does a PC that was set up again.
        Note {
            objectName: "peer:" + pc.pid + ":twin"
            visible: !pc.peer.online && !!pc.peer.twin
            width: Math.min(600, parent.width)
            text: "This looks like the same PC as " + Theme.pcName(pc.peer.twin) + ", paired another time. If you don't use this one any more, remove it here."
        }

        // Direction
        Row {
            // (Off ends the connection, so the choice has to stay to come back.)
            visible: pc.peer.online === true || (pc.peer.mode === "off" && !pc.kindOff)
            spacing: 8
            Txt { width: pc.labelW; text: "This PC"; color: pc.t.dim; anchors.verticalCenter: parent.verticalCenter }
            Choice {
                name: "mode:" + pc.pid
                about: Theme.pcName(pc.peer.name)
                maxWidth: pc.width - pc.labelW - 80
                options: [["send", "Sends to it"], ["receive", "Receives from it"], ["both", "Both"], ["off", "Off"]]
                value: pc.peer.mode || "off"
                onPicked: (v) => pc.link.setMode(pc.pid, v)
            }
            Info { name: "direction"; anchors.verticalCenter: parent.verticalCenter; text: "Pick whether this PC sends its sound to " + Theme.pcName(pc.peer.name) + ", plays the sound it sends, or both at once. Off ends the connection to that PC. It stays paired and doesn't come back by itself." }
        }
        // This PC sends, but the other one isn't set to play it.
        Txt {
            objectName: "peer:" + pc.pid + ":notplayed"
            visible: pc.peer.online === true && !pc.peer.paused && pc.peer.theyPlay === false
                     && (pc.peer.mode === "send" || pc.peer.mode === "both")
            x: pc.labelW + 8; width: pc.width - pc.labelW - 8 - 40
            wrapMode: Text.WordWrap; font.pixelSize: 12; color: pc.t.dim
            text: Theme.pcName(pc.peer.name) + " isn't playing this PC's sound right now. To hear it there, open Lantern Link on " + Theme.pcName(pc.peer.name) + " and set This PC to Receives from it or Both. Check it isn't paused there too."
        }

        // What to send
        Column {
            visible: pc.peer.online === true && pc.sending
            spacing: 10; width: parent.width
            Row {
                spacing: 8
                Txt { width: pc.labelW; text: "Send"; color: pc.t.dim; anchors.verticalCenter: parent.verticalCenter }
                Choice {
                    name: "source:" + pc.pid
                    about: Theme.pcName(pc.peer.name)
                    maxWidth: pc.width - pc.labelW - 80
                    options: [["all", "Everything you hear"]]
                             .concat(pc.appsOffered ? [["apps", "Apps you choose"]] : [])
                             .concat([["mic", "A microphone"]])
                             .concat(pc.lanternShown ? [["lantern", "A Lantern Audio mix"]] : [])
                    value: pc.source
                    onPicked: (v) => pc.link.setSource(pc.pid, v)
                }
                Info { name: "source"; anchors.verticalCenter: parent.verticalCenter; text: "Everything you hear sends all the sound that plays on this PC." + (pc.appsOffered ? " Apps you choose sends only the apps you point at Lantern Link." : "") + " A microphone sends one input, like a mic or a capture card." + (pc.lanternShown ? " A Lantern Audio mix sends one of Lantern Audio's mixes, like what your stream hears." : "") }
            }
            Note {
                x: pc.labelW + 8; width: Math.min(600, parent.width - x)
                exact: pc.source === "apps"   // holds a device name to find in other apps
                text: pc.source === "apps" ? "Lantern Link adds a sound device called \"Lantern Link: to " + Theme.pcName(pc.peer.name) + "\". Pick it as an app's sound output, and only that app is sent. Your PC may remember this for similar apps, so check in its sound settings which apps use it."
                    : pc.source === "mic" ? "Sends one input, such as a microphone or a capture card."
                    : pc.source === "lantern" ? (pc.lanternOffered ? "Shown because Lantern Audio is running on this PC. " : "") + "Pick one of its mixes to send."
                    : "Sends whatever plays on this PC's speakers or headphones."
            }
            // No sound is sent, and why.
            Note {
                visible: !!pc.peer.sendNote && !pc.peer.paused
                objectName: "sendNote:" + pc.pid
                x: pc.labelW + 8; width: Math.min(600, parent.width - x)
                tone: "warn"; text: pc.peer.sendNote || ""
            }
            Pick {
                visible: pc.source === "mic"; x: pc.labelW + 8
                hint: count > 0 ? "Pick a microphone" : "No microphones found"
                objectName: "mic:" + pc.pid; label: "Microphone"; Accessible.description: Theme.pcName(pc.peer.name)
                model: pc.link ? pc.link.mics : []; chosen: pc.peer.mic === undefined ? 0 : pc.peer.mic
                onActivated: (i) => pc.link.setMic(pc.pid, i)
            }
            Row {
                visible: pc.source === "lantern"; x: pc.labelW + 8; spacing: 8
                Choice {
                    name: "mix:" + pc.pid
                    about: Theme.pcName(pc.peer.name)
                    options: [["stream", "Stream mix"], ["personal", "Your mix"], ["chat", "Voice chat mix"]]
                    value: pc.peer.mix || "stream"
                    onPicked: (v) => pc.link.setMix(pc.pid, v)
                }
                Info { name: "mix"; anchors.verticalCenter: parent.verticalCenter; text: "Stream mix is what your stream hears. Your mix is what you hear in your headphones. Voice chat mix is what your voice chat app hears." }
            }
        }

        // Where received sound plays
        Column {
            visible: pc.peer.online === true && pc.receiving
            spacing: 8; width: parent.width
            Row {
                spacing: 8
                Txt { width: pc.labelW; text: "Plays on"; color: pc.t.dim; anchors.verticalCenter: parent.verticalCenter }
                Toggle {
                    visible: !pc.windows
                    objectName: "hear:" + pc.pid; label: "This PC's speakers or headphones"; Accessible.description: Theme.pcName(pc.peer.name)
                    anchors.verticalCenter: parent.verticalCenter
                    checked: pc.peer.hear !== false
                    onToggled: (on) => pc.link.setHear(pc.pid, on, pc.level)
                    help: "Plays " + Theme.pcName(pc.peer.name) + "'s sound here, so you hear it. It's never sent back to that PC, so there's no echo. Turn it off to use the sound only in an app such as OBS."
                    helpName: "hear"
                }
                Pick {
                    visible: pc.windows
                    objectName: "output:" + pc.pid; label: "Plays on"; Accessible.description: Theme.pcName(pc.peer.name)
                    model: pc.link ? pc.link.outputs : []; chosen: pc.peer.output === undefined ? 0 : pc.peer.output; hint: "Pick speakers"
                    onActivated: (i) => pc.link.setOutput(pc.pid, i)
                }
            }
            Volume {
                visible: !pc.windows && pc.peer.hear !== false
                x: pc.labelW + 8; width: Math.min(300, parent.width - x)
                objectName: "level:" + pc.pid; label: "How loud " + Theme.pcName(pc.peer.name) + " plays here"
                value: pc.level
                onMoved: (to) => pc.link.setHear(pc.pid, pc.peer.hear !== false, to)
            }
            Note {
                visible: !!pc.peer.playNote && !pc.peer.paused
                objectName: "playNote:" + pc.pid
                x: pc.labelW + 8; width: Math.min(600, parent.width - x)
                tone: "warn"; text: pc.peer.playNote || ""
            }
            PillButton { visible: pc.peer.tooLoud === true; x: pc.labelW + 8; objectName: "playAgain:" + pc.pid; about: Theme.pcName(pc.peer.name); icon: "play"; primary: true; text: "Play again"; onClicked: pc.link.playAgain(pc.pid) }
            Note {
                x: pc.labelW + 8; width: Math.min(600, parent.width - x)
                text: pc.windows ? "Pick where this PC plays the sound. For OBS, pick a virtual cable. Lantern Link can't add its own sound device on Windows yet."
                                 : "For OBS or a voice chat, pick \"Lantern Link: from " + Theme.pcName(pc.peer.name) + "\" there, the way you'd pick a microphone. It always gets the sound in full."
                exact: !pc.windows   // holds a device name to find in other apps
            }
        }

        // Video, both ways
        VideoPart {
            visible: pc.peer.online === true && !pc.peer.paused && pc.peer.video !== undefined
            width: parent.width; roomW: pc.width - 40; labelW: pc.labelW
            link: pc.link; peer: pc.peer
        }

        // Files to it. What's on its way stays to be seen while the PC is out
        // of reach for a while.
        FilesPart {
            id: filesPart
            visible: some
            width: parent.width; roomW: pc.width - 40; labelW: pc.labelW
            link: pc.link; peer: pc.peer
        }

        // Buttons
        Row {
            x: pc.labelW + 8; spacing: 8
            PillButton { visible: pc.peer.online === true; objectName: "peer:" + pc.pid + ":pause"; about: Theme.pcName(pc.peer.name); icon: pc.peer.paused ? "play" : "pause"; text: pc.peer.paused ? "Resume" : "Pause"; onClicked: pc.link.setPaused(pc.pid, !pc.peer.paused) }
            PillButton { id: removeBtn; objectName: "peer:" + pc.pid + ":remove"; about: Theme.pcName(pc.peer.name); icon: "remove"; text: "Remove"; onClicked: { confirm.visible = true; keepBtn.forceActiveFocus() } }
        }
        Column {
            id: confirm
            visible: false; x: pc.labelW + 8; spacing: 10; width: parent.width - x
            Txt { width: parent.width; wrapMode: Text.Wrap; text: "Remove " + Theme.pcName(pc.peer.name) + "? You'd need a new code to pair again." }
            Row {
                spacing: 10
                PillButton { objectName: "peer:" + pc.pid + ":remove-yes"; about: Theme.pcName(pc.peer.name); text: "Remove"; primary: true; onClicked: { confirm.visible = false; pc.removed(); pc.link.remove(pc.pid) } }
                PillButton { id: keepBtn; objectName: "peer:" + pc.pid + ":keep"; about: Theme.pcName(pc.peer.name); text: "Keep it"; onClicked: { confirm.visible = false; removeBtn.forceActiveFocus() } }
            }
        }
    }
}
