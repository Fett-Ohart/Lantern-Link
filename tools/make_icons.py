# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# Turns our copy of the Solar icon set (assets/vendor/solar, CC BY 4.0, by
# 480 Design) into a QML singleton of path strings, so Icon.qml can draw them
# with Canvas (no Qt SVG module needed). Same tool and set as Lantern Audio.
#
#   python3 tools/make_icons.py assets/vendor app/qml/LanternLink/style/IconPaths.qml
#
# Each icon becomes a list of layers. A layer is one or more SVG shapes that
# are drawn the same way: filled or stroked, at an opacity (two-tone sets
# draw their lighter half as a second layer).
import json, os, re, sys
import xml.etree.ElementTree as ET

vendor, out = sys.argv[1], sys.argv[2]

# our name -> the icon in the set. A trailing "/" means "draw a slash across it",
# and a leading "!" draws every layer at full strength.
NAMES = ["pcs", "add", "away", "gear", "lock", "laptop", "ok", "eye", "eye-off", "copy", "router", "home",
         "shield", "bug", "pause", "play", "remove", "chev", "check", "tray", "warn", "link", "refresh"]
SETS = {
    "solar": ("iconify", "solar/icons.json", "-bold-duotone",
              ["monitor", "add-circle", "global", "settings", "lock-keyhole", "laptop", "check-circle", "eye", "eye-closed",
               "copy", "wi-fi-router", "home-wifi", "shield-check", "bug", "pause-circle", "play-circle", "trash-bin-trash",
               "!alt-arrow-down", "!check", "inbox-in", "danger-triangle", "link", "refresh"]),
}

NUM = r"[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?"
def f(v): return float(v)
def absolute_start(d):
    # Each SVG <path> starts fresh, so a leading "m" means an absolute point.
    # Joined into one path it would be read as relative, so make it "M", and
    # keep any pairs after it relative with an explicit "l".
    d = d.strip()
    if not d.startswith("m"): return d
    m = re.match(r"m\s*(" + NUM + r")\s*,?\s*(" + NUM + r")\s*,?\s*(.*)", d, re.S)
    x, y, rest = m.groups()
    if rest and re.match(r"[-+.\d]", rest): rest = "l" + rest
    return f"M{x} {y}" + rest
def shape_d(tag, a):
    if tag == "path": return absolute_start(a["d"])
    if tag == "line": return f"M{a['x1']} {a['y1']}L{a['x2']} {a['y2']}"
    if tag in ("polyline", "polygon"):
        p = re.split(r"[ ,]+", a["points"].strip()); pts = list(zip(p[0::2], p[1::2]))
        return "M" + "L".join(f"{x} {y}" for x, y in pts) + ("Z" if tag == "polygon" else "")
    if tag in ("circle", "ellipse"):
        cx, cy = f(a.get("cx", 0)), f(a.get("cy", 0)); rx = f(a.get("r", a.get("rx", 0))); ry = f(a.get("r", a.get("ry", 0)))
        return f"M{cx-rx} {cy}a{rx} {ry} 0 1 0 {2*rx} 0a{rx} {ry} 0 1 0 {-2*rx} 0Z"
    if tag == "rect":
        x, y, w, h = f(a.get("x", 0)), f(a.get("y", 0)), f(a["width"]), f(a["height"]); r = f(a.get("rx", a.get("ry", 0)))
        r = min(r, w / 2, h / 2)
        if r == 0: return f"M{x} {y}h{w}v{h}h{-w}Z"
        return (f"M{x+r} {y}h{w-2*r}a{r} {r} 0 0 1 {r} {r}v{h-2*r}a{r} {r} 0 0 1 {-r} {r}"
                f"h{-(w-2*r)}a{r} {r} 0 0 1 {-r} {-r}v{-(h-2*r)}a{r} {r} 0 0 1 {r} {-r}Z")
    raise SystemExit("unknown element " + tag)

def layers_of(root):
    """Walk the SVG, carrying fill, stroke and opacity down from groups."""
    shapes = []
    def walk(el, st):
        st = dict(st)
        for k in ("fill", "stroke", "stroke-width", "fill-rule"):
            if k in el.attrib: st[k] = el.attrib[k]
        if "opacity" in el.attrib: st["opacity"] = st["opacity"] * f(el.attrib["opacity"])
        tag = el.tag.split("}")[-1]
        if tag in ("g", "svg"):
            for c in el: walk(c, st)
            return
        if tag in ("title", "desc", "defs"): return
        d = shape_d(tag, el.attrib)
        rule = "evenodd" if st.get("fill-rule") == "evenodd" else "nonzero"
        if st.get("fill", "black") != "none":
            shapes.append(("fill", round(st["opacity"], 3), 0, rule, d))
        if st.get("stroke", "none") != "none":
            shapes.append(("stroke", round(st["opacity"], 3), f(st.get("stroke-width", 1)), "nonzero", d))
    walk(root, {"opacity": 1.0})
    # Join shapes drawn the same way into one layer, keeping their order.
    layers = []
    for mode, op, lw, rule, d in shapes:
        if layers and (layers[-1]["mode"], layers[-1]["op"], layers[-1]["lw"], layers[-1]["rule"]) == (mode, op, lw, rule):
            layers[-1]["d"] += " " + d
        else:
            layers.append({"mode": mode, "op": op, "lw": lw, "rule": rule, "d": d})
    return layers

ICONIFY = {}
def load(kind, where, suffix, name):
    if kind == "svgdir":
        return ET.parse(os.path.join(vendor, where, name + suffix + ".svg")).getroot()
    if where not in ICONIFY: ICONIFY[where] = json.load(open(os.path.join(vendor, where)))
    j = ICONIFY[where]
    key = name + suffix
    alias = j.get("aliases", {}).get(key)
    icon = j["icons"].get(key) or (alias and j["icons"][alias["parent"]])
    if not icon: raise SystemExit(f"{where}: no icon {key}")
    return ET.fromstring('<svg xmlns="http://www.w3.org/2000/svg">' + icon["body"] + "</svg>")

sets = {}
for set_name, (kind, where, suffix, names) in SETS.items():
    assert len(names) == len(NAMES), set_name
    icons, vb = {}, 24.0
    for ours, src in zip(NAMES, names):
        name, full = src.rstrip("/"), src.startswith("!")
        name = name.lstrip("!")
        root = load(kind, where, suffix, name)
        if "viewBox" in root.attrib: vb = f(root.attrib["viewBox"].split()[2])
        layers = layers_of(root)
        if full:
            for ly in layers: ly["op"] = 1
        icons[ours] = {"layers": layers, "slash": src.endswith("/")}
    sets[set_name] = {"vb": vb, "icons": icons}

with open(out, "w") as o:
    o.write("// SPDX-License-Identifier: GPL-3.0-or-later AND CC-BY-4.0\n"
            "// Copyright (C) 2026 Lantern Link contributors\n"
            "// Made by tools/make_icons.py from our copy of the Solar icon set in\n"
            "// assets/vendor/solar: Solar icons by 480 Design, CC BY 4.0, turned into\n"
            "// drawing paths (see THIRD_PARTY_NOTICES.md). Don't edit by hand.\n"
            "pragma Singleton\nimport QtQuick\n\nQtObject {\n"
            "    readonly property var solar: (" + json.dumps(sets["solar"], separators=(",", ":")) + ")\n}\n")
print("ok", {k: (v["vb"], len(v["icons"])) for k, v in sets.items()})
