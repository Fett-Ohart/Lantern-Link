# Third-party notices

Lantern Link is GPL-3.0-or-later (see [LICENSE](LICENSE)). These outside
parts are copied into this repo, unchanged, with their own licenses kept.
The libraries the shared Link code (the Rust crates) is built with are
listed in [crates/THIRD_PARTY_NOTICES.md](crates/THIRD_PARTY_NOTICES.md).

| What | Where | From | License |
| --- | --- | --- | --- |
| Manrope font (Regular, Medium, SemiBold, Bold) | `app/qml/LanternLink/fonts/` | The Manrope Project Authors, https://github.com/googlefonts/manrope (same files Lantern Audio ships) | SIL Open Font License 1.1, text in `app/qml/LanternLink/fonts/OFL.txt` |
| Solar icons, "Bold Duotone" set (23 icons) | `assets/vendor/solar/` | 480 Design, through the npm package `@iconify-json/solar` 1.2.18 (see `assets/vendor/solar/UPSTREAM.md`) | Creative Commons Attribution 4.0, text in `assets/vendor/solar/LICENSE` |

Credit shown in the app (bottom of Settings): "Font: Manrope (SIL Open Font
License). Solar icons by 480 Design, CC BY 4.0."

`app/qml/LanternLink/style/IconPaths.qml` is made from the Solar icons by
`tools/make_icons.py`; its icon shapes stay under CC BY 4.0 and the file
as a whole is marked `GPL-3.0-or-later AND CC-BY-4.0`.

The Lantern Link logo and the other pictures in `assets/` are this
project's own drawings.

Lantern Link is not made by, approved by or affiliated with Beacn. It uses
none of Beacn's code or artwork.

## The Lantern Link app

The app (`app/`, program `lantern-link`) is built on the shared Link code
above. It also uses:

- **Qt 6** (Qt Quick, Qt Widgets, Qt Gui, Qt D-Bus, Qt Core), The Qt Company and
  others, under the GNU LGPL 3.0. Qt is not copied into this repo: the app
  uses the Qt already on the PC, as a shared library. When we hand out a
  build that bundles Qt (an AppImage, say), Qt's license texts and a way to
  get its source must go with it.
- **PipeWire**, under the MIT license, also not copied in: the app uses the
  PipeWire already on the PC to move sound and pictures.
- **libva** (VA-API), under the MIT license, also not copied in: the app uses
  the one already on the PC, if any, to pack AV1 on the graphics card.
- **dav1d** 1.5.5 (VideoLAN, BSD-2-Clause), for AV1 video, copied into
  `crates/dav1d/` (see [crates/THIRD_PARTY_NOTICES.md](crates/THIRD_PARTY_NOTICES.md)).
- **libvpx** 1.17.0 (The WebM Project, BSD-3-Clause), for video, copied into
  `crates/libvpx/` (see [crates/THIRD_PARTY_NOTICES.md](crates/THIRD_PARTY_NOTICES.md)).
- **CXX-Qt** 0.10.0 (Klarälvdalens Datakonsult AB, a KDAB Group company,
  MIT OR Apache-2.0), copied unchanged into `crates/cxx-qt/` with both
  license texts in `crates/cxx-qt/LICENSES/` (see
  `crates/cxx-qt/UPSTREAM.md`).
- **CXX** 1.0.206 (David Tolnay, MIT OR Apache-2.0), copied unchanged into
  `crates/cxx/`, each crate with its own license files (see
  `crates/cxx/UPSTREAM.md`).

Checked on 2026-12-16 with `cargo tree -p lantern-link-app` for x86_64
Linux: these are the libraries the app adds on top of the ones in
[crates/THIRD_PARTY_NOTICES.md](crates/THIRD_PARTY_NOTICES.md). All are
permissive (MIT, Apache-2.0, Zlib or Unlicense); none is GPL or any other
copyleft license. Some are only used while building and don't end up in
the program. When we hand out built copies, the license text of each
library in the program must ship with them.

