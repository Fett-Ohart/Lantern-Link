**Early test. Not finished, and not signed yet.**

The first Windows version of Lantern Link. It sends live sound between a Windows PC and your Linux PCs running Lantern Link or Lantern Audio. Pair once with a six-digit code, and the sound is locked (encrypted) by default. No driver and nothing to install: download the file and run it.

**Windows will warn you before it runs**, because the file isn't signed yet. Click **More info**, then **Run anyway**. Only do that for a file you downloaded from this page.

**What works** (tested under Wine against a Linux PC):
- Pairing with a code, sound both ways at once, Pause, and reconnecting by itself after a restart
- Sending a microphone, and picking which speakers play what you receive
- Tray icon: Close hides the window and the sound keeps going. Click the icon to open it, or right-click it and pick Quit
- Start with Windows

**Not done or not checked yet:**
- "Everything you hear" and "One app" haven't been tried on a real Windows PC yet
- "One app" needs Windows 10 version 2004 or newer
- The Tab key doesn't move between buttons yet
- Not signed yet

The source is on the [`windows` branch](https://github.com/Fett-Ohart/Lantern-Link/tree/windows). If something goes wrong, use **Report a problem** in Settings (it leaves out addresses, names and keys) and open an issue here.

SHA-256: `67c205840fc2fd4c3d4a41575d3fd228ef4dbd2d5d2cdca5b0dced7d138fe7f5`
