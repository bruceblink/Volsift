"""P7: keyboard-only entry and exit of the Other aggregate, retaining root focus."""
import json
import time

from macos_reachability import contains, node, rect, require
from macos_directory_navigation import BROWSER, ANCHOR, controls

# Test both physical return keys and a root no-op; never invoke the close button.
SEQUENCE = [
    ("inherited", False, None, None),
    ("down", False, "project", 0),
    ("down", False, "其他小项", 1),
    ("enter", True, "其他小项", None),
    ("down", True, "small-000", 0),
    ("backspace", False, None, None),
    ("down", False, "project", 0),
    ("down", False, "其他小项", 1),
    ("enter", True, "其他小项", None),
    ("down", True, "small-000", 0),
    ("escape", False, None, None),
    ("backspace", False, None, None),
]


def snapshot(data, pid, percent):
    native = data["window_state"]
    require(data["pid"] == pid and data["coordinate_space"] == "macOS AX screen points"
            and native["pid"] == native["frontmost_pid"] == pid
            and native["application_active"] is True and native["window_focused"] is True,
            "Wrong aggregate fixture or coordinates")
    outer, inner, browser, anchor = [node(data, ident) for ident in (
        "overview-scroll-viewport", "usage-list-viewport", BROWSER, ANCHOR)]
    require(all(n["role"] == "AXGroup" for n in (outer, inner, browser, anchor))
            and browser["enabled"] is True
            and "目录浏览导航与选择" in anchor["labels"]
            and "目录列表滚动区域" in inner["labels"], "Wrong directory viewport/header")
    crumbs = [n for n in data["nodes"] if (n.get("id") or "").startswith("usage-crumb-")]
    require(len(crumbs) == 1, "Aggregate must not enter a directory")
    crumb = node(data, "usage-crumb-0")
    back = node(data, "usage-back")
    close = [n for n in data["nodes"] if n.get("id") == "usage-close-group"]
    require(len(close) <= 1, "Ambiguous aggregate close control")
    rows = [node(data, f"usage-row-0-{i}") for i in range(2)]
    require(all(n["role"] == "AXButton" for n in [crumb, back]+rows+close),
            "Wrong native root controls")
    return validate(dict(window=rect(data["window_bounds"]), outer=rect(outer["bounds"]),
                         inner=rect(inner["bounds"]), anchor=rect(anchor["bounds"]),
                         rows=[controls(n) for n in rows], back=controls(back),
                         crumb=controls(crumb), selection=controls(node(data, "usage-keyboard-selection")),
                         close=controls(close[0]) if close else None), percent)


def validate(s, percent):
    window, outer, inner, anchor = [rect(s[k]) for k in ("window", "outer", "inner", "anchor")]
    expanded = s["close"] is not None
    require(percent in (100, 200) and abs(window[2]-980) <= 2 and abs(window[3]-640) <= 2
            and contains(window, outer) and inner[3] <= outer[3] and inner[2] <= outer[2]
            and 30*percent/100 <= anchor[3] <= outer[3], "Invalid aggregate geometry")
    for control in (s["crumb"], s["back"], s["selection"]):
        require(contains(anchor, rect(control["bounds"]))
                and isinstance(control["labels"], list) and control["labels"],
                "Control outside root header")
    require(s["crumb"]["enabled"] is False and s["back"]["enabled"] is expanded,
            "Wrong root breadcrumb or return control")
    if expanded:
        close = s["close"]
        require(close["enabled"] is True and "返回目录列表" in close["labels"]
                and rect(close["bounds"])[1] >= anchor[1]+anchor[3]-1,
                "Missing aggregate close control")
    expected = ["small-000；文件 · ", "small-001；文件 · "] if expanded else [
        "project；目录 · ", "其他小项；聚合项 · "]
    require(len(s["rows"]) == 2, "Missing root/aggregate member rows")
    for row, prefix in zip(s["rows"], expected):
        bounds = rect(row["bounds"])
        require(row["enabled"] is True and bounds[3] >= 40*percent/100
                and any(label.startswith(prefix) for label in row["labels"]),
                "Wrong root/aggregate row")
    require(s["rows"][1]["bounds"][1] >= s["rows"][0]["bounds"][1]+s["rows"][0]["bounds"][3]-1,
            "Wrong row order")
    return s


