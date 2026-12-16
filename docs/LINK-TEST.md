# Lantern Link test: how to run it

This test checks the Lantern Link part of Lantern Audio before any Beacn gear
is involved. Lantern Audio (demo mode, on Linux) sends a test sound; the small
**Lantern Link test app** on another PC receives it, plays it, checks every
bit of it and writes a short report.

No Beacn gear is needed on either side, and only test sounds are sent, never
anything from a microphone.

There are two tests:

| Test | Who | Network | What it shows |
| --- | --- | --- | --- |
| 1 | A friend on **Windows**, somewhere else | Over the internet, through Tailscale | The Windows test app, pairing, sound arriving over a real, uneven connection |
| 2 | The project owner, **two Linux PCs** at home | Home network | Pairing and sound at home, where the delay should be much lower |

Over the internet the delay is always higher than at home (usually 30 to 150
ms instead of about 10 ms). That is normal for test 1 and is not a problem
with Lantern Link.

## What you need

- The newest Lantern Audio build on the Linux PC that sends.
- For test 1: `Lantern Link Test.exe` (the build of `lantern-link-tester`
  for Windows, renamed) and the friend's one-page instructions
  (`Read me first - Lantern Link test.txt`). Send both, for example in a
  cloud folder or a chat app; some email services block .exe files.
- For test 2: `lantern-link-tester` (the Linux version).
- For test 1 only: Tailscale on both PCs (free for personal use). Tailscale
  makes a private network between the two PCs, so no router settings or
  port forwarding are needed. It also scrambles everything that goes between
  them.

A note on safety: the pairing code in this test build is a stand-in, not a
real lock yet (real keys come later, see `LINK.md`). That's why the test only
ever sends test sounds, and why test 1 goes through Tailscale, which does
lock the connection.

## Test 1: a Windows PC somewhere else

### Once, before the test

**The owner (Linux PC):**

1. Install Tailscale from tailscale.com/download (pick Linux) and sign in.
   Some systems, like SteamOS or Bazzite, install it differently.
2. Open the Tailscale admin page (login.tailscale.com/admin/machines) in a
   browser. Next to your PC, press the **...** button, then **Share**.
3. Choose **Copy invite link** (or share by email) and send the link to the
   friend. Treat the link like a password.

**The friend (Windows PC):**

1. Install Tailscale from tailscale.com/download (pick Windows) and sign in.
2. Open the invite link and accept it.

The friend doesn't need to find or type any address: the test app asks
Tailscale on the friend's PC for its list of PCs and tries each one until
Lantern Audio answers. That list is never shown, saved or put in the report.

Sharing works one way: the friend's PC can reach the owner's PC, not the
other way round. That's why the friend's test app starts the connection.

Privacy and safety with sharing:

- Each of you sees the name and email on the other's Tailscale account.
- The owner's PC can't reach the friend's PC through the share.
- The friend's PC can reach **anything** on the owner's PC that listens on
  the network, not just Lantern Link, unless the owner limits it in
  Tailscale's access rules (allowing only port 47800 for shared users).
  That's an optional step; at the least, share only for the test and stop
  sharing right after.
- Don't tick **Reusable link** for the invite.

### Running the test

**The owner:**

1. Start Lantern Audio (demo mode) and open the **Link** page (the chain
   icon).
2. Scroll down to **Test with a PC somewhere else** and turn on **Let the
   test app connect**. It shows "Waiting for the test app to connect".

**The friend:**

1. Turn the speaker volume down a little first.
2. Double-click **Lantern Link Test.exe**. If Windows shows **Windows
   protected your PC**, press **More info**, then **Run anyway**. This shows
   because the test app is new and not signed, which is normal for a small
   test program. If the antivirus blocks it, stop and tell the owner; don't
   turn the antivirus off.
3. If Windows Firewall asks about the app, press **Allow access**. If you
   press Cancel, the test should still work.
4. Wait. The app finds the owner's PC by itself. If Tailscale isn't
   installed, connected or hasn't got the share yet, the window says what
   to do and keeps checking. When it finds Lantern Audio, it shows a box
   with a **six-digit code**. Read it to the owner.

