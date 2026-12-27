#!/usr/bin/env python3
"""在独立 macOS 应用包中验收菜单栏、后台扫描及可选登录注册。"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import signal
import subprocess
import time
import uuid


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def run(args, **kwargs):
    result = subprocess.run([str(arg) for arg in args], capture_output=True, text=True, timeout=30, **kwargs)
    require(result.returncode == 0, f"原生命令失败 {result.returncode} {result.stderr.strip()[:600]}")
    return result.stdout.strip()


def manifest(root):
    """记录测试目录的文件内容和结构，不跟随链接。"""
    result = {}
    for path in sorted(root.rglob("*")):
        require(not path.is_symlink(), "测试目录中出现链接")
        result[str(path.relative_to(root))] = (
            "directory" if path.is_dir() else hashlib.sha256(path.read_bytes()).hexdigest())
    return result


def prepare_bundle(binary, root, identifier):
    app = root / "Volsift.app"
    contents = app / "Contents"
    executable = contents / "MacOS" / "Volsift"
    executable.parent.mkdir(parents=True)
    executable.write_bytes(binary.read_bytes())
    executable.chmod(0o755)
    # 使用仓库生成的包信息和图标，测试包采用独立系统标识。
    repo = Path(__file__).resolve().parents[3]
    plist = contents / "Info.plist"
    run(["python3", repo / "packaging/macos/write-info-plist.py", plist, "0.1.1"])
    values = plistlib.loads(plist.read_bytes())
    values["CFBundleIdentifier"] = "io.github.bruceblink.volsift.qa." + identifier
    values["CFBundleDisplayName"] = "Volsift QA"
    plist.write_bytes(plistlib.dumps(values))
    run(["/bin/bash", repo / "packaging/macos/build-app-icon.sh", app])
    run(["/usr/bin/codesign", "--force", "--deep", "--sign", "-", app])
    run(["/usr/bin/codesign", "--verify", "--deep", "--strict", app])
    return app


class NativeSession:
    """只操作指定临时应用包产生的进程。"""

    def __init__(self, helper, app):
        self.helper = helper
        self.app = app
        self.pid = None
        self.status_env = {}

    def find(self):
        value = run([self.helper, "find", self.app])
        return int(value) if value else None

    def call(self, action, *args):
        require(self.pid is not None and self.find() == self.pid, "测试进程身份变化")
        return run([self.helper, action, self.pid, self.app, *args], env={**os.environ, **self.status_env})

    def bind_status(self, log):
        pattern = re.compile(r"VOLSIFT_NATIVE_STATUS visible=true button_window=true window_number=Some\((\d+)\) "
                             r"appkit_screen_rect=Some\((\[[^\]]+\])\) template=true "
                             r'label=Some\("Volsift"\) identifier=Some\("volsift-status-item"\)')
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            if log.exists():
                for line in log.read_text(errors="replace").splitlines():
                    match = pattern.fullmatch(line)
                    if match:
                        rect = json.loads(match.group(2))
                        require(len(rect) == 4 and 0 < rect[2] <= 100 and 0 < rect[3] <= 100,
                                "菜单栏按钮尺寸无效")
                        self.status_env = {"VOLSIFT_QA_STATUS_WINDOW": match.group(1),
                                           "VOLSIFT_QA_STATUS_RECT": json.dumps(rect)}
                        return
            time.sleep(0.2)
        raise RuntimeError("缺少原生菜单栏按钮记录")

    def inspect(self):
        return json.loads(self.call("inspect"))

    def wait(self, predicate, description, seconds=30):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            state = self.inspect()
            if predicate(state):
                return state
            time.sleep(0.25)
        raise RuntimeError(f"等待超时 {description}")

    def control(self, ident):
        require(self.call("window", ident) == "invoked", f"设置操作失败 {ident}")

    def menu(self, ident):
        result = json.loads(self.call("menu", ident))
        require(result["selected"] == ident, f"菜单操作失败 {ident}")
        return result

    def stop(self):
        # 清理时再次验证进程的包路径及标识。
        if self.pid is not None and self.find() == self.pid:
            os.kill(self.pid, signal.SIGTERM)
            deadline = time.monotonic() + 10
            while self.find() == self.pid and time.monotonic() < deadline:
                time.sleep(0.1)
            require(self.find() != self.pid, "测试进程未退出")


def controls(state):
    return {entry["id"]: entry for entry in state["window_controls"]}


def enabled_control(state, ident):
    return controls(state).get(ident, {}).get("enabled") is True


def menu_items(result):
    items = {entry["id"]: entry for entry in result["items"]}
    require(len(items) == len(result["items"]), "菜单控件标识重复")
    require(set(items) == {"volsift-show-window", "volsift-background-status", "volsift-toggle-background",
                           "volsift-show-results", "volsift-quit"}, "菜单控件不完整")
    return items


def wait_log(log, stage, offset=0, seconds=45):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        lines = []
        if log.exists():
            with log.open("rb") as stream:
                stream.seek(offset)
                lines = stream.read().decode("utf-8", errors="replace").splitlines()
        for line in lines:
            if line.startswith(f"P7_BACKGROUND_SCAN stage={stage} count="):
                return line
        time.sleep(0.25)
    raise RuntimeError(f"缺少后台扫描记录 {stage}")


def launch(session, root, fixture, login, background=True):
    environment = {
        "GPUI_A11Y_ACTIVE": "1", "DISKLOOM_UI_TRACE_A11Y": "1",
        "DISKLOOM_UI_SCENARIO": "real-tree", "DISKLOOM_UI_REAL_SCAN_ROOT": str(fixture),
        "DISKLOOM_UI_WINDOW_SIZE": "980x640", "DISKLOOM_UI_ACTIVATE_WINDOW": "1",
        "VOLSIFT_BACKGROUND_ACCEPTANCE": "1",
    }
    if background:
        environment["DISKLOOM_UI_BACKGROUND_SCAN"] = "1"
    if login:
        environment["VOLSIFT_QA_LOGIN_ROUNDTRIP"] = "1"
    args = ["/usr/bin/open", "-n"]
    for key, value in environment.items():
        args.extend(["--env", f"{key}={value}"])
    args.extend(["--stdout", str(root / "stdout.log"), "--stderr", str(root / "desktop.log"), session.app])
    run(args)
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        session.pid = session.find()
        if session.pid:
            session.bind_status(root / "desktop.log")
            return
        time.sleep(0.25)
    raise RuntimeError("未找到独立测试应用进程")


def test_lifecycle(session, root, receipt, dock=False, manual=False):
    initial = session.wait(lambda state: state["status_present"] and state["window_count"] == 1,
                           "菜单栏与窗口")
    receipt["initial"] = initial
    session.control("nav-settings")
    settings = session.wait(lambda state: "settings-background-status" in controls(state), "设置页")
    receipt["settings_before_close"] = settings
    try:
        receipt["window_capture"] = json.loads(session.call("capture"))
    except (RuntimeError, subprocess.SubprocessError) as exc:
        receipt["window_capture_error"] = str(exc)
    require(session.call("close") == "closed", "关闭窗口失败")
    receipt["hidden"] = session.wait(lambda state: state["status_present"] and state["hidden"], "收起到菜单栏")
    log = root / "desktop.log"
    offset = log.stat().st_size
    receipt["hidden_log_offset"] = offset
    receipt["started"] = wait_log(log, "started", offset)
    receipt["completed"] = wait_log(log, "completed", offset)
    receipt["notification_requested"] = wait_log(log, "notification_requested", offset)
    receipt["hidden_after_scan"] = session.inspect()
    require(receipt["hidden_after_scan"]["hidden"] and receipt["hidden_after_scan"]["status_present"],
            "后台扫描期间窗口未保持收起")
    count = int(receipt["completed"].rsplit("count=", 1)[1])
    require(count > 0 and receipt["notification_requested"].endswith(f"count={count}"),
            "缺少正数候选与提醒记录")
    if manual:
        return
    if dock:
        require(session.call("dock-reopen") == "requested", "Dock 恢复请求失败")
        receipt["reopen_route"] = "Dock"
    else:
        receipt["show_window_menu"] = session.menu("volsift-show-window")
    restored = session.wait(lambda state: not state["hidden"] and state["window_count"] == 1 and
                            "settings-background-status" in controls(state), "恢复原设置页")
    require(restored["pid"] == initial["pid"], "恢复后进程变化")
    receipt["restored"] = restored


def test_login(session, receipt):
    """只在显式启用测试时注册唯一临时包，始终尝试注销。"""
    before = session.inspect()
    require(enabled_control(before, "settings-login-enable"), "测试登录开关不可用")
    receipt["login_before"] = before
    require("未开启" in " ".join(controls(before).get("settings-login-status", {}).get("labels", [])),
            "独立测试包初始登录状态不是未开启")
    try:
        session.control("settings-login-enable")
        enabled = session.wait(lambda state: enabled_control(state, "settings-login-disable") and
                               any(label in " ".join(controls(state).get("settings-login-status", {}).get("labels", []))
                                   for label in ("已开启", "等待系统批准")), "登录注册状态")
        receipt["login_enabled"] = enabled
    finally:
        # 注册操作可能已成功，即使 AX 更新稍晚也必须等待注销入口。
        state = session.wait(lambda current: enabled_control(current, "settings-login-disable") or
                             "未开启" in " ".join(controls(current).get("settings-login-status", {}).get("labels", [])),
                             "确认登录项状态")
        if enabled_control(state, "settings-login-disable"):
            session.control("settings-login-disable")
            receipt["login_disabled"] = session.wait(
                lambda current: enabled_control(current, "settings-login-enable") and
                "未开启" in " ".join(controls(current).get("settings-login-status", {}).get("labels", [])),
                "登录注销状态")
        else:
            receipt["login_cleanup_state"] = state
            require("未开启" in " ".join(controls(state).get("settings-login-status", {}).get("labels", [])),
                    "无法确认测试登录项已注销，请保留测试包")


def test_background(session, root, receipt):
    receipt["pause_menu"] = session.menu("volsift-toggle-background")
    pause = menu_items(receipt["pause_menu"])
    require(pause["volsift-toggle-background"]["enabled"] and pause["volsift-show-results"]["enabled"]
            and "暂停" in pause["volsift-toggle-background"]["title"], "暂停菜单状态错误")
    receipt["results_menu"] = session.menu("volsift-show-results")
    paused = menu_items(receipt["results_menu"])
    require("恢复" in paused["volsift-toggle-background"]["title"], "暂停状态未生效")
    receipt["results"] = session.wait(lambda state: "findings-list" in controls(state), "扫描结果")
    receipt["resume_menu"] = session.menu("volsift-toggle-background")
    resume = menu_items(receipt["resume_menu"])
    require(resume["volsift-toggle-background"]["enabled"] and
            "恢复" in resume["volsift-toggle-background"]["title"], "恢复菜单状态错误")


def manual_menu(session, root, receipt):
    """等待测试者通过菜单栏操作，逐项记录真实应用状态。"""
    print(f"测试包 {session.app} 已收起。请在菜单栏选择“查看扫描结果”。", flush=True)
    receipt["manual_results"] = session.wait(lambda state: not state["hidden"] and state["active"] and
        "findings-list" in controls(state), "手动查看结果", seconds=300)
    print("已打开发现项。请在菜单栏选择“暂停后台扫描”。", flush=True)
    log = root / "desktop.log"
    deadline = time.monotonic() + 300
    last_count = log.read_text(errors="replace").count("P7_BACKGROUND_SCAN stage=started")
    quiet_since = time.monotonic()
    while time.monotonic() < deadline:
        require(session.find() == session.pid, "测试进程已退出")
        count = log.read_text(errors="replace").count("P7_BACKGROUND_SCAN stage=started")
        if count != last_count:
            last_count = count
            quiet_since = time.monotonic()
        if time.monotonic() - quiet_since >= 8:
            state = session.inspect()
            labels = controls(state).get("settings-background-status", {}).get("labels", [])
            receipt["manual_pause"] = dict(state=state, quiet_seconds=time.monotonic() - quiet_since,
                                           started_count=count, log_bytes=log.stat().st_size,
                                           explicit_label=any("已暂停" in s for s in labels))
            break
        time.sleep(0.5)
    else:
        raise RuntimeError("等待后台扫描暂停超时")
    offset = log.stat().st_size
    print("已暂停。请在菜单栏选择“恢复后台扫描”。", flush=True)
    receipt["manual_resume_scan"] = wait_log(log, "started", offset, seconds=300)
    print("已观察到恢复后的扫描。请在菜单栏选择“退出 Volsift”。", flush=True)
    deadline = time.monotonic() + 300
    while session.find() == session.pid and time.monotonic() < deadline:
        time.sleep(0.25)
    require(session.find() is None, "等待手动退出超时")
    receipt["manual_quit"] = True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True, help="ui-acceptance 构建的桌面二进制")
    parser.add_argument("--helper", type=Path, required=True, help="native-background-macos.swift 编译产物")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--login-roundtrip", action="store_true", help="完整测试并对独立测试包注册、注销登录项")
    modes.add_argument("--login-only", action="store_true", help="只测试独立包的登录项注册和注销")
    modes.add_argument("--dock-lifecycle", action="store_true", help="测试 Dock 恢复和系统退出路径")
    modes.add_argument("--manual-menu", action="store_true", help="等待手动操作本次测试包的菜单栏")
    args = parser.parse_args()
    require(platform.system() == "Darwin", "仅支持 macOS")
    require(run([args.helper.resolve(), "trust-check"]) == "trusted", "辅助功能权限不可用")
    identifier = str(uuid.uuid4())
    root = Path("/private/tmp") / f"volsift-background-qa-{identifier}"
    root.mkdir(mode=0o700)
    fixture = root / "scan-fixture"
    (fixture / "project" / "target").mkdir(parents=True)
    (fixture / "project" / "Cargo.toml").write_text("[package]\nname='fixture'\n")
    (fixture / "project" / "target" / "artifact.bin").write_bytes(b"x" * 8192)
    before = manifest(fixture)
    app = prepare_bundle(args.binary.resolve(), root, identifier)
    session = NativeSession(args.helper.resolve(), app)
    receipt = dict(status="failed", binary_sha256=hashlib.sha256(args.binary.read_bytes()).hexdigest(),
                   bundle_id=f"io.github.bruceblink.volsift.qa.{identifier}")
    try:
        login = args.login_roundtrip or args.login_only
        launch(session, root, fixture, login, background=not args.login_only)
        receipt["pid"] = session.pid
        session.wait(lambda state: state["window_count"] == 1 and enabled_control(state, "nav-settings"), "主窗口")
        if args.login_only:
            session.control("nav-settings")
            session.wait(lambda state: "settings-login-status" in controls(state), "登录状态")
            test_login(session, receipt)
            require(session.call("quit-app") == "requested", "退出请求失败")
        else:
            test_lifecycle(session, root, receipt, dock=args.dock_lifecycle, manual=args.manual_menu)
            if args.dock_lifecycle:
                require(session.call("quit-app") == "requested", "退出请求失败")
            elif args.manual_menu:
                manual_menu(session, root, receipt)
            else:
                if args.login_roundtrip:
                    test_login(session, receipt)
                test_background(session, root, receipt)
                session.menu("volsift-quit")
        deadline = time.monotonic() + 15
        while session.find() == session.pid and time.monotonic() < deadline:
            time.sleep(0.2)
        require(session.find() is None, "退出后测试进程仍在运行")
        receipt["status"] = "passed"
        receipt["scope"] = ("login" if args.login_only else "dock_lifecycle" if args.dock_lifecycle
                            else "manual_menu" if args.manual_menu else "menu_lifecycle_and_scan")
    except Exception as exc:
        receipt["error"] = str(exc)
        raise
    finally:
        session.stop()
        receipt["fixture_unchanged"] = manifest(fixture) == before
        if not receipt["fixture_unchanged"]:
            receipt["status"] = "failed"
        (root / "receipt.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n")
        print(f"验收记录 {root / 'receipt.json'}", flush=True)
    require(receipt["status"] == "passed", "测试目录内容发生变化")


if __name__ == "__main__":
    main()
