# Third-party notices

Lantern Link is GPL-3.0-or-later (see LICENSE). It uses the outside code
below. Everything listed here allows use in a GPL-3.0-or-later program.

## Lantern Link's lock (snow and spake2)

Lantern Link locks the pairing and the sound with two well-known libraries,
copied into this repo with their licenses (see each folder's `UPSTREAM.md`).
We don't write our own cryptography.

- snow (`crates/snow`), the Noise Protocol Framework, MIT OR Apache-2.0,
  Copyright (c) 2021 Jake McGinty and the snow contributors. License texts:
  crates/snow/LICENSE-MIT and crates/snow/LICENSE-APACHE.
- spake2 (`crates/spake2`), from the RustCrypto PAKEs project, MIT OR
  Apache-2.0, Copyright (c) 2017-2023 Brian Warner. License texts:
  crates/spake2/LICENSE-MIT and crates/spake2/LICENSE-APACHE.

The core itself (`crates/lantern-link`) uses only Rust's standard library.

## Lantern Link's video (libvpx, dav1d)

Lantern Link packs and unpacks video with a copy of libvpx 1.17.0
(`crates/libvpx`, VP9 only), Copyright (c) 2010 The WebM Project authors,
BSD-3-Clause, with Google's patent grant. Texts: crates/libvpx/LICENSE and
crates/libvpx/PATENTS. What was left out is in crates/libvpx/UPSTREAM.md.

It unpacks AV1 video with a copy of dav1d 1.5.5 (`crates/dav1d`), Copyright
(c) 2018-2025, VideoLAN and dav1d authors, BSD-2-Clause. Text:
crates/dav1d/COPYING. What was left out is in crates/dav1d/UPSTREAM.md.
The notice and license must ship with every build that has video in it.

## The Lantern Link test app

The test app (`crates/lantern-link-tester`, program `lantern-link-tester`)
uses the core and the lock above, with the libraries they use. The Windows
build is made with the MinGW-w64 toolchain, which adds its small start-up
and runtime pieces to the program: the MinGW-w64 runtime (permissive
licenses, mostly ZPL and MIT-style) and GCC's runtime library (GPL with the
GCC Runtime Library Exception, which allows this). The Linux build is one
self-contained file made with musl (MIT license), so it runs on older and
newer Linux alike. All of these fit GPL-3.0-or-later. On Windows it uses
only Windows' own system files.

## Every library in a build

Checked on 2026-12-16 with `cargo tree` for x86_64 Linux and Windows, when
the core moved here from Lantern Audio. All of them are permissive (MIT,
Apache-2.0, Unicode-3.0 or BSD-3-Clause). None is GPL or any other copyleft
license. curve25519-dalek and subtle are BSD-3-Clause: their copyright
notice and license must ship with every build, like the others. When we hand
out built copies, the license text of each library must ship with them.

| Library | Version | License | Used on | Source |
|---|---|---|---|---|
| aead | 0.6.1 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/traits |
| blake2 | 0.11.0 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/hashes |
| block-buffer | 0.10.4 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/utils |
| block-buffer | 0.12.2 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/utils |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/rust-lang/cfg-if |
| chacha20 | 0.10.2 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/stream-ciphers |
| chacha20poly1305 | 0.11.0 | Apache-2.0 OR MIT | Linux and Windows | https://github.com/RustCrypto/AEADs |
| cipher | 0.5.2 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/traits |
| cmov | 0.5.4 | Apache-2.0 OR MIT | Linux and Windows | https://github.com/RustCrypto/utils |
| cpufeatures | 0.2.17 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/utils |
| cpufeatures | 0.3.2 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/utils |
| crypto-common | 0.1.7 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/traits |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/traits |
| ctutils | 0.4.9 | Apache-2.0 OR MIT | Linux and Windows | https://github.com/RustCrypto/utils |
| curve25519-dalek | 4.1.3 | BSD-3-Clause | Linux and Windows | https://github.com/dalek-cryptography/curve25519-dalek/tree/main/curve25519-dalek |
| curve25519-dalek | 5.1.0 | BSD-3-Clause | Linux and Windows | https://github.com/dalek-cryptography/curve25519-dalek/tree/main/curve25519-dalek |
| curve25519-dalek-derive | 0.1.1 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/dalek-cryptography/curve25519-dalek |
| digest | 0.10.7 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/traits |
| digest | 0.11.3 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/traits |
| generic-array | 0.14.7 | MIT | Linux and Windows | https://github.com/fizyk20/generic-array.git |
| getrandom | 0.2.17 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/rust-random/getrandom |
| getrandom | 0.4.4 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/rust-random/getrandom |
| hkdf | 0.12.4 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/KDFs/ |
| hmac | 0.12.1 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/MACs |
| hybrid-array | 0.4.16 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/hybrid-array |
| inout | 0.2.6 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/utils |
| libc | 0.2.191 | MIT OR Apache-2.0 | Linux | https://github.com/rust-lang/libc |
| poly1305 | 0.9.1 | Apache-2.0 OR MIT | Linux and Windows | https://github.com/RustCrypto/universal-hashes |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/dtolnay/proc-macro2 |
| quote | 1.0.47 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/dtolnay/quote |
| rand_core | 0.6.4 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/rust-random/rand |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/djc/rustc-version-rs |
| semver | 1.0.28 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/dtolnay/semver |
| sha2 | 0.10.9 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/hashes |
| snow | 0.10.3 | Apache-2.0 OR MIT | Linux and Windows | https://github.com/mcginty/snow |
| spake2 | 0.4.0 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/PAKEs/tree/master/spake2 |
| subtle | 2.6.1 | BSD-3-Clause | Linux and Windows | https://github.com/dalek-cryptography/subtle |
| syn | 2.0.119 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/dtolnay/syn |
| typenum | 1.20.1 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/paholg/typenum |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | Linux and Windows | https://github.com/dtolnay/unicode-ident |
| universal-hash | 0.6.1 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/RustCrypto/traits |
| version_check | 0.9.5 | MIT OR Apache-2.0 | Linux and Windows | https://github.com/SergioBenitez/version_check |
