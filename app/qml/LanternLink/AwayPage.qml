// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A PC in another home: off by default. While on, the router is asked to
// open one way in (UPnP); turning it off closes it. The home's internet
// address stays hidden until Show.
import QtQuick
import LanternLink

Page {
    id: pg
    property var link
    property bool showAddress: false
    readonly property bool on: link ? link.awayOn : false
    readonly property string router: link ? link.routerState : "open"
    title: "A PC in another home"
    sub: "Link with a PC at a friend's place over the internet. PCs at home don't need any of this."
    signal codeShown()
    // The address hides again whenever "Link with a PC in another home" changes, the router's
    // state changes or the page is left. Old error text goes too.
    onOnChanged: { showAddress = false; awayErr.text = "" }
    onRouterChanged: showAddress = false
    onVisibleChanged: if (!visible) { showAddress = false; awayErr.text = ""; theirs.text = "" }

    Toggle {
        objectName: "away:on"
        label: "Link with a PC in another home"
        checked: pg.on
        helpName: "away"
        help: "While this is on, a PC outside your home can reach this one, but only to pair with a code or to connect if already paired. Sound over the internet is always locked. Turning it off closes the way in at once."
        onToggled: (v) => pg.link.setAway(v)
    }

    Card {
        visible: !pg.on
        width: pg.contentW
        Note { width: parent.width; icon: "home"; size: 14; text: "Off. Nothing outside your home can reach this PC." }
    }

    Card {
        visible: pg.on && pg.router === "checking"
        width: pg.contentW
        Note { width: parent.width; icon: "router"; size: 14; text: "Asking your router to open one way in for Lantern Link..." }
    }

    Card {
        objectName: "away:open"
        visible: pg.on && pg.router === "open"
        width: pg.contentW
        Column {
            width: parent.width; spacing: 12
            Note { width: parent.width; icon: "router"; tone: "ok"; size: 14; text: "Your router opened one way in for Lantern Link. It closes when you turn this off." }
            readonly property bool known: pg.link ? pg.link.publicAddress !== "" : false
            Note { objectName: "away:unknown"; visible: !parent.known; width: parent.width; text: "Your router didn't say your home's internet address, so Lantern Link can't show it. The easy way: ask the other home to turn this on and send you their address, then connect to them below." }
            Txt { visible: parent.known; text: "Your home's internet address"; color: pg.t.dim }
            Row {
                visible: parent.known
                spacing: 10
                Txt {
                    objectName: "away:address"
                    readonly property bool shown: pg.showAddress && pg.link
                    text: shown ? pg.link.publicAddress : "Hidden"
                    Accessible.name: shown ? "Your home's internet address: " + text : "Your home's internet address is hidden. Press Show to see it."
                    font.pixelSize: shown ? 26 : 20; font.weight: shown ? Font.ExtraBold : Font.DemiBold
                    color: shown ? pg.t.accent : pg.t.dim; anchors.verticalCenter: parent.verticalCenter
                }
                PillButton { objectName: "away:show"; about: "Your home's internet address"; icon: pg.showAddress ? "eye-off" : "eye"; text: pg.showAddress ? "Hide" : "Show"; anchors.verticalCenter: parent.verticalCenter; onClicked: pg.showAddress = !pg.showAddress }
                CopyButton { objectName: "away:copy"; about: "Your home's internet address"; what: pg.link ? pg.link.publicAddress : ""; anchors.verticalCenter: parent.verticalCenter }
            }
            Note { visible: parent.known; width: parent.width; text: "Send it only to people you trust. They type it into Lantern Link on their PC. Their screen then shows a code, and this PC asks you to type it." }
        }
    }

    Card {
        objectName: "away:stopped"
        visible: pg.on && pg.router === "stopped"
        width: pg.contentW
        Column {
            width: parent.width; spacing: 10
            Note { width: parent.width; icon: "warn"; tone: "warn"; size: 14; text: "Lantern Link isn't connecting right now, so PCs in other homes can't reach this one." }
            Note { width: parent.width; text: pg.link ? pg.link.trouble : "" }
        }
    }

    Card {
        objectName: "away:refused"
        visible: pg.on && (pg.router === "refused" || pg.router === "silent" || pg.router === "taken")
        width: pg.contentW
        Column {
            width: parent.width; spacing: 10
            Note { width: parent.width; icon: "router"; tone: "warn"; size: 14; text: pg.router === "taken" ? "Your router's way in for Lantern Link is already open to another PC in your home, so PCs in other homes can't reach this one yet." : pg.router === "silent" ? "Your router didn't answer, so PCs in other homes can't reach this one yet." : "Your router didn't open the way in, so PCs in other homes can't reach this one yet." }
            Note { width: parent.width; text: pg.router === "taken" ? "Only one PC in a home can be reached this way at a time. To use this one, turn off \"Link with a PC in another home\" on the other PC, and this PC takes over the way in by itself in about a minute. Or, if the other home's router opens the way in, connect to them below." : pg.router === "silent" ? "Lantern Link asked for a way in, but no router answered. A VPN on this PC often causes that, since this PC can't reach your own router through it. Without a VPN: turn on UPnP in your router's settings, or let port 47801 (UDP) through to this PC by hand. Only one of the two PCs needs to be reachable, so if the other home's router opens the way in, you can connect to them below." : "To fix it, turn on UPnP in your router's settings, or let port 47801 (UDP) through to this PC by hand. Only one of the two PCs needs to be reachable, so if the other home's router opens the way in, you can connect to them below." }
            Note { visible: pg.link ? pg.link.homeOn : false; width: parent.width; text: "Linking with your PCs at home still works." }
        }
    }

    Card {
        objectName: "away:shared"
        visible: pg.on && pg.router === "shared"
        width: pg.contentW
        Column {
            width: parent.width; spacing: 10
            Note { width: parent.width; icon: "away"; tone: "warn"; size: 14; text: "PCs in other homes can't reach this one from the internet." }
            Note { width: parent.width; text: "Most often your internet provider shares one address between many homes, which no setting can change. Sometimes there's a second router in front of yours (one from your internet provider, say), and opening the way in on that one fixes it. The easy way: ask the other home to turn this on and send you their address, then connect to them below." + (pg.link && pg.link.homeOn ? " Linking with your PCs at home still works." : "") }
        }
    }

    // Connecting to a PC in another home works whatever this home's router
    // did: only one of the two PCs needs to be reachable.
    Card {
        objectName: "away:theircard"
        visible: pg.on && pg.router !== "checking" && pg.router !== "stopped"
        width: pg.contentW
        Column {
            width: parent.width; spacing: 10
            Txt { text: "Connect to a PC in another home"; font.pixelSize: 15; font.weight: Font.Bold }
            Note { width: parent.width; text: "Ask them for their home's internet address and type it here. This PC then shows a code for them to type." }
            Row {
                spacing: 8
                Field { id: theirs; objectName: "away:theirs"; width: 240; placeholderText: "their address"; Accessible.name: "Their home's internet address"; onAccepted: connectBtn.clicked() }
                PillButton { id: connectBtn; objectName: "away:connect"; text: "Connect"; anchors.verticalCenter: parent.verticalCenter; onClicked: { awayErr.text = pg.link.connectTo(theirs.text, true); if (awayErr.text === "") { theirs.text = ""; pg.codeShown() } } }
            }
            Note { id: awayErr; objectName: "away:error"; width: parent.width; tone: "warn"; visible: text !== "" }
        }
    }

    // Copying uses a hidden text box, so no extra Qt module is needed.
}
