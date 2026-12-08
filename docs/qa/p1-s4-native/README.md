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

## Follow-up acceptance (2026-12-07)

Baseline: PR #23, commit `55e513c892172cc5270d8686bccc9a67e4fc3b1d`. The project owner explicitly requires P1-S4 acceptance before any P4-B implementation.

### Actual same-device bind mounts: Linux passed

[Reproducible integration test](check-bind-mount.py) and [actual result](bind-mount-evidence.json). The test creates a private user/mount namespace with the invoking UID mapped to namespace root, without sudo or host root. All mount sources and targets are owned temporary fixtures. Before starting the Release scanner probe, all capabilities are removed; CapEff is zero. Both the directory bind and file bind have the same device identity as the selected root, and the mounted inode identities match their respective source objects. The test asserts exact results:

- Legacy scan and tree-enabled scan: 4 entries, 1 candidate, 13 candidate bytes, completed, zero warnings.
- Directory tree: 4 retained nodes, 7 local logical bytes, explicitly partial. The 13-byte bound directory and 19-byte bound file do not contribute to the tree.
- Explicitly selecting the mounted directory as the root: 2 nodes, 13 bytes, complete.
- Both actual mounts were removed in the private namespace. No host mount, user file, application cleanup, or write grant was changed.

The prior denied mount attempt remains historical evidence. This follow-up closes the static same-device Linux bind-mount integration gap, not the residual concurrent mount-substitution threat or macOS runtime gap.

Reproduce using the production Release scanner probe:

```bash
cargo build --locked --release -p diskloom-scanner --example p1_s4_probe
python3 docs/qa/p1-s4-native/check-bind-mount.py \
  --probe target/release/examples/p1_s4_probe \
  --output /tmp/diskloom-bind-mount-evidence.json
```

### Native click/return measurement pilot: functional pass, latency not met

Extended capture-large-tree.py with explicit build-profile labeling, lavapipe ICD discovery, pre-scan black-frame recovery, actual XTEST aggregate click and Escape transitions, prevalidated distinct list pixel signatures, and an optional strict P95 threshold. The initial black-frame run was rejected. A retry on the existing verified Debug acceptance binary and 10,000 generated real entries produced 20 hover, 20 expansion and 20 collapse samples; all transitions completed. P95: hover 55.726 ms, aggregate expand 76.750 ms, Escape collapse 103.075 ms. All exceed 50 ms. The actual application peak RSS was 264,960 KiB after these interactions. The aggregate screenshot contains 8,997 members (450 pages); Escape returns to the root list. These are debug X11-observable transitions, not Release acceptance or physical display latency.

[Raw samples, signatures and captured image hashes](debug-expansion-pilot/metrics.json); [expanded member list](debug-expansion-pilot/05-expanded.jpg); [returned root list](debug-expansion-pilot/06-collapsed.jpg).

### Native platform CI entry

The proposed workflow `.github/workflows/p1-s4-native-acceptance.yml` runs Linux Release real-scan hover/expand/collapse at 10k/100k/200k with a 50 ms threshold, native macOS scanner/access/desktop MAS tests and build, and native Windows scanner/CLI tests and desktop build. It uses read-only repository permissions, pinned official actions, the recorded Rust 1.99.1 toolchain, and temporary synthetic fixtures. It does not enable P4, publish an app, or perform user-file cleanup. CI definitions alone are not execution evidence. GitHub-hosted macOS tests cannot substitute for signed App Sandbox/NSOpenPanel and security-scoped lifecycle acceptance; Windows tree capture remains unavailable under the current implementation.

## GitHub Actions actual native results (2026-12-07)

