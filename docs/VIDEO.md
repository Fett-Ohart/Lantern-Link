# Video

Lantern Link can show a screen, one window or a camera of one paired PC on
another, beside the sound. This is how it works and what it promises.

## What it promises

- **Nothing is shown until two people choose it.** On the PC with the
  picture someone picks a thing and presses Start showing. On the other PC
  someone presses Watch. Before both have happened nothing is even read: the
  camera is off, the desktop's sharing is paused, and the other PC is only
  told "a screen", "a window" or "a camera". (Start showing opens a camera
  for a moment, to say at once when it can't be used.)
- **It's always clear that it's on.** A red bar stays across the top of
  every page, with Stop showing in it. The tray icon gets a red dot, its
  text says what's shown and to whom, and its menu can stop it. The desktop
  shows a short message when the other PC starts watching while the window
  isn't in front.
- **It never starts by itself.** Not after a restart, not after Resume, not
  after linking is turned back on, and not because the other PC asks. A break
  in the network of up to two minutes (or Link starting afresh for a new name) is the only thing it carries on
  after; a PC that was closed or switched off ends it at once, both ways.
  When a PC was away for longer, or slept at all, someone presses again. So
  does the watching PC when something of another kind is shown.
- **Never the wrong thing.** When a window or camera that was picked goes
  away before Start showing, nothing takes its place by itself. When screens
  are plugged in, taken away or moved around while one of several is shown,
  showing stops at once: which is which can't be told for sure then.
- **Sound goes first on a busy PC too.** Video work stands back behind other
  programs, and on Windows the sound goes ahead of them, so a full processor
  costs pictures, not sound.
- **Always locked.** Video is sealed like the sound (ChaCha20-Poly1305), and
  the switch that can unlock sound at home doesn't touch it. It goes straight
  from one PC to the other, never through a server.
- **What's shown stays private.** Window names and picked things are never
  sent, saved or put in the problem report. The report holds the kind, the
  picture's size and counts.

## The way a picture takes

1. **Reading it.** `app/src/video_linux.rs` picks the way:
   - Wayland desktops: the desktop portal's own dialog (`app/cpp/portal.cpp`), then
     PipeWire (`app/cpp/pw_video.cpp`). Lantern Link only sees what was
     picked there.
   - X11 desktops (Linux Mint's Cinnamon): straight from the X
     server (`app/src/x11.rs`). A window is read on its own, so what covers
     it isn't shown.
   - Cameras: straight from the kernel, V4L2 (`app/src/camera.rs`).
   On Windows (`crates/lantern-link-windows/src/video_win.rs`, no driver):
   - Screens and windows: Windows.Graphics.Capture (Windows 10 version 1903
     and newer, `cpp/video.cpp`), and the older GDI way where that's missing.
     Windows may draw a yellow line around what's shown.
   - Cameras: Media Foundation.
2. **Packing it.** `crates/lantern-video` turns it into VP9 with our copy of
   libvpx, off the engine's thread. It makes the picture smaller or slower by
   itself when either PC or the network can't keep up: "Games and video" keeps
   the movement, "Text and desktop" keeps the size.
   After a PC was too busy it tries the larger size again within seconds,
   at the latest after two minutes.
   A graphics card can pack AV1 in its place (see below).
3. **Sending it.** `crates/lantern-link/src/video.rs` cuts it into pieces
   that fit one packet, spreads them out in time so the sound isn't held up,
   sends lost ones again when asked, and finds a speed the connection can
   carry (from the losses and the delay the receiver reports). Packets that
   come late in a bunch after a Wi-Fi stall, each less late than the last,
   aren't taken for a line that's too thin. Lost for good:
   the receiver asks for a fresh start (a key frame).
4. **Showing it.** The receiver puts the pieces together and unpacks them.
   Every picture carries the time it was taken; the two PCs' clocks are
   matched with pings, so picture and sound play together. If the picture is
   slower, the sound waits for it, by 120 ms at most. It goes by the usual
   picture, and only waits longer once pictures have been slow for eight
   seconds in a row: a short slow spell changes nothing.
5. **Other apps.** On Linux a watched picture is also a camera called
   "Lantern Link: video from ..." (PipeWire), for apps like OBS. It's only
   fed while an app uses it. Windows lets only signed parts installed for
   the whole PC add a camera, so there the video has a window of its own with
   nothing but the picture in it, which OBS can capture as it is.

## AV1 on graphics cards

AV1 looks better than VP9 at the same speed, and newer graphics cards pack
it by themselves, which leaves the processor free. It's used when all of
these are true, and VP9 goes on in every other case:

- the other PC says it can unpack AV1. Every copy can that has our dav1d
  (`crates/dav1d`, `crates/lantern-video/src/av1.rs`); older ones get VP9;
- this PC has such a card: on Windows through the encoder the card's driver
  gives Windows (`cpp/av1.cpp`), on Linux through VA-API, which the drivers
  for AMD's and Intel's cards offer (`crates/lantern-video/c/va_card.c`, our
  own AV1 headers in `src/av1_head.rs`). NVIDIA's driver has no VA-API for
  packing, so those get VP9 on Linux. A copy of the app looks for the card
  first, so a driver that crashes or hangs can't take the app down with it;
- the card passed a check on this very PC (`crates/lantern-video/src/card.rs`):
  it packs twelve made-up pictures at the size about to be used, Lantern Link
  unpacks them again and compares, and looks how long it took;
- the switch in Settings is on. If the app went down while a card was first
  tried, the switch turns itself off and says why.

A card packs sizes in steps of 64 x 16, so an AV1 picture starts with four
bytes that hold the size to show; the rest is cut off after unpacking. A card
that gives up three times isn't used again until the app restarts.

No real card has been tried yet, on Linux or Windows. The tests use a pretend
VA-API driver (`c/va_pretend.c`) that's strict about the rules, and pictures
libaom packed, put behind our headers and unpacked with dav1d.

## Messages between paired PCs

Both are only taken sealed, from a paired PC. Older copies of Lantern Link
drop them and never get any.

| Number | What | Holds |
| --- | --- | --- |
| 16 | a piece of video | stream, frame and piece numbers, codec, whether it's a fresh start, when it was taken, up to 1120 bytes |
| 17 | the receiver's report | what arrived, what's missing, the delay, whether it needs a fresh start |

A ping also says which codecs this PC can unpack (VP9 is 1, AV1 is 2), whether it's
watching (flag 8; flag 4 says a PC was switched off), and which kind of thing it offers (0 nothing, 1 a screen,
2 a window, 3 a camera).

## Limits

Pictures up to 8K are taken; bigger ones are refused before any memory is
used. One frame can be 4 MB at most. Speeds: up to 25 Mbit/s to another
home, more at home for the larger sizes.

## Trying it

    LANTERN_LINK_PRETEND_VIDEO=1 target/debug/lantern-link   # made-up moving pictures

- `cargo test -p lantern-link -p lantern-video -p lantern-link-app`
- Ignored tests that need a (pretend) desktop: `x11::tests` with
  `app/tests/helpers/xwin.c` under Xvfb, and
  `video_linux::tests::a_screen_shared_by_the_desktop` with
  `app/tests/helpers/fake_portal.cpp`, PipeWire and WirePlumber.
