"""P7: real keyboard directory transitions reveal the retained-focus header."""
import json
import time

from macos_reachability import contains, node, rect, require

BROWSER = "usage-keyboard-browser"
ANCHOR = "usage-keyboard-anchor"
# Each directory transition starts after a real arrow selection.
SEQUENCE = [
    ("inherited", (), None),
    ("down", (), "project"),
    ("enter", ("project",), None),
    ("down", ("project",), "target"),
    ("enter", ("project", "target"), None),
    ("down", ("project", "target"), "artifact.bin"),
    ("escape", ("project",), None),
    ("down", ("project",), "target"),
    ("escape", (), None),
]
FIRST_ROWS = {(): "project；目录", ("project",): "target；目录",
              ("project", "target"): "artifact.bin；文件"}


def controls(n):
    return dict(bounds=rect(n["bounds"]), labels=n["labels"], enabled=n["enabled"])


def snapshot(data, pid, percent):
    native = data["window_state"]
    require(data["pid"] == pid and data["coordinate_space"] == "macOS AX screen points"
            and native["pid"] == native["frontmost_pid"] == pid
            and native["application_active"] is True and native["window_focused"] is True,
            "Wrong navigation fixture or coordinates")
    outer, inner, browser, anchor = [node(data, ident) for ident in (
        "overview-scroll-viewport", "usage-list-viewport", BROWSER, ANCHOR)]
    require(all(n["role"] == "AXGroup" for n in (outer, inner, browser, anchor))
            and browser["enabled"] is True
            and "目录浏览导航与选择" in anchor["labels"]
            and "目录列表滚动区域" in inner["labels"], "Wrong directory viewport/header")
    crumbs = [n for n in data["nodes"] if (n.get("id") or "").startswith("usage-crumb-")]
    require(1 <= len(crumbs) <= 3, "Unexpected breadcrumb depth")
    crumbs = [node(data, f"usage-crumb-{i}") for i in range(len(crumbs))]
    back = node(data, "usage-back")
    rows = [n for n in data["nodes"] if n.get("id") == "usage-row-0-0"]
    require(len(rows) <= 1, "Ambiguous first directory row")
    require(all(n["role"] == "AXButton" for n in crumbs+[back]+rows)
            and all(n["enabled"] is True for n in rows), "Wrong directory controls")
    return validate(dict(window=rect(data["window_bounds"]), outer=rect(outer["bounds"]),
                         inner=rect(inner["bounds"]), anchor=rect(anchor["bounds"]),
                         row=controls(rows[0]) if rows else None, back=controls(back),
                         selection=controls(node(data, "usage-keyboard-selection")),
                         crumbs=[controls(n) for n in crumbs]), percent)


def validate(s, percent):
    window, outer, inner, anchor = [rect(s[k]) for k in ("window", "outer", "inner", "anchor")]
    require(percent in (100, 200) and abs(window[2]-980) <= 2 and abs(window[3]-640) <= 2
            and contains(window, outer) and 0 < inner[3] <= outer[3]
            and inner[2] <= outer[2] and 30*percent/100 <= anchor[3] <= outer[3]
            and 1 <= len(s["crumbs"]) <= 3, "Invalid directory geometry")
    for control in s["crumbs"]+[s["back"], s["selection"]]:
        require(contains(anchor, rect(control["bounds"]))
                and isinstance(control["labels"], list) and control["labels"],
                "Control outside its real header")
    # A header reveal can move the entire list below the outer viewport.
    # AX may omit a wholly clipped row; never accept its absence in view.
    row = s["row"]
    if row is None:
        require(inner[1] >= outer[1]+outer[3], "Missing first directory row in view")
    else:
        require(rect(row["bounds"])[3] >= 40*percent/100
                and row["enabled"] is True, "Invalid first directory row")
    require(s["back"]["enabled"] is (len(s["crumbs"]) > 1)
            and all(c["enabled"] is (i < len(s["crumbs"])-1)
                    for i, c in enumerate(s["crumbs"])), "Wrong breadcrumb enabled states")
    return s


