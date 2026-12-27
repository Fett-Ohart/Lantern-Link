#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Check that Lantern Audio's copy of the Lantern Link core matches this
# repo exactly, so a fix is never made in only one place.
#
#   sh tools/check-same-core.sh /path/to/Lantern-Audio
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
other=${1:?Give the path to a Lantern Audio checkout}
status=0
for dir in crates/lantern-link crates/lantern-lock crates/snow crates/spake2 crates/lantern-link-tester crates/lantern-video crates/libvpx crates/dav1d docs/LINK.md docs/LINK-TEST.md docs/VIDEO.md docs/FILES.md; do
    if ! diff -r -q "$here/$dir" "$other/$dir" >/dev/null 2>&1; then
        echo "DIFFERENT: $dir"
        diff -r -q "$here/$dir" "$other/$dir" || true
        status=1
    fi
done
if [ "$status" -eq 0 ]; then
    echo "SAME: Lantern Audio's copy of the core matches this repo."
fi
exit "$status"
