// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Settings: the look, this PC's name, the window and tray, help and credits.
import QtQuick
import LanternLink

Page {
    id: pg
    property var link
    property bool windows: false
    property bool showReport: false
    property string reportNow: ""
    function refreshReport() { reportNow = link ? link.reportText() : ""; return reportNow }
    // The report is remade only while it can be seen: open, on this page, in
    // a window that isn't hidden in the tray or minimized.
    readonly property bool reportSeen: showReport && visible && pg.Window.visibility !== Window.Hidden && pg.Window.visibility !== Window.Minimized
    onReportSeenChanged: if (reportSeen) refreshReport()
    Connections { target: pg.link; enabled: pg.reportSeen; function onRevisionChanged() { pg.refreshReport() } }
    property bool trayWorks: true
    property bool ownBar: true
    title: "Settings"
    // The look is saved with the other settings, so it's the same next time.
    function pickStyle(n) { Theme.name = n; if (link) link.style = n }
    // Set when another PC's request takes the window away mid-typing: the
    // name isn't saved then, and is still there to finish on coming back.
    property bool holdName: false
    // Quitting saves a name typed before going to another app.
    function saveName() { if (link && nameField.edited && nameField.text.trim() !== "") { link.rename(nameField.text.replace(/[\r\n\t\u0085\u2028\u2029]+/g, " ")); nameField.edited = false } }
    onVisibleChanged: { if (visible) holdName = false; else showReport = false }
    function focusName() { nameField.forceActiveFocus(); nameField.selectAll() }

    Card {
        width: pg.contentW
        Column {
            width: parent.width; spacing: 12
            Txt { text: "Look"; font.pixelSize: 15; font.weight: Font.Bold }
            Grid {
                columns: width > 640 ? 4 : 2; spacing: 10; width: parent.width
                Repeater {
                    model: Theme.order
                    Rectangle {
                        id: sc
                        required property string modelData
                        readonly property var s: Theme.styles[modelData]
                        readonly property bool on: Theme.name === modelData
                        objectName: "style:" + modelData
                        width: (parent.width - (parent.columns - 1) * 10) / parent.columns; height: 92
                        radius: 12; color: s.bg; border.width: 2; border.color: on ? s.accent : "transparent"
                        activeFocusOnTab: true
                        Accessible.role: Accessible.RadioButton; Accessible.name: s.label; Accessible.checked: on
                        Accessible.onPressAction: pg.pickStyle(sc.modelData)
                        Accessible.onToggleAction: pg.pickStyle(sc.modelData)
                        Keys.onPressed: (e) => { if (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter) { pg.pickStyle(sc.modelData); e.accepted = true } }
                        FocusRing { }
                        Column {
                            x: 12; y: 12; width: parent.width - 24; spacing: 6
                            Rectangle { width: parent.width * 0.6; height: 8; radius: 4; color: sc.s.accent }
                            Text { text: sc.s.label; color: sc.s.text; font.family: Theme.font; font.pixelSize: 14; font.weight: Font.Bold; font.capitalization: sc.s.upper ? Font.AllUppercase : Font.MixedCase }
                            Text { text: sc.s.about; color: sc.s.dim; font.family: Theme.font; font.pixelSize: 11; width: parent.width; wrapMode: Text.WordWrap }
                        }
                        MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: pg.pickStyle(sc.modelData) }
                    }
                }
            }
        }
    }

    Card {
        width: pg.contentW
        Column {
            width: parent.width; spacing: 10
            Txt { text: "This PC's name"; font.pixelSize: 15; font.weight: Font.Bold }
            Field {
                id: nameField; objectName: "settings:name"; width: 300; maximumLength: 40
                placeholderText: "Lantern PC"; Accessible.name: "This PC's name"
                Component.onCompleted: text = pg.link ? pg.link.name : ""   // kept up to date below, never while being typed in
                // Only a name the person typed is saved; otherwise show the current one.
                    property bool edited: false
                    onTextEdited: edited = true
                    onEditingFinished: if (pg.link && !(pg.holdName && !pg.visible) && !leftForAnotherApp()) { if (meantToSave() && edited) pg.link.rename(text.replace(/[\r\n\t\u0085\u2028\u2029]+/g, " ")); edited = false; text = pg.link.name }
            }
            Note { width: parent.width; text: "Your other PCs see this name. Your computer's own name is never sent. To use \"Lantern PC\", empty the box and press Enter." }
        }
    }

    Card {
        width: pg.contentW
        Column {
            width: parent.width; spacing: 12
            Txt { text: "Window and tray"; font.pixelSize: 15; font.weight: Font.Bold }
            Toggle { objectName: "settings:login"; label: pg.windows ? "Start with Windows" : "Start when I log in"; checked: pg.link ? pg.link.startAtLogin : true; onToggled: (on) => pg.link.startAtLogin = on }
            Note { objectName: "settings:logintrouble"; width: parent.width; tone: "warn"; icon: "warn"; text: pg.link && pg.link.loginTrouble ? pg.link.loginTrouble : ""; visible: text !== "" }
            Toggle { objectName: "settings:close"; enabled: pg.trayWorks; label: "Close button hides to the tray"; checked: pg.trayWorks && (pg.link ? pg.link.closeToTray : true); onToggled: (on) => pg.link.closeToTray = on }
            Toggle { objectName: "settings:min"; enabled: pg.trayWorks && pg.ownBar; label: "Minimize button hides to the tray"; checked: pg.trayWorks && pg.ownBar && (pg.link ? pg.link.minimizeToTray : true); onToggled: (on) => pg.link.minimizeToTray = on }
            Toggle { objectName: "settings:bar"; label: "Use Lantern Link's own title bar"; checked: pg.link ? pg.link.ownTitleBar : true; onToggled: (on) => pg.link.ownTitleBar = on }
            Note {
                objectName: "settings:traynote"; width: parent.width
                text: !pg.trayWorks ? "Your desktop has no tray, so Close quits Lantern Link and Minimize minimizes it. Quitting stops all sound."
                    : !pg.ownBar ? "The tray menu has Quit, which really closes Lantern Link and stops all sound. Hiding with Minimize needs Lantern Link's own title bar."
                    : "The tray menu has Quit, which really closes Lantern Link and stops all sound."
            }
        }
    }

    Card {
        width: pg.contentW
        Column {
            width: parent.width; spacing: 12
            Txt { text: "Files from your PCs"; font.pixelSize: 15; font.weight: Font.Bold }
            Txt {
                objectName: "settings:filesfolder"; width: parent.width; wrapMode: Text.Wrap; font.capitalization: Font.MixedCase
                text: pg.link && pg.link.filesFolder ? pg.link.filesFolder : "\"Lantern Link\" in your Downloads"
            }
            Flow {
                width: parent.width; spacing: 8
                PillButton { objectName: "settings:filespick"; about: "for files from your PCs"; text: "Pick a folder..."; onClicked: pg.link.filesPickAlways() }
                PillButton { objectName: "settings:filesreset"; visible: pg.link !== null && pg.link.filesFolder !== ""; text: "Use Downloads"; onClicked: pg.link.setFilesFolder("") }
            }
            Note { width: parent.width; text: "Files you say yes to go there. Lantern Link still asks every time." }
        }
    }

    Card {
        width: pg.contentW
        visible: pg.link !== null && pg.link.videoCardThere === true
        Column {
            width: parent.width; spacing: 12
            Txt { text: "Video"; font.pixelSize: 15; font.weight: Font.Bold }
            Toggle { objectName: "settings:videocard"; label: "Use the graphics card for video (Experimental)"; helpName: "videocard"; help: "Newer graphics cards can make AV1 video, which looks better at the same speed and leaves the processor free for games. Lantern Link tests the card for a moment first and uses the processor when the test fails or the other PC can't show AV1. It's new and hasn't been tried on many cards, so turn it off if the video looks wrong."; checked: pg.link ? pg.link.videoCard === true : true; onToggled: (on) => pg.link.videoCard = on }
            Note { objectName: "settings:videocardnote"; width: parent.width; tone: "warn"; icon: "warn"; text: pg.link && pg.link.videoCardNote ? pg.link.videoCardNote : ""; visible: text !== "" }
        }
    }

    // About Lantern Link itself. It only looks online when this is pressed.
    Card {
        width: pg.contentW
        Column {
            id: news
            width: parent.width; spacing: 10
            property var s: pg.link ? pg.link.appUpdate("") : ({ step: "", version: "", apt: false })
            property string openedLink: ""
            readonly property bool busy: s.step === "checking" || s.step === "installing"
            function press() {
                if (busy) return
                if (s.step === "newer" && !s.apt) {
                    openedLink = "https://github.com/Fett-Ohart/Lantern-Link/releases"
                    if (pg.link.simUpdate === undefined) Qt.openUrlExternally(openedLink)
                } else s = pg.link.appUpdate(s.step === "newer" ? "install" : "check")
            }
            Timer { interval: 300; repeat: true; running: news.busy; onTriggered: news.s = pg.link.appUpdate("") }
            Txt { objectName: "settings:version"; text: "Lantern Link" + (pg.link && pg.link.version ? " " + pg.link.version : ""); font.pixelSize: 15; font.weight: Font.Bold }
            Note {
                objectName: "settings:news"; width: parent.width
                text: news.s.step === "checking" ? "Looking..."
                    : news.s.step === "newest" ? "You have the newest version."
                    : news.s.step === "newer" ? (news.s.apt ? "Lantern Link " + news.s.version + " is out. Your computer asks for your password, then only Lantern Link is updated. Your settings stay."
                                                            : "Lantern Link " + news.s.version + " is out. The download page has the file for your computer.")
                    : news.s.step === "unknown" ? "Couldn't check right now. Is the internet working? Try again in a moment."
                    : news.s.step === "installing" ? "Updating to " + news.s.version + "... You can keep using Lantern Link."
                    : news.s.step === "installed" ? "Lantern Link " + news.s.version + " is installed. Quit Lantern Link and open it again to use it."
                    : news.s.step === "notinstalled" ? news.s.version + " couldn't be installed right now. It can take an hour until your computer finds a new version. Try again later, or let your Update Manager bring it."
                    : news.s.apt ? "New versions also show up in your computer's Update Manager by themselves."
                    : "Lantern Link only looks online for a new version when you press this, and sends nothing about you."
            }
            PillButton { objectName: "settings:newspress"; visible: news.s.step !== "installed"; enabled: !news.busy; text: news.s.step === "newer" ? (news.s.apt ? "Update now" : "Open the download page") : "Check for updates"; onClicked: news.press() }
        }
    }

    Card {
        width: pg.contentW
        Column {
            width: parent.width; spacing: 10
            Txt { text: "Help"; font.pixelSize: 15; font.weight: Font.Bold }
            Row {
                spacing: 10
                PillButton {
                    id: reportBtn; objectName: "settings:report"; icon: "bug"; text: "Report a problem"
                    onClicked: {
                        if (pg.showReport && copyRep.activeFocus) reportBtn.forceActiveFocus()
                        pg.showReport = !pg.showReport
                        if (pg.showReport) copyRep.forceActiveFocus()
                    }
                }
                Info { name: "report"; anchors.verticalCenter: parent.verticalCenter; text: "Makes a short report you can read, then copy into a message or a bug report. It holds the app version, your system's name (like Linux Mint), your settings, how many packets were sent or turned away, and how the connection to each PC is doing (as PC 1, PC 2), never addresses, keys, codes or PC names." }
            }
            Rectangle {
                visible: pg.showReport; width: parent.width; height: rep.implicitHeight + 20; radius: 10; color: pg.t.well; border.color: pg.t.border
                Txt { id: rep; objectName: "settings:reporttext"; x: 12; y: 10; width: parent.width - 24; wrapMode: Text.WordWrap; font.family: "monospace"; font.pixelSize: 12; caps: false; font.capitalization: Font.MixedCase; text: pg.reportNow }
            }
            CopyButton { id: copyRep; visible: pg.showReport; objectName: "settings:copyreport"; label: "Copy the report"; what: rep.text; fresh: pg.refreshReport }
            // Made only while it shows (it reads the system's name and asks the
            // engine), and kept up to date every second, since packet counts
            // change without anything else changing. Not while the window is
            // hidden in the tray or minimized.
            Timer { interval: 1000; repeat: true; triggeredOnStart: true; running: pg.reportSeen; onTriggered: pg.refreshReport() }
        }
    }

    Item {
        // Dash stands in the page's own corner, right of the text and a little under it.
        width: pg.contentW; height: Math.max(credit.height, dash.height - 26)
        Txt {
            id: credit; objectName: "settings:credit"
            width: Math.min(parent.width, dash.x - 24); wrapMode: Text.WordWrap; font.pixelSize: 12; color: pg.t.dim; lineHeight: 1.2
            text: "Lantern Link" + (pg.link && pg.link.version ? " " + pg.link.version : "") + " · free and open source (GPL-3.0-or-later) · made for Lantern Audio and works on its own. Not made by or linked to Beacn. Font: Manrope (SIL Open Font License). Solar icons by 480 Design, CC BY 4.0."
        }
        WavingDash { id: dash; objectName: "settings:dash"; x: pg.width - 2 * 32 + 14 - width; y: parent.height + 26 - height; flick: pg; ground: pg.t.bg; ink: pg.t.text; light: pg.t.light }
    }
    // A new name from elsewhere shows here, but never over a name being typed.
    onLinkChanged: nameField.text = link ? link.name : ""
    Connections {
        target: pg.link
        function onNameChanged() { if (!nameField.activeFocus) nameField.text = pg.link.name }
    }
}
