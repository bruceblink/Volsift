# P1-S4 performance and native verification — 2026-12-06

## Scope and measured environment

Baseline commit: `88e533e0917c44daf3e0b6d6bcf81c7f1c6e49d5` (P1-S3).
The candidate contains the layout partition optimization, deferred member sorting and report-local dense browser indexes. Scanner traversal and default budgets, retained weights, path identity, cleanup permissions and candidate semantics are unchanged. The optimized renderer retains exact positive-weight sibling membership and sorts displayed sectors and expanded member lists by measured bytes descending, then native name ascending. The acceptance-only real-tree fixture does not auto-start scanning or enable cleanup.

Linux x86_64, AMD EPYC cloud VM, 8 visible logical CPUs, cgroup CPU quota 1 logical CPU (`100000 100000`), Rust 1.99.1, optimized Cargo release probe. Fixture construction is excluded from scan timing. The runner creates and removes only its own temporary synthetic directories; files have generated sparse logical lengths. No real user data is cleaned, no elevated capabilities are used, and no cache dropping is performed. Both binaries process the same fixture within each scale; alternate mode and implementation order. Baseline binary is built from the P1-S3 source with the identical probe source copied into the scanner examples directory. Three pairs per scale per implementation, 31 fresh layout builds and 11 model constructions/aggregate expansions per tree run, 1,000 cached-model hover operations per tree run. P95 is nearest-rank. The scan summaries have only three samples, so their medians are descriptive, not broad latency guarantees.

## Actual final A/B results

Scan times are medians in milliseconds. RSS is the Linux process VmHWM sampled immediately after scan completion, in MiB. Layout, model construction and aggregate expansion are model-layer P95 values in milliseconds; they exclude native frame presentation.

| Entries | Legacy scan ms | Tree scan ms | Legacy RSS MiB | Tree RSS MiB | Baseline layout P95 ms | Candidate layout P95 ms | Candidate model build P95 ms | Candidate expand P95 ms |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 | 41.97 | 52.80 | 4.12 | 5.33 | 0.768 | 0.170 | 0.269 | 1.399 |
| 100,000 | 425.04 | 454.97 | 17.16 | 28.05 | 23.485 | 1.369 | 2.859 | 18.515 |
| 200,000 | 859.55 | 909.61 | 31.83 | 53.12 | 51.566 | 3.353 | 7.029 | 46.979 |

All three candidate layout P95 values meet the 16.7 ms model-layout target. The 200,000-entry case is intentionally at the existing scanner budget boundary and remains explicitly partial (200,001 retained nodes including root). The retained tree's accounted index allocation is 25,600,128 bytes at that scale, below the existing 128 MiB cap. The 10,000 and 100,000 cases retain all measured entries and match the generated logical byte totals. Within each pair, the legacy and tree scans agree on candidate count, candidate bytes, observed entry count, scan completeness and warnings. The raw data include exact scan/terminal timestamps (elapsed durations), node counts, index allocations, process peaks, sector counts, and all repeated model timings. Terminal-to-return includes aggregation/finalization and is not an isolated tree-construction timer.

Tradeoff: lazy group ordering shifts work to expansion. At 200,000 entries, expansion P95 increased from 14.990 ms to 46.979 ms, still below the 50 ms model interaction target; first-frame/native presentation latency is not established by this probe. The measured model operations alone do not establish the actual renderer's complete input-to-present P95 or memory usage. Results are workload- and host-specific. No budget has been increased.

- [Machine-readable summary](summary.json)
- Raw runs: [10,000](10000.json), [100,000](100000.json), [200,000](200000.json)
- [Benchmark runner](run.py)

## Reproduction

From the candidate checkout, build the probe:

```bash
cargo build --locked --release -p diskloom-scanner --example p1_s4_probe
```

