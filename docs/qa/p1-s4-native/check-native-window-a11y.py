#!/usr/bin/env python3
"""Native AX/UIA/AT-SPI, keyboard and owned-window capture on disposable runners."""
import argparse
import hashlib
import json
import math
import os
import pathlib
import platform
import subprocess
import tempfile
import time

from macos_reachability import run_settings_probe, settings_probe_passed
from macos_detail_reachability import run_detail_actions_probe, detail_actions_probe_passed
from macos_detail_scroll import run_detail_scroll_probe, detail_scroll_probe_passed
from macos_scan_reachability import run_scan_probe, scan_probe_passed
from macos_scan_focus import run_scan_focus_probe, scan_focus_probe_passed
from macos_overview_reachability import run_overview_probe, overview_probe_passed
from macos_overview_focus import run_overview_focus_probe, overview_focus_probe_passed
from macos_directory_entry import run_directory_entry_probe, directory_entry_probe_passed
from macos_directory_rows import run_directory_rows_probe, directory_rows_probe_passed
from macos_directory_pagination import run_directory_pagination_probe, directory_pagination_probe_passed
from macos_overview_lower import run_overview_lower_probe, overview_lower_probe_passed
from macos_directory_arrows import run_directory_arrows_probe, directory_arrows_probe_passed
from macos_directory_navigation import run_directory_navigation_probe, directory_navigation_probe_passed
from macos_aggregate_navigation import run_aggregate_navigation_probe, aggregate_navigation_probe_passed
from macos_usage_detail import run_usage_detail_probe, usage_detail_probe_passed
from macos_volume_keyboard import run_volume_keyboard_probe, volume_keyboard_passed
from macos_findings_rows import run_findings_rows_probe, findings_rows_probe_passed
from macos_findings_header import run_findings_header_probe, findings_header_probe_passed

def require(condition, message):
    if not condition:
        raise RuntimeError(message)

def manifest(root):
    result = {}
    for p in sorted(root.rglob("*")):
        key = str(p.relative_to(root))
        require(not p.is_symlink(), f"Unexpected fixture symlink: {key}")
        if p.is_dir():
            result[key] = {"type": "directory"}
        elif p.is_file():
            result[key] = {"type": "file", "sha256": hashlib.sha256(p.read_bytes()).hexdigest()}
        else:
            raise RuntimeError(f"Unexpected fixture entry: {key}")
    return result

def identified(nodes, identifier):
    found = [n for n in nodes if n["id"] == identifier]
    require(len(found) <= 1, f"Duplicate identifier {identifier}")
    return found[0] if found else None

def require_foreground(state, pid):
    """Accept actual OS evidence only, not an activation request's return code."""
    require(isinstance(state, dict) and state.get("pid") == pid,
            "Missing or wrong native window focus identity")
    require(state.get("frontmost_pid") == pid and
            state.get("application_active") is True and
            state.get("window_focused") is True,
            f"Native test window is not the focused foreground window: {state}")

def require_focused(data, identifier):
    require(data.get("focused_id") == identifier,
            f"Expected actual native focused control {identifier}, got {data.get('focused_id')!r}")

def finding_id(nodes, suffix):
    # Normalize only separator spelling for the fixture suffix, never
    # derive authority or a filesystem path from an accessibility label.
    suffix = suffix.replace("\\", "/")
    matches = [node["id"] for node in nodes
               if node["id"].startswith("finding-detail-") and node["enabled"]
               and any(label.replace("\\", "/").endswith("/" + suffix)
                       for label in node["labels"])]
    require(len(matches) == 1, f"Missing unique finding: {suffix}")
    return matches[0]

def validate_capture(data, raw, pid):
    require(data.get("pid") == pid and data.get("width", 0) >= 600
            and data.get("height", 0) >= 400 and data.get("sample_colors", 0) >= 5,
            f"Invalid owned-window capture: {data}")
    require(raw.startswith(b"\x89PNG\r\n\x1a\n") and len(raw) >= 4096,
            "Invalid PNG evidence")
    require(int.from_bytes(raw[16:20], "big") == data["width"]
            and int.from_bytes(raw[20:24], "big") == data["height"],
            "Native capture dimensions mismatch")

# Each capture is a different visible state. The expected macOS nav
# comes from the test's requested page, not the capture or AX response.
CAPTURE_NAV = {
    "01-overview-before": "nav-overview",
    "02-scan": "nav-scan",
    "03-overview-report": "nav-overview",
    "04-findings": "nav-findings",
    "05-finding-detail": None,
    "06-cleanup-preview": "nav-cleanup",
    "07-activity": "nav-activity",
    "08-settings": "nav-settings",
}

def capture_mismatch(data, digest, prior, expected_nav):
    if any(c["sha256"] == digest for c in prior):
        return "duplicate screenshot of an earlier state"
    if expected_nav is not None and data.get("visual_nav") != [expected_nav]:
        return f"expected rendered {expected_nav}, observed {data.get('visual_nav')!r}"
    return None

WINDOW_SIZES = ((980, 640), (1160, 735), (1320, 850))
VIEWPORT_PREFIX = "P7_NATIVE_VIEWPORT "

def observed_viewport(log):
    # The fixture emits this only when the actual rendered viewport changes.
    # Ignore a partial final line while the desktop is still writing it.
    lines = log.read_text(encoding="utf-8", errors="replace").splitlines()
    for line in reversed(lines):
        if line.startswith(VIEWPORT_PREFIX):
            try:
                return json.loads(line[len(VIEWPORT_PREFIX):])
            except ValueError:
                continue
    return None

def validate_viewport(viewport, requested, text_percent=100, expected_dpi_scale=None):
    require(isinstance(viewport, dict), "No actual rendered viewport observation")
    w, h = requested
    for key, expected in (("width", w), ("height", h)):
        value = viewport.get(key)
        require(type(value) in (float, int) and math.isfinite(value)
                and abs(value - expected) <= 0.5,
                f"Actual viewport {key} mismatch: requested {expected}, observed {value}")
    require(text_percent in (100, 125, 150, 175, 200), "Unsupported test text scale")
    require(viewport.get("compact") is (text_percent != 100 or w < 1160 or h < 735),
            f"Incorrect responsive layout for {requested}: {viewport}")
    require(type(viewport.get("text_scale_percent")) is int and
            viewport["text_scale_percent"] == text_percent,
            f"Actual text preference mismatch: {viewport}")
    rem = viewport.get("rem_size_px")
    require(type(rem) in (float, int) and math.isfinite(rem)
            and abs(rem - 16 * text_percent / 100) <= 0.01,
            f"Actual rendered REM size mismatch: {viewport}")
    scale = viewport.get("scale_factor")
    require(type(scale) in (float, int) and math.isfinite(scale) and 0.5 <= scale <= 4,
            f"Invalid actual scale factor: {scale}")
    if expected_dpi_scale is not None:
        require(abs(scale - expected_dpi_scale) <= 0.001,
                f"Text enlargement changed native DPI: {viewport}")

