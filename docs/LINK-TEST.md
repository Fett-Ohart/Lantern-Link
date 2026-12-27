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
| 1 | A friend on **Windows**, somewhere else | Over the internet, straight to the owner's home | The Windows test app, pairing, sound arriving over a real, uneven connection |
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

How test 1 reaches the owner's PC: while **Let the test app connect** is
on, Lantern Audio asks the home router (with its automatic setting, called
UPnP) to let the test app in on one port, UDP 47800, to this one PC. The
way in closes when the switch is turned off, and by itself within an hour
if Lantern Audio stops suddenly. Some routers only open it with no time
limit. Then it stays open until you turn the switch off, so turn it off
after the test. Nothing else on the PC is opened, and
nothing goes through anyone else's service. If the router can't do this,
the Link page shows how to set it up by hand in the router's settings
(forward UDP port 47800 to the PC), and how to undo it afterwards.

Some internet providers share one internet address between several homes
(called carrier-grade NAT), or there's a second router in front of the home
one. Then no PC from outside can reach the owner's PC, and the Link page
says so. Test 2 still works.

A note on safety and privacy:

- The friend sees the owner's home internet address, and the owner sees
  the friend's. That's the same address every website they visit sees.
- While the switch is on, anyone on the internet could send packets to port
  47800. Lantern Audio only answers Lantern Link messages, limits how many
  PCs it keeps track of, and only sends sound to a PC that was paired with
  the code typed by the owner. The Link page always shows where a pairing
  request came from: only type the code if it's the friend's.
- Pairing and sound are locked with keys (SPAKE2 for the code, then Noise),
  and the pairing code itself never goes over the network. The test still
  only sends test sounds, and the switch should only be on during the test.

## Test 1: a Windows PC somewhere else

### Running the test

**The owner:**

1. Start Lantern Audio (demo mode) and open the **Lantern Link** page (the chain
   icon).
2. Scroll down to **Test with a PC somewhere else** and turn on **Let the
   test app connect**. After a few seconds it says whether the router let
   the test app in, and shows the address to send. Press **Copy the
   address** and send it to the friend (in a chat app, for example).
3. If it shows steps to set up the router by hand instead, follow them, or
   ask someone who knows the router. Remove the setting again after the
   test.
4. If this PC has a firewall turned on (Bazzite and Fedora do, SteamOS
   doesn't), it may block the test sound coming in. Allowing incoming UDP
   port 47800 for the test fixes that (in KDE: System Settings, then
   Firewall, if it's there). Only change this if you're sure, and undo it
   after the test.

**The friend:**

1. Turn the speaker volume down a little first.
2. Double-click **Lantern Link Test.exe**. If Windows shows **Windows
   protected your PC**, press **More info**, then **Run anyway**. This shows
   because the test app is new and not signed, which is normal for a small
   test program. If the antivirus blocks it, stop and tell the owner; don't
   turn the antivirus off.
3. If Windows Firewall asks about the app, press **Allow access**. If you
   press Cancel, the test should still work.
4. The app asks for the address. Type (or right-click to paste) the
   address the owner sent, and press Enter. When it finds Lantern Audio, it
   shows a box with a **six-digit code**. Read it to the owner. If it keeps
   saying there's no answer, check the address; it can be typed again at
   any time.

A stray click in the black window doesn't pause the test (Windows' "select
text" mode is turned off in it).

**The owner:**

1. Lantern Audio shows that the test app wants to pair, with the address it
   came from. If that's the friend's PC (the friend can check their own
   address by searching "what is my IP" in a web browser), type the code and
   press **Pair**.
2. The test sound starts by itself once paired (**Send the test sound**
   turns on). Pick which sound plays. A good order:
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

**Afterwards:** the owner turns off **Let the test app connect**, which
closes the way in on the router. If the router was set up by hand, remove
that setting too. The friend can delete the test app.

## Test 2: two Linux PCs at home

1. **PC 1:** start Lantern Audio, open the Link page and turn on **Let the
   test app connect**. Note the home network address it shows (it starts
   with 192.168, 10 or 172).
2. **PC 2:** copy `lantern-link-tester` there. Right-click it, open
   **Properties**, then **Permissions**, and tick **Is executable**.
3. In that folder, right-click an empty spot and choose **Open Terminal
   Here**. Type `./lantern-link-tester` and press Enter.
4. Type PC 1's home network address and press Enter. Then do the same steps as test 1: read
   the code, type it on PC 1, pick a sound, end with Enter.
5. The report is saved on PC 2's Desktop (or next to the test app if there's
   no Desktop folder).

PC 2 plays the sound with the first of `pacat`, `aplay` or `pw-play` that it
has (in that order). If it has none, the test still checks every bit of sound, it just stays
silent.

## If something goes wrong

- **The test app keeps saying it's looking for Lantern Audio:** check that
  **Let the test app connect** is on, that the Link page says the router
  let the test app in, and that the address is right. A firewall on the
  Linux PC may also be blocking the test sound coming in (Lantern Link uses
  UDP port 47800). Don't change firewall settings without being sure; ask
  first.
- **"Port 47800 is already in use":** another copy of Lantern Audio is
  running. Close it and turn the switch on again.
- **The code was wrong:** each code is good for one try. After a wrong one, or if it
  isn't typed within 5 minutes, the test app shows a new code by itself
  (up to 8 codes; after that, start the test app again).
- **"The other PC uses a different version of Lantern Link":** the test app
  and Lantern Audio don't speak the same version. Get the newest of both.
  Lantern Audio says the same on its Link page.
- **Paired, but the test app says it's still waiting for sound:** the test
  app tells Lantern Audio to send once it's paired, and Lantern Audio sends
  only then. A test app from before Dec 16 2026 doesn't say so, so it gets
  nothing: get the newest test app.
- **Closing early:** pressing Ctrl+C, closing the window (or, on Linux, the
  terminal) still saves the report and tells Lantern Audio the test ended.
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
- Delay tuning for home networks. (Finding PCs at home by themselves is
  done in Lantern Audio's "Your PCs at home"; the test app finds Lantern
  Audio by the address you type.)
