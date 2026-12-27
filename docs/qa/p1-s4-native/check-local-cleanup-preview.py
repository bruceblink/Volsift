#!/usr/bin/env python3
"""在已有辅助功能权限的 macOS 上验收独立临时清理预览。"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import time

from macos_cleanup_preview import preview_probe_passed, run_cleanup_preview_probe
from macos_reachability import require

spec = importlib.util.spec_from_file_location(
    "native_window_qa", Path(__file__).with_name("check-native-window-a11y.py"))
native = importlib.util.module_from_spec(spec)
spec.loader.exec_module(native)


class NativeWindow:
    """只操作本次启动的前台测试进程。"""

    def __init__(self, process, helper, log):
        self.process = process
        self.helper = helper
        self.log = log
        self.unavailable_observations = 0
        self.failure_observation = None

    def observe_failure(self):
        """仅读取测试进程，记录前台归属布尔值。"""
        result = subprocess.run([str(self.helper), "reachability-list", str(self.process.pid)],
                                capture_output=True, text=True, timeout=15)
        if result.returncode:
            return dict(accessibility_available=False, returncode=result.returncode)
        state = json.loads(result.stdout).get("window_state", {})
        return dict(accessibility_available=True, application_active=state.get("application_active"),
                    window_focused=state.get("window_focused"),
                    frontmost_is_test_process=state.get("frontmost_pid") == self.process.pid)

    def command(self, action, ident=None):
        require(self.process.poll() is None, "测试窗口已退出")
        args = [str(self.helper), action, str(self.process.pid)]
        if ident is not None:
            args.append(ident)
        result = subprocess.run(args, capture_output=True, text=True, timeout=15)
        if action == "reachability-list" and (
                result.returncode == 3 or result.stderr.strip() == "Expected exactly one accessible test window"):
            self.unavailable_observations += 1
            return None
        if result.returncode:
            self.failure_observation = self.observe_failure()
        require(result.returncode == 0, f"原生操作失败 {action} {result.stderr.strip()}")
        return result.stdout.strip()

    def wait(self, ident, label=None):
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            raw = self.command("reachability-list")
            if raw:
                data = json.loads(raw)
                match = [n for n in data["nodes"] if n.get("id") == ident]
                require(len(match) <= 1, f"重复控件 {ident}")
                if match and match[0]["enabled"] and (label is None or label in str(match[0]["labels"])):
                    return data
            time.sleep(.2)
        raise RuntimeError(f"等待控件超时 {ident}")

    def invoke(self, ident):
        self.wait(ident)
        require(self.command("invoke", ident) == "invoked", f"操作失败 {ident}")

    def viewport(self, percent, scale=None):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            view = native.observed_viewport(self.log)
            try:
                native.validate_viewport(view, (980, 640), percent, scale)
                return view
            except RuntimeError:
                time.sleep(.2)
        raise RuntimeError(f"实际视口未达到 {percent}%")

    def setup(self, percent, receipt):
        self.wait("overview-start-scan", "开始只读扫描")
        initial = self.viewport(100)
        activation = json.loads(self.command("activate-window"))
        native.require_foreground(activation["after"], self.process.pid)
        receipt["activation"] = activation
        require(self.command("invoke", "overview-start-scan") == "invoked", "启动只读扫描失败")
        self.wait("overview-start-scan", "重新只读扫描")
        if percent == 200:
            self.invoke("nav-settings")
            self.wait("settings-text-scale", "文字大小 100%")
            receipt["scale_transitions"] = [initial]
            for scale in (125, 150, 175, 200):
                self.invoke(f"settings-text-scale-{scale}")
                self.wait("settings-text-scale", f"文字大小 {scale}%")
                receipt["scale_transitions"].append(self.viewport(scale, initial["scale_factor"]))
            self.invoke("nav-overview")
            self.wait("overview-start-scan", "重新只读扫描")
        receipt["viewport"] = self.viewport(percent, initial["scale_factor"])
        self.invoke("nav-findings")
        data = self.wait("findings-list", "发现项列表")
        primary = native.finding_id(data["nodes"], "project/target")
        index = primary.rsplit("-", 1)[1]
        self.invoke(f"finding-preview-{index}")
        self.wait(f"finding-preview-{index}", "移出预览")
        self.invoke("nav-cleanup")
        self.wait(f"cleanup-item-{index}", "移出预览")
        receipt["selected_index"] = index

    def review_roundtrip(self, receipt):
        self.invoke("begin-cleanup-review")
        self.wait("cancel-cleanup-review")
        self.invoke("cancel-cleanup-review")
        self.wait("cleanup-show-all")
        self.wait(f"cleanup-item-{receipt['selected_index']}", "移出预览")
        receipt["review_cancelled_with_selection_preserved"] = True

    def capture(self, helper, output):
        """仅在现有权限允许时截取本次前台窗口。"""
        env = dict(os.environ, VOLSIFT_LOCAL_CAPTURE_PID=str(self.process.pid))
        try:
            result = subprocess.run([str(helper), "capture", str(self.process.pid), str(output), "nav-cleanup"],
                                    capture_output=True, text=True, timeout=20, env=env)
            observation = dict(returncode=result.returncode, stdout=result.stdout.strip(), stderr=result.stderr.strip())
            if result.returncode == 0:
                observation["sha256"] = hashlib.sha256(output.read_bytes()).hexdigest()
            return observation
        except subprocess.TimeoutExpired:
            return dict(error="原生窗口截图超时")


def create_fixture(root):
    (root / "project" / "target").mkdir(parents=True)
    (root / "project" / "Cargo.toml").write_text("[package]\nname='fixture'\n", encoding="utf-8")
    (root / "project" / "target" / "artifact.bin").write_bytes(b"x" * 8192)
    second = root / "project" / "z-secondary"
    (second / "target").mkdir(parents=True)
    (second / "Cargo.toml").write_text("[package]\nname='secondary'\n", encoding="utf-8")
    (second / "target" / "artifact.bin").write_bytes(b"y" * 1024)


def run_case(binary, helper, output, percent, capture_helper=None):
    output.mkdir()
    receipt = dict(status="failed", requested_text_scale=percent, platform=platform.platform(),
                   binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                   helper_sha256=hashlib.sha256(helper.read_bytes()).hexdigest(),
                   repository_head_at_run=subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip())

    def save():
        (output / "receipt.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    trust = subprocess.run([str(helper), "trust-check"], capture_output=True, text=True, timeout=15)
    receipt["accessibility_trusted"] = trust.returncode == 0 and trust.stdout.strip() == "trusted"
    save()
    require(receipt["accessibility_trusted"], "已有辅助功能权限不可用")
    with tempfile.TemporaryDirectory(prefix="volsift-cleanup-preview-") as temp:
        root = Path(temp).resolve()
        create_fixture(root)
        before = native.manifest(root)
        env = dict(os.environ, GPUI_A11Y_ACTIVE="1", DISKLOOM_UI_TRACE_A11Y="1",
                   DISKLOOM_UI_SCENARIO="real-tree", DISKLOOM_UI_REAL_SCAN_ROOT=str(root),
                   DISKLOOM_UI_PAGE="overview", DISKLOOM_UI_WINDOW_SIZE="980x640",
                   DISKLOOM_UI_ACTIVATE_WINDOW="1")
        env.pop("DISKLOOM_UI_VOLUME_FIXTURE", None)
        with (output / "desktop.log").open("wb") as log:
            process = subprocess.Popen([str(binary)], env=env, stdout=log, stderr=subprocess.STDOUT)
            receipt["pid"] = process.pid
            try:
                window = NativeWindow(process, helper, output / "desktop.log")
                window.setup(percent, receipt)
                probe = receipt["cleanup_preview_reachability"] = {}
                run_cleanup_preview_probe(window.command, process.pid, percent, probe, save)
                require(preview_probe_passed(probe, process.pid, percent), "预览收据未通过")
                window.review_roundtrip(receipt)
                receipt["final_viewport"] = window.viewport(percent, receipt["viewport"]["scale_factor"])
                if capture_helper:
                    receipt["capture"] = window.capture(capture_helper, output / "preview.png")
                receipt["status"] = "passed"
            except Exception as exc:
                receipt["error"] = str(exc)
                if capture_helper and "cleanup_preview_reachability" in receipt:
                    receipt["failure_capture"] = window.capture(capture_helper, output / "failed-preview.png")
                raise
            finally:
                if "window" in locals():
                    receipt["unavailable_observations"] = window.unavailable_observations
                    receipt["failure_observation"] = window.failure_observation
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=10)
                receipt["exit_code"] = process.returncode
                receipt["fixture_unchanged"] = native.manifest(root) == before
                if not receipt["fixture_unchanged"] or process.poll() is None:
                    receipt["status"] = "failed"
                save()
    require(receipt["status"] == "passed", "本机预览验收失败")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--helper", type=Path, required=True)
    parser.add_argument("--capture-helper", type=Path, help="可选的本机受限原生窗口截图工具")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--scale", type=int, choices=(100, 200), required=True)
    args = parser.parse_args()
    require(platform.system() == "Darwin", "仅支持本机 macOS")
    require(not args.output.exists(), "输出目录必须不存在")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    capture = args.capture_helper.resolve() if args.capture_helper else None
    run_case(args.binary.resolve(), args.helper.resolve(), args.output.resolve(), args.scale, capture)
    print(f"{args.scale}% 清理预览验收通过", flush=True)


if __name__ == "__main__":
    main()
