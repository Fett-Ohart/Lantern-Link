// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A panel whose height follows what's inside it. Put a Column (or anything)
// inside; it gets 20 px of room on each side.
import QtQuick
import LanternLink

Panel {
    id: card
    property int pad: 20
    default property alias content: body.data
    // What lies over the whole card, edges too.
    property alias overlay: over.data
    implicitHeight: body.childrenRect.height + 2 * pad
    Item { id: body; x: card.pad; y: card.pad; width: card.width - 2 * card.pad; height: childrenRect.height }
    Item { id: over; anchors.fill: parent }
}
