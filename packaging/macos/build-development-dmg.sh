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
bash packaging/macos/build-app-icon.sh "$app"
# The linker signature covers a standalone Mach-O, not the completed bundle.
# Seal the actual development app, with no Developer ID, extra entitlements,
# or trusted timestamp. This is integrity signing, NOT Gatekeeper approval.
cmp target/release/volsift-desktop "$app/Contents/MacOS/Volsift"
/usr/bin/codesign --force --sign - --timestamp=none "$app"
check_app() {
  local bundle="$1" plist="$1/Contents/Info.plist" binary="$1/Contents/MacOS/Volsift"
  plutil -lint "$plist"
  test "$(plutil -extract CFBundleIdentifier raw "$plist")" = "io.github.bruceblink.volsift"
  test "$(plutil -extract CFBundleExecutable raw "$plist")" = Volsift
  test "$(plutil -extract CFBundleIconFile raw "$plist")" = Volsift.icns
  test -s "$bundle/Contents/Resources/Volsift.icns"
  cmp "$app/Contents/Resources/Volsift.icns" "$bundle/Contents/Resources/Volsift.icns"
  test "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version"
  test "$(plutil -extract CFBundleVersion raw "$plist")" = "$version"
  test "$(lipo -archs "$binary")" = "$arch"
  test -x "$binary"
  # Signing changes the executable's signature bytes. Compare the sealed
  # source bundle with the transported copy, never the pre-sign executable.
  test -s "$bundle/Contents/_CodeSignature/CodeResources"
  /usr/bin/codesign --verify --deep --strict --verbose=4 "$bundle"
  /usr/bin/codesign --display --verbose=4 "$bundle" 2>&1 | grep -Fx 'Signature=adhoc'
  cmp "$app/Contents/MacOS/Volsift" "$binary"
  cmp "$app/Contents/Info.plist" "$plist"
  cmp "$app/Contents/_CodeSignature/CodeResources" "$bundle/Contents/_CodeSignature/CodeResources"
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
# Negative control: changing sealed metadata on a DISPOSABLE copy must fail.
# The original installed app and published DMG are never modified.
diagnostic="$installed/bundle-integrity-diagnostics"
mkdir "$diagnostic"
ditto "$installed/Volsift.app" "$diagnostic/Volsift.app"
probe="$diagnostic/Volsift.app"
/usr/libexec/PlistBuddy -c 'Set :CFBundleVersion 0.0.0' "$probe/Contents/Info.plist"
if /usr/bin/codesign --verify --deep --strict --verbose=4 "$probe" > "$diagnostic/tamper-check.txt" 2>&1; then
  echo "Tampered bundle unexpectedly passed signature verification" >&2
  exit 1
fi
printf '%s\n' 'Tampered metadata rejected (expected).' >> "$diagnostic/tamper-check.txt"
# A changed icon resource must also invalidate the signed app.
icon_probe="$diagnostic/icon-tamper/Volsift.app"
mkdir "$diagnostic/icon-tamper"
ditto "$installed/Volsift.app" "$icon_probe"
printf 'tampered' >> "$icon_probe/Contents/Resources/Volsift.icns"
if /usr/bin/codesign --verify --deep --strict --verbose=4 "$icon_probe" >> "$diagnostic/tamper-check.txt" 2>&1; then
  echo "Tampered icon unexpectedly passed signature verification" >&2
  exit 1
fi
printf '%s\n' 'Tampered icon rejected (expected).' >> "$diagnostic/tamper-check.txt"
# Separate, synthetic quarantine probe. Do not remove quarantine, change
# system security settings, or count rejection as successful Gatekeeper use.
policy="$diagnostic/quarantine/Volsift.app"
mkdir "$diagnostic/quarantine"
ditto "$installed/Volsift.app" "$policy"
xattr -w com.apple.quarantine "0081;$(printf '%x' "$(date +%s)");Volsift-CI;" "$policy"
/usr/bin/codesign --verify --deep --strict --verbose=4 "$policy"
{
  printf '%s\n' 'Synthetic quarantine diagnostic; not an actual browser download or Finder first-launch acceptance.'
  xattr -p com.apple.quarantine "$policy"
  status=0
  /usr/sbin/spctl --assess --type execute --verbose=4 "$policy" || status=$?
  printf 'spctl_exit=%s\n' "$status"
  if command -v syspolicy_check >/dev/null 2>&1; then
    status=0
    syspolicy_check distribution "$policy" || status=$?
    printf 'syspolicy_check_exit=%s\n' "$status"
  fi
  xattr -p com.apple.quarantine "$policy"
} > "$diagnostic/gatekeeper-assessment.txt" 2>&1
cat "$diagnostic/gatekeeper-assessment.txt"
git rev-parse HEAD > "$out/SOURCE_COMMIT"
(cd "$out" && shasum -a 256 "$dmg" SOURCE_COMMIT > SHA256SUMS && shasum -a 256 -c SHA256SUMS)