def validate_native_geometry(data, viewport, system):
    # Window decorations belong to the native screenshot, not the
    # logical drawable area. Compare independently measured geometry.
    w, h, scale = viewport["width"], viewport["height"], viewport["scale_factor"]
    if system == "Darwin":
        for key, expected in (("native_width", w), ("native_height", h),
                              ("capture_scale_x", scale), ("capture_scale_y", scale)):
            value = data.get(key)
            tolerance = 0.02 if key.startswith("capture_scale") else 2
            require(type(value) in (int, float) and math.isfinite(value)
                    and abs(value - expected) <= tolerance,
                    f"macOS native geometry mismatch: {key}={value}, expected {expected}")
        require(abs(data["width"] - w * scale) <= 2 and abs(data["height"] - h * scale) <= 2,
                "macOS native image is cropped or scaled")
    elif system == "Windows":
        dpi = data.get("window_dpi")
        require(type(dpi) is int and abs(dpi / 96 - scale) <= 0.02,
                "Windows DPI and GPUI scale disagree")
        for key, expected in (("client_width", w * scale), ("client_height", h * scale)):
            value = data.get(key)
            require(type(value) is int and abs(value - expected) <= 2,
                    f"Windows native client geometry mismatch: {key}={value}, expected {expected}")
        require(0 <= data["width"] - data["client_width"] <= 96 * scale
                and 0 <= data["height"] - data["client_height"] <= 96 * scale,
                "Windows image does not contain the expected full native client area")
    elif system == "Linux":
        for key, expected in (("client_width", w * scale), ("client_height", h * scale)):
            value = data.get(key)
            require(type(value) is int and abs(value - expected) <= 2,
                    f"X11 client geometry mismatch: {key}={value}, expected {expected}")
        require(data["width"] == data["client_width"] and
                data["height"] == data["client_height"],
                "X11 screenshot must contain exactly the native drawable")
    else:
        raise RuntimeError(f"Unsupported native platform: {system}")

def focus_geometry(nodes, identifier, minimum_height=38):
    # AX/UIA focus is not sufficient: a focused off-scroll control cannot be
    # considered reachable. Compare the real button and actual scroll group
    # in the same native coordinate space. This checks in-window visibility,
    # not whether the entire oversized window fits the host monitor.
    button = identified(nodes, identifier)
    group = identified(nodes, "findings-list")
    require(button is not None and group is not None, "Missing native scroll/focus geometry")
    inner, outer = button.get("bounds"), group.get("bounds")
    for rect in (inner, outer):
        require(isinstance(rect, list) and len(rect) == 4 and
                all(type(v) in (float, int) and math.isfinite(v) for v in rect) and
                rect[2] > 0 and rect[3] > 0, f"Invalid native control bounds: {rect}")
    ix, iy, iw, ih = inner
    ox, oy, ow, oh = outer
    require(ih >= minimum_height,
            f"Focused finding button height is clipped: {ih} < {minimum_height}")
    require(ix >= ox - 2 and iy >= oy - 2 and
            ix + iw <= ox + ow + 2 and iy + ih <= oy + oh + 2,
            f"Focused finding button is outside scroll viewport: {inner} vs {outer}")
    return {"control": identifier, "button_bounds": inner, "scroll_bounds": outer,
            "os_offscreen": button.get("offscreen")}

def console_receipt(receipt):
    # Windows redirected consoles may use CP1252 even when the receipt is UTF-8.
    # ASCII JSON escapes preserve every Unicode label on any such console.
    return json.dumps(receipt, ensure_ascii=True)

