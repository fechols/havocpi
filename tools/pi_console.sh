#!/bin/sh
# Runs H.A.V.O.C. on the Raspberry Pi 5's console: no desktop, the display at 1920x1080 (a 4K TV or
# monitor scales it up), 60 frames a second. A desktop compositor would copy every frame itself, which
# costs the GPU several milliseconds of each: with it the monitor cannot be drawn in a sixtieth of a
# second. (From ../chopper2/tools/pi_console.sh.)
#
# The game runs as a systemd service (havoc-console), not as a child of this shell: stopping the
# desktop ends the desktop's terminals, this one included. The service stops the desktop (lightdm)
# before the game starts and starts it again whenever the game ends, by quitting, a crash or a kill.
# The arguments are the game's (the default: --fullscreen).
#   tools/pi_console.sh                                   # from the repository, after cargo build --release
#   HAVOC_CRT=classic tools/pi_console.sh                 # the flat picture
#   tools/pi_console.sh --fullscreen --stage 3 --seconds 60
#   journalctl -u havoc-console                           # the game's output
#   sudo systemctl stop havoc-console                     # end it (the desktop comes back)
cd "$(dirname "$0")/.." || exit 1
game="$(pwd)/target/release/havoc"
[ -x "$game" ] || { echo "build first: cargo build --release" >&2; exit 1; }
if systemctl is-active --quiet havoc-console; then
    echo "already running (sudo systemctl stop havoc-console ends it)" >&2
    exit 1
fi
[ $# -gt 0 ] || set -- --fullscreen
# Run through sudo (as the remote tools do), the game is still the user's.
uid=${SUDO_UID:-$(id -u)}
gid=${SUDO_GID:-$(id -g)}
home=$(getent passwd "$uid" | cut -d: -f6)
run=systemd-run
[ "$(id -u)" -eq 0 ] || run="sudo systemd-run"
exec $run --unit=havoc-console --collect --quiet \
    --uid="$uid" --gid="$gid" \
    -p WorkingDirectory="$(pwd)" \
    -p ExecStartPre="+/usr/bin/systemctl stop lightdm" \
    -p ExecStopPost="+/usr/bin/systemctl start lightdm" \
    --setenv=HOME="$home" \
    --setenv=XDG_RUNTIME_DIR="/run/user/$uid" \
    --setenv=SDL_VIDEO_DRIVER=kmsdrm \
    ${HAVOC_MODE:+--setenv=HAVOC_MODE="$HAVOC_MODE"} \
    ${HAVOC_CRT:+--setenv=HAVOC_CRT="$HAVOC_CRT"} \
    ${HAVOC_LEAN:+--setenv=HAVOC_LEAN="$HAVOC_LEAN"} \
    ${HAVOC_VSYNC:+--setenv=HAVOC_VSYNC="$HAVOC_VSYNC"} \
    ${HAVOC_MASK:+--setenv=HAVOC_MASK="$HAVOC_MASK"} \
    ${HAVOC_ASSETS:+--setenv=HAVOC_ASSETS="$HAVOC_ASSETS"} \
    "$game" "$@"