[Run 47731926454](https://github.com/bruceblink/diskloom/actions/runs/47731926454) completed successfully on all three runners. The tested commit `dcc74e05ff7419e754451dd380218e2700ece4b0` and merged PR #24 commit `fe72f7303f9fa9a144d500610e60b598525b0530` have the identical Git tree `2f6629bce436281e922e16453a1db6df6a186b5c`.

### Linux Release native response: passed

[Actual job log](https://github.com/bruceblink/diskloom/actions/runs/47731926454/job/146343057700); [raw measurements and screenshots artifact 16022437967](https://github.com/bruceblink/diskloom/actions/runs/47731926454/artifacts/16022437967), uploaded ZIP SHA-256 `d611d50bed71bce9870e0ce65ba2210b13062150e8c01a05cd8d40a1a5ae781f`. Rust 1.99.1; Ubuntu 24.04 GitHub-hosted runner; X11 observable frame method as above. Release binary SHA-256 `d43a448c3ba2b9c1534d8ff7b90c9f17cad7b1fc6e31d23c50c3a2f83b5517be`. Log values, milliseconds:

| Entries | Hover P95 (60 samples) | Expand P95 (30 samples) | Escape return P95 (30 samples) |
| ---: | ---: | ---: | ---: |
| 10,000 | 14.191832 | 16.944088 | 23.989771 |
| 100,000 | 14.285856 | 28.717493 | 24.001199 |
| 200,000 | 14.181878 | 48.112127 | 25.284088 |

All nine P95 values meet the 50 ms gate. The 200,000-entry expansion margin under the historical uniform gate was 1.887873 ms. Continue reporting raw values on every rerun; see the owner-approved current gate policy below. This is not a physical-display latency or macOS performance pass. Historical Debug failures remain valid for their environment.

### Native macOS and Windows build/test: passed within stated scope

- [macOS arm64 job](https://github.com/bruceblink/diskloom/actions/runs/47731926454/job/146343057713): access 22, native bookmark bridge 3, CLI 1, core 14, scanner 13, MAS desktop library 37 tests passed (90 total); three scanner permission tests ignored; native Release MAS desktop build and entitlement template check passed. No signed sandbox interaction, real NSOpenPanel or persisted scope lifecycle was tested.
- [Windows MSVC x64 job](https://github.com/bruceblink/diskloom/actions/runs/47731926454/job/146343057449): CLI 1, core 14, scanner 7 tests passed (22 total); native all-target desktop check and Release build passed. Tree capture remains unavailable on Windows; no native window or accessibility test was performed.

### macOS mounted-volume integration candidate (pending native run)

The new `check-macos-mounted-volume.py` uses the production Release scanner probe, a private temporary HFS+ read-only image, and an actual different-device mountpoint. It verifies legacy/tree scan parity, no mounted bytes counted in the parent tree, partial marking, explicit selection of the mounted root, fixture integrity and successful detach before deleting only the generated temporary directory. It does not elevate privileges, touch user files, modify entitlements or invoke cleanup. Ambiguous attach/detach errors retain the generated fixture and fail the test.

```bash
cargo build --locked --release -p diskloom-scanner --example p1_s4_probe
python3 docs/qa/p1-s4-native/test-macos-mounted-volume.py
python3 docs/qa/p1-s4-native/check-macos-mounted-volume.py \
  --probe target/release/examples/p1_s4_probe \
  --output /tmp/diskloom-macos-mounted-volume.json
```

Candidate local validation on Linux x86_64 / Rust 1.99.1: both portable parser/criteria tests passed; YAML, macOS shell syntax, Python AST, entitlement-template, Cargo fmt and Git diff checks passed. The actual Release production scanner probe compiled offline and its output parsed against a generated, unmounted fixture (3 entries, 1 finding, 13 candidate bytes, 4 tree nodes, 20 logical bytes, complete, zero warnings). This is not macOS mount evidence. The mount operation requires actual macOS. The native CI candidate also runs the three previously ignored scanner permission cases as a non-root user. This is a different-device mount check, not proof for same-device mount aliases, concurrent replacement or signed sandbox authorization. No native result is claimed before the new job actually executes.

## PR #25 native CI follow-up (2026-12-07)

[Run 47778231068](https://github.com/bruceblink/diskloom/actions/runs/47778231068) passed all three native jobs. Tested head `af15ce9ef0516e687e3c5c8a0253da41815dc063` and merged main `f3830976a8a5e6ba0715db6d0199cc8354a55012` have identical tree `a5a1b5048643f37138d5c4eec0d0fea201cc5eb0`.

- [Actual macOS mounted-volume job](https://github.com/bruceblink/diskloom/actions/runs/47778231068/job/146490575562), [raw JSON artifact](https://github.com/bruceblink/diskloom/actions/runs/47778231068/artifacts/16040303575): macOS 15.8.2 arm64, UID 501. Read-only HFS+ fixture on a different device (16777237 vs. 16777226); scanner SHA-256 `034ac48b7b89daeedd47467b0a413f5393c3bf6ebd283d2642623ddc51721ce8`. Legacy/tree scan both 3 entries, 1 finding, 13 candidate bytes, complete, zero warnings. Parent tree 3 nodes, 7 measured bytes, partial; explicitly mounted root 2 nodes, 13 bytes, complete. Detach and fixture integrity verified. This closes the macOS actual different-device mount check, not same-device alias or concurrent replacement.
- macOS three formerly ignored non-root permission tests now passed, in addition to the 90 native tests from the other test commands (93 total). Native Release MAS build passed; no signed product UI or bookmark lifecycle test.
- [Windows native job](https://github.com/bruceblink/diskloom/actions/runs/47778231068/job/146490576064): 22 native tests and Release build/type check passed; no Windows native window test, tree capture remains unsupported.
- [Linux Release job](https://github.com/bruceblink/diskloom/actions/runs/47778231068/job/146490575963), [raw metrics/screenshots artifact](https://github.com/bruceblink/diskloom/actions/runs/47778231068/artifacts/16041843200): binary SHA-256 `b37e74ac8458470d4d326d9b2d85c2acd8219ce42083b98420517b3ed74d6551`, uploaded ZIP SHA-256 `7c923b68c9da4830fb43b50b3d9e83c3545a1fa2a0332f02c1d3de814b433ed9`. All nine P95 values meet 50 ms, in milliseconds:

| Entries | Hover (60) | Expand (30) | Return (30) |
| ---: | ---: | ---: | ---: |
| 10,000 | 14.022221 | 26.702002 | 23.740662 |
| 100,000 | 14.197896 | 26.988533 | 23.354154 |
| 200,000 | 14.352471 | 44.475970 | 22.760744 |

## Signed macOS sandbox runtime candidate (pending native CI)

The new [Rust QA example](../../../crates/diskloom-access-macos/examples/p1_s4_sandbox_probe.rs) and [driver](check-macos-sandbox.py) use a newly generated fixture under the test user's home (outside the app container, not a system temp directory), separate random QA bundle identity, ad-hoc local signature, and the **unchanged** production read-only entitlement template. The identical compiled example is first run as a signed control without entitlements to verify normal read and create-new access to both fixture directories. The signed app must then return four actual OS PermissionDenied results (read/create-new for each directory without a grant). Codesign strict verification, exact bundle and executable entitlements, marker integrity, and a successful mode receipt are mandatory. A missing or unexpected denial, signature, timeout or evidence fails CI. No Full Disk Access, sudo, TCC change, distribution signing or store registration is requested.

On a native non-root macOS machine (prefer a disposable test account):

```bash
cargo build --locked --release -p diskloom-access-macos --example p1_s4_sandbox_probe
python3 docs/qa/p1-s4-native/test-macos-sandbox.py
python3 docs/qa/p1-s4-native/check-macos-sandbox.py \
  --probe target/release/examples/p1_s4_sandbox_probe \
  --output /tmp/diskloom-sandbox-denial.json
```

CI runs this no-grant gate, **not** interactive consent. The isolated example is not the signed production desktop. To exercise the actual native picker and production bookmark broker/worker manually, repeat the driver with `--interactive` and a separate evidence output path. Follow its prompts to cancel the first real NSOpenPanel and explicitly choose only its generated `selected` directory in the second. It will require: unchanged catalog and denial after cancel; native read-only bookmark persistence; 100 real scoped scanner/tree cycles with selected marker readable only during the lease, write attempts and sibling access denied, exact 7-byte tree and released admission slot; a fresh process explicitly restoring the saved grant; actual revocation during a scan, cancellation and withheld tree; another fresh process proving removal persisted. The QA container's Foundation-resolved identity and support path must match the random bundle ID before any catalog is opened. Only generated fixture files and that separate QA catalog are used. The driver removes its own fixture/app bundle, not any app container; use a disposable account to avoid leaving QA containers in a normal profile.

The interactive candidate requires a real WindowServer/session and user selection, and ad-hoc signing may not support persistent app-scoped bookmarks on a particular host. A failure is evidence of an unclosed gate, not permission to substitute paths or forge bookmarks. Stable signing, full GPUI desktop/window interaction and visual/performance/assistive-technology checks remain separate. A successful helper test does not satisfy all ADR A3–A6 cases (stale/moved/offline/identity changes, real window close, persistence failure etc.).

Local validation: Linux-hosted Rust 1.99.1 strict Clippy for the actual aarch64-apple-darwin example passed. Formatting, Python syntax, exact entitlement template, workflow YAML/macOS shell and Git diff checks passed. Two new portable signature/fixture predicate tests and two existing mounted-volume parser/criteria tests passed. These are not native signed runtime results.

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

Linux Release native input-to-observable-frame performance passed in run 47731926454; native macOS and Windows build/test passed within the documented scope. Remaining: physical/native macOS performance and actual security-scoped sandbox runtime; Windows native window runtime (tree unavailable on the current implementation); macOS actual different-device mounted-volume verification passed in run 47778231068; same-device aliases where applicable remain unverified; external assistive-technology and final cross-platform visual verification. Linux static same-device directory and file bind integration is now verified. Do not claim full acceptance or advance P4-B until remaining gates are resolved or explicitly rescheduled.

## PR #26 native CI follow-up (2026-12-07)

[Run 47792845974](https://github.com/bruceblink/diskloom/actions/runs/47792845974) completed successfully on Linux, macOS and Windows. Its tested tree matches merged main `7e81f06676e9b81c7b7ab82e134c0514c98c08be`. The [isolated ad-hoc signed macOS evidence](https://github.com/bruceblink/diskloom/actions/runs/47792845974/artifacts/16047601561) confirms an ordinary unsandboxed control can read and create fixture files, and the sandboxed QA helper with the unchanged three production entitlements receives four actual EPERM denials for reading and creating files in both ungranted directories. No fixture mutation. This closes the isolated signed no-grant runtime gate, not the production app's real picker and persisted bookmark lifecycle. The Linux Release response rerun again meets the 50 ms P95 gate (200,000-entry aggregate expansion: 46.743098 ms).

## Native accessibility interaction candidate (2026-12-07)

The new driver runs the real GPUI `ui-acceptance` binary on macOS or Windows, with a newly generated real directory fixture and `GPUI_A11Y_ACTIVE=1`. It uses only the launched process's native AX or UI Automation tree and actions. No synthetic report or internal state injection is used. It verifies the initial scan state, invokes the normal scan button, verifies the actual completed state, then navigates on macOS through the project directory, candidate target, back navigation and aggregated small entries. Windows verifies the explicit tree-unavailable fallback and preserved real candidate. Both open the real candidate details and verify fixture contents and directory structure are unchanged. New accessibility identifiers and labels expose existing state/actions without changing authorization or scan semantics.

The Swift helper requires an already-authorized interactive accessibility session (`AXIsProcessTrusted`); it never requests or modifies system permissions. The Windows helper uses Windows UI Automation via Windows PowerShell. Missing permission, window, unique identifier, expected state, or supported invoke action fails the gate rather than substituting mock data. CI preserves the receipt and logs. Neither successful native AX/UIA actions nor a build prove physical mouse/keyboard latency, actual screenshot layout or screen-reader behavior. These require separate evidence. The signed production picker and bookmark lifecycle remain separate.

Reproduce from a native development session:

```bash
cargo build --locked --release -p diskloom-desktop --features ui-acceptance
swiftc -swift-version 5 docs/qa/p1-s4-native/native-a11y-macos.swift -o /tmp/diskloom-native-a11y
python3 docs/qa/p1-s4-native/check-native-window-a11y.py --binary target/release/diskloom-desktop --helper /tmp/diskloom-native-a11y --output /tmp/diskloom-a11y-run
```

On Windows use the same build, `target/release/diskloom-desktop.exe` and `docs/qa/p1-s4-native/native-a11y-windows.ps1` as the helper. Choose a new output directory for each run.

Local portable harness tests (unique accessible identity and fixture-integrity changes), Python syntax, Rust formatting and diff checks passed. Native Swift/Windows compilation and actual accessibility interaction are pending CI; do not mark the stage complete from this candidate.

## PR #27 native interaction failures and correction (2026-12-07)

[Run 47810467203](https://github.com/bruceblink/diskloom/actions/runs/47810467203) compiled both native accessibility fixtures and helpers. Linux Release response, the macOS mounted-volume and signed no-grant denial, and both platforms' native build/regression steps passed. The overall run failed; the interaction gate has not passed.

- [macOS failure receipt and last AX tree](https://github.com/bruceblink/diskloom/actions/runs/47810467203/artifacts/16057081210): actual AX start-scan succeeded, the next action was labelled `重新只读扫描`, and the tree contained the real project (8.0 KiB) and 120-byte aggregate. The subsequent AXPress on nav-scan returned success but the observed tree remained the overview. The expected scan-phase observation never occurred. Fixture unchanged.
- [Windows failure receipt and last UIA tree](https://github.com/bruceblink/diskloom/actions/runs/47810467203/artifacts/16056617862): the expected usage-chart-unavailable ControlType.Text existed with an empty Name, before scan. No scan was invoked in this run. Fixture unchanged.

Source inspection of the locked AccessKit Windows adapter (accesskit_windows 0.34.0 and accesskit_consumer 0.38.0) shows that Role::Label obtains its UIA Name from its value, not its label. The correction supplies both from the actual displayed state. Source inspection of GPUI Fast 0.1.19 shows that default accessible Click falls back to synthetic pointer-down/up at the cached node center when no explicit listener exists. The failed macOS observation is consistent with that route, but does not establish exactly which event was lost. The correction binds an explicit semantic Click handler to the same GPUI Kit button callback used by pointer and keyboard activation, without changing layout, focus, disabled predicates or live report validation. This covers navigation, scan start/cancel, directory rows, ancestor/return controls, pagination and finding detail. No accessibility permission changes, mocks, or weaker assertions are introduced.

The original native interaction gate remains mandatory. Re-run it against the corrected commit; only actual observed states and unchanged fixtures can close the gate. No signed production picker, visual acceptance or physical-input performance pass is inferred.

## PR #27 semantic-action rerun and remaining correction (2026-12-07)

[Run 47815549538](https://github.com/bruceblink/diskloom/actions/runs/47815549538) passed Linux Release response, strict desktop Clippy and regressions, macOS mounted-volume and signed denial, and both native builds/regressions. The native interaction gate remains failed.

- [Windows receipt](https://github.com/bruceblink/diskloom/actions/runs/47815549538/artifacts/16059530204): all UIA assertions passed, including real scan, readable state, explicit unavailable-tree fallback, candidate details, and the actual sheet copy button; receipt status passed and fixture unchanged. The final console print failed with UnicodeEncodeError on redirected CP1252 stdout. The correction uses ASCII-escaped JSON only for console output (lossless Unicode round trip); the UTF-8 receipt remains unchanged, and CI enables Python UTF-8 mode. A portable regression covers Chinese labels under CP1252.
- [macOS receipt](https://github.com/bruceblink/diskloom/actions/runs/47815549538/artifacts/16059092405): actual AX scan, navigation, directory down/back, candidate linkage and 120-byte aggregate expand/close passed. The last detail-sheet copy control was not observed after the finding detail action; fixture unchanged. The precise reason the sheet was not exposed is not yet established. The correction defers opening the existing GPUI sheet until the current action dispatch completes, revalidates report revision, page, selection and finding identity, explicitly labels the sheet content group, and adds fixture-only boolean diagnostics of actual sheet state and the last internal accessibility tree. The native AX/UIA test requires both the actual group and copy control; internal diagnostics cannot substitute for either.

The macOS helper now performs an explicit, read-only existing Accessibility trust preflight and preserves failure evidence. The gate fails closed on absent trust; it neither grants TCC permission nor skips the test. Both previous macOS runs reached actual interactions, demonstrating that trust was available on those particular runners, not on every possible runner. Interactive signed production picker, bookmark lifecycle, visual acceptance and physical-input latency remain open.

## PR #27 third native rerun and view identity correction (2026-12-07)

[Run 47823597829](https://github.com/bruceblink/diskloom/actions/runs/47823597829): Linux Release performance and engineering checks passed; Windows native UIA completed all assertions and emitted a successful UTF-8 receipt, including actual sheet group and copy control, unchanged fixture ([artifact](https://github.com/bruceblink/diskloom/actions/runs/47823597829/artifacts/16061493723)). macOS build/regression, mounted volume and signed no-grant denial passed. The overall CI still failed.

The [macOS failed receipt and final AX tree](https://github.com/bruceblink/diskloom/actions/runs/47823597829/artifacts/16061339074) prove existing Accessibility trust, actual scan completion, page navigation, project and target drill-down, and candidate linkage. AXPress on usage-back reported success, but the final tree remained at target; the expected removal of usage-crumb-2 never occurred. No fixture mutation. This run did not reach the detail sheet, so it does not validate the preceding macOS sheet correction.

Inspection of GPUI Fast 0.1.19 shows that its internal accessibility NodeId hashes the full element identity path. Diskloom previously reused the same usage-browser internal identity even when the captured report/view generation changed; cached callbacks could therefore retain obsolete tokens. This is a plausible failure mechanism, not a proved root cause. The correction scopes the internal usage-browser subtree identity to the exact report version and view generation, leaving public accessibility IDs unchanged. Scope changes on navigation, page, aggregate, extent and report changes, not hover. Native semantic dispatch is deferred only for token-validated usage controls, after GPUI restores its temporarily removed action listeners. Pointer and keyboard behavior and stale report rejection are preserved. The native test additionally verifies the expected parent breadcrumb and row after returning; it does not retry clicks or relax a previous assertion. Fixture-only diagnostics record whether the back callback received a current token and whether navigation changed.

A new model regression checks view identity across hover, navigation, aggregation, pagination, resize and report replacement. Running the shared layout example as a test exposed a pre-existing missing UUID dev dependency. The scanner now declares the already locked UUID version for tests only, and CI runs the actual example test target. Local Rust test attempts were blocked by shared build/cache contention or timeout; no completed post-change Rust result is claimed. Native AX sheet and navigation acceptance still require the new actual CI run.

## PR #27 fourth native rerun and action-dispatch diagnostics (2026-12-07)

[Run 47831906562](https://github.com/bruceblink/diskloom/actions/runs/47831906562) tested head `2ed2c1a74bab8468cc7e6d36fbe172d7fe4a4d08`. Linux strict desktop Clippy, 81 desktop tests and 13 shared layout/probe tests passed. The [Linux performance artifact](https://github.com/bruceblink/diskloom/actions/runs/47831906562/artifacts/16064004506) records all nine Release P95 values below 50 ms; 200,000-entry aggregate expand was 44.709260 ms. Windows native UIA passed with unchanged fixture and actual sheet controls ([artifact](https://github.com/bruceblink/diskloom/actions/runs/47831906562/artifacts/16067135314)). macOS mounted volume, signed no-grant denial, and native build/regressions passed. The overall CI failed.

The [macOS failure receipt and last AX tree](https://github.com/bruceblink/diskloom/actions/runs/47831906562/artifacts/16067095452) show a real completed scan and successful navigation to the scan page. AXPress on nav-overview was reported as invoked, but the final observed tree still contains start-scan and scan-phase, not the overview controls. The fixture is unchanged. This failure occurred before any directory drill-down; it neither demonstrates a bad tree calculation nor verifies the preceding directory-generation correction. The desktop log was empty, so action delivery versus post-action redraw is not established.

The next correction requests an explicit window refresh after direct native semantic activation, consistent with the already deferred view-token path. Pointer/keyboard callbacks, authorization, data and stale-token validation remain unchanged. The real-scan UI-acceptance build now records named control IDs at native callback receipt and completion, native window-active state, and navigation source/destination; the native harness explicitly opts into this fixture-only trace. No filesystem paths, bookmark bytes, or file contents are logged by these diagnostics. The harness additionally requires the actual overview scan control and absence of the scan-page phase before continuing to chart assertions. No retries of actions, relaxed expectations, or native permission changes are introduced. If the next run fails, the traces must distinguish absent callback delivery from state change without corresponding AX tree update before further product changes.

Native CI must actually pass on the new commit. Do not infer that the macOS interaction defect has been fixed from this diagnostic correction or earlier Windows/Linux success.


## Owner-approved split performance gate (2026-12-07)

The project owner explicitly approved relaxing the aggregate expansion gate. For the shared Linux Release X11 CI at 10k, 100k and 200k real generated entries:

- Hover and Escape collapse: hard P95 limit remains 50 ms.
- Aggregate expansion: P95 ≤ 50 ms meets the optimization target; 50 < P95 ≤ 100 ms produces an explicit non-blocking warning; P95 > 100 ms fails the job.
- Keep 60 hover and 30 samples per expansion/collapse action, the existing nearest-rank estimator, all actual state transitions, raw samples, screenshots and fixture constraints. Missing/invalid measurements or incorrect sample counts fail closed. All native AX/UIA interaction, mounted-volume, build/regression and sandbox authorization gates remain unchanged.
- The JSON artifact records each action's observed P95, target, hard limit, sample counts and verdict. The console emits an Actions warning for a missed optimization target. The old uniform CLI option remains compatible unless the explicit expansion override is supplied.

Historical [run 47837547032](https://github.com/bruceblink/diskloom/actions/runs/47837547032) passed Linux strict Clippy, 81 desktop and 13 shared layout tests, and Windows native UIA. Its [Linux evidence](https://github.com/bruceblink/diskloom/actions/runs/47837547032/artifacts/16066359788) measured the following P95 values in milliseconds:

| Entries | Hover | Expand | Escape collapse |
| ---: | ---: | ---: | ---: |
| 10,000 | 14.486371 | 32.542674 | 23.807029 |
| 100,000 | 14.561973 | 31.386726 | 25.930894 |
| 200,000 | 14.707173 | 50.939470 | 25.181412 |

The 200k expansion exceeded the then-current 50 ms hard limit. The historical CI conclusion remains failure; under the new policy these numeric measurements would pass with one warning. macOS was cancelled without running, so that run has no macOS acceptance evidence. The new commit requires actual CI and review before merge. This change is a gate-policy adjustment, not a performance optimization or complete P1-S4 acceptance.

Reproduce the pure policy boundary tests with `python3 docs/qa/p1-s4-native/test-performance-gate.py`. For native measurement, retain `--require-p95-ms 50` and add `--require-expand-p95-ms 100 --target-expand-p95-ms 50` to the existing capture command.


## PR #29: actual inactive-window failure and foreground fixture correction (2026-12-08)

[Run 47963686461](https://github.com/bruceblink/diskloom/actions/runs/47963686461) passed Linux Release performance and Windows native UIA. macOS passed scanner/CLI/bookmark regressions, unprivileged permissions, actual mounted-volume and signed sandbox-denial checks, and the MAS build with 38 desktop tests. The native AX step failed before the finding detail action. Its [receipt, desktop trace and final AX tree](https://github.com/bruceblink/diskloom/actions/runs/47963686461/artifacts/16124753380) show completed real scan, project/target drill-down, both parent returns, aggregate expansion and collapse, then a received and handled nav-findings callback with P1_S4_NAV from=overview to=findings. Despite that callback, the last actual AX tree still showed the overview controls. Every logged native action had window_active=false. No fixture mutation.

Inspection of the pinned GPUI Fast 0.1.19 code confirms that macOS occlusion handling pauses the Metal display link or stops the legacy display link, while the general frame scheduler throttles inactive windows. This makes a raw CLI-launched, non-key test window an unsuitable uncontrolled foreground-interaction fixture. The log does not establish actual occlusion or prove this was the sole root cause.

The correction explicitly activates only the macOS, unsandboxed, real-tree UI-acceptance test instance on launch, through GPUI's existing public application and window activation methods. The helper observes the actual launched PID, frontmost application, active application and focused AX window. If needed, it requests AXFrontmost and AXRaise once at startup with its existing Accessibility trust, records the real result, and requires actual OS foreground/focus before any product action and throughout the measured smoke flow. It never re-activates after a failed product action, retries AXPress, changes TCC, grants permissions, injects pointer events, or reduces any original state assertion. The finding-page transition now additionally requires absence of the overview scan control. A refused activation or lost foreground focus is a failed fixture prerequisite, not a successful interaction. The original inactive/background AX issue remains unproven; the new foreground run must actually pass. Production launch and MAS entitlements are unchanged.

[PR #29 P4-B1 contract CI 47963686478](https://github.com/bruceblink/diskloom/actions/runs/47963686478) independently passed: 13 portable authorization tests on all three platforms, 12 Linux filesystem tests, and 11 native macOS filesystem tests. The macOS filesystem refused the deliberately invalid non-Unicode fixture name with EILSEQ; the test did not convert it lossily. Linux related regressions passed. These results validate the isolated B1-b1 increment, not production write authorization or full P4 acceptance.

Local verification of this correction: five native-harness predicates, six performance-policy predicates, two sandbox predicates and two mount-volume predicates passed; exact Entitlement check, Rust formatting and diff check passed. The bounded Linux desktop type-check attempt timed out during dependency compilation; no completed post-change desktop or native Swift build is claimed. No new macOS foreground interaction receipt exists yet.


## PR #29: foreground verified; stale AX tree after handled navigation

[Run 47968827302](https://github.com/bruceblink/diskloom/actions/runs/47968827302) passed Linux and Windows native jobs; [P4-B1 contract CI 47968827577](https://github.com/bruceblink/diskloom/actions/runs/47968827577) passed all three platform jobs. The macOS job passed native scanner/CLI/bookmark and permission regressions, actual mounted volume, signed no-grant sandbox denial, 38 MAS desktop tests, Release desktop builds and compilation of the Swift helper. The remaining AX smoke failed.

The [actual receipt, desktop log and final AX tree](https://github.com/bruceblink/diskloom/actions/runs/47968827302/artifacts/16128131081) show foreground PID 15896, application active and its window focused, both before the actions and at the failure. The real scan completed; AX actions overview-start-scan and nav-scan succeeded, and scan-phase was observed as completed. The nav-overview action was received and handled with window_active=true and P1_S4_NAV from=scan to=overview. However, the last native AX tree still contained start-scan and scan-phase, not overview-start-scan. The fixture remained unchanged. Therefore startup activation was effective, but inactivity cannot be the sole explanation.

The pinned GPUI Fast 0.1.19 source shows Window::refresh only marks a window dirty for a scheduled frame; the real AX tree is built and submitted to the platform during Window::draw. The next correction requests a single real frame rebuild after native macOS semantic-action dispatch and deferred entity/overlay updates, using the public Window::draw and matching arena-clear API. This path also applies to ordinary macOS accessibility use, not just the fixture. It never repeats the action, does not force a synthetic AX tree or manually assert success, and leaves presentation to the normal frame source. If accessibility has deactivated, it uses normal refresh. Pointer, keyboard, Windows and Linux behavior and all authorization boundaries are unchanged. Fixture-only diagnostics record whether the resulting internal captured tree includes known overview, scan, findings or detail controls, without logging filesystem paths. The external native AX tree must still satisfy every original assertion. This is a proposed correction, not a proved fix; the actual new native run must establish whether the issue is frame scheduling, retained rendering or adapter publication. No extra timeout, action retry, permission grant or gate waiver is introduced.

Local post-correction verification: 32 cleanup tests, strict cleanup Clippy, 15 Python harness/policy/sandbox/mount tests, exact Entitlements, Rust formatting and diff checks passed. Linux desktop type checking timed out again without a compiler conclusion. Native macOS frame publication must be verified by the new CI run; no successful post-change AX receipt is claimed.

## PR #29 final actual acceptance (2026-12-08)

Both [native CI 47972448564](https://github.com/bruceblink/diskloom/actions/runs/47972448564) and [B1 contract CI 47972448621](https://github.com/bruceblink/diskloom/actions/runs/47972448621) succeeded on head 08a27c34ba764dc74e6412565509b0fc60a15393; the merge commit 4489cbab224cf4782bd5d2d584f62bb52950a627 has the identical tree 12618ee8493bc912ca785448e033e4de376c3fd2. macOS actual foreground AX smoke passed, including scan, navigation, drill-down/return, aggregate and finding detail ([receipt](https://github.com/bruceblink/diskloom/actions/runs/47972448564/artifacts/16129490573)); Windows actual UIA passed ([receipt](https://github.com/bruceblink/diskloom/actions/runs/47972448564/artifacts/16129655900)). macOS native MAS build and 38 desktop tests, isolated signed denial and mounted volume evidence passed. Linux 81 desktop and 13 shared probe tests, all native performance groups passed; 200k aggregate expand P95 was 27.249632 ms ([metrics](https://github.com/bruceblink/diskloom/actions/runs/47972448564/artifacts/16129346194)). Portable authorization 13 tests per platform, 12 Linux and 11 macOS filesystem fixtures passed. Historical AX failures are retained; this is actual successful automated smoke on the tested build, not a proof of every assistive-technology, inactive-window, native performance or production security-scoped picker/bookmark lifecycle condition. No production cleanup is enabled.