A stray click in the black window doesn't pause the test (Windows' "select
text" mode is turned off in it).

**The owner:**

1. Lantern Audio shows that the test app wants to pair, with the address it
   came from. If that's the friend's PC (a 100. address on Tailscale), type
   the code and press **Pair**.
2. Pick a sound and turn on **Send the test sound**. A good order:
   - **Test tones** for a minute.
   - **Left, then right**: a beep in the left speaker, then a lower beep in
     the right one, every two seconds. The friend checks they come from the
     right sides.
   - **Music** for a minute or two: an original short tune that loops.
3. Watch **What the other PC hears**: how much arrived, how much went
   missing, and the delay.

**Optional extras for the friend:**

- **OBS check:** with OBS open, the **Desktop Audio** meter in the Audio
  Mixer should move while the sound plays.
- **Long run:** leave it running for 30 to 60 minutes or more, with the PC
  awake. The report then also measures how far the two PCs' clocks drift
  apart.

**Ending the test:**

1. The owner turns off **Let the test app connect**, which ends the test on
   both sides (or the friend presses **Enter** in the black window).
2. The window asks two questions: did it sound smooth, and did the OBS meter
   move. Type **y** or **n** and press Enter, or just Enter to skip.
3. The report file (`lantern-link-report-...txt`) is saved on the friend's
   **Desktop**, and a File Explorer window opens with it picked out. The
   friend sends it to the owner, who passes it on. It holds no addresses or
   names, only the test results. It's also saved every 30 seconds during
   the test, so closing the window early still leaves a report.

**Afterwards:** the owner can stop sharing on the Tailscale admin page
(**Share**, then **Revoke**). The friend can delete the test app and remove
Tailscale if they like.

## Test 2: two Linux PCs at home

No Tailscale needed.

1. **PC 1:** start Lantern Audio, open the Link page and turn on **Let the
   test app connect**. Note the home network address it shows (it starts
   with 192.168, 10 or 172).
2. **PC 2:** copy `lantern-link-tester` there. Right-click it, open
   **Properties**, then **Permissions**, and tick **Is executable**.
3. In that folder, right-click an empty spot and choose **Open Terminal
   Here**. Type `./lantern-link-tester` and press Enter.
4. Type PC 1's address and press Enter (if both PCs are on Tailscale, it
   may find PC 1 by itself first). Then do the same steps as test 1: read
   the code, type it on PC 1, pick a sound, send, end with Enter.
5. The report is saved on PC 2's Desktop (or next to the test app if there's
   no Desktop folder).

PC 2 plays the sound with whichever of `aplay`, `pacat` or `pw-play` it has.
If it has none, the test still checks every bit of sound, it just stays
silent.

## If something goes wrong

- **The test app keeps saying it's looking for Lantern Audio:** check that
  **Let the test app connect** is on, that Tailscale shows as connected on
  both PCs, and that the address is right. A firewall on the Linux PC may
  also be blocking the test sound coming in (Lantern Link uses UDP port
  47800). Don't change firewall settings without being sure; ask first.
- **"Port 47800 is already in use":** another copy of Lantern Audio is
  running. Close it and turn the switch on again.
- **The code was wrong:** just type it again. After 3 wrong tries, or if it
  isn't typed within 5 minutes, the test app shows a new code by itself
  (up to 8 codes; after that, start the test app again).
- **The numbers move but there's no sound:** check the volume and that the
  right speakers are the default sound output.
- **Lots of gaps over the internet:** try again from a wired connection, or
  at a quieter time. The report still counts as useful.

## What these two tests don't cover yet

- A Windows PC and a Linux PC on the **same home network** (Windows firewall
  and Windows sound timing at home).
- **Real Beacn sound** going through Link (needs the device work first).
- Sound arriving cleanly in **OBS on the streaming PC** as its own source
  (the test only checks OBS hears the speakers).
- **Several hours** in a row, for slow clock drift (the long run gives a
  first measurement).
- Delay tuning for home networks and **finding PCs at home by themselves**
  (typing the address works now; auto-finding comes later).
