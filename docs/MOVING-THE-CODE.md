# Moving the code here

Lantern Link is built inside
[Lantern Audio](https://github.com/Fett-Ohart/Lantern-Audio) for now. This
note says what moves here later, and how, so that one tested core powers
both apps and no fix has to be made twice.

## When

After two-way Link (send, receive or both for each paired PC) is finished
and tested inside Lantern Audio, including a real test between two PCs.
Until then all Link work happens in the Lantern Audio repo, and this repo
holds only the page, the license and the pictures.

## What moves

These parts of Lantern Audio don't depend on Beacn gear or on Lantern
Audio's window, so they can move as they are:

| From Lantern Audio | What it is |
| --- | --- |
| `crates/lantern-link` | The shared Link core: the network transport, pairing steps, which addresses are allowed, the router (UPnP) helper, test sounds and reports. Plain Rust with no outside libraries. |
| `crates/lantern-lock` | The real lock: SPAKE2 for the code, Noise for keys and sealing, and the key file. |
| `crates/snow`, `crates/spake2` | The copied security libraries, with their licenses and `UPSTREAM.md` notes. |
| `crates/lantern-link-tester` | The small test app (Linux and Windows builds). |
| `docs/LINK.md`, `docs/LINK-TEST.md` | The design notes and the test steps. |
| Link parts of `THIRD_PARTY_NOTICES.md` | The license notices for the libraries above. |

These stay in Lantern Audio, because they tie Link to that app's window and
mixer: `src/link_hub.rs`, `src/link_net.rs`, `src/link_demo.rs`,
`src/link_audio.rs` and `qml/LinkPage.qml`. The standalone app gets its own
small window built on the same core.

## How

1. Copy the crates above into this repo with their history, so the record
   of who changed what and why is kept.
2. Make this repo the one home of the shared core. Lantern Audio then uses
   it from here (as a git dependency pinned to a tagged version, or as a
   copy updated from here), so a fix is made once, here, and both apps get
   it.
3. Run the same tests here that run in Lantern Audio today: unit tests, the
   shared transport checks, the hostile-packet tests and the two-copy test.
   Both repos must pass before a release.
4. Build the standalone window and its PipeWire sound in and out on top of
   the core.
5. Keep the network format and the key file format the same, so PCs paired
   with Lantern Audio stay paired with the standalone app.

## Rules that come along

- Outside libraries are copied into this repo the day they are used, with
  their licenses and an `UPSTREAM.md`, and listed in the third-party notices.
- We never write our own cryptography.
- When the lock fails, Link never falls back to unlocked sound.
- Bug reports never hold addresses, keys, codes, PC names or ids.
- Lantern Link is its own app for any sound on any PC. Inside Lantern Audio it can take the place of Beacn Link with our own code, and it never claims to connect to Beacn's Link app.
