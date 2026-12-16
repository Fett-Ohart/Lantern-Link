# Moving the code here

Lantern Link started inside
[Lantern Audio](https://github.com/Fett-Ohart/Lantern-Audio). This note
says what moved here and how the two repos share it, so that one tested
core powers both apps and no fix has to be made twice.

## When

The core moved here on December 16, 2026, with its history, so the
standalone app can be built on it. Two-way Link is built and tested with
simulated PCs inside Lantern Audio; a real two-way test between two PCs is
still to come.

## Keeping the two copies the same

This repo is the one home of the core. Lantern Audio keeps a copy of
`crates/lantern-link`, `crates/lantern-lock`, `crates/snow`,
`crates/spake2` and `crates/lantern-link-tester`, because it copies every
outside library into its own repo and builds without fetching code. Its
`crates/LANTERN-LINK-UPSTREAM.md` names the commit here that its copy
matches.

- Make every change to those folders here first, run the tests here, then
  copy the folders into Lantern Audio and update the commit it names.
- `tools/check-same-core.sh` compares the two copies and fails if they
  differ.
- Keep the core's public interface (`link_api.rs`, `lock.rs`, `net.rs` and
  `lantern-lock`'s `lib.rs`) stable and documented, since both apps sit on
  it. Changes to it are added, not broken; the network format and the key
  file format stay the same.

## What moved

These parts of Lantern Audio don't depend on Beacn gear or on Lantern
Audio's window, so they moved as they are:

| From Lantern Audio | What it is |
| --- | --- |
| `crates/lantern-link` | The shared Link core: the network transport, pairing steps, which addresses are allowed, the router (UPnP) helper, test sounds and reports. Plain Rust with no outside libraries. |
| `crates/lantern-lock` | The real lock: SPAKE2 for the code, Noise for keys and sealing, and the key file. |
| `crates/snow`, `crates/spake2` | The copied security libraries, with their licenses and `UPSTREAM.md` notes. |
| `crates/lantern-link-tester` | The small test app (Linux and Windows builds). |
| `docs/LINK.md`, `docs/LINK-TEST.md` | The design notes and the test steps. |
| Link parts of `THIRD_PARTY_NOTICES.md` (here: `crates/THIRD_PARTY_NOTICES.md`) | The license notices for the libraries above. |

These stay in Lantern Audio, because they tie Link to that app's window and
mixer: `src/link_hub.rs`, `src/link_net.rs`, `src/link_demo.rs`,
`src/link_audio.rs` and `qml/LinkPage.qml`. The standalone app gets its own
small window built on the same core.

## How

1. Done: the crates above came here with their history, so the record of
   who changed what and why is kept.
2. Done: this repo is the one home of the shared core, and Lantern Audio
   keeps a copy updated from here (see above).
3. Done: the same tests run here as in Lantern Audio: unit tests, the
   shared transport checks, the hostile-packet tests and the two-copy test.
   Both repos must pass before a release.
4. Next: build the standalone window and its PipeWire sound in and out on
   top of the core.
5. Always: keep the network format and the key file format the same, so
   PCs paired with Lantern Audio stay paired with the standalone app.

## Rules that come along

- Outside libraries are copied into this repo the day they are used, with
  their licenses and an `UPSTREAM.md`, and listed in the third-party notices.
- We never write our own cryptography.
- When the lock fails, Link never falls back to unlocked sound.
- Bug reports never hold addresses, keys, codes, PC names or ids.
- Lantern Link is its own app for any sound on any PC. Inside Lantern Audio it can take the place of Beacn Link with our own code, and it never claims to connect to Beacn's Link app.
