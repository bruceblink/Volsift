"""清理预览的原生焦点与滚动验收。所有按键均发送至已核验的前台进程。"""
import json
import time

from macos_reachability import contains, node, rect, require

NAV = ["nav-scan", "nav-findings", "nav-cleanup", "nav-activity", "nav-settings"]
START = ["cleanup-destination-0", "cleanup-destination-1", "cleanup-show-all", "cleanup-show-selected"]
ACTIONS = ["begin-cleanup-review", "clear-cleanup-selection"]
SCROLL = "cleanup-preview-scroll"
FIXED = "cleanup-preview-actions"


def preview_controls(data, percent):
    """按实际启用状态确定预览顺序，保留每个候选的选择与复制按钮。"""
    for ident in START + ACTIONS:
        require(node(data, ident).get("enabled") is True, f"预览控件不可用 {ident}")
    for ident in ["cleanup-prev", "cleanup-next", "execute-cleanup"]:
        require(node(data, ident).get("enabled") is False, f"测试夹具应禁用 {ident}")
    items = [n["id"] for n in data["nodes"] if n["id"].startswith("cleanup-item-")]
    require(len(items) >= 2 and len(items) == len(set(items)), "缺少真实预览候选")
    items.sort(key=lambda ident: int(ident.rsplit("-", 1)[1]))
    rows = []
    for item in items:
        copy = item.replace("cleanup-item-", "cleanup-copy-", 1)
        require(node(data, item).get("enabled") is True and node(data, copy).get("enabled") is True,
                "候选操作不可用")
        rows.extend([item, copy])
    optional = []
    for ident in ["load-direct-history"]:
        matches = [n for n in data["nodes"] if n.get("id") == ident]
        require(len(matches) <= 1, f"重复控件 {ident}")
        if matches and matches[0].get("enabled") is True:
            optional.append(ident)
    require(percent in (100, 200), "不支持的文字大小")
    return ACTIONS + START + rows + optional


def preview_state(data, pid, percent, controls, expected_window=None):
    """读取真实窗口、滚动区域和控件几何。"""
    # Settings validation also checks the window owner and exact minimum size.
    native = data.get("window_state", {})
    require(data.get("coordinate_space") == "macOS AX screen points" and
            data.get("pid") == pid and native.get("pid") == pid and
            native.get("frontmost_pid") == pid and native.get("application_active") is True and
            native.get("window_focused") is True, "清理预览窗口失去前台焦点")
    window = rect(data.get("window_bounds"))
    require(abs(window[2] - 980) <= 2 and abs(window[3] - 640) <= 2 and
            (expected_window is None or window == expected_window), "清理预览窗口尺寸变化")
    scroll = rect(node(data, SCROLL).get("bounds"))
    require(contains(window, scroll), "清理预览滚动区超出窗口")
    fixed = rect(node(data, FIXED).get("bounds")) if percent == 100 else None
    if fixed:
        require(contains(window, fixed), "清理预览固定操作区超出窗口")
    geometry = {}
    for ident in controls:
        control = node(data, ident)
        require(control.get("enabled") is True and control.get("role") == "AXButton", f"控件状态变化 {ident}")
        geometry[ident] = rect(control.get("bounds"))
    nav_bounds = {ident: rect(node(data, ident).get("bounds")) for ident in ["nav-overview"] + NAV}
    return dict(pid=pid, native=native, coordinates=data["coordinate_space"],
                window=window, scroll=scroll, fixed=fixed, controls=geometry, nav_bounds=nav_bounds,
                focused=data.get("focused_id"), observation=data.get("focus_observation"))


def validate_focus(state, ident, percent):
    """检查焦点唯一且目标完整显示在负责它的区域。"""
    observation = state.get("observation") or {}
    require(state.get("focused") == ident and observation.get("candidates") == [ident], "原生焦点身份错误")
    if ident not in state["controls"]:
        require(contains(state["window"], state["nav_bounds"][ident]), "导航焦点超出窗口")
        return
    clip = state["fixed"] if percent == 100 and ident in ACTIONS + ["cleanup-prev", "cleanup-next"] else state["scroll"]
    bounds = state["controls"][ident]
    require(bounds[3] >= 24 * percent / 100 and contains(clip, bounds),
            f"焦点控件未完整显示 {ident} bounds={bounds} clip={clip}")


def validate_reveal(before, after, ident, percent):
    """只有裁切目标和独立正文锚点一起移动时才记录滚动。"""
    require(before["window"] == after["window"] and before["scroll"] == after["scroll"] and
            before["fixed"] == after["fixed"], "窗口或预览视口变化")
    if ident not in after["controls"] or (percent == 100 and ident in ACTIONS):
        return False
    old = before["controls"][ident]
    if contains(before["scroll"], old):
        return False
    new = after["controls"][ident]
    top = before["scroll"][1]
    bottom = top + before["scroll"][3]
    direction = 1 if old[1] < top else -1 if old[1] + old[3] > bottom else 0
    delta = new[1] - old[1]
    require(direction and delta * direction > 1 and contains(after["scroll"], new) and
            all(abs(old[i] - new[i]) <= 1 for i in (0, 2, 3)), "裁切目标未随滚动完整显示")
    for anchor in START:
        if anchor == ident:
            continue
        a, b = before["controls"][anchor], after["controls"][anchor]
        if abs((b[1] - a[1]) - delta) <= 1 and all(abs(a[i] - b[i]) <= 1 for i in (0, 2, 3)):
            return True
    raise RuntimeError("滚动目标缺少同向移动的独立正文锚点")


