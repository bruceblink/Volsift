#!/usr/bin/env bash
# 构建供本机窗口验收使用的未签名 macOS 调试应用包。
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "本脚本需要在 macOS 上运行。" >&2
  exit 2
fi
if [[ $# -gt 1 || ( $# -eq 1 && "$1" != "--open" ) ]]; then
  echo "用法：$0 [--open]" >&2
  exit 2
fi

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo"
cargo build --locked -p diskloom-desktop

app="$repo/target/debug/Diskloom.app"
if [[ -e "$app" || -L "$app" ]]; then
  echo "调试应用包已存在。请先移走它：$app" >&2
  exit 2
fi

version="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c \
  'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="diskloom-desktop"))')"
stage="$(mktemp -d "$repo/target/.diskloom-debug-stage.XXXXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
mkdir -p "$stage/Diskloom.app/Contents/MacOS"
install -m 755 target/debug/diskloom-desktop "$stage/Diskloom.app/Contents/MacOS/Diskloom"
python3 - "$stage/Diskloom.app/Contents/Info.plist" "$version" <<'PY'
import pathlib
import plistlib
import sys

path, version = sys.argv[1:]
with pathlib.Path(path).open("wb") as stream:
    plistlib.dump(
        {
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
        },
        stream,
    )
PY
plutil -lint "$stage/Diskloom.app/Contents/Info.plist"
mv "$stage/Diskloom.app" "$app"
echo "本机调试应用包：$app"

if [[ $# -eq 1 ]]; then
  open "$app"
fi
