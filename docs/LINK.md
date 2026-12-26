# Lantern Link

Lantern Link is its own product: a private, locked way to send sound,
video and files between the user's PCs. Here it sends sound from the PC with the Beacn gear (running
Lantern Audio on Linux) to another PC on the same home network, for example a
streaming PC, and can bring sound back the other way too. It is made for
Lantern Audio and built into it, with no separate program to install on
Linux. Its core (`crates/lantern-link`) has no ties to Beacn gear, so it can
also work on its own for other uses; the standalone Lantern Link app is
in [its own repo](https://github.com/Fett-Ohart/Lantern-Link/releases).

For Lantern Audio users it takes the place of Beacn's Link. It is built from
scratch with our own original code, is unofficial and not affiliated with
Beacn, and connects Lantern apps to each other.

Lantern Audio itself stays a Linux app. For sound at home, the other PC runs
Lantern Audio (Linux) or the standalone Lantern Link app (Windows
or Linux). For a connection test there's also the Lantern Link test app (see
`LINK-TEST.md`).

## Where it stands (stage 7, Dec 16 2026)

| Part | State |
| --- | --- |
| Shared Link code (`crates/lantern-link`) | Done. Plain Rust with no outside libraries; Lantern Audio and the test app both build on it, and so will the Windows receiver. The lock is plugged in through the `Lock` trait (`lock.rs`); the pretend lock there is for its own tests only. |
| The lock (`crates/lantern-lock`) | Done: SPAKE2 turns the six-digit code into a shared secret without sending the code; Noise (XXpsk0) then swaps and pins the two PCs' keys; every later session uses Noise IK, and every packet after that is sealed (ChaCha20-Poly1305) and checked against replays. A PC's id is the first 16 bytes of its public key, so an id can't be borrowed. A code is good for one try. Libraries: snow 0.10.3 and spake2 0.4.0, copied into `crates/`. |
| Key file | Done: `~/.config/lantern-audio/link-key`, readable by the user only (0600), wiped from memory after use, never logged or reported. A damaged file stops Link with a plain message; it is never silently replaced (that would undo every pairing): the window offers "Make a new key", which asks first. |
| Home-network switch | Done: "Lock the sound (recommended)" on the Link page, on by default (owner, Dec 16 2026). Off lets the sound go unlocked only to a paired PC on the home network whose switch is off too. Pairing, keys and every other message stay locked, and over the internet the sound is always locked. |
| When the lock fails | Link never falls back to unlocked. It stops with a plain message and offers a bug report that holds versions, the failed step, the kind of error, the lock's library versions and packet counts; never addresses, keys, codes, PC names or ids. |
| Link interface (`link_api.rs`, `LinkTransport`) | Done. Like the device interface: the window never talks to the network itself. |
| Shared checks (`link_api::contract`) | Done. Every transport must pass them; the full Link will run the same ones. |
| `UdpLink` (`link_udp.rs`) | Done: real UDP packets, pairing with a six-digit code through the lock, sealed sessions, 5 ms blocks, reordering, silence for lost blocks, clock matching with pings, a buffer that adapts to the connection, reports from the receiver. Saved pairings come back after a restart without a new code. Unlocked messages are refused, apart from sound at home when both switches are off (the receiver checks both switches, its own and the sender's, so unlocked sound faked from a PC whose switch is on is refused). Sound only goes to a PC that said it plays it (see "Messages between paired PCs" below). A paired PC only counts as connected from packets its key proved, and an older session start (a PC restarted with its clock behind) is taken once until locked traffic proves it, so a recorded start played back can't keep a PC looking connected. A copy of another version gets a short hello back (at most twice a second, never bigger than what came) so both sides can say "different version". |
| Which addresses are allowed (`net.rs`) | Done: this PC, home networks and private networks (VPNs) always; ordinary internet addresses only while Link with a PC somewhere else is on. Everything else is dropped and counted. Typing an address works, and PCs at home also find each other by themselves (see "Finding PCs on the network" below). |
| Router (`upnp.rs`) | Done: asks the home router (UPnP) to let UDP port 47801 through to this PC only while Link with a PC somewhere else is on, with a one-hour time limit renewed every half hour, and closes it when turned off. Some routers only open it with no time limit. Then it stays open until you turn the switch off, so turn it off after the test. Spots providers that share one address between homes. Only the router on the home network is asked; nothing goes to any outside service. |
| Test sounds (`test_sound.rs`) | Done: test tones, an original music loop, and a left-then-right beep. The receiver checks every block sample for sample. |
| Lantern Link test app (`crates/lantern-link-tester`) | Done: Windows and Linux builds, with the real lock (a fresh key each run). Receives, plays (Windows sound, or the first of `pacat`/`aplay`/`pw-play` on Linux), shows delay and gaps, saves a report that says how the link was locked. The Linux build is one self-contained file (musl) and opens its own terminal window when double-clicked. Tested locked against Lantern Audio on Linux and under Wine 9 (Dec 16 2026): every block arrived exactly. Expected to work on real Windows; to confirm at the end. See `LINK-TEST.md`. |
| Lantern Audio side, test (`src/link_net.rs`, Link page) | Done: "Test with a PC somewhere else" (in demo mode) lets the test app connect, pair and receive a test sound. |
| Lantern Audio side, real (`src/link_live.rs`, "Your PCs at home" on the Link page) | Done and tested between two copies on one PC: PCs running Lantern Audio find each other on the home network, pair once with a code and find each other again by themselves after that. For each paired PC you pick Sends to it, Receives from it, Both or Off, and which mix to send (Stream mix, Your mix or Voice chat mic). Sound only goes when the other PC is set to receive it there, so a PC set to Off or Sends to it gets nothing, and a new pairing (Sends to it on both sides) sends nothing until one side picks Receive or Both. The Stream mix is read from its mic, after Main Out's Stream fader and mute, so a muted Stream mix sends silence. Sound you receive plays on the device you listen on, with its own volume and mute, and is also there as its own device, "Lantern Link: from" and the other PC's name, for OBS or a voice chat. It is never part of a mix, so it can't travel back. "Off" ends the connection to that PC and tells it so; it stays paired and doesn't come back by itself. Addresses stay hidden until Show. Pairings are kept in `~/.config/lantern-audio/link-pcs.json` (0600: each PC's name, public key, last home address and your choices; no secrets). First tried between two real PCs on Dec 25 2026 (Linux Mint and a Windows laptop); the repairs from that try are checked in a test PipeWire. |
| Demo (`src/link_demo.rs`, Link page) | Done: "This PC", a pretend "Streaming PC" and a pretend stranger on one PC. |
| Two separate copies (`tests/link_two_copies.rs`) | Done: two processes pair (one wrong code first) and send one second of sound each way at real speed. |
| Sound in and out (PipeWire, `src/link_audio.rs`) | Done and checked in a test PipeWire: a Lantern mix read in 5 ms blocks, and Link sound played out of its own device. |
| Finding PCs on the network by themselves (`link_live.rs`) | Done: while "Link with my PCs at home" is on (kept between starts), a small hello goes out on the home network every 3 seconds (UDP port 47801). It holds this PC's Link name and its id; nothing else, and never past the home network. Off by default. |
| A PC in another home (`link_live.rs`, `link_router.rs`) | Done: "Link with a PC in another home" on the Lantern Link page, off by default and not kept between starts. While it's on, internet addresses are read, the router is asked (UPnP) to let port 47801 in, and a PC can be reached by its typed internet address; that PC shows a code to type on the other side, or the other side reaches this one and this one types theirs. An unpaired PC on the internet isn't listed unless it's pairing. Turning it off closes the router again and leaves PCs paired over the internet alone (still saved). Same port and pairing as the Lantern Link app, checked against its core over two real internet addresses in a network of its own (`tests/internet_link_check.sh`). Over the internet the sound is always locked. |
| This PC's Link name | "Lantern PC" unless the person picks another with Rename on the Lantern Link page (setting `link_pc_name`, up to 40 characters). The computer's own name (its hostname) is never sent, since it can hold a person's name (owner's rule, Dec 16 2026). |
| Real home test (Dec 16 2026) | Done: Lantern Audio on a SteamOS desktop sent locked test sound over Wi-Fi to the Linux test app on a Linux Mint laptop for 4.6 minutes: 21312 of 21312 blocks exact, none lost, 43 ms delay on average (98 ms at worst), and it sounded smooth. The sound paused twice; see the buffer notes below. |

The way in from the internet is only open while the test with a PC
somewhere else, or "Link with a PC in another home", is on.

After the first real home test (Dec 16 2026) the test screen was made
clearer: the home address comes first, in big type, with its own Copy
button; the router only comes up under "For a PC in another home", and
always says that PCs at home aren't affected; the test sound starts by
itself once paired. The test app says "waiting for sound" or "playing" every
5 seconds, asks "Did you mean 192.168...?" for a near-miss address like
192.169..., and plays through `pacat` first (the desktop's sound server),
then `aplay`, then `pw-play`, naming the one it used in its report.

## Keeping sound steady: the adaptive buffer

The receiver keeps a small store of sound blocks before playing them, so an
uneven connection doesn't cause gaps.

- It starts with 2 blocks (10 ms).
- It watches how unevenly blocks arrive (measured against the quickest block
  of the last 10 to 20 seconds) and remembers the stalls of the last two
  minutes, up to 40 blocks (200 ms). Stalls that keep coming, three or more in
  the last minute, are waited for in full; the longest one alone only up to
  60 ms, and the next up to 100 ms. So one bad moment doesn't put a long delay
  on everything after it, and Wi-Fi that stalls all the time still plays
  without pauses.
- A block that arrives too late, or a pause to wait for sound, makes it hold
  back a little more at once; it pauses playback briefly so the extra sound
  really builds up.
- After 3 seconds with no trouble it holds back less, a quarter of the way
  down to what the connection needs. Each time the sound has run dry, it waits
  four times longer before holding back less, up to 10 seconds.
- When more sound piles up than needed (for example after a hiccup), it
  skips the extra so the delay comes back down. The sound is blended over
  the skipped 5 ms, so there's no tick.
- Clock matching: every 250 ms a ping measures the time difference between
  the two PCs, so the delay shown is the real delay from sending to playing.

Measured here with a pretend rough network (a relay adding delay, jitter and
loss): 25 ms ± 2 ms with 0.2% loss gave 47 ms delay and no late blocks; 40 ms
± 12 ms with 1% loss gave 138 ms delay and no late blocks. On one PC the
delay is about 10 ms.

The first real home test over Wi-Fi paused twice in 4.6 minutes, because the
buffer forgot a stall after a second or two and shrank before the next one.
It now remembers stalls for two minutes. A test with a pretend Wi-Fi
that stalls for 60 ms once a minute for five minutes now pauses once (the
first stall) instead of on every stall.

On the first two real PCs with video (one on crowded 2.4 GHz Wi-Fi, which
stalled about ten times a minute, once for a whole second) the delay stayed at
200 ms long after the Wi-Fi was better, because it only came down by 5 ms a
minute. That's why it now comes down in quarters.

On Linux, everything but video is marked as urgent (the network's "expedited
forwarding" mark), so on Wi-Fi sound doesn't wait behind a big picture.
Windows doesn't take such a mark from a program.

Files and video leave a quarter of the network socket free, and sound that
finds it full waits in order and goes out before anything else, so a big file
doesn't cost a block of sound.

Later: very gently speeding up or slowing down playback so the two sound
cards' small clock differences never build up over hours (the long test run
measures how big that drift is).

## Playing it on the computer

PipeWire is asked for pieces of 1024 frames (about 21 ms). Asking for much
smaller ones made the whole computer's sound run at that pace, which a busy
PC can't always keep up with: the sound crackled on both ends. The player
keeps about 35 ms in store, more after it ran dry once, and takes or leaves a
single frame now and then so two sound cards' clocks can't drift apart.

Before it is heard, received sound passes a guard (`loud.rs`): sound much
louder than what came before rises 6 dB a second instead of jumping, peaks are
held just below full, and if it stays very loud for most of a second it stops,
with a plain message and "Play again".

On Linux, received sound does two things at once: it comes out of the
speakers (each PC has its own switch and volume), and it's offered as a sound
device for apps like OBS, always in full. So it can't go back to the PC it came
from, "Everything you hear" then takes the apps that play on the default
output one by one and leaves Lantern Link's own sound out (`pw_watch.h`,
`Others`). Nothing is measured or changed on the apps themselves.

## Sound format

48,000 samples a second, 2 channels, 16-bit, in blocks of 240 frames (5 ms).
One block is under 1 KB, so it fits in one network packet. A paired PC can
send several streams (one per mix the user ticks on the Link page); each
shows up on the other PC as its own sound device. The full Link may add a
24-bit or a compressed option if testing on real networks shows a need.

## Messages between paired PCs

Paired PCs ping each other every 250 ms (locked). A ping holds the sender's
clock (8 bytes), one flag byte that says what the sender takes from the
PC it goes to (bits it doesn't know are ignored), and then the sender's Link
name (a length byte and the name). A paired PC's name is only taken from
these locked pings, never from a hello, which anyone on the network could
fake. The flag bits:

- bit 0, "unlocked is fine": its "Lock the sound" switch is off. Sound goes
  unlocked only when both PCs said so and they're on the home network; the
  receiver checks both switches before taking an unlocked block.
- bit 2, "switched off": the person set this PC to Off there, or closed Link.
  The sender lets go of the session after it, and the receiver shows "Not
  connected" at once instead of waiting for the silence. An older copy
  ignores the bit and notices the silence.
- bit 3, "I'm watching": it wants the video this PC shows (docs/VIDEO.md).
- bit 4, "takes files": it can be sent files (docs/FILES.md). Without it none
  are offered, so an older copy is never asked.
- bit 1, "send me your sound": it plays this PC's sound (its way for this PC
  is Receives from it or Both, or it's the test app receiving). Without it
  nothing is sent, locked or not.

Until a PC's first ping in a session says so, it gets no sound and no
unlocked sound (privacy first). A changed switch or choice is pinged at
once rather than at the next ping. In the core, `set_wants_sound(peer, on)`
sets bit 1 for one PC (Lantern Audio calls it for every saved PC, on every
tick, and the test app once it's paired), `UdpLink::only_wanted_sound()`
switches a copy to "nothing unless asked" before any PC pairs, and
`peer_wants_sound(peer)` says whether the other PC asked. A copy that never
calls either (the demo's pretend PCs) asks every paired PC for its sound,
as copies did before.

A PC paired at home can be paired again over the internet without removing it
first: type its home's internet address, and the code. Its saved key stays
until the new code is proven. The check for this needs two internet addresses,
so it runs in a network of its own: `pcs_paired_at_home_link_from_afar` in
`app/src/engine/tests.rs` says how.

Copies that want to find each other at home all use UDP port 47801
(`net::HOME_PORT`); port 47800 (`net::LINK_PORT`) is the test app's. A copy
with home linking turned off calls `set_allow_home(false)`: nothing from the
home network or private networks is read or answered and nothing is sent
there, and the pairings are kept for when it's turned on again.

## Pairing design: only your own PCs

Goal: no PC can hear or send Lantern Link sound unless the user paired it
themselves, on both screens, and nothing on the network can listen in.

1. **Each install has its own key pair**, made on first start with the
   system's random source and kept in the user's config folder, readable by
   the user only. The id shown in the app is a short fingerprint of the
   public key.
2. **Pairing uses a short code and a proper code-based key exchange.** The
   receiving PC (for example the Link test app) shows a six-digit code
   when the user presses Pair; the user types it into Lantern Audio. The two
   PCs run a password-authenticated key exchange (SPAKE2) keyed by that code.
   Someone watching the network learns nothing about the code, and someone
   guessing gets one try per pairing, not a million offline tries. (The
   pretend lock in the core's own tests uses a plain checksum instead; it is
   never used for real sound.)
3. **Under that exchange the PCs swap their public keys**, and each saves the
   other's key as "paired". The pairing list is shown on the Link page with
   a Remove button. A paired PC that only says hello for 8 seconds and never
   starts a session has most likely forgotten this one: it can then be paired
   again with a new code, without removing it first.
4. **Every session is locked to those saved keys** (Noise protocol, IK
   pattern: each side proves it holds its own key, and every packet is
   encrypted and checked). Packets from an unknown key are dropped unread.
   A changed key means pairing again, never a silent switch.
5. **Limits:** a code is good for one try, right or wrong, and for
   five minutes; pairing only works while both screens show it.
6. **Home first; the internet only when asked.** Lantern Link answers on
   this PC, home network addresses and private networks. Only when the user
   turns on "Link with a PC in another home" (or the test with a PC
   somewhere else) does it take internet addresses
   too, and ask the home router (UPnP) to let its one port through to this
   PC, closing it again when turned off. No outside service is used.
7. **Unpairing** deletes the other PC's key at once and tells it, if it is
   reachable.

Libraries for this would be outside code, so per the repo's rules they get
copied into the repo with their licenses and checked for GPL-3.0-or-later
fit first (candidates: `snow` for Noise, `spake2` from RustCrypto, both
Apache-2.0/MIT). We don't write our own cryptography.

## Full Link on Linux (after the foundation, alongside real device work)

- Keys and pairing as above; pairings saved and listed.
- Finding PCs on the home network by themselves (a small local broadcast or
  mDNS), plus "add by address" as a fallback.
- PipeWire: each ticked mix becomes a Link output on the sending PC; on a
  receiving Linux PC each paired stream becomes its own input device.
- Keeping sound in sync: the receiver measures the clock difference with
  short ping messages, keeps its buffer near a target delay (start at 10 ms,
  adjust if the network is jittery), and very gently speeds up or slows down
  playback so the two sound cards' small clock differences never build up.
- Real Beacn sound goes through Link as soon as the devices work.
- Tests: the shared checks, plus network trouble on purpose (loss, delay,
  reordering, a PC leaving mid-stream) on one PC, and a long run (an hour)
  checking the delay stays steady.

## Windows receiver (the early plan)

This became the standalone Lantern Link app, which sends as well as receives.
The plan is kept for its reasons.

The plan it started from: a small separate program for the streaming PC.
(Lantern Link for Windows now sends too. Lantern Audio itself does not come
to Windows.)

1. **First version:** shows a Pair code, receives the paired PC's streams and
   plays them into a sound device that already exists: an OBS source (via a
   small OBS plugin or OBS's own audio capture) or an existing free virtual
   audio cable the user installs themselves (for example VB-Audio's free
   cable). No driver of our own.
2. **Our own Windows sound driver** only if the project owner decides the signing cost is
   worth it (a paid code-signing certificate plus Microsoft's driver
   signing). Never unsigned or test-mode drivers: they need Secure Boot off
   or test mode on, which weakens the PC and breaks some anti-cheat games.
3. **Tested here, without a Windows PC:** the receiver's network and pairing
   code is shared Rust, so it runs in the same shared checks on Linux; the
   Windows build is cross-compiled and its sound output is a small, separate
   part.

### Test plan with real PCs

1. **Test 1:** a Windows PC somewhere else, straight over the internet (the
   router lets it in while the test is on), with the test
   app (`LINK-TEST.md`).
2. **Test 2:** two Linux PCs on one home network, with the Linux test app.
   Done Dec 16 2026 (see above).

Windows and Linux on the same home network: done Dec 25 2026, both ways.

Still open after both: real Beacn sound through Link, sound into OBS as its own source, and a run of
several hours for clock drift.

What the test app checks that only a real Windows PC can show: Windows
sound output (waveOut), the SmartScreen and firewall prompts, real Windows
timing, and OBS hearing the sound.

### Checks that need a real Windows PC (kept for later)

- The receiver installs and starts without a terminal.
- Pairing with Lantern Audio on Linux over a real home network (wired and
  Wi-Fi).
- Sound arrives in OBS and in the free virtual cable; levels and left/right
  are right.
- Delay and steadiness over an hour, with a game running.
- Windows firewall prompt appears once and is clear about home networks.
- Sleep and wake, and the Linux PC restarting mid-stream.

### Checks that need two real PCs (any OS, kept for later)

- Two-way sound between two copies of Lantern Audio (finding each other and
  two-way sound with the separate Link app: done Dec 25 2026).
- Real network delay and jitter, wired (Wi-Fi done Dec 16 2026).
- Clock drift over a long session.
