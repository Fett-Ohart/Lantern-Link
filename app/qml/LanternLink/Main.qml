// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The Lantern Link window: our own title bar, the left rail, and four pages
// (Your PCs, Add a PC, A PC in another home, Settings), plus a welcome page
// the first time. Same look as Lantern Audio: Manrope, Solar icons and the
// four styles.
//
// `link` is Lantern Link as seen from the window, set by whoever makes the
// window: the working one (RealLink.qml) in the app (App.qml), the pretend
// one (sim/SimLink.qml) in the tests and pictures (sim/SimWindow.qml). Both
// have the same properties and functions (docs/APP-WINDOW.md).
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Window
import LanternLink

ApplicationWindow {
    id: window
    width: 1200; height: 780
    minimumWidth: 760; minimumHeight: 520
    // What's shown is also in the taskbar: some desktops have no tray.
    title: showingText ? showingText + " - Lantern Link" : "Lantern Link"
    color: "transparent"
    flags: ownBar ? (Qt.Window | Qt.FramelessWindowHint) : Qt.Window
    font.family: Theme.font

    property var link: null
    // "linux" or "windows": a few words and choices differ.
    property string plat: Qt.platform.os === "windows" ? "windows" : "linux"
    readonly property bool windows: plat === "windows"
    // 0 Your PCs, 1 Add a PC, 2 A PC in another home, 3 Settings
    property int page: 0
    // With our own title bar the window has no frame: thin strips along its
    // edges resize it (see the end of this file).
    readonly property bool resizeEdges: ownBar && visibility !== Window.Maximized && visibility !== Window.FullScreen
    // Keyboard focus never stays on something that has just been hidden (a
    // page that was left, the welcome page, a finished pairing step), so
    // typing never changes something you can't see.
    function dropHiddenFocus() {
        // Written this way (not `it && !it.visible`) because Qt 6.4's QML
        // compiler gets that pattern wrong and the app crashes at start.
        var it = window.activeFocusItem
        if (it === null) return
        if (!it.visible) root.forceActiveFocus()
    }
    // The same, for something that changed outside the window (the other PC
    // went offline, the router or Lantern Audio stopped): focus goes to the
    // top of the page, not to nothing, so the next Tab carries on there.
    function dropHiddenFocusHere() {
        var it = window.activeFocusItem
        if (it === null) return
        if (it.visible) return
        root.forceActiveFocus()
        if (!area.welcome) focusPageStart()
    }
    // Focus left on nothing after a page change goes to that page's rail button,
    // so the next Tab carries on from there.
    function focusRail() {
        var it = window.activeFocusItem
        var nav = navRep.itemAt(page)
        // Leave focus where it is, unless it's on nothing or on another rail button.
        if (it && it !== root && it.parent && it.visible && String(it.objectName).indexOf("nav:") !== 0) return
        if (nav && nav.visible) nav.forceActiveFocus()
    }
    onPageChanged: { Qt.callLater(dropHiddenFocus); Qt.callLater(focusRail) }
    // A focused button can go away because of something on another PC (a
    // found PC that left the list, or a PC that removed this one): focus then
    // falls to the bare window, so it goes to the top of the page instead and
    // the next Tab carries on there. lastFocus turns null when the item it
    // held is gone.
    property Item lastFocus: null
    property bool hadFocus: false
    onActiveFocusItemChanged: {
        var it = window.activeFocusItem
        if (it === null) return
        // The window's own top item, which has no parent, is where focus
        // falls when the focused item goes away.
        if (it.parent !== null) { lastFocus = it; hadFocus = true; return }
        Qt.callLater(focusAfterLost)
    }
    function focusAfterLost() {
        var it = window.activeFocusItem
        if (it === null) return
        if (it.parent !== null) return
        if (lastFocus !== null) return
        if (!hadFocus) return
        if (area.welcome) return
        focusPageStart()
    }
    function focusPageStart() {
        if (page === 0) pcsPage.focusAfterRemove()
        else if (page === 1 && addPage.step === "idle") addPage.focusStart()
        else focusRail()
    }
    // Something may have been hidden while another window was in front.
    onActiveChanged: if (active) Qt.callLater(dropHiddenFocus)
    Connections {
        target: window.link
        ignoreUnknownSignals: true
        function onFirstRunChanged() { Qt.callLater(window.dropHiddenFocus) }
        function onRevisionChanged() { Qt.callLater(window.dropHiddenFocusHere) }
        function onHomeOnChanged() { Qt.callLater(window.dropHiddenFocusHere) }
        function onAwayOnChanged() { Qt.callLater(window.dropHiddenFocusHere) }
        function onRouterStateChanged() { Qt.callLater(window.dropHiddenFocusHere) }
        function onOwnTitleBarChanged() { Qt.callLater(window.dropHiddenFocus) }
        function onLanternAudioRunningChanged() { Qt.callLater(window.dropHiddenFocusHere) }
        // Only when the step changes, so a backend that refreshes the name or
        // the code never clears what's being typed.
        function onPairStateChanged() { Qt.callLater(window.dropHiddenFocus); window.showIncoming() }
    }
    // Another PC asked to pair: bring the window up on the code it has to type.
    function showIncoming() {
        if (!link || link.pairState !== "code") return
        // A name half typed in Settings stays there, unsaved, to finish later.
        if (page === 3) settingsPage.holdName = true
        page = 1
        if (!inFront) showFromTray()
        Qt.callLater(addPage.focusIncoming)
    }
    // The saved look, at start and whenever the saved settings change it
    // (for example once a settings file that couldn't be read is fixed).
    function followStyle() { if (link && link.style && Theme.styles[link.style]) Theme.name = link.style }
    Component.onCompleted: followStyle()
    Connections { target: window.link; function onStyleChanged() { window.followStyle() } }
    property bool trayWanted: true
    readonly property var t: Theme.c
    readonly property bool ownBar: link ? link.ownTitleBar : true

    // ---- Tray -------------------------------------------------------------
    Loader {
        id: trayLoader
        active: window.trayWanted
        source: "Tray.qml"
        onLoaded: { item.win = window; item.link = Qt.binding(function () { return window.link }) }
    }
    // pretendTray is only for making the pictures in assets/app on a machine
    // with no screen (and so no tray). The app never sets it.
    property bool pretendTray: false
    readonly property bool trayWorks: pretendTray || (trayLoader.item ? trayLoader.item.available : false)
    // Load the tray icon again (the desktop's tray came up after the app).
    function reloadTray() { trayLoader.source = ""; trayLoader.source = "Tray.qml" }
    property bool quitting: false
    readonly property bool allPaused: {
        if (!link) return false
        var r = link.revision
        for (var i = 0; i < link.peers.length; i++) if (!link.peers[i].paused) return false
        return link.peers.length > 0
    }
    function pauseAll(on) { for (var i = 0; i < link.peers.length; i++) link.setPaused(link.peers[i].id, on) }
    function hideToTray() { if (!trayWorks) return false; window.hide(); return true }
    // Coming back from the tray or a minimized state keeps a maximized window maximized.
    property bool wasMaximized: false
    onVisibilityChanged: (v) => {
        if (v === Window.Maximized) wasMaximized = true
        else if (v === Window.Windowed) wasMaximized = false
    }
    function showFromTray() { if (wasMaximized) window.showMaximized(); else window.showNormal(); window.raise(); window.requestActivate() }
    // Shown and in front. Wayland never says a window is minimized, so a
    // window that isn't the active one counts as not shown: the tray brings
    // it up instead of hiding it.
    readonly property bool inFront: window.visible && window.visibility !== Window.Minimized && window.active
    function toggleFromTray() { if (inFront) hideToTray(); else showFromTray() }
    // Qt.exit, not Qt.quit: that may ask every window first, and one with
    // another PC's video says no to closing (it goes once watching ends).
    function quitApp() { quitting = true; settingsPage.saveName(); Qt.exit(0) }
    function minimizeButton() { if (link.minimizeToTray && trayWorks) hideToTray(); else window.showMinimized() }
    function maximizeButton() { if (visibility === Window.Maximized) window.showNormal(); else window.showMaximized() }
    onClosing: (close) => {
        if (!quitting && link.closeToTray && trayWorks) { close.accepted = false; hideToTray() }
        // Said outright, because Qt isn't left to guess it from the last
        // window closing (cpp/widgets_app.cpp): a video window may still be
        // open, or be the one that closes while this one is in the tray.
        else if (!quitting) quitApp()
    }

    // ---- Video --------------------------------------------------------------
    readonly property string showingText: showingBar.plain
    function stopShowing() { showingBar.stopAll() }
    // A window for each PC being watched, kept as long as it is.
    ListModel { id: watching }
    Instantiator {
        id: videoWindows
        model: watching
        delegate: VideoWindow {
            required property string wid
            objectName: "videowindow:" + wid
            pid: wid; link: window.link; visible: true
            onStopped: window.link.videoWatch(wid, false)
        }
    }
    // What was said last about each PC, so each change is told once.
    property var saidOf: ({})
    // The same message about a PC comes once in 20 seconds at most, however
    // often that PC changes its mind.
    property var toldAt: ({})
    function tellOnce(key, title, text, always) {
        var now = Date.now()
        if (toldAt[key] !== undefined && now - toldAt[key] < 20000) return false
        if (tell(title, text, always)) toldAt[key] = now
        return true
    }
    function followVideo() {
        var said = {}
        for (var i = 0; link && i < link.peers.length; i++) {
            var p = link.peers[i], v = p.video || ({})
            var at = -1
            for (var k = 0; k < watching.count; k++) if (watching.get(k).wid === p.id) at = k
            if (v.watching === true && at < 0) watching.append({ wid: p.id })
            else if (v.watching !== true && at >= 0) watching.remove(at)
            var was = saidOf[p.id] || ({ offered: "", out: "" })
            // While a PC is out of touch its offer is unknown, not gone.
            said[p.id] = { offered: p.online && p.quiet !== true ? (v.offered || "") : was.offered, out: v.out || "" }
            if (v.offered && v.offered !== was.offered && v.watching !== true) tellOnce(p.id + ":offer:" + v.offered, videoWords(p, v.offered, "wants to show you its", "wants to show you a"), "Open Lantern Link and press Watch to see it.")
            if (v.out === "on" && was.out !== "on") tellOnce(p.id + ":watch:" + v.what, (p.name || "The other PC") + " is watching " + (v.what === "window" ? "a window of yours" : "your " + (v.what || "screen")), "Press Stop showing in Lantern Link to end it.")
        }
        for (var j = watching.count - 1; j >= 0; j--) if (!link || !link.peer(watching.get(j).wid)) watching.remove(j)
        saidOf = said
    }
    // Files from another PC that wait for a yes or no: said on every page, on
    // the tray icon, and by a desktop message that stays until it's seen.
    readonly property var asking: link ? (link.revision, link.peers.filter(function (p) { return p.files && p.files.into && p.files.into.state === "asking" })) : []
    readonly property string waitingText: asking.length === 0 ? "" : asking.length > 1 ? "Files from " + asking.length + " PCs are waiting for your answer" : String(asking[0].files.into.title || "A file is waiting for your answer")
    readonly property bool waitingSeen: waitingText === "" || (inFront && page === 0)
    onWaitingSeenChanged: if (waitingSeen && link && link.tellWaiting) { waitingUp = ""; link.tellWaiting("", "") }
    // What the message that stays says now: when one of two questions goes,
    // it names the other. (A little later, so it isn't said again and again.)
    property string waitingUp: ""
    onWaitingTextChanged: if (waitingUp !== "") reword.start()
    Timer { id: reword; interval: 1500; onTriggered: if (!window.waitingSeen && window.waitingUp !== "" && window.waitingUp !== window.waitingText) window.putWaiting(window.waitingText) }
    function putWaiting(title) { waitingUp = title; link.tellWaiting(title, "Open Lantern Link to say yes or no."); reword.start() }
    // Pressed in the bar or the desktop's message (cpp/waiting_notice.cpp).
    function openWaiting() {
        // A name half typed in Settings stays there, unsaved, to finish later.
        if (page === 3) settingsPage.holdName = true
        page = 0
        if (!inFront) showFromTray()
        Qt.callLater(pcsPage.showAsking)
    }
    function askOnce(key, title) {
        var now = Date.now()
        if (toldAt[key] !== undefined && now - toldAt[key] < 20000) return false
        if (waitingSeen) return true
        toldAt[key] = now
        putWaiting(title)
        if (visible) window.alert(0)
        return true
    }
    // Files: a question that waits, and how it ended, each told once.
    property var filesOf: ({})
    // A question came too soon after the last one: looked at again until
    // it's told, also when nothing else changes.
    property bool filesHeld: false
    Timer { interval: 1000; repeat: true; running: window.filesHeld; onTriggered: window.followFiles() }
    function followFiles() {
        var said = {}, held = false
        for (var i = 0; link && i < link.peers.length; i++) {
            var p = link.peers[i], f = p.files || ({}), ways = ["into", "out"]
            for (var k = 0; k < 2; k++) {
                var s = f[ways[k]], key = p.id + ":" + ways[k]
                if (!s) continue
                said[key] = s.batch + ":" + s.state
                if (said[key] === filesOf[key]) continue
                if (ways[k] === "into" && s.state === "asking") {
                    // Too soon after the last one: told once that's over.
                    if (!askOnce(key + ":ask", s.title)) { said[key] = filesOf[key]; held = true }
                }
                else if (s.state === "done" || s.state === "no" || (s.state === "failed" && filesOf[key] !== undefined)) tell(s.title, s.state === "done" && ways[k] === "into" ? (s.where ? "In " + s.where + "." : "") : "")
            }
        }
        filesOf = said
        filesHeld = held
    }
    function videoWords(p, what, its, a) { return (p.name || "The other PC") + " " + (what === "window" ? a : its) + " " + (what === "window" ? "window" : what) }
    // A small desktop message, only while the window isn't in front (or
    // `always`). Whether it was shown.
    function tell(title, text, always) {
        if ((inFront && !always) || !trayLoader.item || !trayLoader.item.available) return false
        trayLoader.item.showMessage(title, text)
        return true
    }
    Connections { target: window.link; function onRevisionChanged() { window.followVideo(); window.followFiles() } }
    // Meters only move while they can be seen: Your PCs on screen, with a
    // PC online that sound can move with (not paused or set to Off).
    Binding {
        target: window.link; property: "metering"
        value: window.visible && window.visibility !== Window.Minimized && window.page === 0
               && window.link.peers.some(function (p) { return p.online === true && p.paused !== true && p.mode !== "off" })
    }

    Item {
        id: root
        objectName: "root"
        anchors.fill: parent
        Rectangle {
            anchors.fill: parent
            gradient: Gradient { GradientStop { position: 0; color: window.t.bg } GradientStop { position: 1; color: window.t.bg2 } }
        }

        Rectangle {
            id: rail
            visible: !(window.link && window.link.firstRun)
            width: visible ? 76 : 0; height: parent.height
            color: window.t.rail
            border.color: window.t.light ? window.t.border : "transparent"
            Rectangle { visible: window.t.glow; anchors.right: parent.right; width: 1; height: parent.height; color: "#18ffffff" }
            Image { source: "images/lantern-link-64.png"; width: 36; height: 36; smooth: true; mipmap: true; anchors.horizontalCenter: parent.horizontalCenter; y: 12 }
            Item {
                visible: window.ownBar; width: parent.width; height: 56
                DragHandler { target: null; onActiveChanged: if (active) window.startSystemMove() }
            }
            Column {
                anchors.horizontalCenter: parent.horizontalCenter; y: 64; spacing: 10
                Repeater {
                    id: navRep
                    model: [["pcs", "Your PCs", 0], ["add", "Add a PC", 1], ["away", "A PC in another home", 2], ["gear", "Settings", 3]]
                    Rectangle {
                        id: navItem
                        required property var modelData
                        readonly property bool on: modelData[2] === window.page
                        objectName: "nav:" + modelData[2]
                        width: 56; height: 56
                        radius: window.t.metal ? 6 : (window.t.glow ? 18 : Math.min(window.t.radius + 6, 28))
                        color: on ? (window.t.metal ? "#2d3a2b" : Theme.tint(window.t.accent, 0.14))
                                  : (navArea.containsMouse ? Theme.tint(window.t.text, 0.06) : "transparent")
                        border.color: on && window.t.metal ? window.t.accent : (activeFocus ? window.t.accent : "transparent")
                        border.width: (on && window.t.metal) || activeFocus ? 1 : 0
                        activeFocusOnTab: true
                        readonly property bool waits: modelData[2] === 0 && window.waitingText !== ""
                        Accessible.role: Accessible.PageTab; Accessible.name: modelData[1] + (waits ? ", a file is waiting" : "")
                        Accessible.selectable: true; Accessible.selected: navItem.on
                        Keys.onPressed: (e) => { if (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter) { window.page = navItem.modelData[2]; e.accepted = true } }
                        Accessible.onPressAction: window.page = navItem.modelData[2]
                        FocusRing { }
                        Rectangle { visible: navItem.on && !window.t.metal; width: 3; height: 26; radius: 2; color: window.t.accent; anchors.verticalCenter: parent.verticalCenter; x: -10 }
                        Icon { anchors.centerIn: parent; name: navItem.modelData[0]; width: 28; height: 28; color: navItem.on ? window.t.accent : window.t.dim }
                        Rectangle { objectName: navItem.modelData[2] === 0 ? "nav:waits" : ""; visible: navItem.waits; width: 12; height: 12; radius: 6; x: 36; y: 10; color: window.t.warn; border.width: 2; border.color: window.t.rail }
                        MouseArea { id: navArea; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: window.page = navItem.modelData[2] }
                        ToolTip.visible: navArea.containsMouse; ToolTip.delay: 500; ToolTip.text: modelData[1]
                    }
                }
            }
        }

        TitleBar {
            id: titleBar
            objectName: "titlebar"
            visible: window.ownBar
            win: window
            anchors.left: rail.right; anchors.right: parent.right; anchors.top: parent.top
            height: window.ownBar ? 34 : 0
            onMinimizeClicked: window.minimizeButton()
            onMaximizeClicked: window.maximizeButton()
            onCloseClicked: window.close()
        }

        ShowingBar { id: showingBar; objectName: "showing"; anchors.left: rail.right; anchors.right: parent.right; anchors.top: titleBar.bottom; link: window.link }

        WaitingBar { id: waitingBar; objectName: "waiting"; visible: window.waitingText !== "" && window.page !== 0 && !area.welcome; anchors.left: rail.right; anchors.right: parent.right; anchors.top: showingBar.bottom; text: window.waitingText; onOpen: window.openWaiting() }

        Item {
            id: area
            objectName: "area"
            anchors.left: rail.right; anchors.right: parent.right; anchors.top: waitingBar.bottom; anchors.bottom: parent.bottom
            // Clear of the strip that resizes the window from its right edge,
            // so a page's scroll bar can be dragged along its whole width.
            anchors.rightMargin: window.resizeEdges ? 6 : 0
            readonly property bool welcome: window.link ? window.link.firstRun : false
            WelcomePage { objectName: "page:welcome"; anchors.fill: parent; visible: area.welcome; link: window.link; windows: window.windows; trayWorks: window.trayWorks; onDone: { window.page = (window.link && window.link.pairState === "code") ? 1 : 0; Qt.callLater(window.focusRail) } }
            PcsPage { id: pcsPage; objectName: "page:0"; anchors.fill: parent; visible: !area.welcome && window.page === 0; link: window.link; windows: window.windows; onRename: { window.page = 3; settingsPage.focusName() } onAddPc: window.page = 1 }
            AddPage { id: addPage; objectName: "page:1"; anchors.fill: parent; visible: !area.welcome && window.page === 1; link: window.link; onFinished: window.page = 0 }
            AwayPage { objectName: "page:2"; anchors.fill: parent; visible: !area.welcome && window.page === 2; link: window.link; onCodeShown: { window.page = 1; Qt.callLater(addPage.showStep) } }
            SettingsPage { id: settingsPage; objectName: "page:3"; anchors.fill: parent; visible: !area.welcome && window.page === 3; link: window.link; windows: window.windows; trayWorks: window.trayWorks; ownBar: window.ownBar }
        }

        // With our own title bar the window has no frame, so these thin
        // strips along the edges and corners resize it.
        Repeater {
            model: [
                [Qt.LeftEdge, 0, 0, 6, -1, Qt.SizeHorCursor], [Qt.RightEdge, -6, 0, 6, -1, Qt.SizeHorCursor],
                [Qt.TopEdge, 0, 0, -1, 4, Qt.SizeVerCursor], [Qt.BottomEdge, 0, -6, -1, 6, Qt.SizeVerCursor],
                [Qt.LeftEdge | Qt.TopEdge, 0, 0, 10, 10, Qt.SizeFDiagCursor], [Qt.RightEdge | Qt.BottomEdge, -10, -10, 10, 10, Qt.SizeFDiagCursor],
                [Qt.RightEdge | Qt.TopEdge, -10, 0, 10, 10, Qt.SizeBDiagCursor], [Qt.LeftEdge | Qt.BottomEdge, 0, -10, 10, 10, Qt.SizeBDiagCursor]
            ]
            Item {
                required property var modelData
                objectName: "resize:" + modelData[0]
                visible: window.resizeEdges
                z: 100
                x: modelData[1] < 0 ? root.width + modelData[1] : 0
                y: modelData[2] < 0 ? root.height + modelData[2] : 0
                width: modelData[3] < 0 ? root.width : modelData[3]
                height: modelData[4] < 0 ? root.height : modelData[4]
                HoverHandler { cursorShape: modelData[5] }
                DragHandler { target: null; onActiveChanged: if (active) window.startSystemResize(modelData[0]) }
            }
        }
    }
}
