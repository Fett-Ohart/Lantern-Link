// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Finds an item by objectName under root.
.pragma library
function find(root, name) {
    var todo = [root]
    while (todo.length) {
        var it = todo.pop()
        if (it.objectName === name) return it
        var kids = it.children || []
        for (var i = 0; i < kids.length; i++) todo.push(kids[i])
        var data = it.data || []
        for (i = 0; i < data.length; i++) if (data[i] && data[i].objectName !== undefined && kids.indexOf && Array.prototype.indexOf.call(kids, data[i]) < 0) todo.push(data[i])
    }
    return null
}