def preview_sequence(controls):
    order = NAV + controls
    return ([("tab", ident) for ident in order] +
            [("shift-tab", ident) for ident in reversed(["nav-overview"] + order[:-1])])


def preview_probe_passed(probe, pid, percent):
    """重新核验已保存的按键、窗口、控件和滚动证据。"""
    try:
        require(probe["status"] == "passed" and probe["pid"] == pid and
                probe["text_scale_percent"] == percent, "预览收据身份错误")
        controls = preview_controls(probe["discovery"], percent)
        require(probe["controls"] == controls, "预览控件顺序变化")
        steps = probe["steps"]
        require([(s["key"], s["id"]) for s in steps] == preview_sequence(controls),
                "预览按键序列不完整")
        previous = probe["initial"]
        reveals = 0
        for step in steps:
            state = step["state"]
            native = state["native"]
            require(state["pid"] == pid and state["coordinates"] == "macOS AX screen points" and
                    native.get("pid") == pid and native.get("frontmost_pid") == pid and
                    native.get("application_active") is True and native.get("window_focused") is True,
                    "预览窗口身份变化")
            require(set(state["controls"]) == set(controls), "预览控件缺失")
            validate_focus(state, step["id"], percent)
            revealed = validate_reveal(previous, state, step["id"], percent)
            require(step["revealed"] is revealed, "滚动记录不一致")
            reveals += revealed
            previous = state
        require(reveals > 0 and probe["reveals"] == reveals, "缺少真实滚动证据")
        return True
    except (RuntimeError, KeyError, ValueError, TypeError, IndexError):
        return False


def snapshot(command):
    """窗口树暂不可用时只重读观察，不重复发送按键。"""
    raw = command("reachability-list")
    return json.loads(raw) if raw else None


def run_cleanup_preview_probe(command, pid, percent, probe, save):
    """从导航种子出发，以真实 Tab 和 Shift+Tab 遍历预览。"""
    probe.update(status="failed", pid=pid, text_scale_percent=percent, steps=[])
    try:
        deadline = time.monotonic() + 12
        data = snapshot(command)
        while data is None and time.monotonic() < deadline:
            time.sleep(.12)
            data = snapshot(command)
        require(data is not None, "预览窗口树不可用")
        controls = preview_controls(data, percent)
        initial = preview_state(data, pid, percent, controls)
        probe["initial"] = initial
        probe["discovery"] = dict(nodes=[n for n in data["nodes"] if
                                       n.get("id") in START + ACTIONS +
                                       ["cleanup-prev", "cleanup-next", "execute-cleanup", "load-direct-history"] or
                                       n.get("id", "").startswith(("cleanup-item-", "cleanup-copy-"))])
        probe["controls"] = controls
        require(command("seed-focus", "nav-overview") == "seeded", "导航焦点播种失败")
        deadline = time.monotonic() + 12
        seed_observed = False
        previous_seed = None
        while time.monotonic() < deadline:
            data = snapshot(command)
            if data and data.get("focused_id") == "nav-overview":
                state = preview_state(data, pid, percent, controls, initial["window"])
                validate_focus(state, "nav-overview", percent)
                if state == previous_seed:
                    seed_observed = True
                    probe["seed"] = state
                    break
                previous_seed = state
            else:
                previous_seed = None
            time.sleep(.12)
        require(seed_observed, "导航播种焦点未被原生工具观察到")
        previous_state = initial
        reveals = 0
        for key, ident in preview_sequence(controls):
            require(command("key", key) == "keyed", "原生按键失败")
            deadline = time.monotonic() + 12
            previous = None
            error = "几何尚未稳定"
            failed_observation = None
            while time.monotonic() < deadline:
                data = snapshot(command)
                if data is None:
                    time.sleep(.12)
                    continue
                failed_observation = dict(focused=data.get("focused_id"),
                                          candidates=data.get("focus_observation", {}).get("candidates"),
                                          window=data.get("window_bounds"))
                try:
                    if data.get("focused_id") == ident:
                        state = preview_state(data, pid, percent, controls, initial["window"])
                        validate_focus(state, ident, percent)
                        if state == previous:
                            revealed = validate_reveal(previous_state, state, ident, percent)
                            reveals += revealed
                            probe["steps"].append(dict(key=key, id=ident, revealed=revealed, state=state))
                            previous_state = state
                            save()
                            break
                        previous = state
                except RuntimeError as exc:
                    error = str(exc)
                    failed_observation = dict(focused=data.get("focused_id"),
                                              candidates=data.get("focus_observation", {}).get("candidates"),
                                              window=data.get("window_bounds"))
                    previous = None
                time.sleep(.12)
            else:
                probe["failed_observation"] = failed_observation
                raise RuntimeError(f"等待焦点稳定超时 {ident} {error}")
        require(reveals > 0, "预览未观察到真实滚动揭示")
        probe["reveals"] = reveals
        probe["status"] = "passed"
        require(preview_probe_passed(probe, pid, percent), "预览收据核验失败")
    except Exception as exc:
        probe["error"] = str(exc)
        raise
    finally:
        save()
