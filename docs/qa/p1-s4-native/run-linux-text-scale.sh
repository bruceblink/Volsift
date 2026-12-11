#!/usr/bin/env bash
# Own the entire disposable session; never alter a caller's desktop or bus.
set -euo pipefail
test "$#" -eq 2
binary=$(realpath "$1")
output=$(realpath -m "$2")
driver=$(realpath "$(dirname "$0")")
test ! -e "$output"
profile=$(mktemp -d)
cleanup() {
    mkdir -p "$output"
    for name in openbox.log preflight.log; do
        if [[ -f "$profile/$name" ]]; then
            cp "$profile/$name" "$output/$name"
        fi
    done
    rm -rf -- "$profile"
}
trap cleanup EXIT

# Set these before dbus-run-session so the activated services inherit the
# isolated profile too. Never let an inherited AT-SPI address bypass it.
unset WAYLAND_DISPLAY DISPLAY XAUTHORITY DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS
export HOME="$profile/home"
export XDG_CONFIG_HOME="$profile/config"
export XDG_CACHE_HOME="$profile/cache"
export XDG_DATA_HOME="$profile/data"
export XDG_RUNTIME_DIR="$profile/runtime"
export GSETTINGS_BACKEND=memory
mkdir -m 700 "$HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME" "$XDG_RUNTIME_DIR"
mkdir -p "$(dirname "$output")"

dbus-run-session -- xvfb-run -a -s "-screen 0 1600x1000x24" bash -c '
    set -euo pipefail
    binary=$1
    output=$2
    driver=$3
    profile=$4
    test -n "${DISPLAY:-}"
    test -n "${DBUS_SESSION_BUS_ADDRESS:-}"
    # D-Bus was started before Xvfb: forward only the newly created display
    # and profile to this private bus, not to systemd or a host session.
    dbus-update-activation-environment DISPLAY XAUTHORITY HOME XDG_RUNTIME_DIR         XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME GSETTINGS_BACKEND
    openbox >"$profile/openbox.log" 2>&1 &
    wm=$!
    trap '"'"'kill "$wm" 2>/dev/null || true; wait "$wm" 2>/dev/null || true'"'"' EXIT
    sleep 1
    kill -0 "$wm"

    /usr/bin/python3 "$driver/preflight-linux-atspi.py" >"$profile/preflight.log" 2>&1
    export VOLSIFT_QA_ISOLATED_X11=1
    python3 "$driver/check-native-window-a11y.py"         --binary "$binary" --helper "$driver/native-a11y-linux.py"         --output "$output" --linux-text-scale
' bash "$binary" "$output" "$driver" "$profile"