def matches(s, expanded, selected, slot, root):
    if (s["close"] is not None) != expanded or s["crumb"]["labels"] != root:
        return False
    label = "键盘未选择" if selected is None else f"键盘已选择：{selected}"
    if label not in s["selection"]["labels"]:
        return False
    if slot is not None:
        return (contains(s["outer"], s["inner"]) and contains(s["inner"], s["rows"][slot]["bounds"])
                and s["anchor"][1] < s["outer"][1]-1)
    return contains(s["outer"], s["anchor"])


def movement(before, after, key):
    require(before["window"] == after["window"] and before["outer"] == after["outer"],
            "Page viewport changed")
    delta = after["anchor"][1]-before["anchor"][1]
    changed = (before["close"] is None) != (after["close"] is None)
    if changed:
        require(key in ("enter", "escape", "backspace") and delta > 1
                and before["anchor"][1] < before["outer"][1]-1
                and contains(after["outer"], after["anchor"]), "No real upward aggregate reveal")
    elif key == "backspace":
        require(before == after, "Root Backspace must not navigate or scroll")
    return delta


def aggregate_navigation_probe_passed(child):
    try:
        p = child["aggregate_navigation_reachability"]
        percent = child["requested_text_scale"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] > 0
                and p["pid"] == child["directory_navigation_reachability"]["pid"],
                "Wrong aggregate receipt provenance")
        steps = p["steps"]
        require([(s["key"], s["expanded"], s["selected"], s["slot"]) for s in steps] == SEQUENCE,
                "Wrong aggregate keyboard sequence")
        before = validate(steps[0]["state"], percent)
        root = before["crumb"]["labels"]
        require(any(label.startswith("返回目录 ") for label in root), "Missing root identity")
        for step in steps:
            after = validate(step["state"], percent)
            require(step["focus"] == BROWSER and step["candidates"] == [BROWSER]
                    and matches(after, step["expanded"], step["selected"], step["slot"], root),
                    "Wrong aggregate visibility/selection/focus")
            require(step["delta"] == movement(before, after, step["key"]), "Wrong aggregate displacement")
            before = after
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, IndexError):
        return False


def run_aggregate_navigation_probe(command, pid, percent, previous, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent, steps=[])
    last = {}
    root = None

    def observe(expanded, selected, slot):
        nonlocal last, root
        deadline = time.monotonic()+8
        prior = None
        while True:
            last = json.loads(command("reachability-list"))
            state = snapshot(last, pid, percent)
            if root is None:
                root = state["crumb"]["labels"]
            focused = (last.get("focused_id") == BROWSER and
                       last.get("focus_observation", {}).get("candidates") == [BROWSER])
            if focused and matches(state, expanded, selected, slot, root):
                if prior == state:
                    return state
                prior = state
            else:
                prior = None
            require(time.monotonic() < deadline, f"Expected aggregate {expanded} {selected} {slot}")
            time.sleep(0.2)

    try:
        require(previous["pid"] == pid, "Different aggregate fixture")
        before = observe(*SEQUENCE[0][1:])
        for key, expanded, selected, slot in SEQUENCE:
            if key != "inherited":
                require(command("key", key) == "keyed", "Missing physical aggregate key")
            after = observe(expanded, selected, slot)
            probe["steps"].append(dict(key=key, expanded=expanded, selected=selected, slot=slot,
                focus=last["focused_id"], candidates=last["focus_observation"]["candidates"],
                state=after, delta=movement(before, after, key)))
            save()
            before = after
        probe["status"] = "passed"
        require(aggregate_navigation_probe_passed(dict(requested_text_scale=percent,
            directory_navigation_reachability=previous, aggregate_navigation_reachability=probe)),
            "Incomplete aggregate receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