To compare against the baseline, create a separate clean worktree at the commit above, copy only the candidate probe source `crates/diskloom-scanner/examples/p1_s4_probe.rs` to the corresponding examples directory and build it with the same Rust toolchain. Preserve the two resulting binaries under separate paths. Run each scale without elevated capabilities, e.g.:

```bash
python3 docs/qa/p1-s4-benchmark/run.py --baseline /absolute/path/to/baseline-probe --probe /absolute/path/to/candidate-probe --size 200000 --pairs 3 --output /tmp/diskloom-benchmark-200000.json
```

Repeat for 10000 and 100000. The probe measures the actual scanner and imports the same pure layout/browser source files, without GPUI dependencies. The runner asserts paired scan semantic consistency, exact complete fixture totals, existing node/index/sector bounds and conservative partial status at the budget boundary.

## Engineering acceptance

- Linux workspace: 141 tests passed, including permission regressions with all capabilities removed; zero failures or ignored tests.
- Linux desktop with `ui-acceptance`: 79 tests passed. Added tests cover top-ranked prefix and exact aggregate membership, deferred member order, dense index reset and allocation release.
- Workspace formatting, strict Clippy and all-target type check passed; desktop acceptance-feature strict Clippy passed.
- macOS aarch64 `mas-sandbox` desktop all-target cross type check passed, using the existing P1-S1 host-side Metal shader generation workaround. Windows x86_64 GNU scanner and CLI all-target cross type check passed. These are not native builds/runs. Windows tree capture remains explicitly unavailable under the existing implementation.

## Native Linux evidence

Built `diskloom-desktop` with `ui-acceptance` and launched actual GPUI X11 windows on an isolated Xvfb/Openbox display with software Vulkan. The real-tree mode explicitly selects only a generated temporary fixture, with no scan until the normal Start Scan button is clicked and cleanup execution disabled. The fixture has 104 actual directory entries, 1,268,776,960 logical bytes, a 90 MiB candidate and a largest directory of 560 MiB. The actual report reached complete status, displayed the correct relative weights, accepted drill-down and back, displayed a long native basename and a non-Unicode basename in encoded form, and preserved the compact scan action. Volume capacity is intentionally not sampled by this acceptance fixture.

- [Before actual scan](actual-scan-01-before.jpg)
- [Actual completed scan](actual-scan-02-real-scan.jpg)
- [Actual drill-down and native names](actual-scan-03-real-drill.jpg)
- [Actual compact window](actual-scan-05-compact.jpg)
- [Fixture expected values](fixture.json)

The P1-S3 synthetic interaction suite was rerun on this candidate: all 23 captures are valid and their SHA-256 values match existing P1-S3 archived images exactly; clipboard content exactly matched the candidate path. Five further actual-scan captures were collected, with the return-to-root image matching the completed scan image. The [capture manifest](captures.json) preserves all 28 observations, hashes and referenced archived images. The [clipboard record](clipboard.json) and [real-scan runner](capture-real-scan.py) are included. Native screenshot capture is a functional smoke test, not a calibrated presentation latency measurement.

Reproduce the real scan with the acceptance build in an isolated Linux test environment with Xvfb, Openbox, xdotool, ImageMagick and software Vulkan:

```bash
cargo build --locked -p diskloom-desktop --features ui-acceptance
dbus-run-session -- python3 docs/qa/p1-s4-benchmark/capture-real-scan.py --binary target/debug/diskloom-desktop --output /tmp/diskloom-real-scan
```

## Remaining stage acceptance

P1-S4 is not fully closed. Native macOS and Windows runtime/window validation, actual macOS security-scoped bookmark/sandbox runtime validation, full native input-to-present latency and GPUI process peak memory measurements on large trees, same-device mount boundaries, extreme-path native clipboard/accessibility end-to-end and final visual acceptance remain unverified. Linux real-scan evidence uses only the 104-entry fixture; the 10k/100k/200k probes do not render a window. No Windows tree implementation is enabled by this change. Do not start P4-B until the remaining P1-S4 gates are resolved or explicitly rescheduled by the project owner.
