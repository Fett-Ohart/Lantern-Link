// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A line of explanation with a small icon in front: calm, never scary.
// tone: "plain" | "ok" | "warn"
import QtQuick
import LanternLink

Item {
    id: n
    property string text: ""
    property string icon: ""
    property string tone: "plain"
    property int size: 13
    // Never in capitals, for text that holds an exact name to look for elsewhere.
    property bool exact: false
    readonly property var t: Theme.c
    readonly property color ink: tone === "ok" ? t.ok : (tone === "warn" ? t.warn : t.dim)
    implicitHeight: Math.max(body.implicitHeight, n.icon ? 20 : 0)
    Icon { id: ic; visible: n.icon !== ""; name: n.icon; width: 20; height: 20; color: n.ink; y: 0 }
    Txt {
        id: body
        x: n.icon ? 28 : 0; width: n.width - x
        text: n.text; wrapMode: Text.Wrap; font.pixelSize: n.size; lineHeight: 1.15
        color: n.tone === "plain" ? n.t.dim : n.ink
        font.capitalization: n.exact ? Font.MixedCase : (n.t.upper ? Font.AllUppercase : Font.MixedCase)
    }
}
