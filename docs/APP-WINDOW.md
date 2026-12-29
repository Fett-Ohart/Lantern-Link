# The Lantern Link window

The window lives in `app/qml/LanternLink/` (Qt 6 QML, module `LanternLink`).
It looks like Lantern Audio: the same four styles (Midnight, Ember,
Daylight, Console), the Manrope font, Solar "Bold Duotone" icons, its own
title bar, a left rail and pill buttons, and a (?) next to anything that
needs explaining.

The window talks to one object, set as its `link` property. Two objects
fit it:

- `app/qml/LanternLink/RealLink.qml`, used by the app itself
  (`App.qml`). It passes every call to the Rust side through `LinkCore`
  (`app/src/core.rs`), which runs the Link core, the sound (PipeWire), the
  router (UPnP) and the saved settings in `app/src/engine.rs`. `LinkCore`
  answers with JSON: `poll()` returns everything the window shows, but
  only when something changed ("" when nothing did; asked every 100 ms), `levels()` the meters, and `call(name, args)` runs one
  command.
- `app/qml/LanternLink/sim/SimLink.qml`, a **pretend backend** with no
  network and no sound and made-up PCs, for the tests, the pictures and
  `tools/run_window.py`. `sim/SimWindow.qml` is the window on it; the app
  itself leaves both out.

## Try it

The app (needs Rust and the development files of Qt 6, PipeWire and VA-API
to build; PipeWire and VA-API are only opened when it runs):

    cargo build --release -p lantern-link-app   # makes target/release/lantern-link
    cargo test -p lantern-link-app           # two pretend PCs pairing and sending sound

The window alone, on the pretend backend:

    pip install PySide6-Essentials          # Qt 6.5 or newer
    python3 tools/run_window.py              # --style ember|daylight|console, --windows, --welcome
    python3 -m unittest discover -s tests/ui -v
    python3 tools/app_shots.py assets/app    # remakes the pictures in assets/app (not the Windows one)
    python3 tools/app_shots.py --page FOLDER SCREEN.png   # larger ones for the itch.io page

