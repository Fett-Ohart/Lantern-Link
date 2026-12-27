// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The working Lantern Link, as the window sees it: the same properties and
// functions as the pretend one (sim/SimLink.qml, docs/APP-WINDOW.md), read
// from and passed to LinkCore (src/core.rs), which runs the Link core.
//
// LinkCore answers in JSON. Everything here is a thin copy of its answers:
// the core decides, this only passes things along.
import QtQuick
import LanternLink

QtObject {
    id: link

    property int revision: 0

    // ---- This PC ---------------------------------------------------------
    property string name: "Lantern PC"
    property bool homeOn: true
    property bool lockOn: true
    property bool lanternAudioRunning: false
    property bool firstRun: true
    property string style: "midnight"
    property bool metering: true

    // ---- PCs -------------------------------------------------------------
    property var peers: []
    property var found: []
    property var mics: []
    property var _micIds: []
    property var _outputIds: []
    property var outputs: []

    // ---- Pairing ---------------------------------------------------------
    property string pairState: "idle"
    property string shownCode: ""
    property string pairWith: ""
    property int secondsLeft: 300
    property string pairError: ""

    // ---- A PC in another home --------------------------------------------
    property bool awayOn: false
    property string routerState: "checking"
    property string publicAddress: ""

    // ---- Window and tray -------------------------------------------------
    property bool startAtLogin: true
    property bool closeToTray: true
    property bool minimizeToTray: true
    property bool ownTitleBar: true

    // ---- Only in the working version ---------------------------------------
    // A plain sentence when Link can't run (its network port is taken, say),
    // otherwise "".
    property string trouble: ""
    property string loginTrouble: ""
    property string filesFolder: ""
    property string filesWhere: "the folder \"Lantern Link\" in your Downloads"
    property bool videoCard: false
    property bool videoCardThere: false
    property string videoCardNote: ""
    // This PC's key file is damaged, so a new key is offered.
    property bool keyDamaged: false
    property string version: ""
    // False when PipeWire couldn't be reached, so no sound can move.
    property bool soundWorks: true

    // ---- Talking to the core -----------------------------------------------
    // A question that changes nothing (safe inside a binding).
    function _ask(cmd, args) {
        var answer = LinkCore.call(cmd, JSON.stringify(args || []))
        try { return JSON.parse(answer) } catch (e) { return false }
    }
    // A command: the window shows its result at once.
    function _call(cmd, args) {
        var v = _ask(cmd, args)
        _poll()
        return v
    }

    // True while copying the core's answer in, so the settings written
    // below aren't sent straight back to it.
    property bool _syncing: false
    property string _peersText: "[]"
    property string _foundText: "[]"
    property string _reportKey: ""
    function _poll() {
        // Not inside itself: a window handler that sends a command while an
        // answer is being copied in waits for the next poll (100 ms).
        if (_syncing) return
        var text = LinkCore.poll()
        if (text === "") return
        var s
        try { s = JSON.parse(text) } catch (e) { return }
        // Only a whole answer: one with a missing piece is skipped, so the
        // window keeps what it last showed.
        if (!_whole(s)) return
        _syncing = true
        try { _copy(s) } catch (e) { console.warn("Lantern Link: skipped an answer it couldn't read") }
        _syncing = false
    }
    function _whole(s) {
        if (s === null || typeof s !== "object" || Array.isArray(s)) return false
        var text = ["name", "style", "pairWith", "shownCode", "pairError", "routerState", "publicAddress", "trouble", "pairState"]
        var flags = ["homeOn", "lockOn", "awayOn", "lanternAudioRunning", "firstRun", "startAtLogin", "closeToTray", "minimizeToTray", "ownTitleBar", "soundWorks"]
        for (var i = 0; i < text.length; ++i) if (typeof s[text[i]] !== "string") return false
        for (i = 0; i < flags.length; ++i) if (typeof s[flags[i]] !== "boolean") return false
        if (typeof s.secondsLeft !== "number") return false
        return Array.isArray(s.peers) && Array.isArray(s.found) && Array.isArray(s.mics) && Array.isArray(s.outputs)
    }
    function _copy(s) {
        name = s.name; homeOn = s.homeOn; lockOn = s.lockOn; awayOn = s.awayOn
        lanternAudioRunning = s.lanternAudioRunning; firstRun = s.firstRun
        style = s.style; startAtLogin = s.startAtLogin; closeToTray = s.closeToTray
        minimizeToTray = s.minimizeToTray; ownTitleBar = s.ownTitleBar
        _micIds = Array.isArray(s.micIds) ? s.micIds : []
        _outputIds = Array.isArray(s.outputIds) ? s.outputIds : []
        if (JSON.stringify(s.mics) !== JSON.stringify(mics)) mics = s.mics
        if (JSON.stringify(s.outputs) !== JSON.stringify(outputs)) outputs = s.outputs
        pairWith = s.pairWith; shownCode = s.shownCode
        secondsLeft = s.secondsLeft; pairError = s.pairError
        routerState = s.routerState; publicAddress = s.publicAddress
        trouble = s.trouble; soundWorks = s.soundWorks
        keyDamaged = s.keyDamaged === true
        loginTrouble = typeof s.loginTrouble === "string" ? s.loginTrouble : ""
        if (typeof s.filesFolder === "string") filesFolder = s.filesFolder
        if (typeof s.filesWhere === "string") filesWhere = s.filesWhere
        // Older cores don't say anything about graphics cards.
        videoCardThere = s.videoCardThere === true
        videoCardNote = typeof s.videoCardNote === "string" ? s.videoCardNote : ""
        videoCard = s.videoCard !== false
        keyDamaged = s.keyDamaged === true
        if (typeof s.version === "string") version = s.version
        var changed = false
        var p = JSON.stringify(s.peers), f = JSON.stringify(s.found)
        if (p !== _peersText) { _peersText = p; peers = s.peers; changed = true }
        if (f !== _foundText) { _foundText = f; found = s.found; changed = true }
        // Report a problem redraws on revision, so it also goes up when
        // something the report tells changes.
        var k = JSON.stringify([s.lockOn, s.homeOn, s.awayOn, s.routerState, s.soundWorks, s.trouble, s.pairState])
        if (k !== _reportKey) { _reportKey = k; changed = true }
        // Last, so the step's details are in place when the window reacts.
        pairState = s.pairState
        if (changed) revision++
    }
    Component.onCompleted: _poll()

    // Settings the window writes as plain property changes.
    onStyleChanged: if (!_syncing) _call("set", ["style", style])
    onFirstRunChanged: if (!_syncing) _call("set", ["firstRun", firstRun])
    onCloseToTrayChanged: if (!_syncing) _call("set", ["closeToTray", closeToTray])
    onMinimizeToTrayChanged: if (!_syncing) _call("set", ["minimizeToTray", minimizeToTray])
    onVideoCardChanged: if (!_syncing) _call("set", ["videoCard", videoCard])
    onOwnTitleBarChanged: if (!_syncing) _call("set", ["ownTitleBar", ownTitleBar])
    // The login entry can fail to save: the core then turns the switch back
    // off, and the next poll shows it.
    onStartAtLoginChanged: if (!_syncing) _call("set", ["startAtLogin", startAtLogin])

    function peer(id) {
        for (var i = 0; i < peers.length; i++) if (peers[i].id === id) return peers[i]
        return null
    }
    function setMode(id, mode) { return _call("setMode", [id, mode]) === true }
    function setSource(id, source) { return _call("setSource", [id, source]) === true }
    function setMix(id, mix) { return _call("setMix", [id, mix]) === true }
    // With the id of the one shown there: the list may have changed since.
    function setMic(id, index) { return _call("setMic", [id, index, String(_micIds[index] || "")]) === true }
    function setOutput(id, index) { return _call("setOutput", [id, index, String(_outputIds[index] || "")]) === true }
    function setHear(id, on, level) { return _call("setHear", [id, !!on, Number(level)]) === true }
    function setPaused(id, on) { return _call("setPaused", [id, !!on]) === true }
    function playAgain(id) { return _call("playAgain", [id]) === true }
    function newKey() { return _call("newKey", []) === true }
    function remove(id) { return _call("remove", [id]) === true }
    function rename(newName) { var n = _call("rename", [String(newName)]); return typeof n === "string" ? n : name }

    // ---- Video -------------------------------------------------------------
    // The part of the app that draws the pictures (see VideoWindow.qml).
    readonly property url videoSource: Qt.resolvedUrl("VideoPicture.qml")
    function videoThings() { return _ask("videoThings", []) || null }
    signal filesPicked(string id, var urls)
    // A folder was picked: for the files `batch` from a PC.
    signal folderPicked(string id, string batch, string folder)
    property Connections _picks: Connections {
        target: LinkCore; ignoreUnknownSignals: true
        function onFiles_picked(what, list) {
            var urls = String(list).split("\n").filter(function (u) { return u !== "" })
            var w = String(what).split(":")
            if (w[0] === "folder") { if (urls.length === 1) link.folderPicked(w[1], w[2], urls[0]) }
            else if (w[0] === "always") { if (urls.length === 1) link.setFilesFolder(urls[0]) }
            else link.filesPicked(what, urls)
        }
    }
    // "Check for updates": {step, version, apt}.
    function appUpdate(what) { return JSON.parse(LinkCore.app_update(String(what))) }
    // Files: the picker is the desktop's own, and answers later.
    function tellWaiting(title, text) { LinkCore.tell_waiting(title, text) }
    function filesPick(id) { LinkCore.pick_files(id, "Send files to " + ((peer(id) || ({})).name || "the other PC")); return true }
    function filesSend(id, urls) { return String(_call("filesSend", [id, urls]) || "") }
    // `folder` (optional) is where to save just these.
    function filesAnswer(id, batch, yes, folder) { return _call("filesAnswer", [id, String(batch), !!yes, folder === undefined ? null : String(folder)]) === true }
    function filesPickFolder(id, batch) { LinkCore.pick_folder("folder:" + id + ":" + batch, "Pick a folder for these files"); return true }
    function filesPickAlways() { LinkCore.pick_folder("always", "Pick a folder for files from your PCs"); return true }
    function setFilesFolder(folder) { return _call("filesFolder", [String(folder)]) === true }
    function filesAlways(id, on) { return _call("filesAlways", [id, !!on]) === true }
    function filesReveal(id, batch) { return _call("filesReveal", [id, String(batch)]) === true }
    function filesStop(id, way) { return _call("filesStop", [id, way]) === true }
    function filesShow(id) { return _ask("filesShow", [id]) === true }
    function videoStart(id, what, thing) { var v = _call("videoStart", [id, String(what), String(thing)]); return typeof v === "string" ? v : "That didn't work. Try again." }
    function videoStop(id) { return _call("videoStop", [id]) === true }
    function videoWatch(id, on) { return _call("videoWatch", [id, !!on]) === true }
    function videoQuality(id, rows, rate, sharp) { return _call("videoQuality", [id, Number(rows), Number(rate), !!sharp]) === true }

    // ---- Meters ------------------------------------------------------------
    property int levelTick: 0
    property var _levels: ({})
    function level(id, ch) {
        var l = _levels[id]
        return l ? l[ch ? 1 : 0] : 0
    }

    // ---- Pairing -------------------------------------------------------------
    function startPair(foundId) { return _call("startPair", [foundId]) === true }
    function checkAddress(text) { var v = _ask("checkAddress", [String(text)]); return typeof v === "string" ? v : "" }
    function connectTo(text, overInternet) { var v = _call("connectTo", [String(text), !!overInternet]); return typeof v === "string" ? v : "" }
    function submitCode(code) { return _call("submitCode", [String(code)]) === true }
    function cancelPair() { _call("cancelPair", []) }

    // ---- Settings ------------------------------------------------------------
    function setLock(on) { _call("setLock", [!!on]) }
    function setHome(on) { _call("setHome", [!!on]) }
    function setAway(on) { _call("setAway", [!!on]) }
    function reportText() { var v = _ask("reportText", []); return typeof v === "string" ? v : "" }

    property Timer _pollTimer: Timer {
        interval: 100; repeat: true; running: true
        onTriggered: link._poll()
    }
    property Timer _meterTimer: Timer {
        interval: 60; repeat: true; running: link.metering
        onTriggered: {
            var text = LinkCore.levels()
            try { link._levels = JSON.parse(text) } catch (e) { link._levels = ({}) }
            link.levelTick++
        }
    }
}
