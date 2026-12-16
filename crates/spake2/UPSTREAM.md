# Our copy of spake2

Copied from the spake2 0.4.0 release on crates.io, built from
https://github.com/RustCrypto/PAKEs (folder `spake2`) at commit
3e126d74b692a20d88f6ec62c770ac0c93ab002c. License: MIT OR Apache-2.0
(Copyright the RustCrypto developers). LICENSE-MIT and LICENSE-APACHE are kept here.

spake2 turns the six-digit pairing code into a shared key without sending
the code, so nobody watching the network can test guesses offline. Its own
page says it has not had a formal security audit; the Curve25519 math under
it (curve25519-dalek) has been audited. We don't write our own cryptography.

The libraries spake2 itself uses come from crates.io and are pinned in our
Cargo.lock, like every other Rust library we use.

We can change anything in this folder. List our changes below so we can
compare with upstream when pulling in their newer fixes.

## Our changes

- Removed the release-tool files `.cargo-ok` and `.cargo_vcs_info.json`.
  No code changed.
