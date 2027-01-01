#!/usr/bin/env python3
"""Real default Volsift window: native pickers, separate consent, quarantine,
persistent receipts, V1/V2 restore and rescans. Only disposable fixture data.
No app-side injection, fake responses, permission grant or synthetic write mode.
"""
import argparse
import hashlib
import json
import os
import pathlib
import re
import subprocess
import tempfile
import time
import uuid

from pathlib import Path

def require(value, message):
    if not value:
        raise RuntimeError(message)

def require_summary_only(nodes):
    scope = [node for node in nodes if node["id"] == "artifact-measure-scope"]
    require(len(scope) == 1 and scope[0]["enabled"], "Missing active summary rescan")
    forbidden = {"begin-cleanup-review", "confirm-cleanup-review", "execute-cleanup"}
    require(not any(node["id"] in forbidden or node["id"].startswith("cleanup-item-")
                    for node in nodes), "Quick scan exposed cleanup actions")

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def contents(root):
    result = {}
    for p in sorted(root.rglob("*")):
        key = str(p.relative_to(root))
        require(not p.is_symlink(), f"Unexpected fixture symlink: {key}")
        if p.is_dir():
            result[key] = "directory"
        elif p.is_file():
            result[key] = digest(p)
        else:
            raise RuntimeError(f"Unexpected fixture object: {key}")
    return result

def records(path):
    result = []
    raw = path.read_bytes()
    require(raw.endswith(b"\n"), f"Truncated receipt {path.name}")
    for line in raw.splitlines():
        checksum, payload = line.split(b" ", 1)
        require(hashlib.sha256(payload).hexdigest().encode() == checksum,
                f"Receipt frame checksum mismatch: {path.name}")
        result.append(json.loads(payload))
    require(result, f"Empty receipt {path.name}")
    return result