The tests and the pictures run with no screen (Qt's offscreen platform), and
they fail if the window prints any QML or JavaScript warning.

## Pages

| Rail | Page | File |
| --- | --- | --- |
| (first start) | Welcome | `WelcomePage.qml` |
| Your PCs | paired PCs, what each sends or receives, video, Lock the sound | `PcsPage.qml`, `PeerCard.qml`, `VideoPart.qml` |
| (every page) | a red bar while video is shown | `ShowingBar.qml` |
| (every page but Your PCs) | an amber bar while files wait for a yes or no | `WaitingBar.qml` |
| own window | the video of a PC being watched | `VideoWindow.qml`, `VideoPicture.qml` |
| Add a PC | PCs found at home (also a paired one that forgot this PC), or an address; this PC then shows a six-digit code to type on the other one. When another PC starts pairing, this page asks for the code it shows. | `AddPage.qml`, `CodeBoxes.qml` |
| A PC in another home | linking over the internet, router state, this home's address (hidden until Show), connecting to theirs | `AwayPage.qml` |
| Settings | look, this PC's Link name, window and tray, Report a problem, credits | `SettingsPage.qml`, `WavingDash.qml` (a faint Dash in the corner, for fun) |
| tray | status, Stop showing video (while it is shown), Hide/Show, Pause all PCs, Settings, Quit | `Tray.qml` |

`plat` is `"linux"` or `"windows"`; on Windows the wording changes where the
two systems differ. Windows has no Lantern Link sound device yet (it would
need a signed driver), so received sound plays on a chosen output and
"Apps you choose" isn't offered.

## What the backend must provide

Every function returns quickly; slow work happens in the background and
shows up through the properties. `revision` goes up whenever `peers` or
`found` change.

### Properties

| Name | Type | Meaning |
| --- | --- | --- |
| `name` | string | this PC's Link name, what other PCs see. Default "Lantern PC". Never the computer's own name. |
| `homeOn` | bool | link with PCs at home. When off, PCs at home aren't found and show as not on, and a pairing with a PC at home ends as `failed`. |
| `lockOn` | bool | Lock the sound. **On by default.** Pairing and keys are always locked; over the internet sound is always locked. |
| `lanternAudioRunning` | bool | Lantern Audio is running here, so "A Lantern Audio mix" can be offered (Linux only) |
| `firstRun` | bool | show the Welcome page |
| `settingsBlocked` | bool | the saved settings can't be read right now |
| `keyDamaged` | bool | the key file is damaged; `newKey()` makes a new one, and every PC has to be paired again |
| `style` | string | the saved look: `midnight`, `ember`, `daylight` or `console` |
| `metering` | bool | set by the window: true only while Your PCs is on screen and a paired PC is online, not paused and not set to Off. False while hidden, minimized or on another page, so meters stop. |
| `revision`, `levelTick` | int | change counters for redraws |
| `peers` | list | paired PCs: `{id, name, online, paused, mode, source, mic, mix, hear, level, output, twin, delayMs, away, locked, flowing, theyPlay}`; `away` is true for a PC in another home (its sound is always locked); `locked` (optional) is whether its sound is locked right now, which needs both PCs to turn the lock off before it's false. Without it the card goes by `lockOn`. `flowing` (optional) is false when no sound moves between the two PCs right now: the card then shows no delay, since the figure would be an old one. `theyPlay` (optional) is false when the other PC isn't set to play this PC's sound (or has paused it): a PC set to Sends to it or Both then shows a short note saying where to change that. `mic` (and `output`) is -1 while the one picked isn't there; nothing else is used in its place. `sendNote` (optional) is a sentence on why no sound is sent, when something on this PC is in the way: the microphone picked was unplugged, Lantern Audio stopped, or the app is one kept only by its file name. `playNote` (optional) is the same for sound that comes in. `tooLoud` (optional) is true while its sound is stopped for being dangerously loud (the card offers Play again). `offThere` (optional) is true when that PC said it was closed or switched this one off. `hear` and `level` (Linux, 0 to 1) say whether its sound plays on this PC's speakers and how loud. `twin` (optional) is the name of a connected PC at the same address, for one that isn't connected: most likely the same PC paired another time, so the card offers to remove it. |
| `peers[].video` | object | video with that PC (docs/VIDEO.md): `can` (it can show it), `out` (`""` not shown, `opening`, `waiting` for Watch there, `on`), `what` (`screen`, `window`, `camera`), `w`, `h`, `fps` (what's sent now), `less` (made smaller to keep up), `note` (why it stopped by itself), `rows`, `rate`, `sharp` (the chosen quality), `offered` (what that PC shows, or `""`), `watching`, `camera` (its picture is also a camera for other apps) |
| `peers[].files` | object | files with that PC (docs/FILES.md): `can` (files can be sent there now), `old` (its Lantern Link is too old for files), `out` (going there) and `into` (coming from there), each null or `{state, title, detail, part, batch, saved}`: `state` is `looking`, `asking`, `going`, `done`, `no` or `failed`, `title` and `detail` the plain words to show, `part` 0 to 1 (below 0: no bar), `batch` which files are meant (a string), `saved` whether there's something to show in the folder. `into` also has `hidden` (names are hidden while this PC shows something), `picked` (a folder was picked for just these), `always` (it's kept) and `where` (that folder, in words) |
| `filesFolder`, `filesWhere` | string | the folder kept for files, or "" for the usual one; and the same in words for a sentence |
| `videoSource` | url | the QML file that draws the pictures (`VideoPicture.qml`); empty in the pretend backend |
| `found` | list | unpaired PCs at home running Lantern Link: `{id, name}` |
| `mics`, `outputs` | list of strings | microphones to send, outputs to play on |
| `pairState` | string | `idle`, `showing` (this PC started pairing with Pair or Connect: show `shownCode` for the other PC to type), `code` (another PC asked to pair: type the code it shows; the window opens Add a PC and comes up from the tray, a minimized state or behind other windows), `done`, `failed`. This is the way round the Link core pairs: the PC that starts shows the code. Only one pairing runs at a time: a second request is refused while one is `showing` or `code`, and none is taken while the welcome page is up. |
| `shownCode` | string | the six digits to show while `showing`; "" while the other PC is still being reached, and the window says so |
| `pairWith` | string | the PC being paired, for the page title |
| `secondsLeft` | int | 300 seconds |
| `pairError` | string | a plain sentence, or "" |
| `awayOn` | bool | Link with a PC in another home. **Off by default.** The router port is opened (UPnP) only while this is on. Turning it off disconnects PCs in another home and ends a pairing with one as `failed`. |
| `routerState` | string | `checking` (asking the router; start here when it's turned on), `open`, `refused` (the router said no: port forward by hand), `silent` (no router answered: UPnP is off, or a VPN on this PC hides the router), `taken` (the router's way in is already open to another PC in the home), `shared` (shared internet address, or a second router in front), `stopped` (Link itself isn't running; `trouble` says why) |
| `publicAddress` | string | this home's internet address with the port, like `203.0.113.24:47801`, or "" when it isn't reachable (or the router didn't say its address). The window hides it until Show. |
| `startAtLogin`, `closeToTray`, `minimizeToTray`, `ownTitleBar` | bool | window and tray settings |
| `version` | string | Lantern Link's version, shown at the bottom of Settings. |
| `loginTrouble` | string | why "Start when I log in" couldn't be turned on (the login entry couldn't be written), else "". Settings shows it under that switch. |
| `trouble` | string | a plain sentence when something needs the person to know, else "": Link can't run (its network port is taken, say), changes couldn't be saved, or the start-at-login entry couldn't be written. Your PCs shows it. |
| `keyDamaged` | bool | true when this PC's key file is damaged. Your PCs then offers "Make a new key", which asks first. |
| `soundWorks` | bool | false when this PC's sound system couldn't be reached. Your PCs says so; paired PCs stay paired. |

`mode` is `send`, `receive`, `both` or `off`. Off ends the connection to that
PC (it stays paired, and both sides show it), so the card keeps this choice
while the PC isn't connected. `source` (what this PC sends)
is `all` (everything you hear), `apps`, `mic` or `lantern`. `mix` (which
Lantern Audio mix) is `stream`, `personal` or `chat`.

### Functions

| Call | Returns | Does |
| --- | --- | --- |
| `peer(id)` | object or null | one paired PC |
| `setMode(id, mode)`, `setSource(id, source)`, `setMix(id, mix)` | bool | false for an unknown PC or value; `lantern` is refused when Lantern Audio isn't running. If Lantern Audio stops while a PC sends one of its mixes, nothing is sent until it's back or something else is picked, and `sendNote` says so. |
| `videoThings()` | object | what can be shown here, read in the background: `{ready, asksScreen, asksWindow, screens, windows, cameras}`; the lists hold `{id, label}`. `asksScreen` and `asksWindow`: the desktop's own dialog picks, so there's no list. Asked once a second while something is being picked. |
| `videoStart(id, what, thing)` | string | "" when it started, or a plain reason. `thing` is an id from the list, or "" where the desktop asks. |
| `videoStop(id)`, `videoWatch(id, on)` | bool | stop showing; watch or stop watching (false when nothing is offered) |
| `videoQuality(id, rows, rate, sharp)` | bool | rows 720, 1080, 1440 or 2160; rate 30 or 60. Works while it's shown too, and is kept. |
| `tellWaiting(title, text)` | nothing | a desktop message about waiting files that stays until it's pressed or put away; empty takes it away (`cpp/waiting_notice.cpp`) |
| `filesPick(id)` | bool | open the desktop's file window; the signal `filesPicked(id, urls)` comes when something was picked |
| `filesSend(id, files)` | string | offer files (paths or file URLs) to that PC; "" or a plain reason |
| `filesAnswer(id, batch, yes, folder)` | bool | Save or No thanks, for exactly the files that were shown; `folder` (optional) is where to save just these |
| `filesPickFolder(id, batch)`, `filesPickAlways()` | bool | open the desktop's folder window, for just these files (the signal `folderPicked(id, batch, folder)` answers) or for all from now on |
| `filesAlways(id, on)` | bool | keep the folder just picked for all files, or not after all |
| `setFilesFolder(folder)` | bool | the folder for files from now on, "" for the usual one |
| `filesReveal(id, batch)` | bool | Show: say the names of these files though something is shown |
| `filesStop(id, side)` | bool | `side` `in` or `out`: stop them, or put the last message away |
| `filesShow(id)` | bool | open the folder with what was saved |
| `setHear(id, on, level)` | bool | Linux: play its sound on this PC's speakers, and how loud (0 to 1) |
| `setMic(id, index)`, `setOutput(id, index)` | bool | index into `mics` / `outputs`; the working one also passes on the id of the device shown there, and picks nothing when the list has changed since |
| `setPaused(id, on)` | bool | pause one PC's sound |
| `playAgain(id)` | bool | play a PC's sound again that was stopped for being dangerously loud (`tooLoud`) |
| `remove(id)` | bool | forget a paired PC and its keys (the window asks first) |
| `level(id, channel)` | number 0..1 | meter level for a connected PC, 0 when paused or off |
| `rename(text)` | string | strips control characters, trims, keeps 40 characters; empty means "Lantern PC"; returns the name kept |
| `startPair(foundId)` | bool | start pairing with a found PC; false while another pairing runs |
| `checkAddress(text)` | string | "" when it looks like an address (an IP address or name, with or without `:port`; the port is 47801 when left out), else a plain reason |
| `connectTo(text, overInternet)` | string | start pairing by address (`overInternet` true from A PC in another home); "" or the reason it can't (also when another pairing runs) |
| `submitCode(code)` | bool | while `code`: the six digits the other PC shows; one wrong try or 5 minutes ends it |
| `cancelPair()` | | Cancel while `showing`, Not now while `code` |
| `setLock(on)`, `setHome(on)`, `setAway(on)` | | |
| `newKey()` | bool | only while `keyDamaged`: replaces the damaged key and forgets every paired PC, since they know only the old key |
| `reportText()` | string | what Report a problem copies: versions and states only, **never** addresses, keys, codes, PC names or ids. Paired PCs are listed by number ("PC 1"), with their direction, what they send, home or another home, paused and connected; the report also says which of Lantern Link's files it isn't allowed to read or save, and the start-at-login and tray choices. While it shows, the window asks for it again every second (not while the window is hidden or minimized), so packet counts stay current. |

## Privacy rules the window keeps

- This home's internet address is hidden until Show, and hidden again when
  the page is left, the router's state changes, or "Link with a PC in
  another home" is turned off and on.
- Report a problem holds no names, addresses, codes or keys.
- Leaving a page closes its (?) bubbles and any "Remove?" question, clears old error text, and moves keyboard focus off the page, so typing never changes something you can't see.
- Pause all PCs (tray) pauses every paired PC, so it can always be undone.
- The pretend backend uses made-up names (Desk PC, Stream PC, Laptop,
  Living room PC, Media PC) and a documentation-only address (203.0.113.24; the tests also type
  198.51.100.7), so the pictures show nothing real. `simIncoming()` (another PC asks to
  pair) and `simOtherTyped()` (the other PC types the code shown here) exist
  only in the pretend backend, for tests.
- The window's `pretendTray` property is only for taking the pictures in
  `assets/app` on a machine with no screen (and so no tray). The app never
  sets it.
- Device names that people look for in other apps ("Lantern Link: to Stream
  PC", microphones, outputs) are never shown in capitals, even in Console.
