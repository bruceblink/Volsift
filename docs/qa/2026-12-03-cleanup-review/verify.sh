#!/bin/bash
set -u
cd /home/sprite/diskloom-cleanup-plan-20261203
q=/home/sprite/diskloom-cleanup-review-qa-20261203
export RUSTUP_TOOLCHAIN=1.99.1 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=4 CARGO_TARGET_DIR=/home/sprite/diskloom-ui-20261203/target
exec 9>"$q/validation.lock"
flock -n 9 || exit 0
run() {
  name="$1"; shift
  if [ -f "$q/$name.exit" ]; then
    if [ "$(cat "$q/$name.exit")" = 0 ]; then return; fi
    exit 1
  fi
  printf '%s\n' "$name" > "$q/step"
  printf '%s\n' "$*" > "$q/$name.command"
  "$@" > "$q/$name.log" 2>&1
  rc=$?
  printf '%s\n' "$rc" > "$q/$name.exit"
  if [ "$rc" != 0 ]; then exit "$rc"; fi
}
run fmt cargo fmt --all -- --check
run workspace-test cargo test --workspace --locked --offline
run workspace-clippy cargo clippy --workspace --all-targets --locked --offline -- -D warnings
run fixture-clippy cargo clippy -p diskloom-desktop --all-targets --features ui-acceptance --locked --offline -- -D warnings
run fixture-build cargo build -p diskloom-desktop --features ui-acceptance --locked --offline
printf '%s\n' complete > "$q/step"
exec tail -f /dev/null
