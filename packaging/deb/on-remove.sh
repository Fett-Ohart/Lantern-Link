#!/bin/sh
# The package's prerm. Only when it's really removed, not for an update: a
# Lantern Link still open closes, and nobody keeps an entry that starts it at
# login. What people set up in it stays, for if they come back. Copies from
# elsewhere, such as an AppImage, are left alone.
set -e
[ "$1" = remove ] || exit 0
program=/usr/bin/lantern-link

running() {
    for p in /proc/[0-9]*; do
        case "$(readlink "$p/exe" 2>/dev/null || true)" in
            "$program"|"$program (deleted)") echo "${p#/proc/}" ;;
        esac
    done
}
for pid in $(running); do kill "$pid" 2>/dev/null || true; done
tries=0
while [ -n "$(running)" ] && [ "$tries" -lt 50 ]; do
    sleep 0.1
    tries=$((tries + 1))
done
[ -z "$(running)" ] || echo "Lantern Link is still open. Quit it from its icon by the clock."

# (Done as each person, not as root, because it's in their own folder.)
while IFS=: read -r name _ uid _ _ home _; do
    case "$name" in -*|"") continue ;; esac
    [ "$uid" -ge 1000 ] 2>/dev/null && [ "$uid" -lt 65534 ] || continue
    entry="$home/.config/autostart/lantern-link.desktop"
    [ -f "$entry" ] || continue
    setsid --wait runuser -u "$name" -- sh -c \
        'grep -q "^X-Lantern-Link-Login=true" "$1" && grep -Eq "^Exec=\"?$2\"? " "$1" && rm -f "$1"' \
        sh "$entry" "$program" </dev/null >/dev/null 2>&1 || true
done </etc/passwd
exit 0
