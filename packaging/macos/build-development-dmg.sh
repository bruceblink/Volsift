#!/usr/bin/env bash
# Package the already built default release executable, then install a
# copy from the image into an isolated path for real native acceptance.
set -euo pipefail
[[ "$(uname -s)" = Darwin ]]
[[ $# = 2 ]]
out="$1"
installed="$2"
[[ ! -e "$out" && ! -e "$installed" ]]
mkdir -p "$out" "$installed"
stage=$(mktemp -d)
mount=$(mktemp -d)
mounted=0
cleanup() {
  local rc=$?
  trap - EXIT
  if [[ "$mounted" = 1 ]]; then
    hdiutil detach "$mount" || rc=1
  fi
  rm -rf "$stage"
  if [[ -d "$mount" ]]; then rmdir "$mount" || rc=1; fi
  exit "$rc"
}
trap cleanup EXIT
version=$(cargo +"$RUST_TOOLCHAIN" metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="diskloom-desktop"))')
[[ "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]
arch=$(uname -m)
case "$arch" in arm64|x86_64) ;; *) exit 1 ;; esac
app="$stage/Volsift.app"
mkdir -p "$app/Contents/MacOS"
install -m 755 target/release/volsift-desktop "$app/Contents/MacOS/Volsift"
python3 packaging/macos/write-info-plist.py "$app/Contents/Info.plist" "$version"
check_app() {
  local bundle="$1" plist="$1/Contents/Info.plist" binary="$1/Contents/MacOS/Volsift"
  plutil -lint "$plist"
  test "$(plutil -extract CFBundleIdentifier raw "$plist")" = "io.github.bruceblink.volsift"
  test "$(plutil -extract CFBundleExecutable raw "$plist")" = Volsift
  test "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version"
  test "$(plutil -extract CFBundleVersion raw "$plist")" = "$version"
  test "$(lipo -archs "$binary")" = "$arch"
  test -x "$binary"
  cmp target/release/volsift-desktop "$binary"
}
check_app "$app"
dmg="Volsift-$version-macos-$arch.dmg"
hdiutil create -volname Volsift -srcfolder "$stage" -format UDZO "$out/$dmg"
hdiutil verify "$out/$dmg"
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mount" "$out/$dmg"
mounted=1
check_app "$mount/Volsift.app"
ditto "$mount/Volsift.app" "$installed/Volsift.app"
check_app "$installed/Volsift.app"
cmp "$mount/Volsift.app/Contents/Info.plist" "$installed/Volsift.app/Contents/Info.plist"
hdiutil detach "$mount"
mounted=0
git rev-parse HEAD > "$out/SOURCE_COMMIT"
(cd "$out" && shasum -a 256 "$dmg" SOURCE_COMMIT > SHA256SUMS && shasum -a 256 -c SHA256SUMS)
