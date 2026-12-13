#!/usr/bin/env bash
set -euo pipefail
cd "$1"
shopt -s nullglob dotglob
files=(*)
dmgs=(Volsift-"$VERSION"-macos-*.dmg)
[[ ${#files[@]} = 3 && ${#dmgs[@]} = 1 ]]
dmg="${dmgs[0]}"
case "$dmg" in "Volsift-$VERSION-macos-arm64.dmg"|"Volsift-$VERSION-macos-x86_64.dmg") ;; *) exit 1 ;; esac
for f in "$dmg" SOURCE_COMMIT SHA256SUMS; do
  [[ -f "$f" && ! -L "$f" && -s "$f" ]]
done
test "$(cat SOURCE_COMMIT)" = "$GITHUB_SHA"
# Require a manifest of exactly the intended two files, not arbitrary paths.
diff <(sha256sum "$dmg" SOURCE_COMMIT) SHA256SUMS
sha256sum -c SHA256SUMS
