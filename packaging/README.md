# Packages

| Folder | What | State (Dec 16 2026) |
| --- | --- | --- |
| `deb/build-deb.sh` | `.deb` for Ubuntu, Linux Mint, Debian | Builds here (Ubuntu 24.04) and installs the program, the desktop entry, the AppStream file, the icons and the license texts. Uses the system's Qt 6 (6.4 or newer), so Ubuntu 24.04, Mint 22 and Debian 13 or newer. |
| `appimage/build-appimage.sh` | One-file AppImage with Qt inside, for SteamOS and most desktops | Written from Lantern Audio's AppImage script. You supply linuxdeploy and its Qt plugin (the script downloads nothing). |
| `arch/PKGBUILD` | Arch Linux (not SteamOS) | Built, tested and installed with `makepkg -sic` on an up-to-date Arch system on Dec 28 2026 (Rust 1.101, Qt 6.12). It builds the published version named in `pkgver`, from its tag. How people use it is in the README. Not in the AUR yet. |
| `linux/` | The desktop entry, the AppStream file, and `install-desktop-files.sh`, which puts them and the icons (`assets/lantern-link-*.png` and `.svg`) in place | Used by every package. The name `io.github.fett_ohart.LanternLink` is the same in the entry, the icons, the AppStream file and the app itself (a test checks). |
| `pawos/` | The installer that puts the Windows program on PawOS, run silently by its Setup | See its README. |
| `licenses/` | The license texts every package ships: `install.sh` copies ours, the notices and the texts of everything copied into the program; `rust-crates.txt` holds every Rust library's texts (remake it with `gather.py` after changing dependencies); `LGPL-3.0.txt` goes in the AppImage for its bundled Qt | Used by every package, with no network needed. |

Nobody should need a terminal: packages install from the desktop's
software app, and the AppImage is one file to double-click.

The branch `release` builds both and makes a draft; the project owner
publishes it.
