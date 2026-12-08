# P4-B1 plan mount-boundary acceptance

This is an isolated, read-only preflight test. The probe calls the real
scanner and PreparedCleanupPlan; it does not call the cleanup executor,
acquire OS write authorization, create operation receipts or move files.

Run on a native non-root Linux/macOS host with the pinned Rust toolchain:

```bash
cargo +1.99.1 build --locked -p diskloom-cleanup --example p4_b1_mount_probe
python3 -B docs/qa/p4-b1/test-plan-mounts.py
python3 -B docs/qa/p4-b1/check-plan-mounts.py \
  --probe target/debug/examples/p4_b1_mount_probe \
  --output /tmp/diskloom-plan-mounts.json
```

Linux needs util-linux mount, umount, unshare, setpriv and findmnt, and a
kernel that allows the caller's private user/mount namespace. The probe
has zero effective capabilities. macOS needs hdiutil and uses an owned
HFS+ read-only disk image. The harness creates its own synthetic files,
checks the baseline, attaches the mount after a frozen plan is prepared,
and verifies both revalidation and fresh preparation reject it specifically
as MountBoundary. It verifies detach and original fixture contents before
removing its own temporary directory. On ambiguous mount state it retains
the fixture rather than traversing or deleting a mounted object.

[Linux actual evidence, 2026-12-08](linux-plan-bind-evidence-20261208.json):
same-device directory and regular-file bind mounts both rejected by both
preflight paths, with clean controls accepted and all fixtures unchanged.
The probe binary SHA-256 is recorded in the receipt.

The specialized CI always runs the actual image test on macOS. It repeats
Linux mount testing only when private user/mount namespace setup succeeds;
a denied setup records not_run_environment, not a successful native probe.
A failed assertion after setup remains a failed test. The macOS case-alias
unit test records rejected or not_applicable according to the actual
fixture filesystem. No production permission, existing UI gate or safety
assertion is weakened.

The remaining threat model and authorization gates are defined only in
[the macOS file-access ADR](../../macos-file-access.md).
