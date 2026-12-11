#!/usr/bin/env bash
# Run only inside the private D-Bus/Xvfb session created by CI.
set -euo pipefail
test "$#" -eq 2
test -n "${DISPLAY:-}"
test -n "${DBUS_SESSION_BUS_ADDRESS:-}"
binary=$(realpath "$1")
output=$(realpath -m "$2")
test ! -e "$output"
profile=$(mktemp -d)
wm=""
cleanup() {
    if [[ -n "$wm" ]]; then
        kill "$wm" 2>/dev/null || true
        wait "$wm" 2>/dev/null || true
    fi
    mkdir -p "$output"
    for name in openbox.log preflight.log; do
        if [[ -f "$profile/$name" ]]; then
            cp "$profile/$name" "$output/$name"
        fi
    done
    rm -rf -- "$profile"
}
trap cleanup EXIT
unset WAYLAND_DISPLAY
export VOLSIFT_QA_ISOLATED_X11=1
export XDG_RUNTIME_DIR="$profile/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$(dirname "$output")"
openbox >"$profile/openbox.log" 2>&1 &
wm=$!
sleep 1
kill -0 "$wm"
# Start/verify the private accessibility registry before launching Volsift.
/usr/bin/python3 -c 'import gi; gi.require_version("Atspi", "2.0"); from gi.repository import Atspi; Atspi.set_timeout(2000, 5000); Atspi.init(); assert Atspi.get_desktop(0) is not None' >"$profile/preflight.log" 2>&1
python3 "$(dirname "$0")/check-native-window-a11y.py" \
    --binary "$binary" --helper "$(dirname "$0")/native-a11y-linux.py" \
    --output "$output" --linux-text-scale
