#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Audio contributors
# Print what a .deb runs so its updates come through the computer's own
# Update Manager (see README.md here). Nothing without lantern.asc.
#
#   apt-source.sh add     for postinst
#   apt-source.sh remove  for postrm
#   apt-source.sh source  the file itself, for who begins with apt
here=$(cd "$(dirname "$0")" && pwd)
key=$here/lantern.asc
[ -f "$key" ] || exit 0
file=/etc/apt/sources.list.d/lantern.sources
# There while the programs are removed but may come back.
mark=/var/lib/lantern-source-removed
source_file() {
    cat <<SOURCE
# Updates for Lantern Audio and Lantern Link. Delete this file to stop them.
Types: deb
URIs: https://fett-ohart.github.io/Lantern-Audio/apt
Suites: stable
Components: main
Architectures: amd64
Signed-By:
$(sed -e 's/^$/./' -e 's/^/ /' "$key")
SOURCE
}
case "$1" in
source) source_file ;;
add)
    # Only at the first install (or the first version that knows the source):
    # who took the source out doesn't get it back with an update. Also when
    # it went with the programs and one is installed again.
    cat <<SCRIPT
if [ "\$1" = configure ] && [ -d /etc/apt/sources.list.d ] && [ ! -e $file ] &&
    { [ -z "\$2" ] || [ -e $mark ] || dpkg --compare-versions "\$2" lt 1.0.0; }; then
    cat > $file <<'SOURCE' || true
$(source_file)
SOURCE
    chmod 644 $file || true
fi
[ "\$1" != configure ] || rm -f $mark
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
    if [ "\$others" = no ]; then
        [ "\$1" != remove ] || [ ! -e $file ] || touch $mark 2>/dev/null || true
        [ "\$1" != purge ] || rm -f $mark
        rm -f $file
    fi
fi
SCRIPT
    ;;
esac