def run_test(binary, helper, output, requested_size=None, text_percent=100, volume_keyboard_only=False):
    system = platform.system()
    require(system in ("Darwin", "Windows", "Linux"), "Unsupported native platform")
    require(not volume_keyboard_only or (system == "Darwin" and requested_size == WINDOW_SIZES[0]),
            "Volume keyboard fixture requires a macOS minimum window")
    if system == "Linux":
        require(requested_size == WINDOW_SIZES[0] and text_percent == 200,
                "Linux AT-SPI driver is scoped to the 200% minimum-window case")
        require(os.environ.get("VOLSIFT_QA_ISOLATED_X11") == "1",
                "Private X11/DBus wrapper required")
    output.mkdir(parents=True, exist_ok=False)
    receipt = {"platform": system, "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
               "status": "failed", "scope": "actual native fixture window, keyboard and accessibility actions",
               "events": [], "captures": [], "capture_errors": [], "capture_retries": [],
               "fixture_unchanged": False}
    require(text_percent in (100, 200), "Unexpected native test text scale")
    require(text_percent == 100 or requested_size is not None, "Scaled test requires fixed viewport")
    receipt["requested_text_scale"] = text_percent
    if requested_size is not None:
        require(requested_size in WINDOW_SIZES, "Unexpected matrix size")
        receipt["requested_viewport"] = list(requested_size)
    def save():
        (output / "receipt.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding="utf-8")
    save()
    if system == "Darwin":
        # Observe the runner's existing trust only. Never grant TCC permission
        # or skip the gate. Preserve a failed preflight in the actual receipt.
        try:
            trust = subprocess.run([str(helper), "trust-check"], capture_output=True,
                                   encoding="utf-8", timeout=15)
            receipt["accessibility_preflight"] = {
                "returncode": trust.returncode,
                "stdout": trust.stdout.strip(),
                "stderr": trust.stderr.strip(),
            }
            require(trust.returncode == 0 and trust.stdout.strip() == "trusted",
                    "Existing native Accessibility trust required; no permission changed")
        except Exception as exc:
            receipt["error"] = str(exc)
            save()
            raise
        save()
    with tempfile.TemporaryDirectory(prefix="diskloom-native-a11y-") as tmp:
        root = pathlib.Path(tmp).resolve()
        if system == "Linux":
            root = root / "fixture"
            root.mkdir()
        (root / "project" / "target").mkdir(parents=True)
        (root / "project" / "Cargo.toml").write_text("[package]\nname='fixture'\n", encoding="utf-8")
        (root / "project" / "target" / "artifact.bin").write_bytes(b"x" * 8192)
        second = root / "project" / "z-secondary"
        (second / "target").mkdir(parents=True)
        (second / "Cargo.toml").write_text("[package]\nname='secondary'\n", encoding="utf-8")
        (second / "target" / "artifact.bin").write_bytes(b"y" * 1024)
        # Ordinary files remain browsable; Rust target descendants are summarized.
        (second / "navigation.bin").write_bytes(b"z" * 3072)
        for i in range(120):
            (root / f"small-{i:03}").write_bytes(b"x")
        before = manifest(root)
        env = dict(os.environ, GPUI_A11Y_ACTIVE="1", DISKLOOM_UI_TRACE_A11Y="1",
                   DISKLOOM_UI_SCENARIO="real-tree",
                   DISKLOOM_UI_REAL_SCAN_ROOT=str(root), DISKLOOM_UI_PAGE="overview")
        # Do not inherit an external resize request into a baseline run.
        env.pop("DISKLOOM_UI_WINDOW_SIZE", None)
        env.pop("DISKLOOM_UI_VOLUME_FIXTURE", None)
        if volume_keyboard_only:
            env["DISKLOOM_UI_VOLUME_FIXTURE"] = "1"
        if requested_size is not None:
            env["DISKLOOM_UI_WINDOW_SIZE"] = f"{requested_size[0]}x{requested_size[1]}"
        if system == "Darwin":
            env["DISKLOOM_UI_ACTIVATE_WINDOW"] = "1"
        if system == "Linux":
            env.pop("WAYLAND_DISPLAY", None)
            for name, key in (("home", "HOME"), ("config", "XDG_CONFIG_HOME"),
                              ("data", "XDG_DATA_HOME"), ("cache", "XDG_CACHE_HOME")):
                directory = pathlib.Path(tmp) / name
                directory.mkdir(mode=0o700)
                env[key] = str(directory)
            env.update(LIBGL_ALWAYS_SOFTWARE="1",
                       VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.json")
        with (output / "desktop.log").open("wb") as log:
            proc = subprocess.Popen([str(binary)], env=env, stdout=log, stderr=subprocess.STDOUT)
            try:
                def command(action, identifier=None, visual_nav=None):
                    require(proc.poll() is None, f"Desktop exited with {proc.returncode}")
                    if system == "Darwin":
                        cmd = [str(helper), action, str(proc.pid)]
                        if identifier is not None:
                            cmd.append(identifier)
                        if action == "capture":
                            cmd.append(visual_nav or "-")
                        elif action == "wheel":
                            require(visual_nav in ("up", "down"), "Invalid native wheel direction")
                            cmd.append(visual_nav)
                    elif system == "Linux":
                        cmd = ["/usr/bin/python3", str(helper), action, str(proc.pid)]
                        if identifier is not None:
                            cmd.append(identifier)
                        if action == "capture":
                            cmd.append(visual_nav or "-")
                    else:
                        cmd = ["powershell.exe", "-NoProfile", "-NonInteractive", "-File", str(helper),
                               "-Action", action, "-ProcessId", str(proc.pid)]
                        if identifier is not None:
                            cmd += ["-Identifier", identifier]
                    r = subprocess.run(cmd, capture_output=True, encoding="utf-8", timeout=15)
                    if r.returncode == 3 and action == "list":
                        return None
                    require(r.returncode == 0, f"Native helper failed ({r.returncode}): {r.stderr.strip()}")
                    return r.stdout.strip()
                def keyboard(key):
                    require(command("key", key) == "keyed", f"Missing native key receipt: {key}")
                    receipt["events"].append({"native_key": key})
                    save()
                def wait_viewport(expected_percent=100, expected_dpi_scale=None):
                    deadline = time.monotonic() + 20
                    while time.monotonic() < deadline:
                        require(proc.poll() is None, f"Desktop exited with {proc.returncode}")
                        viewport = observed_viewport(output / "desktop.log")
                        try:
                            validate_viewport(viewport, requested_size, expected_percent, expected_dpi_scale)
                            return viewport
                        except RuntimeError:
                            time.sleep(0.2)
                    receipt["last_viewport"] = observed_viewport(output / "desktop.log")
                    save()
                    validate_viewport(receipt["last_viewport"], requested_size, expected_percent, expected_dpi_scale)
                    raise RuntimeError("Native viewport observation timed out")

                def capture(name):
                    path = output / (name + ".png")
                    expected_nav = CAPTURE_NAV[name] if system in ("Darwin", "Linux") else None
                    try:
                        # Retry observation of the same window only when
                        # its actual pixels still show an old state. Never
                        # repeat a product action or an input event.
                        for attempt in range(6):
                            time.sleep(0.35 if attempt == 0 else 0.5)
                            data = json.loads(command("capture", str(path), expected_nav))
                            raw = path.read_bytes()
                            validate_capture(data, raw, proc.pid)
                            digest = hashlib.sha256(raw).hexdigest()
                            mismatch = capture_mismatch(data, digest, receipt["captures"], expected_nav)
                            viewport = None
                            if mismatch is None and requested_size is not None:
                                viewport = observed_viewport(output / "desktop.log")
                                try:
                                    validate_viewport(viewport, requested_size, text_percent,
                                                      receipt["initial_viewport"]["scale_factor"])
                                    validate_native_geometry(data, viewport, system)
                                except RuntimeError as exc:
                                    mismatch = str(exc)
                            if mismatch is None:
                                receipt["captures"].append(dict(
                                    data, file=path.name, sha256=digest,
                                    expected_visual_nav=expected_nav,
                                    rendered_viewport=viewport,
                                ))
                                break
                            receipt["capture_retries"].append({
                                "page": name, "attempt": attempt + 1, "error": mismatch,
                                "sha256": digest, "visual_nav": data.get("visual_nav"),
                                "nav_blue_counts": data.get("nav_blue_counts"),
                            })
                            path.unlink()
                            save()
                        else:
                            raise RuntimeError(f"Rendered window did not reach {name}: {mismatch}")
                    except Exception as exc:
                        # Preserve the independent keyboard/interaction evidence
                        # even on an OS recording denial; the capture gate
                        # still fails at the end. Never publish an invalid image.
                        receipt["capture_errors"].append({"page": name, "error": str(exc)})
                        if path.is_file():
                            path.unlink()
                    save()
                foreground_verified = False
                last_snapshot = {}
                def snapshot():
                    nonlocal last_snapshot
                    raw = command("list")
                    if raw is None:
                        return None
                    data = json.loads(raw)
                    require(data["pid"] == proc.pid, "Wrong process")
                    if system in ("Darwin", "Linux") and foreground_verified:
                        receipt["last_window_state"] = data.get("window_state")
                        try:
                            require_foreground(data.get("window_state"), proc.pid)
                        except RuntimeError:
                            (output / "last-tree.json").write_text(
                                json.dumps(data["nodes"], ensure_ascii=False, indent=2), encoding="utf-8")
                            raise
                    last_snapshot = data
                    return data["nodes"]
                def wait(identifier, label=None, absent=False, enabled=None):
                    deadline = time.monotonic() + 45
                    while time.monotonic() < deadline:
                        nodes = snapshot()
                        if nodes is not None:
                            n = identified(nodes, identifier)
                            if absent and n is None:
                                receipt["events"].append({"observed_absent": identifier})
                                save()
                                return None
                            if not absent and n is not None:
                                if ((label is None or any(label in x for x in n["labels"])) and
                                    (enabled is None or n["enabled"] == enabled)):
                                    receipt["events"].append({"observed": identifier, "node": n})
                                    save()
                                    return n
                        time.sleep(0.2)
                    if nodes is not None:
                        (output / "last-tree.json").write_text(json.dumps(nodes, ensure_ascii=False, indent=2), encoding="utf-8")
                    raise RuntimeError(f"Expected accessibility state absent: {identifier}, label={label}, absent={absent}")
                def invoke(identifier):
                    wait(identifier, enabled=True)
                    require(command("invoke", identifier) == "invoked", f"Missing native action receipt: {identifier}")
                    receipt["events"].append({"invoked": identifier})
                    save()
                def wait_focus(identifier):
                    deadline = time.monotonic() + 15
                    last_geometry_error = None
                    while time.monotonic() < deadline:
                        nodes = snapshot()
                        if nodes is not None and last_snapshot.get("focused_id") == identifier:
                            require_focused(last_snapshot, identifier)
                            geometry = None
                            if requested_size is not None and identifier.startswith("finding-detail-"):
                                try:
                                    # macOS AX uses points; Windows UIA and Linux
                                    # AT-SPI use device pixels. Reject a clipped sliver,
                                    # even if its reported rect is contained.
                                    scale = (receipt["rendered_viewport"]["scale_factor"]
                                             if system in ("Windows", "Linux") else 1)
                                    geometry = focus_geometry(nodes, identifier, 38 * scale * text_percent / 100)
                                except RuntimeError as exc:
                                    last_geometry_error = str(exc)
                                    time.sleep(0.2)
                                    continue
                            receipt["events"].append({"native_focus_returned": identifier,
                                                      "focus_observation": last_snapshot.get("focus_observation"),
                                                      "focus_geometry": geometry})
                            save()
                            return
                        time.sleep(0.2)
                    if last_geometry_error is not None:
                        receipt["last_focus_geometry_error"] = last_geometry_error
                    receipt["last_focus_observation"] = last_snapshot.get("focus_observation")
                    (output / "last-tree.json").write_text(
                        json.dumps(last_snapshot, ensure_ascii=False, indent=2), encoding="utf-8")
                    save()
                    raise RuntimeError(f"Native focus did not become reachable at {identifier}: {last_snapshot.get('focused_id')!r}; "
                                       f"observation={last_snapshot.get('focus_observation')!r}; geometry={last_geometry_error!r}")

                # Wait for the real fixture window before requesting its
                # activation. Never re-activate or retry a product action
                # to make a failed assertion pass.
                wait("overview-start-scan", "开始只读扫描", enabled=True)
                activation = json.loads(command("activate-window"))
                receipt["window_activation"] = activation
                save()
                require_foreground(activation.get("after"), proc.pid)
                foreground_verified = True
                if requested_size is not None:
                    initial = wait_viewport()
                    receipt["initial_viewport"] = initial
                    receipt["rendered_viewport"] = initial
                    save()
                if text_percent == 200:
                    # Exercise the actual product setting; no fixture-only
                    # font override or synthetic screenshot scaling.
                    invoke("nav-settings")
                    wait("settings-text-scale", "文字大小 100%")
                    receipt["text_scale_transitions"] = [initial]
                    for percent in (125, 150, 175, 200):
                        invoke(f"settings-text-scale-{percent}")
                        wait("settings-text-scale", f"文字大小 {percent}%")
                        observation = wait_viewport(percent, initial["scale_factor"])
                        receipt["text_scale_transitions"].append(observation)
                        save()
                    receipt["rendered_viewport"] = observation
                    invoke("nav-overview")
                    wait("settings-text-scale", absent=True)
                    save()
                wait("overview-start-scan", "开始只读扫描", enabled=True)
                wait("usage-chart-unavailable", "选择目录并扫描后")
                wait("overview-volume-summary", "卷容量")
                if volume_keyboard_only:
                    # Independent focused case; keep the full original matrix unchanged.
                    invoke("overview-start-scan")
                    wait("overview-start-scan", "重新只读扫描", enabled=True)
                    invoke("nav-scan")
                    wait("scan-phase", "扫描完成")
                    invoke("nav-overview")
                    wait("overview-start-scan", "重新只读扫描", enabled=True)
                    wait("overview-volume-name", "验收卷 A")
                    wait("overview-volume-snapshot", "合成容量快照 · 未刷新")
                    probe = receipt["volume_keyboard"] = {}
                    run_volume_keyboard_probe(command, proc.pid, text_percent, probe, save)
                    validate_viewport(observed_viewport(output / "desktop.log"),
                                      requested_size, text_percent, initial["scale_factor"])
                    require(manifest(root) == before, "Volume fixture mutated")
                    receipt["exact_viewport_verified"] = True
                    receipt["status"] = "passed"
                    # The enclosing finally terminates the process and verifies the
                    # manifest again. The matrix independently checks the saved receipt.
                    return
                capture("01-overview-before")
                invoke("overview-start-scan")
                wait("overview-start-scan", "重新只读扫描", enabled=True)
                invoke("nav-scan")
                wait("scan-phase", "扫描完成")
                capture("02-scan")
                if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                    scan_probe = receipt["scan_reachability"] = {}

                    def capture_scan_position(name, captures):
                        path = output / f"p7-scan-{name}.png"
                        for attempt in range(6):
                            time.sleep(0.35 if attempt == 0 else 0.5)
                            data = json.loads(command("capture", str(path), "nav-scan"))
                            raw = path.read_bytes()
                            validate_capture(data, raw, proc.pid)
                            digest = hashlib.sha256(raw).hexdigest()
                            viewport = observed_viewport(output / "desktop.log")
                            validate_viewport(viewport, requested_size, text_percent,
                                              initial["scale_factor"])
                            validate_native_geometry(data, viewport, system)
                            mismatch = capture_mismatch(data, digest, captures, "nav-scan")
                            if mismatch is None:
                                captures.append(dict(data, file=path.name, sha256=digest,
                                                     rendered_viewport=viewport))
                                save()
                                return
                            scan_probe.setdefault("capture_retries", []).append(
                                {"position": name, "attempt": attempt + 1, "reason": mismatch})
                            path.unlink()
                            save()
                        raise RuntimeError(f"Scan screenshot did not reach {name}")

                    run_scan_probe(command, proc.pid, text_percent, scan_probe, save,
                                   capture_scan_position)
                    focus_probe = receipt["scan_focus_reachability"] = {}
                    run_scan_focus_probe(command, proc.pid, text_percent, scan_probe,
                                         focus_probe, save)
                invoke("nav-overview")
                # Assert the actual page transition independently of the
                # platform-specific chart contents before further actions.
                wait("overview-start-scan", "重新只读扫描", enabled=True)
                wait("scan-phase", absent=True)
                capture("03-overview-report")
                if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                    overview_probe = receipt["overview_reachability"] = {}

                    def capture_overview_position(name, captures):
                        path = output / f"p7-overview-{name}.png"
                        for attempt in range(6):
                            time.sleep(0.35 if attempt == 0 else 0.5)
                            data = json.loads(command("capture", str(path), "nav-overview"))
                            raw = path.read_bytes()
                            validate_capture(data, raw, proc.pid)
                            digest = hashlib.sha256(raw).hexdigest()
                            viewport = observed_viewport(output / "desktop.log")
                            validate_viewport(viewport, requested_size, text_percent,
                                              initial["scale_factor"])
                            validate_native_geometry(data, viewport, system)
                            mismatch = capture_mismatch(data, digest, captures, "nav-overview")
                            if mismatch is None:
                                captures.append(dict(data, file=path.name, sha256=digest,
                                                     rendered_viewport=viewport))
                                save()
                                return
                            overview_probe.setdefault("capture_retries", []).append(
                                {"position": name, "attempt": attempt + 1, "reason": mismatch})
                            path.unlink()
                            save()
                        raise RuntimeError(f"Overview screenshot did not reach {name}")

                    run_overview_probe(command, proc.pid, text_percent, overview_probe, save,
                                   capture_overview_position)
                    overview_focus = receipt["overview_focus_reachability"] = {}
                    run_overview_focus_probe(command, proc.pid, text_percent, overview_probe,
                                             overview_focus, save)
                    directory_entry = receipt["directory_entry_reachability"] = {}
                    run_directory_entry_probe(command, proc.pid, text_percent, overview_focus,
                                              directory_entry, save)
                if system in ("Darwin", "Linux"):
                    wait("usage-row-0-0", "project；目录")
                    invoke("usage-row-0-0")
                    wait("usage-crumb-1", "project")
                    wait("usage-row-0-0", "target；目录")
                    invoke("usage-row-0-0")
                    wait("usage-crumb-2", "target")
                    wait("usage-candidate-detail")
                    if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                        usage_detail = receipt["usage_detail_reachability"] = {}
                        run_usage_detail_probe(command, proc.pid, text_percent,
                                               usage_detail, save)
                    invoke("usage-back")
                    wait("usage-crumb-2", absent=True)
                    wait("usage-crumb-1", "project", enabled=False)
                    wait("usage-row-0-0", "target；目录")
                    invoke("usage-back")
                    wait("usage-crumb-1", absent=True)
                    wait("usage-crumb-0", enabled=False)
                    wait("usage-row-0-1", "其他小项")
                    invoke("usage-row-0-1")
                    wait("usage-close-group")
                    wait("usage-row-0-0", "small-000")
                    if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                        row_probe = receipt["directory_rows_reachability"] = {}
                        run_directory_rows_probe(command, proc.pid, text_percent,
                                                 directory_entry, row_probe, save)
                        pagination = receipt["directory_pagination_reachability"] = {}
                        run_directory_pagination_probe(command, proc.pid, text_percent,
                                                       row_probe, pagination, save)
                    invoke("usage-close-group")
                    wait("usage-close-group", absent=True)
                    wait("usage-row-0-0", "project；目录")
                    wait_focus("usage-keyboard-browser")
                    wait("usage-keyboard-selection", "键盘未选择")
                    if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                        # Reopen the existing aggregate to reset page and selection.
                        invoke("usage-row-0-1")
                        wait("usage-close-group")
                        wait("usage-row-0-0", "small-000")
                        arrow_probe = receipt["directory_arrows_reachability"] = {}
                        run_directory_arrows_probe(command, proc.pid, text_percent,
                                                   row_probe, arrow_probe, save)
                        invoke("usage-close-group")
                        wait("usage-close-group", absent=True)
                        wait("usage-row-0-0", "project；目录")
                        wait_focus("usage-keyboard-browser")
                        wait("usage-keyboard-selection", "键盘未选择")
                    if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                        navigation_probe = receipt["directory_navigation_reachability"] = {}
                        run_directory_navigation_probe(command, proc.pid, text_percent,
                            arrow_probe, navigation_probe, save)
                        aggregate_probe = receipt["aggregate_navigation_reachability"] = {}
                        run_aggregate_navigation_probe(command, proc.pid, text_percent,
                            navigation_probe, aggregate_probe, save)
                        lower_probe = receipt["overview_lower_reachability"] = {}
                        run_overview_lower_probe(command, proc.pid, text_percent,
                            aggregate_probe, lower_probe, save)
                    else:
                        keyboard("down")
                        wait("usage-keyboard-selection", "键盘已选择：project")
                        wait_focus("usage-keyboard-browser")
                        keyboard("enter")
                        wait("usage-crumb-1", "project")
                        wait("usage-keyboard-selection", "键盘未选择")
                        wait_focus("usage-keyboard-browser")
                        keyboard("down")
                        wait("usage-keyboard-selection", "键盘已选择：target")
                        wait_focus("usage-keyboard-browser")
                        keyboard("enter")
                        wait("usage-crumb-2", "target")
                        wait("usage-keyboard-selection", "键盘未选择")
                        wait_focus("usage-keyboard-browser")
                        keyboard("escape")
                        wait("usage-crumb-2", absent=True)
                        wait("usage-crumb-1", "project")
                        wait_focus("usage-keyboard-browser")
                        keyboard("escape")
                        wait("usage-crumb-1", absent=True)
                        wait_focus("usage-keyboard-browser")
                    receipt["directory_keyboard_verified"] = True
                else:
                    wait("usage-chart-unavailable", "本次没有可用的目录树快照")
                    wait("usage-row-0-0", absent=True)
                # The minimum-window probe must navigate through real Enter on the overview link.
                # Other cases retain their original navigation path.
                if not (system == "Darwin" and requested_size == WINDOW_SIZES[0]):
                    invoke("nav-findings")
                wait("overview-start-scan", absent=True)
                wait("findings-list", "发现项列表")
                # The scanner does not promise enumeration order. Determine
                # original report IDs using the actual complete native paths.
                nodes = snapshot()
                primary = finding_id(nodes, "project/target")
                secondary = finding_id(nodes, "z-secondary/target")
                require(primary != secondary, "Duplicate finding ID")
                index = primary.rsplit("-", 1)[1]
                capture("04-findings")
                invoke(primary)
                wait("finding-detail-sheet", "发现项详情")
                wait("sheet-copy-path", enabled=True)
                capture("05-finding-detail")
                if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                    probe = receipt["detail_actions_reachability"] = {}
                    run_detail_actions_probe(command, proc.pid, text_percent, probe, save)
                    scroll = receipt["detail_scroll_reachability"] = {}

                    def capture_detail_position(name, captures):
                        path = output / f"p7-detail-body-{name}.png"
                        for attempt in range(6):
                            time.sleep(0.35 if attempt == 0 else 0.5)
                            # The Sheet overlay deliberately dims the navigation;
                            # as with 05-finding-detail, do not require nav pixels.
                            data = json.loads(command("capture", str(path), None))
                            raw = path.read_bytes()
                            validate_capture(data, raw, proc.pid)
                            digest = hashlib.sha256(raw).hexdigest()
                            viewport = observed_viewport(output / "desktop.log")
                            validate_viewport(viewport, requested_size, text_percent,
                                              receipt["initial_viewport"]["scale_factor"])
                            validate_native_geometry(data, viewport, system)
                            mismatch = capture_mismatch(data, digest, captures, None)
                            if mismatch is None:
                                captures.append(dict(data, file=path.name, sha256=digest,
                                                     rendered_viewport=viewport))
                                save()
                                return
                            scroll.setdefault("capture_retries", []).append(
                                {"position": name, "attempt": attempt + 1, "reason": mismatch})
                            path.unlink()
                            save()
                        raise RuntimeError(f"Detail body screenshot did not reach {name}")

                    run_detail_scroll_probe(command, proc.pid, text_percent, scroll, save,
                                            capture_detail_position)
                invoke("close-finding-detail")
                wait("finding-detail-sheet", absent=True)
                wait_focus(primary)
                keyboard("down")
                wait_focus(secondary)
                keyboard("up")
                wait_focus(primary)
                keyboard("enter")
                wait("finding-detail-sheet", "发现项详情")
                keyboard("escape")
                wait("finding-detail-sheet", absent=True)
                wait_focus(primary)
                receipt["findings_keyboard_verified"] = True
                if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                    row_actions = receipt["findings_rows_reachability"] = {}
                    run_findings_rows_probe(command, proc.pid, text_percent, primary, secondary,
                                            row_actions, save)
                    header_actions = receipt["findings_header_reachability"] = {}
                    run_findings_header_probe(command, proc.pid, text_percent, primary,
                                              header_actions, save)
                # Exercise native filter and preview actions on the actual
                # scanned report, not merely inspect their labels.
                invoke("filter-confidence")
                wait("filter-confidence", "高")
                invoke("reset-findings-filter")
                wait("filter-confidence", "全部")
                # Keyboard navigation must not toggle cleanup selection.
                wait(f"finding-preview-{index}", "加入预览")
                invoke(f"finding-preview-{index}")
                wait(f"finding-preview-{index}", "移出预览")
                invoke("nav-cleanup")
                wait(f"cleanup-item-{index}", "移出预览", enabled=True)
                wait("execute-cleanup", enabled=False)
                capture("06-cleanup-preview")
                invoke("clear-cleanup-selection")
                wait(f"cleanup-item-{index}", "加入预览", enabled=True)
                invoke("nav-activity")
                invoke("activity-filter-scan")
                wait("activity-count")
                capture("07-activity")
                invoke("nav-settings")
                wait("settings-hidden-policy", "包含隐藏目录")
                invoke("settings-exclude-hidden")
                wait("settings-hidden-policy", "排除隐藏子目录")
                invoke("settings-include-hidden")
                wait("settings-hidden-policy", "包含隐藏目录")
                wait("settings-save", enabled=False)
                wait("settings-text-scale", f"文字大小 {text_percent}%")
                capture("08-settings")
                if system == "Darwin" and requested_size == WINDOW_SIZES[0]:
                    probe = receipt["settings_reachability"] = {}

                    def capture_settings_position(name, captures):
                        path = output / f"p7-settings-{name}.png"
                        for attempt in range(6):
                            time.sleep(0.35 if attempt == 0 else 0.5)
                            data = json.loads(command("capture", str(path), "nav-settings"))
                            raw = path.read_bytes()
                            validate_capture(data, raw, proc.pid)
                            digest = hashlib.sha256(raw).hexdigest()
                            viewport = observed_viewport(output / "desktop.log")
                            validate_viewport(viewport, requested_size, text_percent,
                                              initial["scale_factor"])
                            validate_native_geometry(data, viewport, system)
                            mismatch = capture_mismatch(data, digest, captures, "nav-settings")
                            if mismatch is None:
                                captures.append(dict(data, file=path.name, sha256=digest,
                                                     rendered_viewport=viewport))
                                save()
                                return
                            probe.setdefault("capture_retries", []).append(
                                {"position": name, "attempt": attempt + 1, "reason": mismatch})
                            path.unlink()
                            save()
                        raise RuntimeError(f"Settings scroll screenshot did not reach {name}")

                    run_settings_probe(command, proc.pid, text_percent, probe, save,
                                       capture_settings_position)
                if text_percent == 200:
                    validate_viewport(observed_viewport(output / "desktop.log"), requested_size, 200,
                                      initial["scale_factor"])
                    invoke("settings-text-scale-100")
                    wait("settings-text-scale", "文字大小 100%")
                    receipt["restored_text_viewport"] = wait_viewport(100, initial["scale_factor"])
                    receipt["text_scale_transitions"].append(receipt["restored_text_viewport"])
                    receipt["text_scale_verified"] = True
                    save()
                invoke("nav-overview")
                wait("overview-start-scan", "重新只读扫描", enabled=True)
                receipt["page_navigation_verified"] = True
                receipt["detail_focus_return_verified"] = True
                require(manifest(root) == before, "Scan fixture mutated")
                receipt["fixture_unchanged"] = True
                save()
                require(len(receipt["captures"]) == 8 and not receipt["capture_errors"],
                        f"Missing native page capture: {receipt['capture_errors']}")
                require(len({c["sha256"] for c in receipt["captures"]}) == 8,
                        "Duplicate native screenshot evidence")
                receipt["native_page_captures_verified"] = True
                receipt["distinct_native_captures_verified"] = True
                if requested_size is not None:
                    validate_viewport(observed_viewport(output / "desktop.log"), requested_size, 100,
                                      receipt["initial_viewport"]["scale_factor"])
                    receipt["exact_viewport_verified"] = True
                    geometries = [event["focus_geometry"] for event in receipt["events"]
                                  if event.get("focus_geometry") is not None]
                    require(len(geometries) == 4 and
                            [g["control"] for g in geometries] == [primary, secondary, primary, primary],
                            "Missing actual reachable focus sequence")
                    receipt["scroll_focus_reachability_verified"] = True
                receipt["status"] = "passed"
            except Exception as exc:
                receipt["error"] = str(exc)
                raise
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait(timeout=10)
                receipt["fixture_unchanged"] = manifest(root) == before
                if not receipt["fixture_unchanged"]:
                    receipt["status"] = "failed"
                save()
    require(receipt["status"] == "passed", "Native accessibility acceptance failed")
    print(console_receipt(receipt))

def run_volume_keyboard_matrix(binary, helper, output, digest):
    results = []
    for percent in (100, 200):
        directory = output / f"volume-keyboard-{percent}"
        failure = None
        try:
            run_test(binary, helper, directory, WINDOW_SIZES[0], percent,
                     volume_keyboard_only=True)
        except Exception as exc:
            failure = str(exc)
        receipt_path = directory / "receipt.json"
        child = json.loads(receipt_path.read_text(encoding="utf-8")) if receipt_path.is_file() else {}
        passed = failure is None and volume_keyboard_passed(child, digest, percent)
        results.append(dict(text_scale_percent=percent,
                            receipt=f"volume-keyboard-{percent}/receipt.json",
                            status="passed" if passed else "failed",
                            error=failure or (None if passed else "Missing enabled volume evidence")))
    return results


def run_matrix(binary, helper, output):
    output.mkdir(parents=True, exist_ok=False)
    system = platform.system()
    require(system in ("Darwin", "Windows"), "Native macOS or Windows is required")
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    matrix = {"platform": system, "binary_sha256": digest, "status": "failed",
              "scope": "three exact native drawable sizes at 100%, plus 200% minimum-window interaction",
              "sizes": []}
    for w, h in WINDOW_SIZES:
        directory = output / f"{w}x{h}"
        failure = None
        try:
            run_test(binary, helper, directory, (w, h))
        except Exception as exc:
            failure = str(exc)
        receipt_path = directory / "receipt.json"
        child = json.loads(receipt_path.read_text(encoding="utf-8")) if receipt_path.is_file() else {}
        passed = (failure is None and child.get("status") == "passed"
                  and child.get("binary_sha256") == digest
                  and child.get("exact_viewport_verified") is True
                  and child.get("scroll_focus_reachability_verified") is True
                  and len(child.get("captures", [])) == 8)
        if system == "Darwin" and (w, h) == WINDOW_SIZES[0]:
            passed = (passed and settings_probe_passed(child) and detail_actions_probe_passed(child)
                      and detail_scroll_probe_passed(child) and scan_probe_passed(child)
                      and scan_focus_probe_passed(child) and overview_probe_passed(child)
                      and overview_focus_probe_passed(child) and directory_entry_probe_passed(child)
                      and directory_rows_probe_passed(child) and directory_arrows_probe_passed(child)
                      and directory_pagination_probe_passed(child)
                      and directory_navigation_probe_passed(child)
                        and aggregate_navigation_probe_passed(child)
                        and usage_detail_probe_passed(child)
                        and overview_lower_probe_passed(child)
                        and findings_rows_probe_passed(child)
                        and (child.get("findings_rows_reachability") is None
                             or findings_header_probe_passed(child)))
        matrix["sizes"].append({
            "requested": [w, h], "receipt": f"{w}x{h}/receipt.json",
            "rendered_viewport": child.get("rendered_viewport"),
            "last_viewport": child.get("last_viewport"),
            "captures": len(child.get("captures", [])),
            "settings_reachability": child.get("settings_reachability", {}).get("status"),
            "detail_actions_reachability": child.get("detail_actions_reachability", {}).get("status"),
            "detail_scroll_reachability": child.get("detail_scroll_reachability", {}).get("status"),
            "scan_reachability": child.get("scan_reachability", {}).get("status"),
            "scan_focus_reachability": child.get("scan_focus_reachability", {}).get("status"),
            "overview_reachability": child.get("overview_reachability", {}).get("status"),
            "overview_focus_reachability": child.get("overview_focus_reachability", {}).get("status"),
            "directory_entry_reachability": child.get("directory_entry_reachability", {}).get("status"),
            "directory_rows_reachability": child.get("directory_rows_reachability", {}).get("status"),
            "directory_pagination_reachability": child.get("directory_pagination_reachability", {}).get("status"),
            "directory_arrows_reachability": child.get("directory_arrows_reachability", {}).get("status"),
            "directory_navigation_reachability": child.get("directory_navigation_reachability", {}).get("status"),
            "aggregate_navigation_reachability": child.get("aggregate_navigation_reachability", {}).get("status"),
            "usage_detail_reachability": child.get("usage_detail_reachability", {}).get("status"),
            "overview_lower_reachability": child.get("overview_lower_reachability", {}).get("status"),
            "findings_rows_reachability": child.get("findings_rows_reachability", {}).get("status"),
            "findings_header_reachability": child.get("findings_header_reachability", {}).get("status"),
            "scroll_focus_reachability_verified": child.get("scroll_focus_reachability_verified", False),
            "status": "passed" if passed else "failed",
            "error": failure or (None if passed else "Missing exact-size evidence"),
        })
        (output / "matrix.json").write_text(json.dumps(matrix, ensure_ascii=False, indent=2), encoding="utf-8")
    # Preserve all existing three-size results and add a separate scaled
    # fixture run. A failed enlarged run cannot be masked by baseline passes.
    directory = output / "text-scale-200"
    failure = None
    try:
        run_test(binary, helper, directory, WINDOW_SIZES[0], 200)
    except Exception as exc:
        failure = str(exc)
    receipt_path = directory / "receipt.json"
    child = json.loads(receipt_path.read_text(encoding="utf-8")) if receipt_path.is_file() else {}
    passed = (failure is None and child.get("status") == "passed"
              and child.get("binary_sha256") == digest
              and child.get("exact_viewport_verified") is True
              and child.get("scroll_focus_reachability_verified") is True
              and child.get("text_scale_verified") is True
              and len(child.get("captures", [])) == 8)
    if system == "Darwin":
        passed = (passed and settings_probe_passed(child) and detail_actions_probe_passed(child)
                  and detail_scroll_probe_passed(child) and scan_probe_passed(child)
                  and scan_focus_probe_passed(child) and overview_probe_passed(child)
                  and overview_focus_probe_passed(child) and directory_entry_probe_passed(child)
                      and directory_rows_probe_passed(child) and directory_arrows_probe_passed(child)
                      and directory_pagination_probe_passed(child)
                      and directory_navigation_probe_passed(child)
                      and aggregate_navigation_probe_passed(child)
                      and usage_detail_probe_passed(child)
                        and overview_lower_probe_passed(child)
                        and findings_rows_probe_passed(child)
                        and (child.get("findings_rows_reachability") is None
                             or findings_header_probe_passed(child)))
    matrix["text_scale_200"] = {
        "requested": list(WINDOW_SIZES[0]), "receipt": "text-scale-200/receipt.json",
        "rendered_viewport": child.get("rendered_viewport"),
        "restored_text_viewport": child.get("restored_text_viewport"),
        "settings_reachability": child.get("settings_reachability", {}).get("status"),
        "detail_actions_reachability": child.get("detail_actions_reachability", {}).get("status"),
        "detail_scroll_reachability": child.get("detail_scroll_reachability", {}).get("status"),
        "scan_reachability": child.get("scan_reachability", {}).get("status"),
        "scan_focus_reachability": child.get("scan_focus_reachability", {}).get("status"),
        "overview_reachability": child.get("overview_reachability", {}).get("status"),
        "overview_focus_reachability": child.get("overview_focus_reachability", {}).get("status"),
        "directory_entry_reachability": child.get("directory_entry_reachability", {}).get("status"),
            "directory_rows_reachability": child.get("directory_rows_reachability", {}).get("status"),
            "directory_pagination_reachability": child.get("directory_pagination_reachability", {}).get("status"),
            "directory_arrows_reachability": child.get("directory_arrows_reachability", {}).get("status"),
            "directory_navigation_reachability": child.get("directory_navigation_reachability", {}).get("status"),
            "aggregate_navigation_reachability": child.get("aggregate_navigation_reachability", {}).get("status"),
            "usage_detail_reachability": child.get("usage_detail_reachability", {}).get("status"),
            "overview_lower_reachability": child.get("overview_lower_reachability", {}).get("status"),
            "findings_rows_reachability": child.get("findings_rows_reachability", {}).get("status"),
            "findings_header_reachability": child.get("findings_header_reachability", {}).get("status"),
        "captures": len(child.get("captures", [])),
        "status": "passed" if passed else "failed",
        "error": failure or (None if passed else "Missing scaled native evidence"),
    }
    baseline_passed = passed and len(matrix["sizes"]) == len(WINDOW_SIZES) and all(
        item["status"] == "passed" for item in matrix["sizes"])
    if baseline_passed and system == "Darwin":
        matrix["volume_keyboard"] = run_volume_keyboard_matrix(binary, helper, output, digest)
        baseline_passed = (len(matrix["volume_keyboard"]) == 2 and
                           all(item["status"] == "passed" for item in matrix["volume_keyboard"]))
    if baseline_passed:
        matrix["status"] = "passed"
    (output / "matrix.json").write_text(json.dumps(matrix, ensure_ascii=False, indent=2), encoding="utf-8")
    print(console_receipt(matrix))
    require(matrix["status"] == "passed", "Native three-size matrix failed")

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=pathlib.Path)
    parser.add_argument("--helper", required=True, type=pathlib.Path)
    parser.add_argument("--output", required=True, type=pathlib.Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--window-matrix", action="store_true")
    modes.add_argument("--linux-text-scale", action="store_true")
    args = parser.parse_args()
    binary, helper, output = (args.binary.resolve(strict=True), args.helper.resolve(strict=True),
                              args.output.resolve())
    if args.linux_text_scale:
        require(platform.system() == "Linux", "Linux native case requires Linux")
        run_test(binary, helper, output, WINDOW_SIZES[0], 200)
    else:
        run = run_matrix if args.window_matrix else run_test
        run(binary, helper, output)
