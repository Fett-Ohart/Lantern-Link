// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The four art styles, the same as Lantern Audio's, all our own. Midnight
// is the default. ok and warn are the colors for good news and gentle warnings.
// Every screen reads its colors and shapes from Theme.c, so switching the
// style in Settings restyles the whole window at once.
pragma Singleton
import QtQuick

QtObject {
    id: theme
    property string name: "midnight"
    readonly property var order: ["midnight", "ember", "daylight", "console"]
    readonly property var styles: ({
        midnight: { label: "Midnight", about: "Deep blue glass with soft neon", font: "Manrope",
            bg: "#0b1024", bg2: "#1a0f3d", rail: "#0a0d1e", panel: "#12ffffff", panel2: "#0affffff", well: "#08ffffff",
            border: "#22ffffff", text: "#eef0ff", dim: "#a6acd6", faint: "#666d9c", accent: "#3fe0ff", accent2: "#ff5fd2",
            onAccent: "#0b1024", danger: "#ff4f7b", track: "#55000000", meterLo: "#3fe0ff", meterHi: "#ff5fd2", cap: "#ffffff",
            ok: "#4dffb5", warn: "#ffb547", radius: 16, capRadius: 9, ledMeter: false, glow: true, metal: false, light: false, scribble: false, upper: false,
            chan: ["#3fe0ff","#ff5fd2","#8c7bff","#4dffb5","#ffb547","#ff6b6b","#5fa8ff","#d68cff","#7af0ff"] },
        ember: { label: "Ember", about: "Warm dark with a soft brass accent", font: "Manrope",
            bg: "#15120e", bg2: "#1b1712", rail: "#100d0a", panel: "#231d17", panel2: "#2b241c", well: "#1b1712",
            border: "#3a3026", text: "#f4ece1", dim: "#a8998a", faint: "#6d6052", accent: "#d4a463", accent2: "#e8c890",
            onAccent: "#1b140c", danger: "#ff5d4a", track: "#120f0b", meterLo: "#c9a06a", meterHi: "#d97a5c", cap: "#fff4e0",
            ok: "#8fb84a", warn: "#e0c27e", radius: 10, capRadius: 4, ledMeter: false, glow: false, metal: false, light: false, scribble: false, upper: false,
            chan: ["#d4a463","#d98b6a","#56c7b8","#e0699b","#8fb84a","#e0c27e","#7fa7ff","#c78df5","#f08a5d"] },
        daylight: { label: "Daylight", about: "Soft light gray, easy on the eyes", font: "Manrope",
            bg: "#d8dde5", bg2: "#d1d7e0", rail: "#e1e5eb", panel: "#e7eaef", panel2: "#dde2e9", well: "#dde2e9",
            border: "#c3cad5", text: "#1c2430", dim: "#4a5767", faint: "#8a96a6", accent: "#2f6fed", accent2: "#5b8ff3",
            onAccent: "#ffffff", danger: "#e5484d", track: "#76839a", meterLo: "#2fb67a", meterHi: "#f0a030", cap: "#f0f2f5",
            ok: "#155f39", warn: "#7a4700", radius: 12, capRadius: 6, ledMeter: false, glow: false, metal: false, light: true, scribble: false, upper: false,
            chan: ["#2f6fed","#ef6c3a","#12a5a0","#c94fa0","#3ea34f","#e2a11b","#6a5ae0","#0f8fd8","#e0504f"] },
        console: { label: "Console", about: "Analog mixing desk: metal and LED green", font: "Manrope",
            bg: "#1a1b1d", bg2: "#202225", rail: "#141516", panel: "#34373c", panel2: "#2a2c30", well: "#1f2124",
            border: "#4a4e55", text: "#e9e6df", dim: "#bdb9b0", faint: "#6f6c66", accent: "#7dff6a", accent2: "#c8ff9c",
            onAccent: "#111111", danger: "#ff3b30", track: "#0c0d0e", meterLo: "#59e85a", meterHi: "#ff3b30", cap: "#d9d6cf",
            ok: "#7dff6a", warn: "#ffb000", radius: 3, capRadius: 1, ledMeter: true, glow: false, metal: true, light: false, scribble: true, upper: true,
            chan: ["#e8e3d6","#e8e3d6","#e8e3d6","#e8e3d6","#e8e3d6","#e8e3d6","#e8e3d6","#e8e3d6","#e8e3d6"] }
    })
    readonly property var c: styles[name] || styles.midnight
    // The app's font: Manrope (shipped in app/qml/LanternLink/fonts, SIL Open Font
    // License), in every style. The project owner picked it on Dec 15 2026.
    readonly property string font: c.font
    // Loaded here, when the first text asks for its font, so every text is
    // measured in Manrope from the start (not in the system's font first).
    readonly property list<QtObject> fontFiles: [
        FontLoader { source: "../fonts/Manrope-Bold.ttf" },
        FontLoader { source: "../fonts/Manrope-Medium.ttf" },
        FontLoader { source: "../fonts/Manrope-Regular.ttf" },
        FontLoader { source: "../fonts/Manrope-SemiBold.ttf" }
    ]

    // A PC name set apart from the words around it, so a right-to-left name
    // (Hebrew, Arabic) doesn't turn the whole line around. Missing names read
    // "the other PC".
    function pcName(s) { return "\u2068" + (s ? String(s) : "the other PC") + "\u2069" }
    // A style color (the styles hold them as "#rrggbb" text) at a given
    // strength, for hover and selected tints. Reading .r off the text itself
    // gives 0, which made every tint black.
    function tint(c, a) {
        var k = Qt.darker(c, 1.0)
        return Qt.rgba(k.r, k.g, k.b, a)
    }
    // Minutes and seconds left, as 4:05.
    function clock(secs) {
        var s = Math.max(0, Math.floor(Number(secs) || 0))
        return Math.floor(s / 60) + ":" + ("0" + s % 60).slice(-2)
    }
    // Mouse-wheel steps for a control: whole notches, with touchpad scrolling
    // added up until it makes a notch. Takes the event, so the page around
    // the control doesn't scroll as well. `area` keeps the leftover in its
    // `wheelRest` property.
    function wheelSteps(area, e) {
        e.accepted = true
        var d = e.angleDelta.y !== 0 ? e.angleDelta.y : e.pixelDelta.y * 4
        area.wheelRest += d
        var n = area.wheelRest > 0 ? Math.floor(area.wheelRest / 120) : Math.ceil(area.wheelRest / 120)
        area.wheelRest -= n * 120
        return n
    }
}
