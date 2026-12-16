// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A Copy button that says "Copied" for two seconds, so you know it worked.
import QtQuick
import LanternLink

PillButton {
    id: cb
    property string label: "Copy"
    property string what: ""
    // Optional: a function giving the newest text at the moment of the click
    // (for text that keeps changing, like the report).
    property var fresh: null
    property bool copied: false
    icon: copied ? "ok" : "copy"
    text: copied ? "Copied" : label
    onClicked: { copier.copyText(fresh ? fresh() : what); copied = true; back.restart() }
    onVisibleChanged: if (!visible) { copied = false; back.stop() }
    Copier { id: copier }
    Timer { id: back; interval: 2000; onTriggered: cb.copied = false }
}
