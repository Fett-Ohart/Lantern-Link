# dav1d (our copy)

- What: VideoLAN's library that unpacks AV1 video. It can't pack any.
- From: https://github.com/videolan/dav1d (VideoLAN's own mirror of
  https://code.videolan.org/videolan/dav1d), tag `1.5.5`
  (commit 6c7bee685677fd997a431302be4fea8ea4017606, November 2026).
- License: BSD 2-Clause (`COPYING`).
- Changed: nothing. Left out, because Lantern Link doesn't use them: the
  program and its tools, examples, tests, docs, its Meson build files, the
  parts for 10 and 12 bit pictures, and those for 32-bit ARM, PowerPC, RISC-V
  and LoongArch processors.

`crates/lantern-video/build/dav1d.rs` builds it with the C compiler and
`nasm`, in Cargo's output folder (so this folder stays as it is). It holds
the choices dav1d's own `meson.build` would make for these systems.

To update: take the new release's same folders and files, compare its
`meson.build` and `src/meson.build` with the lists in `build/dav1d.rs`, check
`NEWS` for security fixes, update this note, and run the tests.
