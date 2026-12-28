# Where Lantern Link stands

Written December 28, 2026. A short note for picking the work back up. The
[README](README.md) has the full picture.

## Which branch is what

| Branch | What it is |
| --- | --- |
| `main` | Lantern Link 1.0 for Linux and Windows: sound, video and files. |
| `windows` | The same code; the Windows links in older notes point here. |
| `release`, `windows-release` | A push here makes the draft of a download, for Linux and for Windows. |

`pairing-one-try`, `link-sound-fix`, `sound-fix-2`, `windows-0.1.1` and
`windows-sound-fix` are merged. The `video-test-5` branches, `downloads-temp`,
`release-setup` and `windows-release-setup` are leftovers. All of these can be
deleted.

## What works

Tried between a real Windows laptop and a real Linux PC: pairing and finding
each other again, sound both ways, video with sound, and files. Two homes over
the internet has been tried once. The README's "Tested so far" has it all.

## What's not tried or not finished

- The programs aren't signed, so Windows warns before the first start
- See "Known issues" in the README for the rest

## How to build it

The README has the steps for both systems. To test: `cargo test --workspace`,
and `python tests/ui/test_window.py` for the window. A push to `release` or
`windows-release` makes a draft download on GitHub, so only do that for a real
release.
