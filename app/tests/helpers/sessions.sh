#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Lantern Link contributors
# For app/src/engine/video.rs: whose desktop is in front, tried with made-up
# sessions, seen by the test only. Run as root: sessions.sh <test program>.
[ -n "$IN" ] || exec env IN=1 unshare -m "$0" "$@"
mount -t tmpfs none /run
me=$(id -u)
# one <right answer> <what> <session:seat:active>...
one() {
    right=$1; what=$2; shift 2
    rm -rf /run/systemd; mkdir -p /run/systemd/users /run/systemd/sessions /run/systemd/seats
    all=; act=
    for s; do
        id=${s%%:*}; r=${s#*:}; seat=${r%%:*}; on=${r#*:}
        all="$all $id"; [ "$on" = 1 ] && act="$act $id"
        { echo "UID=$me"; echo "ACTIVE=$on"; echo "STATE=$([ "$on" = 1 ] && echo active || echo online)"; [ -z "$seat" ] || echo "SEAT=$seat"; } > /run/systemd/sessions/$id
    done
    [ $# = 0 ] || printf 'NAME=me\nSTATE=active\nSESSIONS=%s\nACTIVE_SESSIONS=%s\nONLINE_SESSIONS=%s\n' "${all# }" "${act# }" "${all# }" > /run/systemd/users/$me
    LANTERN_IN_FRONT=$right "$TEST" --ignored desktop_in_front > /run/out 2>&1 && grep -q "1 passed" /run/out && echo "ok: $what" || { echo "WRONG: $what"; tail -5 /run/out; }
}
TEST=$1
one yes "nothing known"
one yes "at the screen" 2:seat0:1
one no "switched away" 2:seat0:0
one yes "at the screen, with a background session" 2:seat0:1 1::1
one no "switched away, with a background session" 2:seat0:0 1::1
one no "switched away, with a remote one" 2:seat0:0 5::1 1::1
one yes "only a remote desktop" 5::1
