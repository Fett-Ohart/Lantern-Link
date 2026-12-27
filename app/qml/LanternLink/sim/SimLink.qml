// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A pretend Lantern Link, for building and testing the window with no
// network and no sound. It has the same properties and functions as the
// working one (RealLink.qml, docs/APP-WINDOW.md), so the window can't tell
// them apart. Every name and address in here is made up.
import QtQuick

QtObject {
    id: link

    // Bumped on every change, so bindings that read the lists below update.
    property int revision: 0

    // ---- This PC ---------------------------------------------------------
    property string name: "Desk PC"             // what other PCs see; never the computer's own name
    property bool homeOn: true                  // link with PCs at home
    property bool lockOn: true                  // lock the sound (pairing and keys are always locked)
    property bool lanternAudioRunning: true     // shows "A Lantern Audio mix" as a source (Linux)
    property bool firstRun: false
    property string style: "midnight"           // the saved look
    property bool metering: true                // the window sets this off unless Your PCs is showing a PC sound can move with

    // ---- Paired PCs ------------------------------------------------------
    // mode: "send" | "receive" | "both" | "off"
    // source: "all" | "apps" | "mic" | "lantern"; mix: "stream" | "personal" | "chat"
    property var peers: [
        { id: "p1", name: "Stream PC", online: true, paused: false, mode: "both", source: "all", mic: 0, mix: "stream", hear: true, level: 1, output: 0, delayMs: 41, video: _noVideo(true), files: _noFiles(true) },
        { id: "p2", name: "Laptop", online: false, paused: false, mode: "receive", source: "all", mic: 0, mix: "stream", hear: true, level: 1, output: 0, delayMs: 0, video: _noVideo(false), files: _noFiles(false) }
    ]
    // The working one says what else can be in the way of sending.
    onLanternAudioRunningChanged: {
        for (const p of peers) _change(p.id, "sendNote", p.source === "lantern" && !lanternAudioRunning
                                       ? "Lantern Audio isn't running, so no sound is sent. Start it, or pick something else to send." : "")
    }
    // PCs at home running Lantern Link that aren't paired yet.
    property var found: [ { id: "f1", name: "Living room PC" } ]
    readonly property var mics: ["USB microphone", "Headset microphone", "Capture card"]
    readonly property var outputs: ["Speakers (default)", "Headphones", "A virtual cable, for OBS"]

    // ---- Pairing ---------------------------------------------------------
    // idle, showing (this PC started pairing: show shownCode for the other
    // PC to type), code (another PC asked to pair: type the code it shows),
    // done, failed. This is the way round the real Link pairs: the PC where
    // Pair was pressed shows the code.
    property string pairState: "idle"
    property string shownCode: ""
    property bool _pairAway: false
    property string pairWith: ""
    property int secondsLeft: 300
    property string pairError: ""
    readonly property string simCode: "482917"   // the code in this pretend version, shown here or "shown" on the other PC

    // ---- A PC in another home --------------------------------------------
    property bool awayOn: false
    // routerState: "checking" | "open" | "refused" | "silent" | "taken" | "shared" | "stopped"
    property string routerState: "open"
    // Off: a router that opened the way in but didn't say the address.
    property bool routerSaysAddress: true
    readonly property string publicAddress: awayOn && routerState === "open" && routerSaysAddress ? "203.0.113.24:47801" : ""

    // ---- Problems --------------------------------------------------------
    // A plain sentence when Link can't run (its network port is taken, say).
    property string trouble: ""
    property bool keyDamaged: false
    property string version: "1.0.0"
    property bool videoCard: true
    property bool videoCardThere: true           // this PC has a graphics card that may make AV1
    property string videoCardNote: ""            // why it was switched off
    property string loginTrouble: ""             // why "Start when I log in" turned itself off
    // False when this PC's sound system couldn't be reached.
    property bool soundWorks: true

    // ---- Window and tray -------------------------------------------------
    property bool startAtLogin: true
    property bool closeToTray: true
    property bool minimizeToTray: true
    property bool ownTitleBar: true

    function _peer(id) {
        for (var i = 0; i < peers.length; i++) if (peers[i].id === id) return i
        return -1
    }
    function _change(id, key, value) {
        var i = _peer(id)
        if (i < 0) return false
        var copy = peers.slice()
        var p = Object.assign({}, copy[i])
        p[key] = value
        copy[i] = p
        peers = copy
        revision++
        return true
    }
    function peer(id) { var i = _peer(id); return i < 0 ? null : peers[i] }

    function setMode(id, mode) {
        if (["send", "receive", "both", "off"].indexOf(mode) < 0) return false
        return _change(id, "mode", mode)
    }
    function setSource(id, source) {
        if (["all", "apps", "mic", "lantern"].indexOf(source) < 0) return false
        if (source === "lantern" && !lanternAudioRunning) return false
        _change(id, "sendNote", "")
        return _change(id, "source", source)
    }
    function setMix(id, mix) {
        if (["stream", "personal", "chat"].indexOf(mix) < 0) return false
        return _change(id, "mix", mix)
    }
    function setMic(id, index) { return index >= 0 && index < mics.length ? _change(id, "mic", index) : false }
    function setOutput(id, index) { return index >= 0 && index < outputs.length ? _change(id, "output", index) : false }
    function setHear(id, on, level) { return level >= 0 && level <= 1 ? _change(id, "hear", !!on) && _change(id, "level", level) : false }
    // Pausing stops video, and Resume doesn't start it again.
    function setPaused(id, on) { if (on) { videoStop(id); videoWatch(id, false) } return _change(id, "paused", !!on) }

    // ---- Files -----------------------------------------------------------
    // out, into: null, or {state, title, detail, part, batch, saved} as the
    // core says it (docs/FILES.md). The words here are only examples.
    signal filesPicked(string id, var urls)
    signal folderPicked(string id, string batch, string folder)
    property string filesFolder: ""
    // The desktop message about waiting files, as last asked for.
    property string toldWaiting: ""
    function tellWaiting(title, text) { toldWaiting = title }
    property var simUpdate: ({ step: "", version: "", apt: false })   // what "Check for updates" finds
    function appUpdate(what) { return what === "check" && simUpdate.step === "" ? { step: "newest", version: "", apt: simUpdate.apt } : simUpdate }
    readonly property string filesWhere: filesFolder === "" ? "the folder \"Lantern Link\" in your Downloads" : "the folder \"" + filesFolder.split("/").pop() + "\""
    property string simFolder: "/home/me/Trip"               // what the folder picker answers
    property var simPicks: ["file:///home/me/holiday.zip"]   // what the file picker answers
    property var simShown: []                                // Show in folder was pressed for these
    function _noFiles(can) { return { can: can, old: false, out: null, into: null } }
    function _files(id, over) { var p = peer(id); return p && p.files ? _change(id, "files", Object.assign({}, p.files, over)) : false }
    function filesPick(id) { if (simPicks.length > 0) filesPicked(id, simPicks); return true }
    function filesSend(id, urls) {
        var p = peer(id)
        if (!p || !p.online) return "That PC isn't on right now."
        if (urls.length === 0) return "Pick at least one file."
        _files(id, { can: true, out: { state: "asking", title: "Waiting for someone at " + p.name + " to accept \"holiday.zip\"", detail: "1.4 GB", part: 0, batch: "1", saved: false } })
        return ""
    }
    function filesPickFolder(id, batch) { if (simFolder !== "") folderPicked(id, batch, simFolder); return true }
    function filesPickAlways() { if (simFolder !== "") setFilesFolder(simFolder); return true }
    function setFilesFolder(folder) { filesFolder = folder; return true }
    function filesAlways(id, on) { filesFolder = on ? simFolder : ""; return _files(id, { into: Object.assign({}, peer(id).files.into, { always: !!on }) }) }
    function filesReveal(id, batch) { return simFile(id, "in", { hidden: false, title: peer(id).name + " wants to send you \"holiday.zip\"", detail: "1.4 GB" }) }
    function filesAnswer(id, batch, yes, folder) {
        var p = peer(id)
        if (!p || !p.files.into || p.files.into.batch !== batch || p.files.into.state !== "asking") return false
        return _files(id, { into: yes ? { state: "going", title: "Getting \"holiday.zip\" from " + p.name, detail: "0 MB of 1.4 GB", part: 0, batch: batch, saved: false, picked: folder !== undefined, always: false } : null })
    }
    function filesStop(id, way) {
        var p = peer(id), s = p && p.files ? (way === "out" ? p.files.out : p.files.into) : null
        if (!s) return false
        var runs = ["looking", "asking", "going"].indexOf(s.state) >= 0
        var left = runs ? { state: "failed", title: "You stopped it.", detail: "", part: 0, batch: s.batch, saved: false } : null
        return _files(id, way === "out" ? { out: left } : { into: left })
    }
    function filesShow(id) { simShown = simShown.concat([id]); return true }
    // Pretend only: the other PC wants to send something, and how it goes.
    function simFile(id, way, over) {
        var p = peer(id), was = (way === "out" ? p.files.out : p.files.into) || {}
        var s = Object.assign({ state: "asking", title: p.name + " wants to send you \"holiday.zip\"", detail: "1.4 GB", part: 0, batch: "7", saved: false }, was, over)
        return _files(id, way === "out" ? { out: s } : { into: s })
    }

    // ---- Video -----------------------------------------------------------
    // out: "" | "opening" | "waiting" | "on"; what, offered: "screen" |
    // "window" | "camera". There's no picture here: videoSource is
    // empty (tools/app_shots.py puts one there).
    property string videoSource: ""
    property bool simDesktopAsks: false          // like Wayland: the desktop asks which screen or window
    property var simCameras: [ { id: "c1", label: "Desk camera" } ]
    property string simVideoTrouble: ""          // what Start showing answers
    function _noVideo(can) { return { can: can, out: "", what: "", w: 0, h: 0, fps: 0, less: false, card: false, note: "", rows: 1080, rate: 60, sharp: false, offered: "", watching: false, camera: false } }
    function _video(id, over) { var p = peer(id); return p && p.video ? _change(id, "video", Object.assign({}, p.video, over)) : false }
    function videoThings() {
        return { ready: true, asksScreen: simDesktopAsks, asksWindow: simDesktopAsks,
                 screens: simDesktopAsks ? [] : [ { id: "s1", label: "Main screen (2560 x 1440)" }, { id: "s2", label: "Second screen (1920 x 1080)" } ],
                 windows: simDesktopAsks ? [] : [ { id: "w1", label: "Web browser" }, { id: "w2", label: "Paint program" } ],
                 cameras: simCameras }
    }
    function videoStart(id, what, thing) {
        var p = peer(id)
        if (!p || !p.online || p.paused) return "That PC isn't on right now."
        if (simVideoTrouble !== "") return simVideoTrouble
        _video(id, { out: "waiting", what: what, note: "" })
        return ""
    }
    function videoStop(id) { return _video(id, { out: "", what: "", w: 0, h: 0, fps: 0, less: false, card: false, note: "" }) }
    function videoWatch(id, on) {
        var p = peer(id)
        if (!p || !p.video || (on && !p.video.offered)) return false
        return _video(id, { watching: !!on, camera: !!on })
    }
    function videoQuality(id, rows, rate, sharp) { return _video(id, { rows: rows, rate: rate, sharp: !!sharp }) }
    // Pretend only: the other PC watches this one, or shows something.
    function simWatched(id, on) { var p = peer(id); return _video(id, on ? { out: "on", w: 1920, h: 1080, fps: 60 } : { out: p.video.out ? "waiting" : "", w: 0, h: 0, fps: 0 }) }
    function simOffer(id, what) { return _video(id, what ? { offered: what } : { offered: "", watching: false, camera: false }) }
    function playAgain(id) { return _change(id, "tooLoud", false) }
    function remove(id) {
        var i = _peer(id)
        if (i < 0) return false
        var copy = peers.slice()
        copy.splice(i, 1)
        peers = copy
        revision++
        return true
    }
    // A sound level 0..1 for a connected PC's meter (pretend: a gentle wobble).
    // levelTick changes about 16 times a second; meters read it to redraw.
    property int levelTick: 0
    property real _phase: 0
    function level(id, ch) {
        var p = peer(id)
        if (!p || !p.online || p.paused || p.mode === "off") return 0
        return 0.45 + 0.35 * Math.abs(Math.sin(_phase * (ch ? 1.3 : 1.0) + (ch ? 1.1 : 0)))
    }

    function rename(newName) {
        var n = String(newName).replace(/[\u0000-\u001f\u007f]/g, "").trim()
        if (n.length > 40) n = n.substring(0, 40)
        name = n === "" ? "Lantern PC" : n
        return name
    }

    // ---- Pairing ---------------------------------------------------------
    function startPair(foundId) {
        if (pairState === "code" || pairState === "showing") return false
        for (var i = 0; i < found.length; i++) {
            if (found[i].id === foundId) {
                pairWith = found[i].name
                _pairAway = false
                shownCode = simCode
                pairState = "showing"; secondsLeft = 300; pairError = ""
                return true
            }
        }
        return false
    }
    // An address typed by hand: four numbers 0-255, or a plain host name,
    // either one perhaps with ":" and a port.
    // Returns "" when it looks fine, or a plain reason when it doesn't.
    function checkAddress(text) {
        var a = String(text).trim()
        if (a === "") return "Type the other PC's address first."
        var colon = a.lastIndexOf(":")
        if (colon > 0 && a.indexOf(":") === colon) {
            var port = a.substring(colon + 1)
            if (!/^\d{1,5}$/.test(port) || Number(port) < 1 || Number(port) > 65535) return "The number after the colon has to be between 1 and 65535."
            a = a.substring(0, colon)
        }
        var m = a.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/)
        if (m) {
            for (var i = 1; i <= 4; i++) if (Number(m[i]) > 255) return "That address has a number bigger than 255. Check it for a typo."
            return ""
        }
        if (/^\d+(\.\d+)*$/.test(a)) return "That address needs four numbers with dots between them."
        if (/^[A-Za-z0-9]([A-Za-z0-9-]{0,62})(\.[A-Za-z0-9]([A-Za-z0-9-]{0,62}))*$/.test(a) && a.length <= 253) return ""
        return "That doesn't look like an address. Check it for a typo."
    }
    // overInternet: true from "A PC in another home", false from Add a PC.
    function connectTo(text, overInternet) {
        var why = checkAddress(text)
        if (why !== "") return why
        if (!overInternet && !homeOn) return "Linking with your PCs at home is off."
        if (pairState === "code" || pairState === "showing") return "Another pairing is under way. Finish or stop it first."
        _pairAway = !!overInternet
        pairWith = "the other PC"
        shownCode = simCode
        pairState = "showing"; secondsLeft = 300; pairError = ""
        return ""
    }
    function submitCode(code) {
        if (pairState !== "code") return false
        var c = String(code).replace(/\s/g, "")
        if (!/^\d{6}$/.test(c)) { pairError = "The code has six digits."; return false }
        if (c === simCode) { _paired(); return true }
        pairState = "failed"
        pairError = "That code didn't match, or the other PC stopped pairing, so it no longer works. To try again, start pairing on the other PC to get a new code."
        return false
    }
    function _paired() {
        pairState = "done"; pairError = ""; shownCode = ""
        // A PC paired by address tells its name while pairing.
        var name = pairWith === "the other PC" ? "Media PC" : pairWith
        var n = 1
        while (_peer("p" + n) >= 0) n++
        peers = peers.concat([{ id: "p" + n, name: name, online: true, paused: false, mode: "both", source: "all", mic: 0, mix: "stream", hear: true, level: 1, output: 0, delayMs: 38, away: _pairAway, video: _noVideo(true), files: _noFiles(true) }])
        pairWith = name
        found = found.filter(function (f) { return f.name !== name })
        revision++
    }
    function cancelPair() { pairState = "idle"; pairError = ""; pairWith = ""; shownCode = "" }

    // Pretend only: another PC asks to pair, and shows a code to type here.
    // A request is turned away while home linking is off, during the welcome
    // page, or while another pairing is under way.
    function simIncoming(otherName) {
        if (!homeOn || firstRun || pairState === "code" || pairState === "showing") return false
        pairWith = otherName; _pairAway = false; shownCode = ""
        pairState = "code"; secondsLeft = 300; pairError = ""
        return true
    }
    // Pretend only: the other PC types the code shown here, right or wrong.
    function simOtherTyped(right) {
        if (pairState !== "showing") return
        if (right) { _paired(); return }
        pairState = "failed"; shownCode = ""
        pairError = "A code that didn't match was typed, so this one has stopped working. Start pairing again to get a new code. If you typed it right, or didn't type it yet, another PC on your network tried."
    }

    // ---- Settings --------------------------------------------------------
    function setLock(on) { lockOn = !!on }
    // Turning off "Link with my PCs at home" (or "Link with a PC in another
    // home") disconnects those PCs at once and ends a pairing of that kind.
    property var _wasOnline: ({})
    function _reach(away, on) {
        var copy = []
        for (var i = 0; i < peers.length; i++) {
            var p = Object.assign({}, peers[i])
            if (!!p.away === away) {
                if (!on) { _wasOnline[p.id] = p.online; p.online = false }
                else if (_wasOnline[p.id] !== undefined) p.online = _wasOnline[p.id]
            }
            copy.push(p)
        }
        peers = copy
        if (!on && (pairState === "code" || pairState === "showing") && _pairAway === away) {
            pairState = "failed"; shownCode = ""
            pairError = away ? "Pairing stopped because \"Link with a PC in another home\" was turned off."
                             : "Pairing stopped because \"Link with my PCs at home\" was turned off."
        }
        revision++
    }
    function setHome(on) { on = !!on; if (on === homeOn) return; homeOn = on; _reach(false, on) }
    function setAway(on) { on = !!on; if (on === awayOn) return; awayOn = on; _reach(true, on) }

    // What "Report a problem" would hold. Never addresses, keys, codes,
    // PC names or ids.
    // For the tests: how often the report was made, and a count that
    // changes without anything else changing (like the real packet counts).
    property int reportMade: 0
    property int packetsSent: 0
    function newKey() {
        if (!keyDamaged) return false
        keyDamaged = false; trouble = ""; peers = []; revision++
        return true
    }
    function reportText() {
        reportMade++
        var online = 0
        for (var i = 0; i < peers.length; i++) if (peers[i].online) online++
        return "Lantern Link 0.1 (pretend version)\n"
             + "Paired PCs: " + peers.length + ", connected: " + online + "\n"
             + "Lock the sound: " + (lockOn ? "on" : "off") + "\n"
             + "Link with my PCs at home: " + (homeOn ? "on" : "off") + "\n"
             + "PC in another home: " + (awayOn ? "on, router " + routerState : "off") + "\n"
             + "Packets: " + packetsSent + " sent\n"
    }

    property Timer _tick: Timer {
        interval: 60; repeat: true; running: link.metering
        onTriggered: { link._phase += 0.35; link.levelTick++ }
    }
    property Timer _count: Timer {
        interval: 1000; repeat: true; running: link.pairState === "code" || link.pairState === "showing"
        onTriggered: {
            link.secondsLeft = Math.max(0, link.secondsLeft - 1)
            if (link.secondsLeft === 0) {
                var wasShowing = link.pairState === "showing"
                link.pairState = "failed"
                link.shownCode = ""
                link.pairError = wasShowing ? "The code ran out after 5 minutes. Start pairing again to get a new code."
                                            : "The code ran out after 5 minutes. To try again, start pairing on the other PC."
            }
        }
    }
}
