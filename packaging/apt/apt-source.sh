#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Audio contributors
# Print what a .deb runs so its updates come through the computer's own
# Update Manager (see README.md here). Nothing without lantern.asc.
#
#   apt-source.sh add     for postinst
#   apt-source.sh remove  for postrm
here=$(cd "$(dirname "$0")" && pwd)
key=$here/lantern.asc
[ -f "$key" ] || exit 0
file=/etc/apt/sources.list.d/lantern.sources
case "$1" in
add)
    # Only at the first install (or the first version that knows the source):
    # who took the source out doesn't get it back with an update.
    cat <<SCRIPT
if [ "\$1" = configure ] && [ -d /etc/apt/sources.list.d ] && [ ! -e $file ] &&
    { [ -z "\$2" ] || dpkg --compare-versions "\$2" lt 1.0.0; }; then
    cat > $file <<'SOURCE' || true
# Updates for Lantern Audio and Lantern Link. Delete this file to stop them.
Types: deb
URIs: https://fett-ohart.github.io/Lantern-Audio/apt
Suites: stable
Components: main
Architectures: amd64
Signed-By:
$(sed -e 's/^$/./' -e 's/^/ /' "$key")
SOURCE
    chmod 644 $file || true
fi
SCRIPT
    ;;
remove)
    cat <<SCRIPT
if [ "\$1" = remove ] || [ "\$1" = purge ]; then
    others=no
    for p in lantern-audio lantern-link; do
        [ "\$p" = "\$DPKG_MAINTSCRIPT_PACKAGE" ] && continue
        dpkg-query -W -f '\${db:Status-Status}' "\$p" 2>/dev/null | grep -qx installed && others=yes
    done
    [ "\$others" = yes ] || rm -f $file
fi
SCRIPT
    ;;
esac
