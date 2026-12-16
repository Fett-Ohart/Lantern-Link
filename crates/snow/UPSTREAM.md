# Our copy of snow

Copied from the snow 0.10.3 release on crates.io, built from
https://github.com/mcginty/snow at commit
5916408bb44b1039dcaeb40cea08fd56fc0265b7. License: MIT OR Apache-2.0
(Copyright the snow contributors). LICENSE-MIT and LICENSE-APACHE are kept here.

snow is the Noise Protocol Framework library that Lantern Link uses to swap
and pin keys and to lock every packet. Its own page says it has not had a
formal security audit; the building blocks it uses (ChaCha20-Poly1305,
Curve25519, BLAKE2s from the RustCrypto and dalek projects) have been
audited. We don't write our own cryptography.

The libraries snow itself uses come from crates.io and are pinned in our
Cargo.lock, like every other Rust library we use.

We can change anything in this folder. List our changes below so we can
compare with upstream when pulling in their newer fixes.

## Our changes

- Removed the release-tool files `.cargo-ok`, `.cargo_vcs_info.json` and the
  `.github` folder (their CI setup). No code changed.
