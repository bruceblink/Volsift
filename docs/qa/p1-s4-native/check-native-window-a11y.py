#!/usr/bin/env python3
"""Native AX/UIA interaction and focus-return smoke test. No screenshot or sandbox-consent claims."""
import argparse
import hashlib
import json
import os
import pathlib
import platform
import subprocess
import tempfile
import time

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

def console_receipt(receipt):
    # Windows redirected consoles may use CP1252 even when the receipt is UTF-8.
    # ASCII JSON escapes preserve every Unicode label on any such console.
    return json.dumps(receipt, ensure_ascii=True)

def run_test(binary, helper, output):
    system = platform.system()
    require(system in ("Darwin", "Windows"), "Native macOS or Windows is required")
    output.mkdir(parents=True, exist_ok=False)
    receipt = {"platform": system, "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
               "status": "failed", "scope": "actual accessibility tree and action smoke only",
               "events": [], "fixture_unchanged": False}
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
        (root / "project" / "target").mkdir(parents=True)
        (root / "project" / "Cargo.toml").write_text("[package]\nname='fixture'\n", encoding="utf-8")
        (root / "project" / "target" / "artifact.bin").write_bytes(b"x" * 8192)
        for i in range(120):
            (root / f"small-{i:03}").write_bytes(b"x")
        before = manifest(root)
        env = dict(os.environ, GPUI_A11Y_ACTIVE="1", DISKLOOM_UI_TRACE_A11Y="1",
                   DISKLOOM_UI_SCENARIO="real-tree",
                   DISKLOOM_UI_REAL_SCAN_ROOT=str(root), DISKLOOM_UI_PAGE="overview")
        if system == "Darwin":
            env["DISKLOOM_UI_ACTIVATE_WINDOW"] = "1"
        with (output / "desktop.log").open("wb") as log:
            proc = subprocess.Popen([str(binary)], env=env, stdout=log, stderr=subprocess.STDOUT)
            try:
                def command(action, identifier=None):
                    require(proc.poll() is None, f"Desktop exited with {proc.returncode}")
                    if system == "Darwin":
                        cmd = [str(helper), action, str(proc.pid)]
                        if identifier is not None:
                            cmd.append(identifier)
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
                foreground_verified = False
                last_snapshot = {}
                def snapshot():
                    nonlocal last_snapshot
                    raw = command("list")
                    if raw is None:
                        return None
                    data = json.loads(raw)
                    require(data["pid"] == proc.pid, "Wrong process")
                    if system == "Darwin" and foreground_verified:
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
                    while time.monotonic() < deadline:
                        nodes = snapshot()
                        if nodes is not None and last_snapshot.get("focused_id") == identifier:
                            require_focused(last_snapshot, identifier)
                            receipt["events"].append({"native_focus_returned": identifier,
                                                      "focus_observation": last_snapshot.get("focus_observation")})
                            save()
                            return
                        time.sleep(0.2)
                    receipt["last_focus_observation"] = last_snapshot.get("focus_observation")
                    (output / "last-tree.json").write_text(
                        json.dumps(last_snapshot, ensure_ascii=False, indent=2), encoding="utf-8")
                    save()
                    raise RuntimeError(f"Native focus did not return to {identifier}: {last_snapshot.get('focused_id')!r}; "
                                       f"observation={last_snapshot.get('focus_observation')!r}")

                # Wait for the real fixture window before requesting its
                # activation. Never re-activate or retry a product action
                # to make a failed assertion pass.
                wait("overview-start-scan", "开始只读扫描", enabled=True)
                if system == "Darwin":
                    activation = json.loads(command("activate-window"))
                    receipt["window_activation"] = activation
                    save()
                    require_foreground(activation.get("after"), proc.pid)
                    foreground_verified = True
                    wait("overview-start-scan", "开始只读扫描", enabled=True)
                wait("usage-chart-unavailable", "选择目录并扫描后")
                invoke("overview-start-scan")
                wait("overview-start-scan", "重新只读扫描", enabled=True)
                invoke("nav-scan")
                wait("scan-phase", "扫描完成")
                invoke("nav-overview")
                # Assert the actual page transition independently of the
                # platform-specific chart contents before further actions.
                wait("overview-start-scan", "重新只读扫描", enabled=True)
                wait("scan-phase", absent=True)
                if system == "Darwin":
                    wait("usage-row-0-0", "project；目录")
                    invoke("usage-row-0-0")
                    wait("usage-crumb-1", "project")
                    wait("usage-row-0-0", "target；目录")
                    invoke("usage-row-0-0")
                    wait("usage-crumb-2", "target")
                    wait("usage-candidate-detail")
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
                    invoke("usage-close-group")
                    wait("usage-close-group", absent=True)
                    wait("usage-row-0-0", "project；目录")
                else:
                    wait("usage-chart-unavailable", "本次没有可用的目录树快照")
                    wait("usage-row-0-0", absent=True)
                invoke("nav-findings")
                wait("overview-start-scan", absent=True)
                wait("finding-detail-0", "target", enabled=True)
                invoke("finding-detail-0")
                wait("finding-detail-sheet", "发现项详情")
                wait("sheet-copy-path", enabled=True)
                invoke("close-finding-detail")
                wait("finding-detail-sheet", absent=True)
                wait_focus("finding-detail-0")
                # Exercise native filter and preview actions on the actual
                # scanned report, not merely inspect their labels.
                invoke("filter-confidence")
                wait("filter-confidence", "高")
                invoke("reset-findings-filter")
                wait("filter-confidence", "全部")
                invoke("finding-preview-0")
                wait("finding-preview-0", "移出预览")
                invoke("nav-cleanup")
                wait("cleanup-item-0", "移出预览", enabled=True)
                wait("execute-cleanup", enabled=False)
                invoke("clear-cleanup-selection")
                wait("cleanup-item-0", "加入预览", enabled=True)
                invoke("nav-activity")
                invoke("activity-filter-scan")
                wait("activity-count")
                invoke("nav-settings")
                wait("settings-hidden-policy", "包含隐藏目录")
                invoke("settings-exclude-hidden")
                wait("settings-hidden-policy", "排除隐藏子目录")
                invoke("settings-include-hidden")
                wait("settings-hidden-policy", "包含隐藏目录")
                wait("settings-save", enabled=False)
                invoke("nav-overview")
                wait("overview-start-scan", "重新只读扫描", enabled=True)
                receipt["page_navigation_verified"] = True
                receipt["detail_focus_return_verified"] = True
                require(manifest(root) == before, "Scan fixture mutated")
                receipt["fixture_unchanged"] = True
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

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=pathlib.Path)
    parser.add_argument("--helper", required=True, type=pathlib.Path)
    parser.add_argument("--output", required=True, type=pathlib.Path)
    args = parser.parse_args()
    run_test(args.binary.resolve(strict=True), args.helper.resolve(strict=True), args.output.resolve())
