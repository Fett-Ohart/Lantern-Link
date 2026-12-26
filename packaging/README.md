# Packages

| Folder | What | State (Dec 16 2026) |
| --- | --- | --- |
| `deb/build-deb.sh` | `.deb` for Ubuntu, Linux Mint, Debian | Builds here (Ubuntu 24.04) and installs the program, the desktop entry, the AppStream file, the icons and the license texts. Uses the system's Qt 6 (6.4 or newer), so Ubuntu 24.04, Mint 22 and Debian 13 or newer. |
| `appimage/build-appimage.sh` | One-file AppImage with Qt inside, for SteamOS and most desktops | Written from Lantern Audio's AppImage script, which is checked; not yet built for Lantern Link. You supply linuxdeploy and its Qt plugin (the script downloads nothing). |
| `linux/` | The desktop entry, the AppStream file, and `install-desktop-files.sh`, which puts them and the icons (`assets/lantern-link-*.png` and `.svg`) in place | Used by every package. The name `io.github.fett_ohart.LanternLink` is the same in the entry, the icons, the AppStream file and the app itself (a test checks). |
| `licenses/` | The license texts every package ships: `install.sh` copies ours, the notices and the texts of everything copied into the program; `rust-crates.txt` holds every Rust library's texts (remake it with `gather.py` after changing dependencies); `LGPL-3.0.txt` goes in the AppImage for its bundled Qt | Used by every package, with no network needed. |

Nobody should need a terminal: packages install from the desktop's
software app, and the AppImage is one file to double-click.

Nothing here is published yet. Downloads go up only with the project
owner's yes.