def run(binary, helper, picker, output, system_trash=False):
    if system_trash:
        require(os.environ.get("GITHUB_ACTIONS") == "true"
                and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
                and os.environ.get("RUNNER_OS") == "macOS",
                "Actual system Trash fixture requires a disposable GitHub-hosted macOS runner")
    output.mkdir(parents=True, exist_ok=False)
    receipt = {"status": "failed", "binary_sha256": digest(binary),
               "scope": "actual default macOS window and native picker, private test fixture only",
               "events": [], "system_trash": system_trash}
    def save():
        (output / "receipt.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding="utf-8")
    def event(kind, **kwargs):
        receipt["events"].append({"kind": kind, **kwargs})
        save()
    save()
    trust = subprocess.run([str(helper), "trust-check"], capture_output=True, text=True, timeout=15)
    receipt["accessibility_preflight"] = {"returncode": trust.returncode, "stdout": trust.stdout, "stderr": trust.stderr}
    save()
    require(trust.returncode == 0 and trust.stdout.strip() == "trusted", "Existing Accessibility trust required")
    with tempfile.TemporaryDirectory(prefix="volsift-native-cleanup-") as temp:
        root = Path(temp).resolve()
        home, source, quarantine = (root / name for name in ("home", "source", "quarantine"))
        for p in (home, source, quarantine):
            p.mkdir(mode=0o700)
        for name, data in [("project-a", b"alpha" * 300), ("project-b", b"beta" * 400)]:
            project = source / name
            (project / "target").mkdir(parents=True)
            (project / "Cargo.toml").write_text("[package]\nname='fixture'\n", encoding="utf-8")
            (project / "target" / "artifact").write_bytes(data)
        before = contents(source)
        expected_final = before
        objects = {str(p.relative_to(source)): p.stat().st_ino for p in source.glob("*/target")}
        store = home / ".volsift-cleanup-v1"
        env = dict(os.environ)
        for key in list(env):
            if key.startswith("DISKLOOM_UI_"):
                env.pop(key)
        env.update(HOME=str(home), GPUI_A11Y_ACTIVE="1")
        with (output / "desktop.log").open("wb") as log:
            proc = subprocess.Popen([str(binary)], env=env, stdout=log, stderr=subprocess.STDOUT)
            try:
                def command(action, identifier=None, allow_missing=False):
                    require(proc.poll() is None, f"Desktop exited: {proc.returncode}")
                    args = [str(helper), action, str(proc.pid)]
                    if identifier is not None:
                        args.append(identifier)
                    r = subprocess.run(args, capture_output=True, text=True, timeout=20)
                    if allow_missing and (r.returncode == 3 or
                            (r.returncode == 2 and "Expected exactly one accessible test window" in r.stderr)):
                        # Native panels can be closing. Accept no UI state
                        # until exactly one actual product window is visible.
                        return None
                    require(r.returncode == 0, f"Native helper {action} failed: {r.stderr.strip()}")
                    return r.stdout.strip()
                focused = False
                def snapshot():
                    raw = command("list", allow_missing=True)
                    if raw is None:
                        return []
                    data = json.loads(raw)
                    require(data["pid"] == proc.pid, "Wrong application PID")
                    if focused:
                        state = data["window_state"]
                        if not (state["frontmost_pid"] == proc.pid and state["application_active"]
                                and state["window_focused"]):
                            return []
                    return data["nodes"]
                def wait(identifier, label=None, enabled=None):
                    deadline = time.monotonic() + 40
                    nodes = []
                    while time.monotonic() < deadline:
                        nodes = snapshot()
                        matching = [node for node in nodes if node["id"] == identifier]
                        require(len(matching) <= 1, f"Duplicate action ID: {identifier}")
                        if matching:
                            node = matching[0]
                            if (label is None or any(label in s for s in node["labels"])) and (
                                    enabled is None or node["enabled"] == enabled):
                                return node
                        time.sleep(0.15)
                    (output / "last-tree.json").write_text(json.dumps(nodes, ensure_ascii=False, indent=2), encoding="utf-8")
                    raise RuntimeError(f"Expected actual accessibility state: {identifier} {label} enabled={enabled}")
                def invoke(identifier, label=None):
                    wait(identifier, label, True)
                    require(command("invoke", identifier) == "invoked", f"Missing native action receipt: {identifier}")
                    event("invoked", id=identifier)
                def select(path, prompt):
                    require(path.is_relative_to(root) and path.is_dir(), "Selection outside fixture")
                    result = subprocess.run([str(picker), str(proc.pid), str(path), prompt, str(root)],
                                            capture_output=True, text=True, timeout=80)
                    event("native_picker", prompt=prompt, path=str(path), returncode=result.returncode,
                          stderr=result.stderr.strip(), stdout=result.stdout.strip())
                    require(result.returncode == 0 and result.stdout.strip() == "selected",
                            f"Native picker failed ({result.returncode}): {result.stderr.strip()}")
                def cleanup_ready():
                    invoke("nav-cleanup")
                    wait("cleanup-item-0", "加入预览", True)
                    wait("cleanup-item-1", "加入预览", True)
                def reviewed_selection():
                    for i in range(2):
                        invoke(f"cleanup-item-{i}", "加入预览")
                        wait(f"cleanup-item-{i}", "移出预览", True)
                    invoke("begin-cleanup-review")
                    invoke("confirm-cleanup-review")
                    wait("execute-cleanup", enabled=True)
                    require(contents(source) == before, "Plan review changed source files")
                def dual_picker(recovery=False):
                    select(source, f"重新选择原扫描目录：{source}")
                    title = "选择独立的同卷隔离目录"
                    select(quarantine, f"{title}：{quarantine}" if recovery else title)
                def confirm(label):
                    wait("approve-direct-cleanup", label, True)
                    nodes = snapshot()
                    lines = [s for node in nodes if node["id"].startswith("direct-confirmation-line-")
                             for s in node["labels"]]
                    require(any(str(source) in s for s in lines) and any(str(quarantine) in s for s in lines),
                            "Actual confirmation does not display both fixture roots")
                    event("visible_confirmation", label=label, lines=lines)
                    return lines
                def rescan():
                    invoke("rescan-after-cleanup")
                    invoke("nav-scan")
                    wait("scan-phase", "扫描完成")
                    invoke("nav-cleanup")
                def review():
                    invoke("review-direct-recovery")
                    dual_picker(True)
                    confirm("确认位置复核")
                    invoke("approve-direct-cleanup", "确认位置复核")

                wait("overview-choose-directory", enabled=True)
                activation = json.loads(command("activate-window"))
                receipt["window_activation"] = activation
                require(activation["after"]["frontmost_pid"] == proc.pid and activation["after"]["window_focused"],
                        "Could not focus default application")
                focused = True
                invoke("nav-cleanup")
                wait("direct-store-path", str(store))
                require(not store.exists(), "Reading UI unexpectedly initialized history")
                invoke("nav-overview")
                invoke("overview-choose-directory")
                select(source, "选择扫描目录")
                wait("overview-choose-directory", str(source), True)
                invoke("overview-start-scan")
                wait("overview-start-scan", "重新只读扫描", True)
                cleanup_ready()
                if not system_trash:
                    # A quick report must invalidate the earlier selection. A full
                    # rescan may restore the rows, never the previous consent.
                    invoke("cleanup-item-0", "加入预览")
                    wait("cleanup-item-0", "移出预览", True)
                    invoke("nav-overview")
                    invoke("overview-quick-scan")
                    wait("overview-start-scan", enabled=True)
                    invoke("nav-cleanup")
                    wait("artifact-measure-scope", enabled=True)
                    require_summary_only(snapshot())
                    event("summary_cleanup_unavailable")
                    invoke("artifact-measure-scope")
                    wait("cleanup-item-0", "加入预览", True)
                    wait("cleanup-item-1", "加入预览", True)
                    wait("begin-cleanup-review", enabled=False)
                    require(contents(source) == before, "Read-only rescans modified the fixture")
                    event("full_rescan_requires_reselection")
                if system_trash:
                    def prepare_trash():
                        invoke("cleanup-destination-0", "系统回收站")
                        invoke("cleanup-item-0", "加入预览")
                        wait("cleanup-item-0", "移出预览", True)
                        invoke("begin-cleanup-review")
                        invoke("confirm-cleanup-review")
                        wait("execute-cleanup", "准备移入回收站", True)
                        require(contents(source) == before, "Trash plan review changed source")
                        invoke("execute-cleanup")
                        select(source, f"重新选择原扫描目录：{source}")
                        wait("approve-direct-cleanup", "确认移入系统回收站", True)
                        lines = [value for node in snapshot()
                                 if node["id"].startswith("direct-confirmation-line-")
                                 for value in node["labels"]]
                        matches = [relative for relative in objects
                                   if any(f"原位置：{source / relative}" in line for line in lines)]
                        require(len(matches) == 1 and any("macOS 系统回收站" in line for line in lines),
                                "Final consent must name the exact selected source and system destination")
                        require(any("不永久删除" in line for line in lines), "Missing non-deletion boundary")
                        event("visible_system_trash_confirmation", lines=lines, selected=matches[0])
                        return matches[0]

                    selected = prepare_trash()
                    invoke("decline-direct-cleanup")
                    wait("rescan-after-cleanup", enabled=True)
                    require(contents(source) == before, "Declining Trash changed fixture")
                    require(not list((store / "active").glob("*.trash-v1")), "Decline created Trash intent")
                    event("system_trash_declined_without_mutation")
                    rescan()
                    require(prepare_trash() == selected, "Selected candidate changed after rescan")
                    original = source / selected
                    stat = original.stat()
                    original_contents = contents(original)
                    invoke("approve-direct-cleanup", "确认移入系统回收站")
                    wait("cleanup-execution-status", "已验证移入系统回收站")
                    wait("rescan-after-cleanup", enabled=True)
                    files = list((store / "active").glob("*.trash-v1"))
                    require(len(files) == 1, "Expected exactly one native Trash receipt")
                    log_path = files[0]
                    frames = records(log_path)
                    require(len(frames) == 2, "Expected durable intent and outcome")
                    intent, outcome = frames
                    def native_path(record):
                        return Path(os.fsdecode(bytes(record["bytes"])))
                    operation = str(uuid.UUID(intent["operation"]))
                    require(log_path.name == f"{operation}.trash-v1" and outcome["operation"] == operation,
                            "Trash receipt operation mismatch")
                    require(native_path(intent["root"]) == source and native_path(intent["source"]) == original,
                            "Trash receipt source mismatch")
                    require(intent["device"] == stat.st_dev and intent["inode"] == stat.st_ino,
                            "Trash receipt identity mismatch")
                    require(outcome["outcome"]["state"] == "verified_moved", "Trash outcome not verified")
                    location = native_path(outcome["outcome"]["location"])
                    require(location.is_absolute() and not location.is_relative_to(root)
                            and not location.is_symlink() and location.is_dir(),
                            "Unexpected OS-returned Trash location")
                    require(not original.exists(), "Original selected candidate remains")
                    require((location.stat().st_dev, location.stat().st_ino) == (stat.st_dev, stat.st_ino),
                            "Native Trash changed directory identity")
                    require(contents(location) == original_contents, "Native Trash changed fixture contents")
                    expected_final = {name: value for name, value in before.items()
                                      if name != selected and not name.startswith(selected + "/")}
                    require(contents(source) == expected_final, "Trash changed unselected source data")
                    event("durable_system_trash", operation=operation, frames=len(frames),
                          receipt_sha256=digest(log_path), source_absent=True, same_inode=True, content_match=True)
                    invoke("load-direct-history")
                    invoke(f"inspect-trash-{operation}")
                    wait("cleanup-execution-status", f"历史回收站操作 {operation}")
                    require(not any(node["id"] == "review-direct-recovery" for node in snapshot()),
                            "Trash receipt entered quarantine recovery path")
                    rescan()
                    wait("cleanup-item-0", "加入预览", True)
                    require(not any(node["id"] == "cleanup-item-1" for node in snapshot()),
                            "Rescan still reports the trashed fixture")
                    require(contents(source) == expected_final, "Rescan changed source")
                    require(digest(log_path) == next(e["receipt_sha256"] for e in receipt["events"]
                                                    if e["kind"] == "durable_system_trash"),
                            "History or rescan changed the Trash receipt")
                    receipt["system_trash_verified"] = True
                else:
                    reviewed_selection()

                    # First explicit decline; no actual operation journal or file move.
                    invoke("execute-cleanup")
                    dual_picker()
                    confirm("确认隔离移动")
                    invoke("decline-direct-cleanup")
                    wait("rescan-after-cleanup", enabled=True)
                    require(contents(source) == before and not list(quarantine.iterdir()), "Decline changed fixture")
                    require(not list((store / "active").glob("*.journal-v1")), "Decline created move receipt")
                    event("declined_without_mutation")
                    rescan()
                    reviewed_selection()

                    # Real quarantine and durable move history.
                    invoke("execute-cleanup")
                    dual_picker()
                    lines = confirm("确认隔离移动")
                    identifiers = {m.group(0) for line in lines for m in re.finditer(
                        r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b", line)}
                    require(len(identifiers) == 1, "Missing exact operation UUID in confirmation")
                    operation = str(uuid.UUID(identifiers.pop()))
                    for relative in objects:
                        require(any(f"原位置：{source / relative}" in line for line in lines),
                                f"Exact candidate path absent from confirmation: {relative}")
                    for index in (0, 1):
                        require(any(f"隔离位置：{quarantine / operation / str(index) / 'target'}" in line
                                    for line in lines), f"Exact quarantine path absent for item {index}")
                    invoke("approve-direct-cleanup", "确认隔离移动")
                    wait("cleanup-execution-status", "隔离完成")
                    wait("rescan-after-cleanup", enabled=True)
                    require(not list(source.glob("*/target")), "Original candidate remains after successful isolation")
                    retained = {name: value for name, value in before.items()
                                if not any(name == relative or name.startswith(relative + "/") for relative in objects)}
                    require(contents(source) == retained, "Isolation changed noncandidate source data")
                    moved = list((quarantine / operation).glob("*/target"))
                    require(len(moved) == 2, "Quarantine entry count mismatch")
                    require(sorted(p.stat().st_ino for p in moved) == sorted(objects.values()), "Directory inode changed")
                    require(sorted(digest(p / "artifact") for p in moved) ==
                            sorted(value for name, value in before.items() if name.endswith("/artifact")), "Artifact changed")
                    log_path = store / "active" / f"{operation}.journal-v1"
                    move_records = records(log_path)
                    event("durable_move", operation=operation, frames=len(move_records), receipt_sha256=digest(log_path))
                    rescan()
                    invoke("load-direct-history")
                    wait(f"inspect-direct-{operation}", enabled=True)
                    invoke(f"inspect-direct-{operation}")
                    wait("cleanup-execution-status", f"历史操作 {operation}")

                    # Real V1, then a fresh V2 recovery review and execution.
                    for index in (0, 1):
                        review()
                        invoke(f"prepare-direct-restore-{index}")
                        dual_picker(True)
                        lines = confirm("确认恢复这一项")
                        target = quarantine / operation / str(index) / "target"
                        expected_inode = target.stat().st_ino
                        original = source / next(relative for relative, inode in objects.items()
                                                 if inode == expected_inode)
                        require(any(str(target) in line for line in lines) and
                                any(str(original) in line for line in lines),
                                "Restore confirmation does not bind exact original and quarantine paths")
                        invoke("approve-direct-cleanup", "确认恢复这一项")
                        wait("cleanup-execution-status", "已验证恢复")
                        wait("rescan-after-cleanup", enabled=True)
                        suffix = ".restore-v1" if index == 0 else ".restore-next-v2-01"
                        restored = store / "active" / f"{operation}{suffix}"
                        event("durable_restore", index=index, frames=len(records(restored)), receipt_sha256=digest(restored))
                    require(contents(source) == before, "Restored fixture contents mismatch")
                    require({str(p.relative_to(source)): p.stat().st_ino for p in source.glob("*/target")} == objects,
                            "Restored directory identities changed")
                    require(not list(quarantine.rglob("artifact")), "Artifact remains in quarantine")
                    require(digest(log_path) == next(e["receipt_sha256"] for e in receipt["events"]
                                                        if e["kind"] == "durable_move"), "Original move receipt changed")
                    rescan()
                    wait("cleanup-item-0", "加入预览", True)
                    wait("cleanup-item-1", "加入预览", True)
                # The activity UI must reflect the actual completed worker,
                # not synthetic events or a separately populated model.
                receipt_digests = {p.name: digest(p) for p in (store / "active").iterdir() if p.is_file()}
                invoke("nav-activity")
                invoke("activity-filter-scan")
                wait("activity-count")
                def activity_button(label):
                    deadline = time.monotonic() + 40
                    while time.monotonic() < deadline:
                        nodes = snapshot()
                        match = next((node for node in nodes
                                      if re.fullmatch(r"activity-detail-[0-9a-f-]{36}", node["id"])
                                      and any(label in text for text in node["labels"])
                                      and node["enabled"]), None)
                        if match is not None:
                            return match["id"]
                        time.sleep(0.15)
                    raise RuntimeError(f"Missing actual activity detail button: {label}")
                invoke(activity_button("扫描完整结束"))
                wait("activity-detail-title", "扫描完整结束")
                wait("activity-detail-message", "任务结束")
                wait("activity-detail-message", str(source))
                wait("activity-detail-task", "任务编号：")
                require(not any(node["id"] == "activity-detail-operation" for node in snapshot()),
                        "Scan result confused with cleanup operation")
                invoke("activity-filter-cleanup")
                audit_label = "系统回收站 · 已验证结果" if system_trash else "恢复单项 · 已验证结果"
                invoke(activity_button(audit_label))
                wait("activity-detail-title", audit_label)
                wait("activity-detail-message", "已验证移入系统回收站" if system_trash else "已验证恢复")
                wait("activity-detail-task", "任务编号：")
                wait("activity-detail-operation", operation)
                require(any(node["id"] == "activity-open-cleanup-history" for node in snapshot()),
                        "Cleanup audit has no navigation to persistent receipts")
                event("activity_detail_verified", operation=operation, scan_exit=True, typed_cleanup_result=True)
                invoke("clear-activity")
                wait("activity-clear-warning", "不删除持久清理收据")
                invoke("cancel-clear-activity")
                wait("activity-count")
                require(not any(node["id"] == "activity-empty" for node in snapshot()),
                        "Cancel clear erased activity")
                invoke("clear-activity")
                invoke("confirm-clear-activity")
                wait("activity-count", "会话活动共 0 条")
                wait("activity-empty")
                require({p.name: digest(p) for p in (store / "active").iterdir() if p.is_file()} == receipt_digests,
                        "Activity clear changed persistent receipts")
                require(contents(source) == expected_final, "Activity clear changed source")
                invoke("nav-cleanup")
                invoke("load-direct-history")
                if system_trash:
                    invoke(f"inspect-trash-{operation}")
                    wait("cleanup-execution-status", f"历史回收站操作 {operation}")
                else:
                    invoke(f"inspect-direct-{operation}")
                    wait("cleanup-execution-status", f"历史操作 {operation}")
                require({p.name: digest(p) for p in (store / "active").iterdir() if p.is_file()} == receipt_digests,
                        "Read-only history changed persistent receipts")
                event("activity_clear_verified", operation=operation, cancelled_clear_preserved=True,
                      confirmed_clear_preserved_receipts=True, source_unchanged=True)
                receipt["activity_audit_verified"] = True
                # Reuse the real default build and private HOME. Test settings
                # after all P4/P5 fixtures; no mutation to their source/receipts.
                if not system_trash:
                    settings_root = root / "settings-source"
                    (settings_root / "project/target/.hidden").mkdir(parents=True)
                    (settings_root / "project/Cargo.toml").write_bytes(b"[package]")
                    (settings_root / "project/target/artifact").write_bytes(b"visible")
                    (settings_root / "project/target/.hidden/artifact").write_bytes(b"excluded")
                    settings_before = contents(settings_root)
                    settings_file = home / ".volsift-settings-v1/settings.json"
                    require(not settings_file.exists(), "Reading settings created persistent file")
                    invoke("nav-settings")
                    wait("settings-status", "已读取本地设置")
                    invoke("settings-choose-directory")
                    select(settings_root, "选择扫描目录")
                    wait("settings-set-default", enabled=True)
                    invoke("settings-set-default")
                    wait("settings-default-scope", str(settings_root))
                    invoke("settings-exclude-hidden")
                    wait("settings-hidden-policy", "排除隐藏子目录")
                    invoke("depth-down")
                    wait("settings-depth", "最大深度 31")
                    invoke("entries-down")
                    wait("settings-entries", "最大目录项数 190000")
                    invoke("settings-text-scale-200")
                    wait("settings-text-scale", "文字大小 200%")
                    require(not settings_file.exists(), "Unsaved appearance created settings")
                    invoke("settings-save")
                    wait("settings-status", "设置已保存并回读验证")
                    saved = json.loads(settings_file.read_bytes())
                    require(saved["version"] == 1 and saved["max_depth"] == 31
                            and saved["max_entries"] == 190000 and saved["include_hidden"] is False
                            and saved["text_scale_percent"] == 200,
                            "Saved preferences do not match actual UI")
                    scope = saved["default_scope"]
                    require(scope["kind"] == "path" and scope["native"]["platform"] == "unix"
                            and Path(os.fsdecode(bytes(scope["native"]["units"]))) == settings_root,
                            "Saved default scope does not match native picker")
                    saved_digest = digest(settings_file)
                    event("settings_saved", depth=31, entries=190000, include_hidden=False,
                          text_scale_percent=200, default_scope=str(settings_root),
                          settings_sha256=saved_digest)
                    # Unsaved draft must not silently persist.
                    invoke("settings-include-hidden")
                    invoke("settings-text-scale-100")
                    wait("settings-text-scale", "文字大小 100%")
                    wait("settings-status", "有待保存的设置")
                    require(digest(settings_file) == saved_digest, "Unsaved settings modified storage")
                    proc.terminate()
                    try:
                        proc.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait(timeout=10)
                    focused = False
                    proc = subprocess.Popen([str(binary)], env=env, stdout=log, stderr=subprocess.STDOUT)
                    wait("overview-choose-directory", str(settings_root), True)
                    activation = json.loads(command("activate-window"))
                    require(activation["after"]["frontmost_pid"] == proc.pid and activation["after"]["window_focused"],
                            "Could not focus restarted application")
                    focused = True
                    wait("overview-start-scan", "开始只读扫描", True)
                    invoke("nav-settings")
                    wait("settings-hidden-policy", "排除隐藏子目录")
                    wait("settings-depth", "最大深度 31")
                    wait("settings-entries", "最大目录项数 190000")
                    wait("settings-default-scope", str(settings_root))
                    wait("settings-text-scale", "文字大小 200%")
                    wait("settings-save", enabled=False)
                    require(digest(settings_file) == saved_digest, "Startup modified settings")
                    # Restore the session to 100% for the existing scan and
                    # cleanup-policy regression; do not save the reset.
                    invoke("settings-text-scale-100")
                    wait("settings-text-scale", "文字大小 100%")
                    wait("settings-status", "有待保存的设置")
                    require(digest(settings_file) == saved_digest, "Unsaved reset modified settings")
                    receipt["text_scale_persistence_verified"] = True
                    invoke("nav-overview")
                    invoke("overview-start-scan")
                    invoke("nav-scan")
                    wait("scan-phase", "部分完成")
                    invoke("nav-cleanup")
                    wait("cleanup-item-0", "加入预览", True)
                    invoke("cleanup-item-0")
                    wait("execute-cleanup", enabled=False)
                    require(contents(settings_root) == settings_before, "Hidden policy modified files")
                    require(contents(source) == expected_final, "Settings modified previous source")
                    require({p.name: digest(p) for p in (store / "active").iterdir() if p.is_file()} == receipt_digests,
                            "Settings modified existing cleanup receipts")
                    event("settings_restart_verified", no_automatic_scan=True, frozen_hidden_exclusion=True,
                          partial_report_blocks_cleanup=True, receipts_unchanged=True, settings_sha256=saved_digest)
                    receipt["settings_verified"] = True
                receipt["status"] = "passed"
                if not system_trash:
                    receipt["restored_exactly"] = True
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
                receipt["final_source_contents_match"] = contents(source) == expected_final
                save()
    require(receipt["status"] == "passed", "Native cleanup acceptance failed")
    print(json.dumps(receipt, ensure_ascii=True))

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "helper", "picker", "output"):
        p.add_argument("--" + name, type=pathlib.Path, required=True)
    p.add_argument("--system-trash", action="store_true")
    a = p.parse_args()
    run(a.binary.resolve(strict=True), a.helper.resolve(strict=True),
        a.picker.resolve(strict=True), a.output.resolve(), a.system_trash)
