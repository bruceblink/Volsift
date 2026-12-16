"""P7: actual row Tab navigation with independent page and list scroll geometry."""
import json
import time

from macos_reachability import contains, node, rect, require

PREP = ("usage-keyboard-browser", "usage-back", "usage-keyboard", "usage-close-group")
ROWS = tuple(f"usage-row-0-{i}" for i in range(7))
SEQUENCE = [("inherited", PREP[0])] + [("tab", i) for i in PREP[1:] + ROWS] + [
    ("shift-tab", i) for i in reversed(ROWS[:-1])]


def snapshot(data, pid, percent):
    state = data["window_state"]
    require(data["pid"] == pid and data["coordinate_space"] == "macOS AX screen points"
            and state["pid"] == state["frontmost_pid"] == pid
            and state["application_active"] is True and state["window_focused"] is True,
            "Wrong active fixture or coordinate space")
    outer = node(data, "overview-scroll-viewport")
    inner = node(data, "usage-list-viewport")
    require(outer["role"] == inner["role"] == "AXGroup"
            and "目录列表滚动区域" in inner["labels"], "Wrong nested list viewport")
    require(node(data, "usage-close-group")["enabled"] is True, "Not expanded")
    selection = node(data, "usage-keyboard-selection")["labels"]
    rows = {}
    labels = {}
    for ident in ROWS:
        row = node(data, ident)
        require(row["role"] == "AXButton" and row["enabled"] is True
                and any(label.startswith("small-") for label in row["labels"]),
                "Not an actual expanded fixture member")
        rows[ident] = rect(row["bounds"])
        labels[ident] = row["labels"]
    return validate(dict(window=rect(data["window_bounds"]), outer=rect(outer["bounds"]),
                         inner=rect(inner["bounds"]), rows=rows, labels=labels,
                         selection=selection), percent)


def validate(s, percent):
    outer, inner = rect(s["outer"]), rect(s["inner"])
    require(percent in (100, 200) and contains(s["window"], outer)
            and abs(s["window"][2]-980) <= 2 and abs(s["window"][3]-640) <= 2
            and 0 < inner[3] <= outer[3] and inner[2] <= outer[2]
            and set(s["rows"]) == set(ROWS) == set(s["labels"])
            and isinstance(s["selection"], list) and len(s["selection"]) > 0,
            "Invalid nested viewport or selection")
    previous = None
    for ident in ROWS:
        r = rect(s["rows"][ident])
        require(r[3] >= 40*percent/100 and r[3] <= inner[3]
                and r[0] >= inner[0]-1 and r[0]+r[2] <= inner[0]+inner[2]+1
                and any(label.startswith("small-") for label in s["labels"][ident]),
                "Invalid expanded row")
        if previous:
            require(r[1] >= previous[1]+previous[3]-1, "Rows overlap or reorder")
        previous = r
    require(len({tuple(v) for v in s["labels"].values()}) == len(ROWS), "Ambiguous row labels")
    return s


def transition(before, after, ident, key):
    require(before["window"] == after["window"] and before["outer"] == after["outer"]
            and before["labels"] == after["labels"] and before["selection"] == after["selection"],
            "Window, member identity or selection changed")
    a, b = before["inner"], after["inner"]
    require(a[0] == b[0] and a[2:] == b[2:], "List viewport changed size")
    outer_delta = b[1]-a[1]
    deltas = []
    for row in ROWS:
        r, t = before["rows"][row], after["rows"][row]
        require(r[0] == t[0] and r[2:] == t[2:], "Row changed shape")
        deltas.append(t[1]-r[1]-outer_delta)
    require(max(deltas)-min(deltas) <= 1, "Rows did not move as a list")
    inner_delta = deltas[0]
    if ident in ROWS:
        require(contains(after["outer"], b) and contains(b, after["rows"][ident]),
                "Focused row clipped by either viewport")
        if not contains(a, before["rows"][ident]):
            require(inner_delta < -1 if key == "tab" else inner_delta > 1,
                    "Clipped row did not scroll inside list")
        else:
            require(abs(inner_delta) <= 1, "Visible row moved inside list")
        if contains(before["outer"], a):
            require(abs(outer_delta) <= 1, "Visible list unexpectedly moved in page")
    return dict(outer_delta=outer_delta, inner_delta=inner_delta)


def directory_rows_probe_passed(child):
    try:
        p = child["directory_rows_reachability"]
        percent = child["requested_text_scale"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] > 0
                and p["pid"] == child["directory_entry_reachability"]["pid"],
                "Wrong row probe provenance")
        steps = p["focus"]
        require([(s["key"], s["id"]) for s in steps] == SEQUENCE, "Wrong row focus sequence")
        start = validate(steps[0]["state"], percent)
        before = start
        inner_down = inner_up = False
        row_zero = None
        for step in steps:
            after = validate(step["state"], percent)
            require(step["observed"] == step["id"] and step["candidates"] == [step["id"]],
                    "Wrong actual row focus")
            delta = transition(before, after, step["id"], step["key"])
            require(step["delta"] == delta, "Invalid displacement receipt")
            if step["id"] in ROWS:
                inner_down |= delta["inner_delta"] < -1
                inner_up |= delta["inner_delta"] > 1
                if row_zero is None:
                    row_zero = after
            before = after
        require(inner_down and inner_up and before == row_zero, "Missing inner scroll roundtrip")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, IndexError):
        return False


def run_directory_rows_probe(command, pid, percent, previous, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent, focus=[])
    last = {}
    def observe(ident):
        nonlocal last
        deadline = time.monotonic()+8
        prior = None
        while True:
            last = json.loads(command("reachability-list"))
            state = snapshot(last, pid, percent)
            focused = last.get("focused_id") == ident and last.get("focus_observation", {}).get("candidates") == [ident]
            visible = ident not in ROWS or (contains(state["outer"], state["inner"])
                                           and contains(state["inner"], state["rows"][ident]))
            if focused and visible and state == prior:
                return state
            prior = state if focused and visible else None
            require(time.monotonic() < deadline, "Expected reachable expanded row: " + ident)
            time.sleep(0.2)
    try:
        require(previous["pid"] == pid, "Different fixture")
        before = observe(PREP[0])
        for key, ident in SEQUENCE:
            if key != "inherited":
                require(command("key", key) == "keyed", "Missing real row keyboard event")
            after = observe(ident)
            delta = transition(before, after, ident, key)
            probe["focus"].append(dict(key=key, id=ident, observed=last["focused_id"],
                candidates=last["focus_observation"]["candidates"], state=after, delta=delta))
            save()
            before = after
        probe["status"] = "passed"
        require(directory_rows_probe_passed(dict(requested_text_scale=percent,
            directory_entry_reachability=previous, directory_rows_reachability=probe)),
            "Incomplete nested row receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
