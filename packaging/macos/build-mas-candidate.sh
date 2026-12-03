#!/usr/bin/env bash
# Build an unsigned Mac App Store candidate from the grant-only feature.
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
  echo "A native macOS/Xcode environment is required; no candidate was built." >&2
  exit 2
fi
if [[ $# -gt 1 ]]; then
  echo "Usage: $0 [aarch64-apple-darwin|x86_64-apple-darwin]" >&2
  exit 2
fi
case "$(uname -m)" in
  arm64) default_target=aarch64-apple-darwin ;;
  x86_64) default_target=x86_64-apple-darwin ;;
  *) echo "Unsupported macOS host architecture" >&2; exit 2 ;;
esac
target="${1:-$default_target}"
case "$target" in
  aarch64-apple-darwin|x86_64-apple-darwin) ;;
  *) echo "Unsupported target: $target" >&2; exit 2 ;;
esac
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo"
python3 packaging/macos/check-entitlements.py
xcrun --sdk macosx --show-sdk-path >/dev/null

build_root="$repo/target/mas-build"
output="$repo/target/mas-candidate/$target"
app="$output/Diskloom.app"
mkdir -p "$output"
if [[ -e "$app" || -L "$app" ]]; then
  echo "Candidate already exists; move or archive it explicitly: $app" >&2
  exit 2
fi
# Dedicated target directory prevents accidentally packaging a default or
# synthetic-fixture binary from another build.
MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --release --locked \
  --target "$target" --target-dir "$build_root" \
  -p diskloom-desktop --no-default-features --features mas-sandbox
version="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c \
  'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="diskloom-desktop"))')"
stage="$(mktemp -d "$output/.diskloom-stage.XXXXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
mkdir -p "$stage/Diskloom.app/Contents/MacOS"
install -m 755 "$build_root/$target/release/diskloom-desktop" \
  "$stage/Diskloom.app/Contents/MacOS/Diskloom"
python3 - "$stage/Diskloom.app/Contents/Info.plist" "$version" <<'PY'
import pathlib
import plistlib
import sys

path, version = sys.argv[1:]
with pathlib.Path(path).open("wb") as stream:
    plistlib.dump({
        "CFBundleDevelopmentRegion": "zh_CN",
        "CFBundleDisplayName": "Diskloom",
        "CFBundleExecutable": "Diskloom",
        "CFBundleIdentifier": "com.diskloom.app",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": "Diskloom",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSApplicationCategoryType": "public.app-category.utilities",
        "LSMinimumSystemVersion": "14.0",
        "NSHighResolutionCapable": True,
    }, stream)
PY
plutil -lint "$stage/Diskloom.app/Contents/Info.plist"
# Refuse collisions rather than delete a pre-existing candidate.
if [[ -e "$app" || -L "$app" ]]; then
  echo "Candidate appeared during build; no overwrite performed." >&2
  exit 2
fi
mv "$stage/Diskloom.app" "$app"
echo "Unsigned MAS candidate: $app"
echo "Sign and verify with the authorized App ID, provisioning profile and MAS entitlements."
echo "This does not enable or validate App Sandbox, notarization, or App Store acceptance."
