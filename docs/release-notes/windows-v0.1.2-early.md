# Lantern Link for Windows 0.1.2 (early test)
**Version 0.1.1 closed by itself as soon as it was opened. This one opens.** Sorry about that! It's otherwise the same as 0.1.1.

The fault was in how the file was built, not in your PC. From this version on, every build has to open on two real Windows machines before it can go on this page.

**Early test. Not finished and not signed yet.** Sending and playing sound has only been tested with Wine so far, which runs Windows programs on Linux.

**New since 0.1.0** (first made for 0.1.1)
- Only the sound you chose is sent. If your microphone or app isn't there, nothing is sent until it's back or you pick another one.
- Pairing: a code allows one try. After a wrong one, start again to get a new code.
- The cause of a rare crash is gone.
- It finds PCs that run Linux by itself when you pair. Before, you had to type their address.
- It copes with the PC going to sleep and waking up, and it lets the PC go to sleep while your other PC is off.
- "Everything you hear" also follows your speakers on Windows 10 versions older than 2004.
- The window fits smaller screens, and several texts are clearer.

**How to update**
1. If an older Lantern Link is running, right-click its icon in the tray and pick **Quit**.
2. Download the new file and run it. Your settings and paired PCs are kept.
3. Do this on every Windows PC that has Lantern Link, because an old and a new Windows copy may not find each other.
4. If you had picked one app or a microphone to send, look at that choice once and pick it again if it's missing.
5. If you opened port 47800 on your router by hand, change it to 47801. A PC in another home has to pair again after that.

**Windows will warn you before it runs**, because the file isn't signed yet. Click **More info**, then **Run anyway**. Only do that for a file you downloaded from this page.

**Not done or not checked yet**
- Sound hasn't been tried on a real Windows PC yet, including "Everything you hear" and "One app"
- "One app" needs Windows 10 version 2004 or newer
- The Tab key doesn't move between buttons yet
- Not signed yet

The source is on the [`windows` branch](https://github.com/Fett-Ohart/Lantern-Link/tree/windows). If something goes wrong, use **Report a problem** in Settings (it leaves out addresses, names and keys) and open an issue here.
