"""P7: actual arrow selection across a directory page boundary and back."""
import json
import time

from macos_reachability import contains, node, rect, require

BROWSER = "usage-keyboard-browser"
PAGE_SIZE = 20
SEQUENCE = [("inherited", None)] + [("down", i) for i in range(21)] + [
    ("up", i) for i in reversed(range(20))]


def row_id(page, slot):
    return f"usage-row-{page}-{slot}"


def snapshot(data, pid, percent):
    native = data["window_state"]
    require(data["pid"] == pid and data["coordinate_space"] == "macOS AX screen points"
            and native["pid"] == native["frontmost_pid"] == pid
            and native["application_active"] is True and native["window_focused"] is True,
            "Wrong arrow fixture or coordinates")
    outer, inner = [node(data, ident) for ident in ("overview-scroll-viewport", "usage-list-viewport")]
    require(outer["role"] == inner["role"] == "AXGroup"
            and "目录列表滚动区域" in inner["labels"]
            and node(data, "usage-close-group")["enabled"] is True,
            "Wrong expanded list viewport")
    pages = [p for p in (0, 1) if any(n.get("id") == row_id(p, 0) for n in data["nodes"])]
    require(len(pages) == 1, "Wrong current directory page")
    page = pages[0]
    rows, labels = [], []
    for slot in range(PAGE_SIZE):
        row = node(data, row_id(page, slot))
        require(row["role"] == "AXButton" and row["enabled"] is True, "Wrong row role")
        rows.append(rect(row["bounds"]))
        labels.append(row["labels"])
    return validate(dict(window=rect(data["window_bounds"]), outer=rect(outer["bounds"]),
                         inner=rect(inner["bounds"]), page=page, rows=rows, labels=labels,
                         selection=node(data, "usage-keyboard-selection")["labels"]), percent)


def validate(state, percent):
    outer, inner, window = [rect(state[k]) for k in ("outer", "inner", "window")]
    page = state["page"]
    require(percent in (100, 200) and abs(window[2]-980) <= 2 and abs(window[3]-640) <= 2
            and contains(window, outer) and 0 < inner[3] <= outer[3]
            and inner[2] <= outer[2] and type(page) is int and page in (0, 1)
            and len(state["rows"]) == len(state["labels"]) == PAGE_SIZE,
            "Invalid expanded viewport")
    previous = None
    for slot, (r, labels) in enumerate(zip(state["rows"], state["labels"])):
        r = rect(r)
        name = f"small-{page*PAGE_SIZE+slot:03}；"
        require(isinstance(labels, list) and any(label.startswith(name) for label in labels)
                and 40*percent/100 <= r[3] <= inner[3]
                and r[0] >= inner[0]-1 and r[0]+r[2] <= inner[0]+inner[2]+1,
                "Invalid page member identity or geometry")
        if previous is not None:
            require(r[1] >= previous[1]+previous[3]-1, "Invalid row order")
        previous = r
    require(isinstance(state["selection"], list) and state["selection"], "Missing selected label")
    return state


def matches(state, index):
    if index is None:
        return state["page"] == 0 and "键盘已选择：其他小项" in state["selection"]
    page, slot = divmod(index, PAGE_SIZE)
    return (state["page"] == page
            and f"键盘已选择：small-{index:03}" in state["selection"]
            and contains(state["outer"], state["inner"])
            and contains(state["inner"], state["rows"][slot]))


def movement(before, after, key, index):
    require(before["window"] == after["window"] and before["outer"] == after["outer"],
            "Page viewport changed")
    a, b = before["inner"], after["inner"]
    require(a[0] == b[0] and a[2:] == b[2:], "List extent changed")
    outer = b[1]-a[1]
    inner = after["rows"][0][1]-before["rows"][0][1]-outer
    if index is not None:
        require(matches(after, index), "Selected row clipped or page mismatch")
        if contains(before["outer"], a):
            require(abs(outer) <= 1, "Already visible list moved")
        else:
            # First arrow must actually bring the below-fold list into view.
            require(outer < -1 and contains(after["outer"], b), "No real outer reveal")
        if before["page"] == after["page"]:
            require(before["labels"] == after["labels"], "Same-page labels changed")
            for r, t in zip(before["rows"], after["rows"]):
                require(r[0] == t[0] and r[2:] == t[2:] and abs(t[1]-r[1]-outer-inner) <= 1,
                        "List rows did not move together")
            target = before["rows"][index % PAGE_SIZE]
            if contains(a, target):
                require(abs(inner) <= 1, "Already visible selection moved")
            else:
                require(inner < -1 if key == "down" else inner > 1,
                        "Clipped selection did not scroll")
        else:
            require(abs(after["page"]-before["page"]) == 1
                    and (inner > 1 if key == "down" else inner < -1),
                    "Cross-page scroll did not reset to the selected boundary")
    return dict(outer_delta=outer, inner_delta=inner)


def directory_arrows_probe_passed(child):
    try:
        p = child["directory_arrows_reachability"]
        percent = child["requested_text_scale"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] > 0
                and p["pid"] == child["directory_rows_reachability"]["pid"],
                "Wrong arrow receipt provenance")
        steps = p["steps"]
        require([(s["key"], s["index"]) for s in steps] == SEQUENCE, "Wrong arrow sequence")
        initial = validate(steps[0]["state"], percent)
        require(matches(initial, None) and not contains(initial["outer"], initial["inner"]),
                "Initial list must be clipped and unselected")
        before = initial
        for step in steps:
            after = validate(step["state"], percent)
            require(step["focus"] == BROWSER and step["candidates"] == [BROWSER]
                    and matches(after, step["index"]), "Wrong group focus or selection")
            require(step["delta"] == movement(before, after, step["key"], step["index"]),
                    "Invalid arrow displacement")
            before = after
        require(before == steps[1]["state"], "Did not return to exact first selection")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, IndexError):
        return False


def run_directory_arrows_probe(command, pid, percent, previous, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent, steps=[])
    last = {}
    def observe(index):
        nonlocal last
        deadline = time.monotonic()+8
        prior = None
        while True:
            last = json.loads(command("reachability-list"))
            state = snapshot(last, pid, percent)
            focused = last.get("focused_id") == BROWSER and last.get("focus_observation", {}).get("candidates") == [BROWSER]
            if focused and matches(state, index):
                if prior == state:
                    return state
                prior = state
            else:
                prior = None
            require(time.monotonic() < deadline, f"Expected reachable arrow selection {index}")
            time.sleep(0.2)
    try:
        require(previous["pid"] == pid, "Different fixture")
        before = observe(None)
        require(not contains(before["outer"], before["inner"]), "Expected clipped list before selection")
        for key, index in SEQUENCE:
            if key != "inherited":
                require(command("key", key) == "keyed", "Missing physical arrow event")
            after = observe(index)
            delta = movement(before, after, key, index)
            probe["steps"].append(dict(key=key, index=index, focus=last["focused_id"],
                candidates=last["focus_observation"]["candidates"], state=after, delta=delta))
            save()
            before = after
        probe["status"] = "passed"
        require(directory_arrows_probe_passed(dict(requested_text_scale=percent,
            directory_rows_reachability=previous, directory_arrows_reachability=probe)),
            "Incomplete arrow receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
