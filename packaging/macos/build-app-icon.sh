#!/usr/bin/env bash
# Create the native ICNS before sealing the bundle. No third-party renderer.
set -euo pipefail
[[ "$(uname -s)" = Darwin && $# = 1 ]]
app="$1"
[[ -d "$app/Contents" ]]
resource="$app/Contents/Resources"
mkdir -p "$resource"
[[ ! -e "$resource/Volsift.icns" && ! -L "$resource/Volsift.icns" ]]
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 "$(dirname "${BASH_SOURCE[0]}")/render-app-icon.py" "$work/Volsift.iconset"
/usr/bin/iconutil -c icns -o "$resource/Volsift.icns" "$work/Volsift.iconset"
test -s "$resource/Volsift.icns"
# Native round trip proves the actual output is a readable multi-resolution icon.
/usr/bin/iconutil -c iconset -o "$work/Decoded.iconset" "$resource/Volsift.icns"
python3 - "$work/Decoded.iconset" <<'PY'
import pathlib
import struct
import sys

directory = pathlib.Path(sys.argv[1])
required = {
    "icon_16x16.png": 16, "icon_16x16@2x.png": 32,
    "icon_32x32.png": 32, "icon_32x32@2x.png": 64,
    "icon_128x128.png": 128, "icon_128x128@2x.png": 256,
    "icon_256x256.png": 256, "icon_256x256@2x.png": 512,
    "icon_512x512.png": 512, "icon_512x512@2x.png": 1024,
}
for name, size in required.items():
    data = (directory / name).read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n" and data[12:16] == b"IHDR", name
    assert struct.unpack(">II", data[16:24]) == (size, size), name
print("Volsift.icns decoded at all ten macOS iconset representations.")
PY
