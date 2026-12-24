// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A drop-down list in the app's style.
import QtQuick
import QtQuick.Controls.Basic
import LanternLink

ComboBox {
    id: cb
    readonly property var t: Theme.c
    // The entry to show. A new list (a device plugged in) makes ComboBox go
    // back to the first entry by itself, so it's put back each time.
    property int chosen: 0
    currentIndex: chosen
    onModelChanged: Qt.callLater(cb.showChosen)
    onChosenChanged: showChosen()
    function showChosen() { if (currentIndex !== chosen) currentIndex = chosen }
    // What the list is for; the screen reader hears it with the entry
    // that's picked.
    property string label: ""
    // Shown when nothing is picked (chosen is -1).
    property string hint: ""
    displayText: currentIndex < 0 && hint !== "" ? hint : currentText
    Accessible.name: label + ": " + displayText
    implicitWidth: 260; implicitHeight: 38
    font.family: Theme.font; font.pixelSize: 13
    // Device names, exactly as other apps list them: never in capitals.
    contentItem: Txt { font.capitalization: Font.MixedCase; leftPadding: 12; rightPadding: 30; text: cb.displayText; verticalAlignment: Text.AlignVCenter; elide: Text.ElideRight }
    indicator: Icon { name: "chev"; width: 14; height: 14; color: cb.t.dim; x: cb.width - width - 12; y: (cb.height - height) / 2 }
    background: Rectangle { radius: 10; color: cb.t.well; border.color: cb.activeFocus ? cb.t.accent : cb.t.border }
    delegate: ItemDelegate {
        required property int index
        required property var modelData
        width: cb.width
        contentItem: Txt { text: modelData; font.capitalization: Font.MixedCase; font.pixelSize: 13; color: index === cb.highlightedIndex ? cb.t.onAccent : cb.t.text }
        background: Rectangle { color: index === cb.highlightedIndex ? cb.t.accent : cb.t.bg }
    }
    popup.background: Rectangle { color: cb.t.bg; border.color: cb.t.border; radius: 8 }
}
