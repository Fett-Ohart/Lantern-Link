# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# Draws the app icon, the README banner and the GitHub social preview in
# assets/. (The pictures of the window in assets/app are taken from the real
# app by tools/app_shots.py.) All shapes are our own drawing, in
# Lantern's default "Midnight" colours. The text uses Manrope (SIL OFL 1.1),
# which must be installed for rsvg-convert to find it (for example: copy the
# Manrope .ttf files to ~/.fonts).
#
#   python3 tools/make_pictures.py assets
#
# Needs rsvg-convert and Python's Pillow (to measure text).
import glob, math, os, re, subprocess, sys

from PIL import Image, ImageDraw, ImageFont

out = sys.argv[1]
os.makedirs(out, exist_ok=True)

BG, BG2, TEXT, DIM, FAINT = "#0b1024", "#1a0f3d", "#eef0ff", "#a6acd6", "#8088b8"
ACCENT, ACCENT2, OK = "#3fe0ff", "#ff5fd2", "#4dffb5"
CHANNELS = ["#3fe0ff", "#ff5fd2", "#8c7bff", "#4dffb5", "#ffb547", "#ff6b6b", "#5fa8ff"]


def font_file(weight):
    name = {500: "Medium", 600: "SemiBold", 700: "Bold"}.get(weight, "Regular")
    hits = glob.glob(os.path.expanduser(f"~/.fonts/Manrope-{name}.ttf"))
    return hits[0] if hits else None


def text_width(s, size, weight=600):
    f = font_file(weight)
    if not f:
        return len(s) * size * 0.55
    return ImageFont.truetype(f, round(size)).getlength(s)