| Library | Version | License | Source |
|---|---|---|---|
| anyhow | 1.0.105 | MIT OR Apache-2.0 | https://github.com/dtolnay/anyhow |
| cc | 1.14.0 | MIT OR Apache-2.0 | https://github.com/rust-lang/cc-rs |
| clang-format | 0.3.0 | MIT OR Apache-2.0 | https://github.com/KDAB/clang-format-rs |
| codespan-reporting | 0.11.1 | Apache-2.0 | https://github.com/brendanzab/codespan |
| codespan-reporting | 0.13.1 | Apache-2.0 | https://github.com/brendanzab/codespan |
| convert_case | 0.6.0 | MIT | https://github.com/rutrum/convert-case |
| cxx | 1.0.206 | MIT OR Apache-2.0 | https://github.com/dtolnay/cxx |
| cxx-gen | 0.7.206 | MIT OR Apache-2.0 | https://github.com/dtolnay/cxx |
| cxx-qt | 0.10.0 | MIT OR Apache-2.0 | https://github.com/KDAB/cxx-qt |
| cxx-qt-build | 0.10.0 | MIT OR Apache-2.0 | https://github.com/KDAB/cxx-qt |
| cxx-qt-gen | 0.10.0 | MIT OR Apache-2.0 | https://github.com/KDAB/cxx-qt |
| cxx-qt-lib | 0.10.0 | MIT OR Apache-2.0 | https://github.com/KDAB/cxx-qt |
| cxx-qt-macro | 0.10.0 | MIT OR Apache-2.0 | https://github.com/KDAB/cxx-qt |
| cxxbridge-flags | 1.0.206 | MIT OR Apache-2.0 | https://github.com/dtolnay/cxx |
| cxxbridge-macro | 1.0.206 | MIT OR Apache-2.0 | https://github.com/dtolnay/cxx |
| equivalent | 1.0.3 | Apache-2.0 OR MIT | https://github.com/indexmap-rs/equivalent |
| find-msvc-tools | 0.1.18 | MIT OR Apache-2.0 | https://github.com/rust-lang/cc-rs |
| foldhash | 0.2.0 | Zlib | https://github.com/orlp/foldhash |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 | https://github.com/rust-lang/hashbrown |
| indexmap | 2.15.0 | Apache-2.0 OR MIT | https://github.com/indexmap-rs/indexmap |
| indoc | 2.0.9 | MIT OR Apache-2.0 | https://github.com/dtolnay/indoc |
| itoa | 1.0.19 | MIT OR Apache-2.0 | https://github.com/dtolnay/itoa |
| jobserver | 0.1.36 | MIT OR Apache-2.0 | https://github.com/rust-lang/jobserver-rs |
| link-cplusplus | 1.0.12 | MIT OR Apache-2.0 | https://github.com/dtolnay/link-cplusplus |
| memchr | 2.8.4 | Unlicense OR MIT | https://github.com/BurntSushi/memchr |
| qt-build-utils | 0.10.0 | MIT OR Apache-2.0 | https://github.com/KDAB/cxx-qt |
| rustversion | 1.0.23 | MIT OR Apache-2.0 | https://github.com/dtolnay/rustversion |
| serde | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs/json |
| shlex | 2.0.1 | MIT OR Apache-2.0 | https://github.com/comex/rust-shlex |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 | https://github.com/nvzqz/static-assertions-rs |
| syn | 3.0.10 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn |
| termcolor | 1.4.1 | Unlicense OR MIT | https://github.com/BurntSushi/termcolor |
| thiserror | 1.0.69 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror |
| thiserror-impl | 1.0.69 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 | https://github.com/unicode-rs/unicode-segmentation |
| unicode-width | 0.1.14 | MIT OR Apache-2.0 | https://github.com/unicode-rs/unicode-width |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 | https://github.com/unicode-rs/unicode-width |
| which | 8.0.7 | MIT | https://github.com/harryfei/which-rs |
| zmij | 1.0.23 | MIT | https://github.com/dtolnay/zmij |
