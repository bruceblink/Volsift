#!/usr/bin/env python3
"""Capture the real Linux X11 Release fixture window at the P7 layout sizes.

Synthetic report contents are explicitly identified as such. Existing real
scanner and P4/P5/P6 native tests remain independent. This is evidence
collection, not an automated visual similarity or accessibility assertion.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from x11_window import visible_product_windows

SIZES = ((1320, 850), (1160, 735), (980, 640))
PAGES = (
    ("overview-empty", "overview", "empty"),
    ("overview-tree", "overview", "tree-results"),
    ("scan", "scan", "partial"),
    ("findings", "findings", "results"),
    ("cleanup", "cleanup", "results"),
    ("activity", "activity", "warnings"),
    ("settings", "settings", "empty"),
)


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def run(args, env, **kwargs):
    return subprocess.run(args, env=env, timeout=15, check=True, **kwargs)


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


def find_window(proc, env):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        require(proc.poll() is None, f"Desktop exited with {proc.returncode}")
        windows = visible_product_windows(proc.pid, env)
        require(len(windows) <= 1, "Ambiguous product window")
        if windows:
            return windows[0]
        time.sleep(0.2)
    raise RuntimeError("No owned visible Volsift window")


def capture(binary, output):
    output.mkdir(parents=True, exist_ok=False)
    receipt = {
        "status": "failed",
        "platform": "Linux X11",
        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "scope": "actual native windows with explicit synthetic report fixtures; visual review still required",
        "captures": [],
    }
    def save():
        (output / "receipt.json").write_text(
            json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    save()
    with tempfile.TemporaryDirectory(prefix="volsift-p7-pages-") as temporary:
        profile = Path(temporary)
        env = dict(os.environ)
        env.pop("WAYLAND_DISPLAY", None)
        for key in list(env):
            if key.startswith("DISKLOOM_UI_"):
                env.pop(key)
        for name in ("home", "config", "cache", "data", "runtime"):
            (profile / name).mkdir(mode=0o700)
        env.update(HOME=str(profile / "home"), XDG_CONFIG_HOME=str(profile / "config"),
                   XDG_CACHE_HOME=str(profile / "cache"), XDG_DATA_HOME=str(profile / "data"),
                   XDG_RUNTIME_DIR=str(profile / "runtime"), LIBGL_ALWAYS_SOFTWARE="1",
                   VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.json")
        require(env.get("DISPLAY"), "An isolated X11 display is required")
        with (output / "openbox.log").open("wb") as wm_log:
            wm = subprocess.Popen(["openbox"], env=env, stdout=wm_log, stderr=subprocess.STDOUT)
            try:
                time.sleep(1)
                require(wm.poll() is None, "Private window manager exited")
                for name, page, scenario in PAGES:
                    e = dict(env, DISKLOOM_UI_SCENARIO=scenario, DISKLOOM_UI_PAGE=page)
                    with (output / f"{name}.log").open("wb") as log:
                        proc = subprocess.Popen([str(binary)], env=e, stdout=log, stderr=subprocess.STDOUT)
                        try:
                            window = find_window(proc, env)
                            run(["xdotool", "windowmove", window, "15", "35"], env)
                            run(["xdotool", "windowactivate", "--sync", window], env)
                            for width, height in SIZES:
                                require(visible_product_windows(proc.pid, env) == [window],
                                        "Product window changed during capture")
                                run(["xdotool", "windowsize", "--sync", window, str(width), str(height)], env)
                                run(["xdotool", "mousemove", "--window", window, str(width-12), "12"], env)
                                path = output / f"{name}-{width}x{height}.jpg"
                                for _ in range(6):
                                    time.sleep(0.5)
                                    run(["import", "-window", window, "-quality", "88", str(path)], env)
                                    fields = run(["identify", "-format", "%wx%h %[fx:mean] %k", str(path)],
                                                 env, capture_output=True, text=True).stdout.split()
                                    if len(fields) == 3 and fields[0] == f"{width}x{height}" and float(fields[1]) > 0.03 and int(fields[2]) > 100:
                                        break
                                else:
                                    raise RuntimeError(f"Invalid or blank native capture: {path.name}")
                                receipt["captures"].append({
                                    "file": path.name, "page": page, "scenario": scenario,
                                    "size": fields[0], "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
                                })
                                save()
                        finally:
                            stop(proc)
                require(len(receipt["captures"]) == len(PAGES) * len(SIZES), "Missing page/size capture")
                receipt["status"] = "passed"
            except Exception as error:
                receipt["error"] = str(error)
                raise
            finally:
                stop(wm)
                save()
    print(json.dumps(receipt, ensure_ascii=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    capture(args.binary.resolve(strict=True), args.output.resolve())
