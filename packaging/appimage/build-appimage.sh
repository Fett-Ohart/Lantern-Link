#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build the Lantern Link app as an AppImage: one file that runs on SteamOS
# and most other desktops, with Qt bundled inside, so it doesn't depend on
# the system's Qt version. It uses linuxdeploy and its Qt plugin, which
# this script does NOT download: get them yourself from the linuxdeploy
# project and pass their paths, so you decide which versions you trust.
#
#   LINUXDEPLOY=/path/linuxdeploy-x86_64.AppImage \
#   LINUXDEPLOY_PLUGIN_QT=/path/linuxdeploy-plugin-qt-x86_64.AppImage \
#   sh packaging/appimage/build-appimage.sh [output folder]
#
# glibc is not bundled (AppImages never do), so build on the oldest system
# you want to support: built on Ubuntu 24.04 it needs glibc 2.39 or newer
# (SteamOS 3.6+, Linux Mint 22+, Ubuntu 24.04+, Fedora 40+).
#
# The desktop entry and icons inside are the ones the packages install, so
# a desktop that adds AppImages to its app menu shows the same name and
# icon.
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$here/target/packages}
target=${CARGO_TARGET_DIR:-$here/target}
: "${LINUXDEPLOY:?Set LINUXDEPLOY to the linuxdeploy AppImage}"
: "${LINUXDEPLOY_PLUGIN_QT:?Set LINUXDEPLOY_PLUGIN_QT to the linuxdeploy Qt plugin AppImage}"
id=io.github.fett_ohart.LanternLink
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/app/Cargo.toml" | head -n 1)

# Without PipeWire's development files the app can't move sound.
pkg-config --exists libpipewire-0.3 || { echo "build: install PipeWire's development files first (Lantern Link's sound needs them): libpipewire-0.3-dev on Debian, Ubuntu and Mint, pipewire-devel on Fedora, pipewire on Arch" >&2; exit 1; }
# Without VA-API's the app would never use a graphics card for AV1.
pkg-config --exists 'libva >= 1.20' || { echo "build: install VA-API's development files first (2.20 or newer): libva-dev on Debian, Ubuntu and Mint, libva-devel on Fedora, libva on Arch" >&2; exit 1; }
cargo build --release --locked -p lantern-link-app --manifest-path "$here/Cargo.toml"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app=$work/AppDir
install -Dm755 "$target/release/lantern-link" "$app/usr/bin/lantern-link"
sh "$here/packaging/linux/install-desktop-files.sh" "$app/usr"
# AppImage tools still look for the older .appdata.xml name.
mv "$app/usr/share/metainfo/$id.metainfo.xml" "$app/usr/share/metainfo/$id.appdata.xml"
# Our license, the notices and every license text of what's copied in.
doc=$app/usr/share/doc/lantern-link
sh "$here/packaging/licenses/install.sh" "$doc"

# The plugin bundles the Qt libraries, the QML modules the window imports
# (found by reading qml/), and the X11 and Wayland platform plugins.
export QML_SOURCES_PATHS="$here/app/qml"
export EXTRA_PLATFORM_PLUGINS="libqwayland-egl.so;libqwayland-generic.so"
export LDAI_OUTPUT="$out/Lantern_Link-$version-x86_64.AppImage"
mkdir -p "$out"
plugindir=$work/plugins
mkdir -p "$plugindir"
ln -s "$LINUXDEPLOY_PLUGIN_QT" "$plugindir/linuxdeploy-plugin-qt"
export APPIMAGE_EXTRACT_AND_RUN=1
PATH="$plugindir:$PATH" "$LINUXDEPLOY" --appdir "$app" \
    --desktop-file "$app/usr/share/applications/$id.desktop" \
    --icon-file "$app/usr/share/icons/hicolor/256x256/apps/$id.png" \
    --plugin qt

# The Qt plugin brings the Wayland platform plugins but not the client
# plugins they load: without the EGL one, Qt Quick has no OpenGL on a
# Wayland session and can't draw the window. The xdg-shell plugin (the
# window protocol every Wayland desktop speaks) and the bradient title bar
# (for desktops that don't draw one) are added too if they're missing.
# Asked of $QMAKE first, so it's the same Qt the plugin bundles.
qt_query() { "${QMAKE:-qmake6}" -query "$1" 2>/dev/null || qtpaths6 --query "$1" 2>/dev/null || true; }
qtplugins=$(qt_query QT_INSTALL_PLUGINS)
[ -d "$qtplugins" ] || { echo "Couldn't find Qt's plugin folder (tried ${QMAKE:-qmake6} and qtpaths6)" >&2; exit 1; }
added=
for p in wayland-graphics-integration-client/libqt-plugin-wayland-egl.so \
    wayland-shell-integration/libxdg-shell.so \
    wayland-decoration-client/libbradient.so; do
    if [ ! -e "$app/usr/plugins/$p" ]; then
        install -Dm755 "$qtplugins/$p" "$app/usr/plugins/$p"
        added="$added $app/usr/plugins/$p"
    fi
done
# A second pass bundles what the added plugins need (libwayland-egl and
# the like).
deps=
for f in $added; do deps="$deps --deploy-deps-only=$f"; done
if [ -n "$deps" ]; then
    # shellcheck disable=SC2086
    "$LINUXDEPLOY" --appdir "$app" $deps
fi

# Qt is bundled, under the LGPL-3.0: ship its text (which adds to the
# GPL-3.0, so that too), where to get Qt's source, and how to swap Qt out.
qtversion=$(qt_query QT_VERSION)
qtversion=${qtversion:-6}
install -Dm644 "$here/packaging/licenses/LGPL-3.0.txt" "$doc/licenses/qt/LGPL-3.0.txt"
install -Dm644 "$here/LICENSE" "$doc/licenses/qt/GPL-3.0.txt"
from=
# The other libraries bundled from the build system keep their own
# licenses: on Debian and Ubuntu, linuxdeploy copies each package's
# copyright file to usr/share/doc/<package>/copyright.
if command -v dpkg >/dev/null 2>&1; then
    # Only when the Qt that was bundled is the system's own.
    qtpkg=$(dpkg -S "$(qt_query QT_INSTALL_LIBS)/libQt6Core.so.6" 2>/dev/null | head -n 1 | sed 's/[:,].*//' || true)
    if [ -n "$qtpkg" ]; then
        src=$(dpkg-query -W -f='${source:Package} ${source:Version}' "$qtpkg" 2>/dev/null || true)
        os=$(sed -n 's/^PRETTY_NAME="\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' /etc/os-release 2>/dev/null || true)
        [ -n "$src" ] && from="
The Qt libraries in this AppImage were taken from the packages of
${os:-the system it was built on}: $src, and the other
Qt packages whose copyright files are in usr/share/doc. That system offers
the exact source of those packages."
    fi
fi
cat > "$doc/licenses/qt/README.txt" <<NOTE
This AppImage includes Qt 6 under the LGPL-3.0 (LGPL-3.0.txt, which adds to
the GPL-3.0 in GPL-3.0.txt). Qt is made by The Qt Company and others.

Its source is at https://download.qt.io/archive/qt/ (version $qtversion).$from

You can replace the bundled Qt libraries in usr/lib (with Qt's plugins in
usr/plugins and its QML modules in usr/qml) with your own: run the AppImage
with --appimage-extract, swap the files in the squashfs-root folder it
makes, and start squashfs-root/AppRun.
NOTE

"$LINUXDEPLOY" --appdir "$app" --output appimage
echo "Built $LDAI_OUTPUT"
