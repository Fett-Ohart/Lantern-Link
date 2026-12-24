#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
#
# Runs the sound tests that need a real PipeWire and WirePlumber, each on a
# private pair of its own, so nothing on this PC is touched or heard.
#   app/tests/helpers/sound.sh <the test program> [test name...]
# (cargo test -p lantern-link-app --no-run says where the test program is.)
set -u
# Memory that was given back is overwritten, so using it later ends the test.
export MALLOC_PERTURB_=170
T=$1; shift
[ $# -gt 0 ] || set -- $("$T" --ignored --list 2>/dev/null | sed -n 's/^\([a-z]*::live::.*\): test$/\1/p')
[ $# -gt 0 ] || { echo "no live sound tests in $T"; exit 1; }
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
one() {
    # (Short: a socket's whole path has to fit in 107 characters.)
    local r; r=$(mktemp -d "$W/XXXX"); mkdir -m700 "$r/run" "$r/cfg" "$r/state"
    # WirePlumber's Bluetooth part stops it where there's no login manager.
    mkdir "$r/cfg/wireplumber"
    [ -f /usr/share/wireplumber/wireplumber.conf ] && sed '/bluetooth.lua, type/d' /usr/share/wireplumber/wireplumber.conf > "$r/cfg/wireplumber/wireplumber.conf"
    # (These two would lead to the PC's own PipeWire.)
    env -u PIPEWIRE_REMOTE -u PIPEWIRE_RUNTIME_DIR \
    XDG_RUNTIME_DIR=$r/run XDG_CONFIG_HOME=$r/cfg XDG_STATE_HOME=$r/state HOME=$r \
    timeout 120 dbus-run-session -- bash -c '
        pipewire > /dev/null 2>&1 & a=$!
        for _ in $(seq 150); do [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] && break; sleep .1; done
        wireplumber > /dev/null 2>&1 & b=$!
        # Ready when it keeps the list of default devices.
        for _ in $(seq 150); do pw-metadata 0 2> /dev/null | grep -q "Found" && break; sleep .1; done
        sleep .5
        "$0" --ignored --exact --nocapture "$1"; r=$?
        kill $b $a; exit $r' "$T" "$1" > "$W/$1.txt" 2>&1
    echo $? > "$W/$1.code"
}
for t in "$@"; do one "$t" & done
wait
bad=0
for t in "$@"; do
    if [ "$(cat "$W/$t.code")" = 0 ] && grep -q "1 passed" "$W/$t.txt"; then echo "ok   $t"; grep "^LIVE" "$W/$t.txt"
    else bad=1; echo "FAIL $t"; tail -25 "$W/$t.txt"; fi
done
exit $bad
