#!/bin/bash
set -uo pipefail
probe=/home/sprite/diskloom-cleanup-review-mas-probe-20261203
meta="$probe/probe-metadata"
cd "$probe"
python3 "$meta/check-inputs.py" || exit 2
export RUSTUP_TOOLCHAIN=1.99.1 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=4
export CARGO_TARGET_DIR=/home/sprite/diskloom-ui-20261203/target
printf '%s\n' 'cargo clippy -p diskloom-desktop --all-targets --features mas-sandbox --locked --offline -- -D warnings (isolated Linux copy with the documented fail-closed native bridge stub)' > "$meta/adapter-typecheck.command"
cargo clippy -p diskloom-desktop --all-targets --features mas-sandbox --locked --offline -- -D warnings > "$meta/adapter-typecheck.log" 2>&1
status=$?
printf '%s\n' "$status" > "$meta/adapter-typecheck.exit"
exit "$status"
