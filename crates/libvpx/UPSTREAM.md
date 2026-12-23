# libvpx (our copy)

- What: Google's WebM Project library that packs and unpacks VP9 video.
- From: https://github.com/webmproject/libvpx, tag `v1.17.0`
  (commit 6df3ec34557879fff673706f4a1d9fbd0f3a6f0e, August 2026).
- License: BSD 3-Clause (`LICENSE`), with Google's patent grant (`PATENTS`).
- Changed: one thing, in `vp9/vp9_dx_iface.c` (`decoder_decode`, marked "Lantern
  Link"): a packet that holds more than one frame is refused. Lantern Link
  packs one picture in one packet, and a paired PC that means harm could put
  thousands in one to keep the other PC busy for minutes. Left out, because Lantern Link doesn't
  use them: VP8, the example programs and tools, the tests and their
  libraries, the docs, and the parts for MIPS, PowerPC and LoongArch
  processors.

`crates/lantern-video/build.rs` builds it with its own `configure` and
`make`, in Cargo's output folder (so this folder stays as it is). That needs
`make`, `perl` and `nasm`.

To update: take the new release's same folders and files, check the
CHANGELOG for security fixes, update this note, and run the tests.
