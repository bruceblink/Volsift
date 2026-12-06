# P1-S4 native Linux window and mount-boundary verification (2026-12-06)

Baseline: PR #22, commit `6be85e96913f87401b0da0ed0e21752c471a1a28`.
Tested code tree before adding evidence: `13a30200f5ba0c28acc35a20740309032e3abf22`.

## Implemented increment

- Linux tree capture reads /proc/self/mountinfo once, before the scan, with an 8 MiB input limit. Native mountpoint bytes (including the four kernel escapes) are preserved. Strict descendant mountpoints are marked as boundaries even on the same device; the selected root itself is not excluded. Device checks are retained. If the table cannot be read or parsed, no usage tree is published, while legacy candidate scanning remains available. This does not change the legacy traversal or candidate budget, and does not prevent concurrent mount substitution. Other platforms retain their existing behavior.
- Real-scan acceptance builds distinguish the real-scan fixture badge and unsampled volume label from synthetic reports. The normal manual scan action is still required. Cleanup remains disabled for acceptance fixtures.
- Added repeatable native X11 hover/memory and extreme-path clipboard tools using only generated temporary fixtures.

## Actual native GPUI process measurement

Linux x86_64, AMD EPYC cloud VM, 8 visible CPUs, cgroup quota 1 CPU, Rust 1.99.1, GPUI Kit debug ui-acceptance executable, Xvfb/Openbox and software Vulkan. All Linux capabilities removed for these runs. The process scans generated real files; it does not use a synthetic report. 1320x850 actual X11 windows. The measured executable SHA-256 is recorded in each metrics file.

After the report appears, two distinct chart hover states are established using four interior pixel samples and their actual captured screenshots. 60 alternating XTEST motions per scale are sent directly via libXtst. The monotonic interval starts immediately before injection and ends when XGetImage first matches the expected four-pixel signature; the previous signature is checked before every sample. Polling sleeps for 1 ms between checks and includes X server round trips. P95 is nearest rank. This measures X11-observable state changes, not physical display scanout or a hardware-GPU production build. RSS/HWM are /proc process values (not just the tree index, nor total system or GPU memory).

| Entries | Samples | Before scan HWM MiB | After scan HWM MiB | After hover HWM MiB | Median ms | P95 ms | Maximum ms |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 | 60 | 241.11 | 260.44 | 260.86 | 46.092 | 56.508 | 59.619 |
| 100,000 | 60 | 248.39 | 282.90 | 283.26 | 46.436 | 54.786 | 64.020 |
| 200,000 | 60 | 248.64 | 308.43 | 309.11 | 45.968 | 54.695 | 63.798 |

All 180 observations completed. The target P95 <= 50 ms is **not met** in this debug/software-rendered environment. These data do not prove a production latency failure on macOS, and cannot be claimed as a production pass either. The 200,000-entry report retains the existing conservative partial-at-budget status. No scan budgets or authorization limits were increased. This is an incremental engineering/evidence merge, not full P1-S4 acceptance.

- [Summary](summary.json)
- Raw measurement records, including signatures and each timing: [10,000](10000-metrics.json), [100,000](100000-metrics.json), [200,000](200000-metrics.json)
- [200,000-entry report](200000-02-report.jpg), [file hover](200000-03-hover-0.jpg), [aggregate hover](200000-03-hover-1.jpg)
- [Capture manifest](captures.json): 20 observations, 17 unique original screenshots, deduplicated by SHA-256.

## Extreme native paths

A normal scan of 104 generated entries with long and invalid-UTF-8 basenames was run in the same acceptance build. The actual clipboard content matched the expected native path: a 300-byte UTF-8 full path, and a 161-character unix-bytes-hex representation of a path containing an invalid UTF-8 byte. The full selected path is accessible in the detail area; the list intentionally abbreviates long names. This validates copying at the tested 1320x850 size, not every viewport or external assistive technology.

- [Long name detail](paths-04-long-path.jpg)
- [Non-Unicode detail](paths-05-native-path.jpg)
- [Exact clipboard comparison](clipboard.json), [fixture](fixture.json)

## Mount-boundary tests and limitations

New scanner tests: mountpoint parsing for same-device entries, root exclusion, component-aware prefixes, escaped and non-Unicode names; malformed/truncated input rejection; injected same-device directory and file mountpoints preserve local 7-byte weight and mark the boundary partial. All three passed. Existing different-device and permission regressions also passed.

An isolated private mount namespace was successfully created. The subsequent actual bind mount of an owned temporary source was rejected by the kernel/tool with `mount: must be superuser to use mount`. No elevation was attempted. The real bind-mount integration check is therefore **not executed successfully**. It remains necessary in a permitted isolated Linux environment; the kernel-table snapshot is not a race-proof traversal authorization mechanism. macOS same-device mount behavior remains unverified.

## Engineering checks

- Linux workspace: 144 tests passed, zero failed/ignored, including ignored permission cases with all capabilities removed.
- Desktop ui-acceptance: 79 tests passed.
- Workspace fmt, diff check, strict Clippy and all-target type check passed; desktop ui-acceptance strict Clippy passed.
- macOS aarch64 mas-sandbox desktop all-target cross type check passed (existing host-side genuine shader workaround); Windows x86_64 GNU scanner and CLI all-target cross type check passed. These are not native runtime results.

## Reproduce

From the candidate checkout on an isolated Linux test machine with Xvfb, Openbox, ImageMagick, xdotool, xclip, DBus, libX11, libXtst and lavapipe installed:

```bash
cargo build --locked -p diskloom-desktop --features ui-acceptance
for n in 10000 100000 200000; do
  dbus-run-session -- python3 docs/qa/p1-s4-native/capture-large-tree.py \
    --binary target/debug/diskloom-desktop --size "$n" --samples 60 \
    --output "/tmp/diskloom-native-$n"
done
dbus-run-session -- python3 docs/qa/p1-s4-native/capture-extreme-paths.py \
  --binary target/debug/diskloom-desktop --output /tmp/diskloom-native-paths
```

The scripts create and remove only their own generated temporary fixtures; they do not execute application cleanup. Fixed window coordinates are fixture/layout-specific. The screenshot hash, pixel signature and clipboard assertions provide observable evidence, with actual display semantics checked visually. The prior release scanner/layout benchmark remains recorded separately under p1-s4-benchmark.

## Remaining P1-S4 gates

Release native input-to-present performance (including click/aggregate expansion, not just hover); physical/native macOS performance and actual security-scoped sandbox runtime; Windows native runtime (tree unavailable on the current implementation); actual same-device mount integration; external assistive-technology and final cross-platform visual verification. Do not claim full acceptance or advance P4-B until remaining gates are resolved or explicitly rescheduled.
