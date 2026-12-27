#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build a .deb of the Lantern Link app for Debian, Ubuntu, Linux Mint and
# friends, using only the system's own tools (cargo, dpkg-deb,
# dpkg-shlibdeps). The package uses the system's Qt 6 (6.4 or newer) and
# PipeWire.
#
#   sh packaging/deb/build-deb.sh [output folder]
#
# Built on Ubuntu 24.04 it suits Ubuntu 24.04, Linux Mint 22 and newer,
# and Debian 13. Build it on the oldest system you want to support.
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$here/target/packages}
target=${CARGO_TARGET_DIR:-$here/target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/app/Cargo.toml" | head -n 1)
arch=$(dpkg --print-architecture)
id=io.github.fett_ohart.LanternLink

# Without PipeWire's development files the app can't move sound.
pkg-config --exists libpipewire-0.3 || { echo "build: install libpipewire-0.3-dev first (Lantern Link's sound needs it)" >&2; exit 1; }
# Without VA-API's the app would never use a graphics card for AV1.
pkg-config --exists 'libva >= 1.20' || { echo "build: install libva-dev first (2.20 or newer)" >&2; exit 1; }
cargo build --release --locked -p lantern-link-app --manifest-path "$here/Cargo.toml"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/lantern-link
install -Dm755 "$target/release/lantern-link" "$root/usr/bin/lantern-link"
strip --strip-unneeded "$root/usr/bin/lantern-link" 2>/dev/null || true
sh "$here/packaging/linux/install-desktop-files.sh" "$root/usr"
# Our license, the notices and every license text of what's copied in.
sh "$here/packaging/licenses/install.sh" "$root/usr/share/doc/lantern-link"
cat > "$root/usr/share/doc/lantern-link/copyright" <<COPY
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Lantern Link
Source: https://github.com/Fett-Ohart/Lantern-Link

Files: *
Copyright: 2026 Lantern Link contributors (see AUTHORS)
License: GPL-3.0-or-later
 See /usr/share/common-licenses/GPL-3. Libraries and other parts copied
 into the program keep their own licenses; see THIRD_PARTY_NOTICES.md,
 with their license texts in the licenses folder next to it.
COPY

# Libraries the program links to, worked out by the system's own tool.
mkdir -p "$work/debian"
printf 'Source: lantern-link\n' > "$work/debian/control"
if ! deps=$(cd "$work" && dpkg-shlibdeps -O -e"$root/usr/bin/lantern-link"); then
    echo "build-deb: dpkg-shlibdeps couldn't work out the libraries the program needs (see above)." >&2
    exit 1
fi
shlibs=$(printf '%s\n' "$deps" | sed -n 's/^shlibs:Depends=//p')
if [ -z "$shlibs" ]; then
    echo "build-deb: dpkg-shlibdeps found no libraries for the program, so the package would install without them." >&2
    exit 1
fi
# QML modules the window uses, which the linker can't see.
qml="qml6-module-qtqml, qml6-module-qtqml-models, qml6-module-qtquick, qml6-module-qtquick-controls, qml6-module-qtquick-templates, qml6-module-qtquick-window, qml6-module-qtqml-workerscript, qml6-module-qt-labs-platform, qt6-qpa-plugins"

mkdir -p "$root/DEBIAN"
# A test copy (0.2.0-test2) is older than what it tests, which a "~" says.
debver=$(printf '%s' "$version" | tr - '~')
size=$(du -sk "$root/usr" | cut -f1)
cat > "$root/DEBIAN/control" <<CTRL
Package: lantern-link
Version: $debver
Architecture: $arch
Maintainer: Joshua C <107557387+Fett-Ohart@users.noreply.github.com>
Installed-Size: $size
Depends: $shlibs, $qml, curl
Recommends: pipewire, wireplumber, qt6-wayland, xdg-desktop-portal
Suggests: libva-drm2
Section: sound
Priority: optional
Homepage: https://github.com/Fett-Ohart/Lantern-Link
Description: Send sound, video and files between your own PCs
 Lantern Link sends sound, video and files between your own PCs, at home
 or in another home. Pair two PCs once with a short code, then pick for each one whether
 it sends, receives or both. It can also show a screen, a window or a
 camera on the other PC, and send files. Made for Lantern Audio, and works on its own
 too. It is not made by or affiliated with Beacn.
CTRL

# Its updates come through the computer's own Update Manager (the source is
# Lantern Audio's, packaging/apt there; nothing without its public key).
if [ -f "$here/packaging/apt/lantern.asc" ]; then
    for when in add:postinst remove:postrm; do
        { printf '#!/bin/sh\nset -e\n'; sh "$here/packaging/apt/apt-source.sh" "${when%:*}"; } > "$root/DEBIAN/${when#*:}"
        chmod 755 "$root/DEBIAN/${when#*:}"
    done
fi
install -m755 "$here/packaging/deb/on-remove.sh" "$root/DEBIAN/prerm"
# So dpkg can tell whether an installed file was damaged.
(cd "$root" && find . -type f -not -path './DEBIAN/*' -printf '%P\0' | sort -z | xargs -0 md5sum > DEBIAN/md5sums)

mkdir -p "$out"
dpkg-deb --root-owner-group --build "$root" "$out/lantern-link_${version}_$arch.deb"
echo "Built $out/lantern-link_${version}_$arch.deb"
