#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Put Lantern Link's desktop entry, AppStream file and icons under a
# prefix (usr), the same way for every package:
#
#   sh packaging/linux/install-desktop-files.sh <folder>/usr
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
usr=${1:?Give the usr folder to put the files in}
id=io.github.fett_ohart.LanternLink
install -Dm644 "$here/packaging/linux/$id.desktop" "$usr/share/applications/$id.desktop"
install -Dm644 "$here/packaging/linux/$id.metainfo.xml" "$usr/share/metainfo/$id.metainfo.xml"
for s in 32 64 256 512; do
    install -Dm644 "$here/assets/lantern-link-$s.png" "$usr/share/icons/hicolor/${s}x$s/apps/$id.png"
done
install -Dm644 "$here/assets/lantern-link.svg" "$usr/share/icons/hicolor/scalable/apps/$id.svg"
