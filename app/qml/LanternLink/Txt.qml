// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Text in the current style's font and colors.
import QtQuick
import LanternLink

Text {
    id: txt
    property bool caps: false
    // The text's width on one line, whatever width it's given. Use this,
    // not implicitWidth, in "as wide as the text, but no wider than ...":
    // on Qt 6.4 implicitWidth moves as the width changes and the two chase
    // each other (a binding loop).
    readonly property real naturalWidth: Math.ceil(metrics.advanceWidth)
    TextMetrics { id: metrics; font: txt.font; text: txt.text }
    color: Theme.c.text
    // Plain text always: names come from people, files and devices, and
    // must never be read as formatting or pictures to load.
    textFormat: Text.PlainText
    font.family: Theme.font
    font.pixelSize: 13
    font.capitalization: (Theme.c.upper || caps) ? Font.AllUppercase : Font.MixedCase
    font.letterSpacing: Theme.c.upper ? 0.6 : 0
}
