<p align="center">
  <img src="assets/banner.png" alt="Lantern Link: sound, video and files between your own PCs" width="100%">
</p>

# Lantern Link

Lantern Link sends live sound, and video and files if you like, from one of your PCs to another, with very
little delay: across your home network, or over the internet to a PC in
another home. Pair two PCs once with a six-digit code and they remember
each other. The sound between them is locked (encrypted) by
default, and it goes straight from one PC to the other, never through a
server.

**New in 1.0:**

- **Video:** show a screen, a window or a camera to another of your PCs.
- **Files:** drop them on a PC, and somebody there presses Save.
- **A PC in another home**, now also for PCs you already paired at home.

<p align="center">
  <img src="assets/app/your-pcs-showing.png" alt="Lantern Link showing a screen to another PC, with a red bar that says so and a Stop button" width="70%">
</p>

It works with any sound on your PC, not with any one brand of gear, so you
can use it to:

- send game sound and voice chat from a gaming PC to a streaming PC
- play a desktop's sound on a laptop in another room
- bring sound from a second PC into a recording or podcast setup
- listen to one PC through the headphones plugged into another
- send sound to a friend's or a second home's PC over the internet

## Download

From the [Releases page](https://github.com/Fett-Ohart/Lantern-Link/releases):

- **Windows 10 and 11:** the .exe. There's nothing to install. It isn't
  signed, so Windows warns first: click More info, then Run anyway.
- **Linux Mint 22, Ubuntu 24.04, Debian 13 and similar:** the .deb. Removing
  the package closes Lantern Link if it's open; your pairings and settings stay.
- **SteamOS and most other Linux systems from 2024 or newer:** the AppImage.

On Mint, Ubuntu and Debian you can also use apt:

```
sudo wget -qO /etc/apt/sources.list.d/lantern.sources https://fett-ohart.github.io/Lantern-Audio/apt/lantern.sources
sudo apt-get update
sudo apt-get install lantern-link
```

**Arch Linux** (not SteamOS: take the AppImage there). There's no ready-made
package yet, so your PC builds one from the newest published version. That took
about 8 minutes on a PC with 4 processor cores. Copy this into a terminal, as
yourself and not as root:

```
sudo pacman -Syu --needed base-devel
mkdir -p ~/lantern-link
cd ~/lantern-link
curl -fLO https://raw.githubusercontent.com/Fett-Ohart/Lantern-Link/main/packaging/arch/PKGBUILD
makepkg -sic
```

It asks for your password for the parts the build needs, and again at the end
to install Lantern Link. Then it's in your app menu.

- **Update:** quit Lantern Link from its tray icon and run the same lines again.
  `pacman -Syu` alone doesn't bring new versions of it.
- **Remove:** quit Lantern Link, then `sudo pacman -R lantern-link`. Your
  pairings and settings stay.

[Lantern Audio](https://github.com/Fett-Ohart/Lantern-Audio) has the same Link
built in, from the same code (see
[Moving the code here](docs/MOVING-THE-CODE.md)), so a PC with Lantern Audio
doesn't need this one too.

## What it can do

- **Pair once with a code:** one PC shows a six-digit code, you type it on
  the other, and from then on they find each other by themselves.
- **Send, receive or both:** for each paired PC you choose whether this PC
  sends sound to it, plays sound from it, or both at once.
- **Choose what to send:** everything you hear on this PC, one
  microphone, only the apps you choose (on Windows, one app), or one of Lantern Audio's mixes
  (the stream mix, your mix or the voice chat mix) when Lantern Audio is running.
- **Only the apps you choose:** Lantern Link adds a sound device called
  "Lantern Link: to" and the other PC's name. Point an app at it and only
  that app's sound goes to that PC.
- **Sound that arrives plays on this PC,** and is never sent back to where it
  came from. On Linux each PC has its own switch and volume, and its sound also
  gets its own device, called "Lantern Link: from" and the other PC's name, like a
  microphone, so OBS, Discord or a recording app can pick it up on its own.
- **At home or in another home:** at home there is nothing to set up. For a
  PC somewhere else, see
  [Linking with a PC in another home](#linking-with-a-pc-in-another-home).
- **Video too:** show a screen, one window or a camera to a paired PC. Nothing
  is sent until you press Start showing and someone there presses Watch, a red
  bar shows the whole time it's on, and video is always locked (see
  [docs/VIDEO.md](docs/VIDEO.md)).
- **Files too:** press Send files on a PC's card, or drop files on it. Someone
  at the other PC presses Save each time, and they go into the folder "Lantern
  Link" in its Downloads, or one you pick. Files are always locked, never replace one that's
  there, and give way to sound and video (see [docs/FILES.md](docs/FILES.md)).
- **Locked by default:** the sound is encrypted between your PCs, and
  always over the internet.
- **Check for updates:** Settings shows your version and looks for a newer
  one when you press the button, not before. On Linux Mint, Ubuntu and Debian,
  new versions also show up in your Update Manager.
- **Stays out of the way:** it can start when you log in and wait in the
  tray, and it has a Report a problem button that copies a report with no
  addresses, keys, codes or PC names in it.

## The app

The Lantern Link window is built and in this repo ([app/qml](app/qml)). It
uses the same look as Lantern Audio: the Manrope font, Solar icons and the
four styles (Midnight, Ember, Daylight and Console). It runs on the real Link
code in this repo: it finds and pairs PCs, sends and plays sound through
PipeWire, shows screens and cameras, sends files, and opens the router only while "Link with a PC in another home"
is on. These
pictures are taken from the real window, with made-up PCs. (The Windows one is
the real Windows program, run on Linux with Wine.)

| Your PCs | Add a PC |
| --- | --- |
| <img src="assets/app/your-pcs-midnight.png" alt="Your PCs: a paired PC that sends and receives, with its sound meters, and one that isn't on"> | <img src="assets/app/add-a-pc-show-code.png" alt="Add a PC: the six-digit code to type on the other PC"> |

| A PC in another home | Settings |
| --- | --- |
| <img src="assets/app/another-home-open.png" alt="A PC in another home: the router opened the way in, the address stays hidden until Show"> | <img src="assets/app/settings.png" alt="Settings: the four looks, this PC's name, window and tray options, and Report a problem"> |

| Showing a screen | A file asks first |
| --- | --- |
| <img src="assets/app/your-pcs-showing.png" alt="Showing a screen: a red bar on top of every page says so, with Stop showing in it"> | <img src="assets/app/your-pcs-file.png" alt="Another PC wants to send a file: Save, Save somewhere else, or No thanks"> |

| First start | On Windows |
| --- | --- |
| <img src="assets/app/welcome.png" alt="Welcome: name this PC and two plain choices"> | <img src="assets/app/your-pcs-windows.png" alt="The Windows program, where you pick where each PC plays the sound. On Linux, each PC has a switch and a volume there"> |

The Windows app draws its own window, so it can look a little different. On Linux, sound from another PC plays on your main output and
also comes in on its own sound device, named after that PC, which apps like
OBS can pick.

The other looks:

| Ember | Daylight | Console |
| --- | --- | --- |
| <img src="assets/app/your-pcs-ember.png" alt="Your PCs in the Ember look"> | <img src="assets/app/your-pcs-daylight.png" alt="Your PCs in the Daylight look"> | <img src="assets/app/your-pcs-console.png" alt="Your PCs in the Console look"> |

To build the app (needs Rust, the development files of Qt 6, PipeWire and
VA-API (libva), a C compiler, make, perl and nasm):

```
cargo build --release -p lantern-link-app
./target/release/lantern-link
```

To try just the window on made-up PCs (needs Python and PySide6 6.5 or newer):

```
python3 tools/run_window.py
```

Add `--style console` (or ember, daylight), `--windows` for the Windows
version, or `--welcome` for the first start. How the window talks to the
sound code is written down in [docs/APP-WINDOW.md](docs/APP-WINDOW.md).

## Linking with a PC in another home

At home, Lantern Link needs no setup: both PCs only have to be on the same
network. To link with a PC somewhere else over the internet, one of the two
PCs has to be reachable from outside on UDP port 47801:

- **Router with UPnP on:** most home routers have an automatic setting
  called UPnP. When it's on, Lantern Link asks the router to open that one
  port to this one PC while "Link with a PC in another home" is on, and
  closes it again when you turn that off.
  Nothing else on the PC is opened.
- **Router with UPnP off:** you can open the port by hand in the router's
  settings ("port forwarding": UDP port 47801 to this PC). Lantern Link
  tells you which port, and you can remove it the same way.
- **Windows Firewall:** on a Windows PC that has to be reachable, Windows
  Firewall must allow Lantern Link too. Windows asks the first time; if that
  was cancelled, allow it in Windows Security under "Firewall & network
  protection", "Allow an app through firewall".
- **A VPN on this PC** often hides your own router from Lantern Link, so it
  says no router answered. This PC can still connect to a PC whose own
  router opened the way in.
- **Shared internet address:** some internet providers share one address
  between several homes (called carrier-grade NAT). Then nothing from
  outside can reach that PC, and Lantern Link says so. If there's a second
  router in front of yours instead, opening the port on that one fixes it.
  Either way, the other PC can often be the reachable one instead.
- **One PC per home:** only one PC in a home can be reached this way at a
  time, since the router opens the port to one PC. Lantern Link says so if
  another PC already has it.

Only one of the two PCs needs to be reachable. Over the internet the sound
is always locked. We tried it once so far
(December 26, 2026), with one PC going out to the internet in another country.

## How it works

- **Pairing:** one PC shows a six-digit code and you type it on the other.
  The code itself is never sent over the network. The two PCs use it to
  prove to each other that they know it (SPAKE2), then swap and remember
  each other's keys (Noise). After that they find each other again without
  a new code. Each code is good for one try.
- **Locked sound:** every sound packet between paired PCs is sealed
  (ChaCha20-Poly1305) and checked against replays. Over the internet the
  sound is always locked. At home you can choose to turn the lock off for
  the sound only; pairing, keys and every other message stay locked.
- **No outside services:** the PCs talk straight to each other over UDP
  port 47801, the same port Lantern Audio uses between PCs at home. Nothing
  goes through a server of ours or
  anyone else's. For a PC somewhere else, Lantern Link can ask your home
  router (UPnP) to open that one port while "Link with a PC in another
  home" is on, and closes it again when you turn that off. "Check for
  updates" is the one thing that asks a server: when you press it, it reads
  the list of releases on GitHub, and it sends nothing about you or your PCs.
- **Steady sound:** sound goes in 5 ms blocks. The receiving PC keeps a
  small buffer that grows when the connection is uneven and shrinks again
  when it settles, so the delay stays as low as the connection allows.
- **Well-known security libraries:** the locking uses
  [snow](https://github.com/mcginty/snow) (the Noise Protocol Framework) and
  [spake2](https://github.com/RustCrypto/PAKEs) from RustCrypto. We don't
  write our own cryptography.

## Tested so far

- **Two Linux PCs at home (December 16, 2026):** one desktop running
  SteamOS and one laptop running Linux Mint, on the same home network, with
  the sound locked. Over 4.6 minutes, 21,312 of 21,312 sound blocks arrived
  exactly, none were lost, and the average delay was about 43 ms, with 2
  short moments where the buffer ran dry. Music and test tones played
  smoothly.
- **Windows (December 25, 2026):** a real Windows laptop and a Linux PC running
  Lantern Audio found each other, paired and played music both ways at once,
  with 15 to 28 ms of delay and no gaps heard. Closing and opening again
  brought the sound back by itself. "One app" and a microphone haven't been
  tried on a real Windows PC yet.
- **Video and files (December 26, 2026):** the same two showed a screen with sound
  in 1080p at 60 pictures a second, and sent files. A 288 MB file took
  19 to 26 seconds and arrived exactly as it was sent.
- **Two homes:** tried once on December 26, 2026: a Windows laptop at home and
  a Linux PC that went out to the internet through Brisbane (a VPN), with
  sound and a shown screen, at about 245 ms. More tries are welcome.
- **Automated tests:** every build runs unit tests, shared checks for the
  network code, tests with hostile packets, a test where two separate
  copies pair and send sound both ways, and tests that click through the
  whole window.

## Plans

- Fix the [known issues](#known-issues) below.
- Try linking more homes, with routers of many kinds.
- A signed Windows version.

## Known issues

The 14 problems that the December 16, 2026 release check found are fixed.
These are still open:

- **Video on the graphics card** is experimental: it hasn't been tried on
  a real card yet, and is off until you turn it on.
- **Windows:** the program isn't signed yet, so Windows warns
  before it runs. The Tab key doesn't move between buttons yet. On Windows 10 older than version 2004,
  "Everything you hear" also sends back what comes from the other PC.
- **One at a time on the same PC:** Lantern Audio's built-in Link and this
  app use the same network port, so only one of them can link on a PC at
  once. On different PCs they find each other.
- Bug checks keep running in rounds, and anything new they find shows up
  here.

## How to help

Lantern Link is free and open, and help of any size is welcome.

- **Try it and tell us what happened:** open an
  [issue](https://github.com/Fett-Ohart/Lantern-Link/issues) with what you
  did, what you expected, and the text from Settings, Report a problem
  (it has no addresses, keys, codes or PC names in it). Tests on other
  Linux systems, between two real PCs both ways, and between two homes are
  especially useful.
- **Fix something:** pick one of the [known issues](#known-issues), say in
  an issue that you're working on it, then send a pull request. Please run
  the tests first:

  ```
  cargo test --release --workspace
  cargo clippy --workspace --all-targets
  QT_QPA_PLATFORM=offscreen python3 -m unittest discover -s tests/ui -v   # needs PySide6 6.5 or newer
  ```

- **A few ground rules:** your work is shared under the same license
  (GPL-3.0-or-later). Write your own code, and don't copy anyone's closed
  code or artwork, Beacn's included. Outside libraries are copied into this
  repo with their licenses (see `crates/`), not downloaded at build time.
  Tests and pictures use made-up PC names and example addresses only.
- **Found a security problem?** Please don't post the details in a public
  issue. Open an issue that only says you found one, and we'll find a
  private way for you to share it.

## What's in this repo

- `app`: the Lantern Link app: its window (`app/qml`), the code that joins
  the window to the core (`app/src`) and its PipeWire sound (`app/cpp`).
- `crates/lantern-link`: the shared core: the network transport, pairing
  steps, which addresses are allowed, sending files, the router (UPnP) helper, test sounds
  and privacy-safe reports. Plain Rust with no outside libraries.
- `crates/lantern-lock`: the lock: SPAKE2 for the code, Noise for keys and
  sealing, and the key file.
- `crates/lantern-video`: packs and unpacks video, with `crates/libvpx`, our
  copy of Google's VP9 library, and `crates/dav1d`, our copy of VideoLAN's
  AV1 reader.
- `crates/snow`, `crates/spake2`: the copied security libraries, with their
  licenses and `UPSTREAM.md` notes.
- `crates/cxx`, `crates/cxx-qt`: the copied libraries that join the app's
  Rust code to its Qt window, with their licenses and `UPSTREAM.md` notes.
- `crates/lantern-link-tester`: the small test app (Linux and Windows).
- `docs`: the design notes (`LINK.md`), test steps (`LINK-TEST.md`), how
  the window talks to the sound code (`APP-WINDOW.md`) and how the code
  moved here from Lantern Audio (`MOVING-THE-CODE.md`).
- `tests/ui`: tests that click through the window.
- `tools`: helpers that run the window on made-up PCs and make the pictures.
- `assets`: the icon, banner and pictures for this page.

The copied libraries and their licenses are listed in
[crates/THIRD_PARTY_NOTICES.md](crates/THIRD_PARTY_NOTICES.md) and, for the
app, in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

To build and test it you need Rust 1.88 or newer:

```
cargo test --release --workspace
cargo build --release -p lantern-link-tester
cargo build --release -p lantern-link-app   # also needs the development files of Qt 6, PipeWire and libva
```

## Works great with Lantern Audio

Lantern Link started inside Lantern Audio, a native Linux app for Beacn
audio gear, and it stays built into that app. There it can also take the
place of Beacn's Link feature, with our own original code that shares
nothing with Beacn's Link. You don't need Lantern Audio or any Beacn gear to use
Lantern Link on its own. Lantern Link and Lantern Audio are independent
projects, not made by, approved by or affiliated with Beacn.

## License

Lantern Link is free software under the GNU General Public License,
version 3 or later (GPL-3.0-or-later). See [LICENSE](LICENSE) and
[AUTHORS](AUTHORS). Outside libraries, fonts and icons are copied into this
repo with their own licenses kept, and listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md): the Manrope font (SIL
Open Font License), Solar icons by 480 Design (CC BY 4.0), and the CXX and
CXX-Qt libraries (MIT or Apache-2.0).

The pictures in `assets/` are our own. The icon, banner and social preview
are drawn by `tools/make_pictures.py`, and the window pictures in
`assets/app/` are taken from the real app by `tools/app_shots.py` (the Windows
one by hand, from the Windows program in Wine). The text in
them uses the Manrope font (SIL Open Font License 1.1).

The desktop entry, app info and package scripts are in `packaging/`. See
[packaging/README.md](packaging/README.md).
