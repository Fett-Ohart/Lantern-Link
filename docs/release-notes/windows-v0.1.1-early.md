# Lantern Link for Windows 0.1.1 (early test)
**Early test. Not finished, not signed yet, and not run on a real Windows PC yet.** It has only been tested with Wine, which runs Windows programs on Linux.

**If you have 0.1.0, please replace it with this one.** What was wrong with it:
- It could pick up a different microphone or speaker than the one you chose, for example when the chosen one was unplugged.
- It could close by itself, though rarely.

**Fixed in this version**
- Only the sound you chose is sent. If your microphone or app isn't there, nothing is sent until it's back or you pick another one.
- Pairing: a code allows one try. After a wrong one, start again to get a new code.
- The cause of the rare crash is gone.
- It now finds PCs that run Linux by itself when you pair. Before, you had to type their address.
- It copes with the PC going to sleep and waking up, and it lets the PC go to sleep while your other PC is off.
- "Everything you hear" also follows your speakers on Windows 10 versions older than 2004.
- The window fits smaller screens, and several texts are clearer.

**How to update**
1. Right-click the old Lantern Link's icon in the tray and pick **Quit**.
2. Download the new file and run it. Your settings and paired PCs are kept.
3. Do this on every Windows PC that has Lantern Link, because an old and a new Windows copy may not find each other.
4. If you had picked one app or a microphone to send, look at that choice once and pick it again if it's missing.
5. If you opened port 47800 on your router by hand, change it to 47801. A PC in another home has to pair again after that.

**Windows will warn you before it runs**, because the file isn't signed yet. Click **More info**, then **Run anyway**. Only do that for a file you downloaded from this page.

**Not done or not checked yet**
- Nothing has been tried on a real Windows PC, including "Everything you hear" and "One app"
- "One app" needs Windows 10 version 2004 or newer
- The Tab key doesn't move between buttons yet
- Not signed yet

The source is on the [`windows` branch](https://github.com/Fett-Ohart/Lantern-Link/tree/windows). If something goes wrong, use **Report a problem** in Settings (it leaves out addresses, names and keys) and open an issue here.
