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
