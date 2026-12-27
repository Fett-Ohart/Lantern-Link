# Lantern Link for Windows 0.1.3 (early test)
**What we learned from the first real try between a Windows laptop and a Linux PC.** They found each other, paired and played music. These are the repairs from it.

**New since 0.1.1** (0.1.2 was only a test version)
- **It opens.** 0.1.1 closed by itself as soon as it was started. Every build now has to open on two real Windows machines before it can go on this page.
- **"Off" really ends the connection** to that one PC. It stays paired, both PCs show it, and it doesn't come back by itself. Closing Lantern Link tells your other PCs right away, too.
- **Careful with your ears:** sound that is suddenly much louder comes up over a second or so, and if it stays dangerously loud, it's stopped. **Play again** brings it back.
- **The delay shown is the one right now,** not the average since you connected.
- **Report a problem** says how the connection to each PC is doing: sound lost, late or run empty, and the delay. Still no names, addresses or keys.

**If you use Lantern Audio on the other PC,** update it to 0.9 as well. A crackle in the sound came from there.

**Early test. Not finished and not signed yet.**

**How to update**
1. If an older Lantern Link is running, right-click its icon in the tray and pick **Quit**.
2. Download the new file and run it. Your settings and paired PCs are kept.
3. Do this on every Windows PC that has Lantern Link.

**If your PCs don't find each other,** set your home network to Private in Windows on both (Settings, Network & internet).

**Coming from 0.1.0?** An old and a new copy don't find each other, so update every Windows PC. If you picked one app to send, pick it again. If you opened port 47800 on your router by hand, change it to 47801. A PC in another home has to be paired again (press Remove first).

**Windows will warn you before it runs**, because the file isn't signed yet. Click **More info**, then **Run anyway**. Only do that for a file you downloaded from this page.

**Not done or not checked yet**
- "One app" and a microphone haven't been tried on a real Windows PC yet ("One app" needs Windows 10 version 2004 or newer)
- The Tab key doesn't move between buttons yet
- Not signed yet

The source is on the [`windows` branch](https://github.com/Fett-Ohart/Lantern-Link/tree/windows). If something goes wrong, use **Report a problem** in Settings and open an issue here.
