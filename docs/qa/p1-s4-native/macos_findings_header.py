"""发现项筛选标题区的真实 Tab/Shift+Tab 可达性验收。"""
import json
import time

from macos_reachability import contains, node, rect, require

HEADER_IDS = [
    "findings-search",
    "apply-findings-search",
    "reset-findings-filter",
    "category-all",
    "category-0",
    "category-1",
    "category-2",
    "category-3",
    "filter-confidence",
    "filter-completeness",
    "sort-findings",
    "findings-next",
]
HEADER_BUTTONS = set(HEADER_IDS[1:])
HEADER_VIEWPORT = "findings-header"
LIST_VIEWPORT = "findings-list"


def sequence(primary, header_ids=HEADER_IDS):
    """从首个真实发现项动作往返到标题区，再返回原动作。"""
    backward = [("shift-tab", ident) for ident in reversed(header_ids)]
    forward = [("tab", ident) for ident in header_ids[1:]]
    return backward + forward + [("tab", primary)]


def raw_node(data, ident):
    matches = [item for item in data["nodes"] if item.get("id") == ident]
    require(len(matches) == 1, f"Missing/ambiguous native node: {ident}")
    return matches[0]


def header_discovery(data):
    """保留每一个候选控件的原生启用和几何观察。"""
    return [dict(id=ident, enabled=raw_node(data, ident).get("enabled"),
                 bounds=raw_node(data, ident).get("bounds")) for ident in HEADER_IDS]


def active_ids_from_discovery(discovery):
    require(isinstance(discovery, list)
            and [item.get("id") for item in discovery] == HEADER_IDS,
            "发现项标题区候选身份或顺序不完整")
    result = []
    for current in discovery:
        ident = current["id"]
        bounds = current.get("bounds")
        require(type(current.get("enabled")) is bool,
                "发现项标题区启用状态缺失")
        if current["enabled"]:
            rect(bounds)
            result.append(ident)
    require("findings-search" in result, "发现项搜索输入不可用")
    return result


def validate_reveal(before, after, ident, percent):
    """仅统计标题区裁切控件随同一内容锚点移动后的完整显示。"""
    anchor = "findings-search"
    old_anchor = rect(before["controls"][anchor]["bounds"])
    new_anchor = rect(after["controls"][anchor]["bounds"])
    delta = new_anchor[1] - old_anchor[1]
    if percent == 100:
        require(abs(delta) <= 1, "100% 标题区发生无用滚动")
    if ident not in HEADER_IDS:
        return False
    old = rect(before["controls"][ident]["bounds"])
    new = rect(after["controls"][ident]["bounds"])
    target_delta = new[1] - old[1]
    if percent == 100:
        require(abs(target_delta) <= 1,
                "100% 标题区发生无用滚动")
        return False
    if contains(before["header"], old):
        return False
    top = before["header"][1]
    bottom = top + before["header"][3]
    direction = 1 if old[1] < top else -1 if old[1] + old[3] > bottom else 0
    require(direction and delta * direction > 1 and abs(delta - target_delta) <= 1
            and abs(new[0] - old[0]) <= 1 and abs(new[2] - old[2]) <= 1
            and abs(new[3] - old[3]) <= 1 and contains(after["header"], new),
            "标题区裁切控件未随内容向可见方向移动")
    return True


def discovery_state(initial, discovery):
    """使用首次原生发现的坐标作为第一次按键前的标题区基准。"""
    controls = dict(initial["controls"])
    for item in discovery:
        if item["id"] in controls:
            controls[item["id"]] = dict(controls[item["id"]], bounds=item["bounds"])
    return dict(initial, controls=controls)


def active_header_ids(data):
    return active_ids_from_discovery(header_discovery(data))


def read_state(data, pid, primary, header_ids=None):
    native = data["window_state"]
    require(data.get("pid") == pid and native.get("pid") == pid
            and native.get("frontmost_pid") == pid
            and native.get("application_active") is True
            and native.get("window_focused") is True
            and data.get("coordinate_space") == "macOS AX screen points",
            "发现项标题区失去前台窗口所有权")
    require(not any(n.get("id") == "finding-detail-sheet" for n in data["nodes"]),
            "发现项标题区出现意外详情抽屉")
    discovered = active_header_ids(data)
    require(header_ids is None or header_ids == discovered, "发现项标题区启用状态变化")
    header_ids = discovered
    controls = {}
    for ident in header_ids + [primary]:
        current = raw_node(data, ident)
        controls[ident] = dict(bounds=rect(current["bounds"]), labels=current["labels"],
                               enabled=current["enabled"], role=current["role"])
    header = node(data, HEADER_VIEWPORT)
    return dict(pid=pid, native=native, window=rect(data["window_bounds"]),
                header=rect(header["bounds"]),
                list_viewport=rect(node(data, LIST_VIEWPORT)["bounds"]),
                controls=controls, active_ids=header_ids, focused=data.get("focused_id"),
                candidates=data.get("focus_observation", {}).get("candidates"))


