#!/bin/bash
set -u
q=/home/sprite/diskloom-overview-refresh-qa-20261203
cd "$(cat "$q/adapter-probe-path")"
export RUSTUP_TOOLCHAIN=1.99.1 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=4 CARGO_TARGET_DIR=/home/sprite/diskloom-ui-20261203/target
printf '%s\n' 'cargo clippy -p diskloom-desktop --all-targets --features mas-sandbox --locked --offline -- -D warnings (isolated Linux source copy; same fail-closed stub as PR #4)' > "$q/adapter-typecheck.command"
cargo clippy -p diskloom-desktop --all-targets --features mas-sandbox --locked --offline -- -D warnings > "$q/adapter-typecheck.log" 2>&1
printf '%s\n' "$?" > "$q/adapter-typecheck.exit"
