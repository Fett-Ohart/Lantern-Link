// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Puts text on the clipboard.
import QtQuick

TextEdit {
    visible: false
    function copyText(s) { text = s; selectAll(); copy(); text = "" }
}