def validate_step(step, expected, initial, pid, percent, primary):
    key, ident = expected
    state = step["state"]
    native = state["native"]
    window, header, list_viewport = (rect(state["window"]), rect(state["header"]),
                                     rect(state["list_viewport"]))
    require(step["key"] == key and step["id"] == ident
            and state["pid"] == pid and native.get("pid") == pid
            and native.get("frontmost_pid") == pid
            and native.get("application_active") is True
            and native.get("window_focused") is True,
            "发现项标题区输入或窗口身份错误")
    require(percent in (100, 200) and abs(window[2] - 980) <= 2
            and abs(window[3] - 640) <= 2
            and window == initial["window"] and header == initial["header"]
            and list_viewport == initial["list_viewport"],
            "发现项标题区窗口或视口变化")
    require(set(state["controls"]) == set(initial["controls"])
            and state["focused"] == ident and state["candidates"] == [ident],
            "发现项标题区焦点身份错误")
    control = state["controls"][ident]
    container = list_viewport if ident == primary else header
    require(control["enabled"] is True
            and control["labels"] == initial["controls"][ident]["labels"]
            and contains(container, control["bounds"]),
            "发现项标题区焦点未完整显示")
    if ident in HEADER_BUTTONS or ident == primary:
        require(control["role"] == "AXButton", "发现项标题区按钮角色错误")
    else:
        require(control["role"] in ("AXTextField", "AXTextArea"),
                "发现项搜索输入角色错误")
    if ident == primary:
        require(contains(list_viewport, control["bounds"]),
                "返回发现项行后焦点未完整显示")


def findings_header_probe_passed(child):
    try:
        probe = child["findings_header_reachability"]
        pid, percent = probe["pid"], child["requested_text_scale"]
        primary = probe["primary"]
        require(probe["status"] == "passed" and type(pid) is int and pid > 0
                and probe["text_scale_percent"] == percent
                and pid == child["overview_lower_reachability"]["pid"]
                and primary.startswith("finding-detail-"),
                "发现项标题区收据来源错误")
        # Historical full-coverage receipts predate dynamic discovery. A
        # dynamic subset must be tied to all original candidate observations;
        # the receipt cannot declare a shorter sequence to make itself pass.
        if "header_ids" in probe:
            header_ids = active_ids_from_discovery(probe["header_discovery"])
            require(probe["header_ids"] == header_ids,
                    "发现项标题区实际候选与收据不一致")
        else:
            require("header_discovery" not in probe, "发现项标题区收据缺少候选序列")
            header_ids = HEADER_IDS
        expected = sequence(primary, header_ids)
        steps = probe["steps"]
        require(len(steps) == len(expected), "发现项标题区键盘序列不完整")
        initial = steps[0]["state"]
        require(set(initial["controls"]) == set(header_ids + [primary]),
                "发现项标题区控制集合不完整")
        reveals = 0
        previous = discovery_state(initial, probe["header_discovery"]) if "header_ids" in probe else initial
        for step, target in zip(steps, expected):
            if "header_ids" in probe:
                require(step["state"]["active_ids"] == header_ids,
                        "发现项标题区实际键盘候选不一致")
                for ident in header_ids:
                    require(step["state"]["controls"][ident]["enabled"] is True,
                            "发现项标题区控件已禁用")
            validate_step(step, target, initial, pid, percent, primary)
            if "header_ids" in probe:
                reveals += validate_reveal(previous, step["state"], target[1], percent)
            elif previous["controls"][target[1]]["bounds"] != step["state"]["controls"][target[1]]["bounds"]:
                # 旧版全覆盖收据缺少候选发现记录，保留原判定。
                reveals += 1
            previous = step["state"]
        require(percent != 200 or reveals > 0, "200% 标题区没有发生真实焦点揭示")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, ValueError, IndexError):
        return False


def run_findings_header_probe(command, pid, percent, primary, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 primary=primary, steps=[])
    last = {}
    initial = None
    try:
        last = json.loads(command("reachability-list"))
        discovered = read_state(last, pid, primary)
        header_ids = discovered["active_ids"]
        probe["header_discovery"] = header_discovery(last)
        probe["header_ids"] = header_ids
        previous = discovered
        for expected in sequence(primary, header_ids):
            key, ident = expected
            require(command("key", key) == "keyed", "未发送真实发现项标题区按键")
            deadline = time.monotonic() + 15
            prior = None
            error = "geometry not stable"
            while time.monotonic() < deadline:
                try:
                    last = json.loads(command("reachability-list"))
                    state = read_state(last, pid, primary, header_ids)
                    step = dict(key=key, id=ident, state=state)
                    validate_step(step, expected, initial or state, pid, percent, primary)
                    if state == prior:
                        validate_reveal(previous, state, ident, percent)
                        if initial is None:
                            initial = state
                        probe["steps"].append(step)
                        previous = state
                        save()
                        break
                    prior = state
                except RuntimeError as exc:
                    error = str(exc)
                    prior = None
                time.sleep(0.2)
            else:
                raise RuntimeError("发现项标题区焦点失败: " + ident + "; " + error)
        probe["status"] = "passed"
        require(findings_header_probe_passed(dict(
            requested_text_scale=percent,
            overview_lower_reachability=dict(pid=pid),
            findings_header_reachability=probe,
        )), "发现项标题区收据不完整")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
