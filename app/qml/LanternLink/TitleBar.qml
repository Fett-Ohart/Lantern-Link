// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Our own title bar (Settings > Window and tray > Title bar, on by default).
// Drag it to move the window, double-click it to maximize, and use our own
// minimize, maximize and close buttons. Because the buttons are ours, the
// minimize button can hide the window to the tray even on Wayland, where the
// desktop never tells apps about its own minimize button.
import QtQuick
import QtQuick.Window
import LanternLink

Item {
    id: bar
    property var win
    signal minimizeClicked()
    signal maximizeClicked()
    signal closeClicked()
    readonly property var t: Theme.c
    readonly property bool maximized: win !== undefined && win !== null && win.visibility === Window.Maximized
    height: 34

    // Moving the window: the desktop does the actual move, so it snaps and
    // tiles like any other window.
    DragHandler {
        target: null
        grabPermissions: PointerHandler.CanTakeOverFromAnything
        onActiveChanged: if (active && bar.win) bar.win.startSystemMove()
    }
    TapHandler {
        acceptedButtons: Qt.LeftButton
        onDoubleTapped: bar.maximizeClicked()
    }

    Txt {
        objectName: "titletext"
        anchors.left: parent.left; anchors.leftMargin: 16
        anchors.right: buttons.left; anchors.rightMargin: 12; elide: Text.ElideRight
        anchors.verticalCenter: parent.verticalCenter
        text: bar.win ? bar.win.title : ""
        font.pixelSize: 12
        color: bar.t.dim
    }

    Row {
        id: buttons
        anchors.right: parent.right
        anchors.top: parent.top
        WinButton { objectName: "tb:min"; kind: "min"; tip: "Minimize"; onClicked: bar.minimizeClicked() }
        WinButton { objectName: "tb:max"; kind: bar.maximized ? "restore" : "max"; tip: bar.maximized ? "Restore" : "Maximize"; onClicked: bar.maximizeClicked() }
        WinButton { objectName: "tb:close"; kind: "close"; tip: "Close"; danger: true; onClicked: bar.closeClicked() }
    }

    component WinButton: Rectangle {
        id: b
        property string kind
        property string tip
        property bool danger: false
        signal clicked()
        width: 46; height: bar.height
        color: area.containsMouse
               ? (danger ? "#d9363e" : Theme.tint(bar.t.text, area.pressed ? 0.16 : 0.09))
               : "transparent"
        readonly property color ink: area.containsMouse && danger ? "#ffffff" : (area.containsMouse ? bar.t.text : bar.t.dim)
        Accessible.role: Accessible.Button
        Accessible.name: tip
        Accessible.onPressAction: b.clicked()
        activeFocusOnTab: true
        Keys.onPressed: (e) => { if (e.key === Qt.Key_Space || e.key === Qt.Key_Return || e.key === Qt.Key_Enter) { b.clicked(); e.accepted = true } }
        FocusRing { gap: -4 }
        Canvas {
            id: glyph
            anchors.centerIn: parent
            width: 12; height: 12
            readonly property string kind: b.kind
            readonly property color ink: b.ink
            onKindChanged: requestPaint()
            onInkChanged: requestPaint()
            onPaint: {
                var g = getContext("2d")
                g.reset()
                g.strokeStyle = ink
                g.lineWidth = 1.2
                g.beginPath()
                if (kind === "min") { g.moveTo(1, 6.5); g.lineTo(11, 6.5) }
                else if (kind === "max") { g.rect(1.5, 1.5, 9, 9) }
                else if (kind === "restore") {
                    g.rect(1.5, 3.5, 7, 7)
                    g.moveTo(3.5, 3.5); g.lineTo(3.5, 1.5); g.lineTo(10.5, 1.5); g.lineTo(10.5, 8.5); g.lineTo(8.5, 8.5)
                } else { g.moveTo(1.5, 1.5); g.lineTo(10.5, 10.5); g.moveTo(10.5, 1.5); g.lineTo(1.5, 10.5) }
                g.stroke()
            }
        }
        MouseArea { id: area; anchors.fill: parent; hoverEnabled: true; onClicked: b.clicked() }
    }
}
