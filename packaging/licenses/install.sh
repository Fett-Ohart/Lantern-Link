#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Put Lantern Link's license and notice files in one folder, for packages:
#
#   sh packaging/licenses/install.sh <folder>
#
# The folder gets Lantern Link's own license (GPL-3.0-or-later), the
# notices, and the license texts of everything copied into the program:
# CXX-Qt, CXX, snow, spake2, libvpx, dav1d, the Manrope font, the Solar icons, and every
# Rust library (rust-crates.txt, made by gather.py). Nothing is downloaded,
# so it works in offline package builds.
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
dest=${1:?Give the folder to put the license files in}

put() { install -Dm644 "$here/$1" "$dest/$2"; }

put LICENSE LICENSE
put THIRD_PARTY_NOTICES.md THIRD_PARTY_NOTICES.md
put crates/THIRD_PARTY_NOTICES.md THIRD_PARTY_NOTICES-core.md
put AUTHORS AUTHORS
for f in "$here"/crates/cxx-qt/LICENSES/*; do
    put "crates/cxx-qt/LICENSES/$(basename "$f")" "licenses/cxx-qt/$(basename "$f")"
done
put crates/cxx/cxx/LICENSE-MIT licenses/cxx/LICENSE-MIT
put crates/cxx/cxx/LICENSE-APACHE licenses/cxx/LICENSE-APACHE
put crates/snow/LICENSE-MIT licenses/snow/LICENSE-MIT
put crates/snow/LICENSE-APACHE licenses/snow/LICENSE-APACHE
put crates/libvpx/LICENSE licenses/libvpx/LICENSE
put crates/libvpx/PATENTS licenses/libvpx/PATENTS
put crates/dav1d/COPYING licenses/dav1d/COPYING
put crates/spake2/LICENSE-MIT licenses/spake2/LICENSE-MIT
put crates/spake2/LICENSE-APACHE licenses/spake2/LICENSE-APACHE
put app/qml/LanternLink/fonts/OFL.txt licenses/manrope-font/OFL.txt
put assets/vendor/solar/LICENSE licenses/solar-icons/LICENSE
put packaging/licenses/rust-crates.txt licenses/rust-crates.txt