def matches(s, path, selected, root, key):
    if (len(s["crumbs"]) != len(path)+1 or s["crumbs"][0]["labels"] != root
            or any(f"返回目录 {name}" not in c["labels"]
                   for name, c in zip(path, s["crumbs"][1:]))):
        return False
    row = s["row"]
    if row is None:
        if key not in ("enter", "escape"):
            return False
    elif not any(label.startswith(FIRST_ROWS[path]+" · ") for label in row["labels"]):
        return False
    label = "键盘未选择" if selected is None else f"键盘已选择：{selected}"
    if label not in s["selection"]["labels"]:
        return False
    if key == "down":
        return (contains(s["outer"], s["inner"]) and contains(s["inner"], row["bounds"])
                and s["anchor"][1] < s["outer"][1]-1)
    if key in ("enter", "escape"):
        return contains(s["outer"], s["anchor"])
    return True


def movement(before, after, key):
    require(before["window"] == after["window"] and before["outer"] == after["outer"],
            "Page viewport changed")
    delta = after["anchor"][1]-before["anchor"][1]
    if key in ("enter", "escape"):
        require(before["anchor"][1] < before["outer"][1]-1 and delta > 1
                and contains(after["outer"], after["anchor"]), "No real upward header reveal")
    return delta


def directory_navigation_probe_passed(child):
    try:
        p = child["directory_navigation_reachability"]
        percent = child["requested_text_scale"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] > 0
                and p["pid"] == child["directory_arrows_reachability"]["pid"],
                "Wrong navigation receipt provenance")
        steps = p["steps"]
        require([(s["key"], tuple(s["path"]), s["selected"]) for s in steps] == SEQUENCE,
                "Wrong directory navigation sequence")
        before = validate(steps[0]["state"], percent)
        root = before["crumbs"][0]["labels"]
        require(any(label.startswith("返回目录 ") for label in root), "Missing actual root label")
        for step in steps:
            after = validate(step["state"], percent)
            require(step["focus"] == BROWSER and step["candidates"] == [BROWSER]
                    and matches(after, tuple(step["path"]), step["selected"], root, step["key"]),
                    "Incorrect directory navigation/visibility/focus")
            require(step["delta"] == movement(before, after, step["key"]), "Wrong header displacement")
            before = after
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, IndexError):
        return False


def run_directory_navigation_probe(command, pid, percent, previous, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent, steps=[])
    last = {}
    root = None

    def observe(key, path, selected):
        nonlocal last, root
        deadline = time.monotonic()+8
        prior = None
        while True:
            last = json.loads(command("reachability-list"))
            state = snapshot(last, pid, percent)
            if root is None:
                root = state["crumbs"][0]["labels"]
            focused = (last.get("focused_id") == BROWSER and
                       last.get("focus_observation", {}).get("candidates") == [BROWSER])
            if focused and matches(state, path, selected, root, key):
                if prior == state:
                    return state
                prior = state
            else:
                prior = None
            require(time.monotonic() < deadline, f"Expected directory/geometry: {key} {path} {selected}")
            time.sleep(0.2)

    try:
        require(previous["pid"] == pid, "Different navigation fixture")
        before = observe(*SEQUENCE[0])
        for key, path, selected in SEQUENCE:
            if key != "inherited":
                require(command("key", key) == "keyed", "Missing physical navigation event")
            after = observe(key, path, selected)
            probe["steps"].append(dict(key=key, path=list(path), selected=selected,
                focus=last["focused_id"], candidates=last["focus_observation"]["candidates"],
                state=after, delta=movement(before, after, key)))
            save()
            before = after
        probe["status"] = "passed"
        require(directory_navigation_probe_passed(dict(requested_text_scale=percent,
            directory_arrows_reachability=previous, directory_navigation_reachability=probe)),
            "Incomplete navigation receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