def esc(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def t(x, y, s, size, weight=500, fill=TEXT, anchor="start", extra=""):
    return (f'<text x="{x:.1f}" y="{y:.1f}" font-family="Manrope" font-weight="{weight}" '
            f'font-size="{size}" fill="{fill}" text-anchor="{anchor}"{extra}>{esc(s)}</text>')


# ---------------------------------------------------------------- the icon
# A lantern sending sound both ways: our own drawing on a dark tile.
ICON_INNER = f'''
  <defs>
    <radialGradient id="ll-glow" cx="50%" cy="56%" r="40%">
      <stop offset="0" stop-color="#bff6ff"/>
      <stop offset="0.5" stop-color="{ACCENT}"/>
      <stop offset="1" stop-color="{ACCENT}" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="ll-tile" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#1a1f45"/>
      <stop offset="1" stop-color="{BG}"/>
    </linearGradient>
  </defs>
  <rect x="2" y="2" width="60" height="60" rx="14" fill="url(#ll-tile)"/>
  <circle cx="32" cy="35" r="15" fill="url(#ll-glow)" opacity="0.5"/>
  <path d="M15 24 a14 14 0 0 0 0 20" fill="none" stroke="{ACCENT}" stroke-width="3" stroke-linecap="round"/>
  <path d="M9 19 a21 21 0 0 0 0 30" fill="none" stroke="{ACCENT}" stroke-width="3" stroke-linecap="round" opacity="0.55"/>
  <path d="M49 24 a14 14 0 0 1 0 20" fill="none" stroke="{ACCENT2}" stroke-width="3" stroke-linecap="round"/>
  <path d="M55 19 a21 21 0 0 1 0 30" fill="none" stroke="{ACCENT2}" stroke-width="3" stroke-linecap="round" opacity="0.55"/>
  <path d="M26 17 a6 5.5 0 0 1 12 0" fill="none" stroke="{TEXT}" stroke-width="2.6" stroke-linecap="round"/>
  <rect x="24.5" y="17.5" width="15" height="4.5" rx="1.8" fill="{TEXT}"/>
  <path d="M25.5 22 h13 l2.3 19 h-17.6 z" fill="{ACCENT}" fill-opacity="0.25" stroke="{TEXT}" stroke-width="2.2" stroke-linejoin="round"/>
  <path d="M32 26 c3.2 4 3.2 7.2 0 10.4 c-3.2 -3.2 -3.2 -6.4 0 -10.4 z" fill="{ACCENT2}"/>
  <path d="M32 29.4 c1.6 2.3 1.6 3.9 0 5.5 c-1.6 -1.6 -1.6 -3.2 0 -5.5 z" fill="#ffe3f6"/>
  <rect x="22.5" y="41" width="19" height="4.5" rx="1.8" fill="{TEXT}"/>
'''


def icon(x, y, size):
    return f'<svg x="{x:.1f}" y="{y:.1f}" width="{size}" height="{size}" viewBox="0 0 64 64">{ICON_INNER}</svg>'


def background(w, h):
    return f'''  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#121735"/>
      <stop offset="0.6" stop-color="{BG}"/>
      <stop offset="1" stop-color="#1b0f2e"/>
    </linearGradient>
    <radialGradient id="halo" cx="0.5" cy="0.5" r="0.5">
      <stop offset="0" stop-color="{ACCENT}" stop-opacity="0.32"/>
      <stop offset="1" stop-color="{ACCENT}" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="{w}" height="{h}" fill="url(#bg)"/>'''


def wave(x0, x1, y, amp, colour, opacity, phase, width=3):
    """A soft sound wave travelling from one PC to the other."""
    pts = []
    n = 120
    for i in range(n + 1):
        x = x0 + (x1 - x0) * i / n
        env = math.sin(math.pi * i / n)
        pts.append(f"{x:.1f},{y + amp * env * math.sin(i * 0.42 + phase):.1f}")
    return (f'<polyline points="{" ".join(pts)}" fill="none" stroke="{colour}" stroke-width="{width}" '
            f'stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}"/>')


def pc(x, y, w, label, colour):
    """A simple monitor on a stand, our own drawing."""
    h = w * 0.62
    return f'''<g>
    <rect x="{x:.1f}" y="{y:.1f}" width="{w:.1f}" height="{h:.1f}" rx="{w * 0.06:.1f}" fill="#ffffff" fill-opacity="0.06" stroke="{colour}" stroke-width="3"/>
    <rect x="{x + w * 0.45:.1f}" y="{y + h:.1f}" width="{w * 0.1:.1f}" height="{w * 0.12:.1f}" fill="{colour}" opacity="0.7"/>
    <rect x="{x + w * 0.3:.1f}" y="{y + h + w * 0.12:.1f}" width="{w * 0.4:.1f}" height="{w * 0.04:.1f}" rx="{w * 0.02:.1f}" fill="{colour}" opacity="0.7"/>
    {t(x + w / 2, y + h + w * 0.3, label, round(w * 0.13), 600, DIM, "middle")}
  </g>'''


def pill(x, y, s, size, stroke=ACCENT, fill="#8fe9ff"):
    w = text_width(s, size, 600) + size * 1.6
    hgt = size * 2.0
    return (f'<rect x="{x:.1f}" y="{y:.1f}" width="{w:.0f}" height="{hgt:.1f}" rx="{hgt / 2:.1f}" fill="#ffffff" '
            f'fill-opacity="0.07" stroke="{stroke}" stroke-opacity="0.5"/>'
            + t(x + size * 0.8, y + hgt * 0.66, s, size, 600, fill)), w


def hero(w, h, icon_size, title_size, tag_size, show_pcs):
    cx = w * 0.06
    text_x = cx + icon_size + w * 0.03
    title_y = h * 0.47
    tag_y = title_y + tag_size * 1.75
    p, _ = pill(text_x, tag_y + tag_size * 1.1, "For Linux and Windows · Free software (GPL-3.0)", round(tag_size * 0.7))
    pcs = ""
    if show_pcs:
        pw = 120
        y = h - 180
        x0, x1 = w * 0.58, w - 60 - pw
        pcs = (pc(x0, y, pw, "Gaming PC", ACCENT) + pc(x1, y, pw, "Streaming PC", ACCENT2)
               + wave(x0 + pw + 18, x1 - 18, y + 38, 16, ACCENT, 0.9, 0.0)
               + wave(x0 + pw + 18, x1 - 18, y + 38, 10, ACCENT2, 0.6, 1.7, 2)
               + t((x0 + x1 + pw) / 2, y + 100, "Locked · 43 ms", 20, 600, OK, "middle"))
    else:
        pcs = (wave(w * 0.55, w - 40, h - 70, 26, ACCENT, 0.25, 0.0)
               + wave(w * 0.55, w - 40, h - 70, 18, ACCENT2, 0.2, 1.7, 2))
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">
{background(w, h)}
  {pcs}
  <circle cx="{cx + icon_size / 2:.1f}" cy="{title_y - title_size * 0.3:.1f}" r="{icon_size * 0.95:.1f}" fill="url(#halo)"/>
  {icon(cx, title_y - title_size * 0.3 - icon_size / 2, icon_size)}
  {t(text_x, title_y, "Lantern Link", title_size, 700)}
  {t(text_x, tag_y, "Sound, video and files between your own PCs", tag_size, 500, "#b9c0e8")}
  {p}
</svg>
'''


def write(name, svg, size=None):
    path = os.path.join(out, name + ".svg")
    with open(path, "w") as f:
        f.write(svg)
    png = os.path.join(out, name + (f"-{size}" if size else "") + ".png")
    cmd = ["rsvg-convert", "-o", png]
    if size:
        cmd += ["-w", str(size), "-h", str(size)]
    subprocess.run(cmd + [path], check=True)
    print("wrote", png)


icon_svg = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">\n'
            '  <!-- Lantern Link icon. Our own drawing: a lantern sending sound both ways. -->'
            + ICON_INNER + '</svg>\n')
for size in (32, 64, 256, 512):
    write("lantern-link", icon_svg, size)

def showing_picture(folder, name, color):
    """The tray icon with a dot: red while this PC shows video, amber while
    files wait for an answer."""
    im = Image.open(os.path.join(folder, "lantern-link-64.png")).convert("RGBA")
    big = Image.new("RGBA", (512, 512))
    d = ImageDraw.Draw(big)
    d.ellipse((272, 272, 508, 508), fill="#0b1024")
    d.ellipse((300, 300, 480, 480), fill=color)
    im.alpha_composite(big.resize((64, 64), Image.LANCZOS))
    im.save(os.path.join(folder, "lantern-link-%s-64.png" % name))


images = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "app", "qml", "LanternLink", "images")
showing_picture(images, "showing", "#ff3b4f")
showing_picture(images, "waiting", "#ffb02e")
write("banner", hero(1280, 400, 180, 72, 28, False))
write("social-preview", hero(1280, 640, 220, 84, 30, True))
