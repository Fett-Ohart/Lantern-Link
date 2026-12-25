# Where Lantern Link stands

Written December 25, 2026. A short note for picking the work back up. The
[README](README.md) has the full picture.

## Which branch is what

| Branch | What it is |
| --- | --- |
| `main` | The public Linux code, sound only. |
| `windows` | The public Windows code, sound only. |
| `pairing-one-try` | `main` plus the pairing fix. Ready to merge. |
| `windows-0.1.1` | `windows` plus the pairing fix. Ready to become the next Windows download. |
| `video-test-5` | **The newest Linux code:** sound and video, with the pairing fix. |
| `video-test-5-windows` | **The newest Windows code:** the same, for Windows. |

`link-sound-fix`, `sound-fix-2` and `windows-sound-fix` are already merged.
`downloads-temp`, `release-setup` and `windows-release-setup` are leftovers.
All of these can be deleted.

## What works

- Pairing two PCs with a code, and finding each other again afterwards
- Locked sound, one way or both ways. One-way sound has worked between two real
  Linux PCs at home.
- Sending everything you hear, one microphone, or only the apps you choose
- On the video branches: showing a screen, a window or a camera, with sound
- The Windows app, tested with Wine (which runs Windows programs on Linux)

Every test passes on the newest branches, but only between pretend PCs.

## What's broken or not finished

- **Pairing in `main`, `windows` and the 0.1.0 Windows download is weaker than
  it should be.** Until a new download is out, only pair PCs on a home network
  where you trust everyone. The other four branches above have the fix.
- **The 0.1.0 Windows download can pick up a different microphone or speaker
  than the one you chose,** for example when yours is unplugged. That's fixed on
  `windows` and everything after it.
- The 0.1.0 Windows download doesn't find Linux PCs by itself when pairing. You
  have to type the address. That's fixed on `windows-0.1.1` and
  `video-test-5-windows`.
- `windows` and the 0.1.0 Windows download can freeze or stop when the PC wakes
  from sleep, and can keep the PC awake. That's fixed on the same two branches.
- Not tried yet: a real Windows PC, video between two real PCs, real graphics
  cards and cameras, two-way sound between two real PCs, and two homes over the
  internet.
- After a Windows shutdown without pressing Quit, a router port that Link opened
  can stay open for up to an hour.
- There's no Linux download yet, and the Windows one isn't signed.

## What's next

1. Merge `pairing-one-try` and `windows-0.1.1`, and put out Windows 0.1.1.
2. Try video test 5 between two real PCs.
3. Try the Windows app on a real Windows PC.
4. Merge the video work and make the first Linux download.

## How to build it

**Linux**, on Ubuntu 24.04 or Linux Mint 22, with Rust 1.88 or newer from
[rustup.rs](https://rustup.rs):

```
sudo apt install build-essential pkg-config lld libpipewire-0.3-dev \
  libva-dev nasm perl \
  qt6-base-dev qt6-base-dev-tools qmake6 qt6-declarative-dev \
  qt6-wayland qt6-wayland-dev libgl-dev libegl-dev libxkbcommon-dev \
  qml6-module-qtqml qml6-module-qtquick qml6-module-qtquick-controls \
  qml6-module-qtquick-templates qml6-module-qtquick-window \
  qml6-module-qtqml-workerscript qml6-module-qt-labs-platform \
  qt6-qpa-plugins

git clone https://github.com/Fett-Ohart/Lantern-Link
cd Lantern-Link
git switch video-test-5        # leave this line out to build main
cargo build --release -p lantern-link-app
./target/release/lantern-link
```

**Windows**, built on Linux:

```
sudo apt install gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 nasm
rustup target add x86_64-pc-windows-gnu
git switch video-test-5-windows        # or windows-0.1.1, without video
cargo build --release --target x86_64-pc-windows-gnu -p lantern-link-windows
```

The program ends up in `target/x86_64-pc-windows-gnu/release/`.

To test: `cargo test --workspace`. Pushing to the branches `release`
or `windows-release` makes a draft download on GitHub, so only do that for a
real release.
