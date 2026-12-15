"""Native detail body reachability, separate from the fixed action Tab gate.

GPUI Kit 0.11.0 Sheet has one scrolling body between fixed siblings.
Its title row uses py_2 and its footer uses py_3 (REM-relative). The
stretched title and footer content AX rectangles define the bounded clip.
The native helper derives its own wheel point from the same fixed anchors.
No caller-supplied coordinates or programmatic scroll offsets are used.
"""
import json
import math
import re
import time

from macos_detail_reachability import (
    ACTIONS, SHEET, observe_geometry, validate_geometry,
)
from macos_reachability import contains, node, rect, require, needed_direction

HEADING = "finding-detail-heading"
START = "finding-detail-body-start"
END = "finding-detail-body-end"
LABELS = {
    HEADING: "发现项详情",
    START: "发现项识别信息",
    END: "此处为报告快照，不是实时文件状态。",
}
MAX_STEPS = 12


def bounds(data, ident):
    item = node(data, ident)
    if ident in LABELS:
        require(LABELS[ident] in item.get("labels", []), f"Wrong detail anchor: {ident}")
    return rect(item.get("bounds"))


def validate_state(state, percent):
    window = rect(state["window_bounds"])
    actions = rect(state["actions_bounds"])
    validate_geometry(window, actions, state["buttons"], percent)
    heading = rect(state["heading"])
    body, start, end = [rect(state[k]) for k in ("body", "start", "end")]
    require(contains(window, heading), "Detail heading outside window")
    x, _, width, _ = body
    top, bottom = heading[1] + heading[3], actions[1]
    band = [x, top, width, bottom - top]
    require(band[2] >= 80 and band[3] >= 160 and contains(window, band),
            "Invalid detail wheel band")
    for fixed in (heading, actions):
        require(fixed[0] >= x - 2 and fixed[0] + fixed[2] <= x + width + 2,
                "Detail fixed anchor outside body horizontal span")
    # py_2 = 0.5 REM and py_3 = 0.75 REM; the title stretches across
    # the title-row content height. No padding is counted as visible body.
    rem = 16 * percent / 100
    clip = [x, top + rem * 0.5, width, bottom - rem * 0.75 - (top + rem * 0.5)]
    require(clip[3] >= 80 and contains(band, clip), "Invalid bounded detail clip")
    require(contains(body, start) and contains(body, end) and
            start[1] + start[3] <= end[1] and
            all(r[3] >= 12 * percent / 100 for r in (start, end)),
            "Missing full ordered detail body anchor geometry")
    require(state.get("band") == band and state.get("clip") == clip,
            "Detail clip does not match fixed anchors")
    return state


def read_state(data, pid, percent):
    state = observe_geometry(data, pid, percent)
    state.update(heading=bounds(data, HEADING), body=bounds(data, SHEET),
                 start=bounds(data, START), end=bounds(data, END))
    x, _, w, _ = state["body"]
    top = state["heading"][1] + state["heading"][3]
    bottom = state["actions_bounds"][1]
    rem = 16 * percent / 100
    state["band"] = [x, top, w, bottom - top]
    state["clip"] = [x, top + rem * 0.5, w, bottom - rem * 0.75 - (top + rem * 0.5)]
    return validate_state(state, percent)


def fixed_matches(before, after):
    return all(before[k] == after[k] for k in
               ("window_bounds", "heading", "actions_bounds", "buttons", "band", "clip"))


def moved(before, after, direction):
    require(fixed_matches(before, after), "Fixed heading/footer changed during detail scroll")
    shifts = []
    for name in ("body", "start", "end"):
        a, b = before[name], after[name]
        require(a[0] == b[0] and a[2:] == b[2:], "Detail content changed shape during scroll")
        shifts.append(b[1] - a[1])
    require(max(shifts) - min(shifts) <= 1, "Detail anchors did not move together")
    return min(shifts) >= 2 if direction == "up" else max(shifts) <= -2


def validate_post(post, state, pid, direction):
    require(post.get("pid") == pid and post.get("viewport") == SHEET
            and post.get("direction") == direction and post.get("posted") is True
            and post.get("bounds") == state["band"]
            and post.get("window_bounds") == state["window_bounds"],
            "Wrong detail wheel receipt identity or geometry")
    point = post.get("point")
    x, y, w, h = state["clip"]
    require(isinstance(point, list) and len(point) == 2 and
            all(type(v) in (int, float) and math.isfinite(v) for v in point)
            and x < point[0] < x + w and y < point[1] < y + h,
            "Native detail wheel point outside body clip")


def detail_scroll_probe_passed(child):
    try:
        percent = child.get("requested_text_scale")
        p = child.get("detail_scroll_reachability", {})
        require(percent in (100, 200) and p.get("text_scale_percent") == percent
                and p.get("status") == "passed" and type(p.get("pid")) is int and p["pid"] > 0,
                "Missing detail body scroll case")
        top = validate_state(p["top"], percent)
        bottom = validate_state(p["bottom"], percent)
        returned = validate_state(p["returned"], percent)
        require(fixed_matches(top, bottom) and fixed_matches(top, returned)
                and contains(top["clip"], top["start"])
                and contains(bottom["clip"], bottom["end"])
                and contains(returned["clip"], returned["start"]),
                "Detail body endpoints or fixed actions not reachable")
        overflow = not contains(top["clip"], top["end"])
        require(p.get("overflow_observed") is overflow and (percent == 100 or overflow),
                "Missing enlarged detail overflow evidence")
        events = p["wheel"]
        names = ("top", "bottom") if overflow else ("top",)
        captures = p["captures"]
        require([c.get("file") for c in captures] == [f"p7-detail-body-{n}.png" for n in names],
                "Missing detail body capture states")
        hashes = [c.get("sha256") for c in captures]
        require(all(isinstance(h, str) and re.fullmatch(r"[0-9a-f]{64}", h) for h in hashes)
                and len(set(hashes)) == len(hashes), "Invalid or duplicate detail body images")
        if not overflow:
            require(not events and top == bottom == returned, "Unexpected no-overflow scroll evidence")
            return True
        state = top
        phases = []
        for event in events:
            phase = event["phase"]
            require(phase in ("down", "up"), "Invalid wheel phase")
            target = "end" if phase == "down" else "start"
            require(event["before"] == state
                    and needed_direction(state[target], state["clip"]) == phase,
                    "Wrong detail wheel starting geometry")
            validate_post(event["posted"], state, p["pid"], phase)
            state = validate_state(event["after"], percent)
            require(moved(event["before"], state, phase), "No actual detail body movement")
            phases.append(phase)
        require(1 <= phases.count("down") <= MAX_STEPS and 1 <= phases.count("up") <= MAX_STEPS
                and phases == ["down"] * phases.count("down") + ["up"] * phases.count("up")
                and events[phases.count("down") - 1]["after"] == bottom
                and state == returned, "Missing complete down/up detail scroll sequence")
        return True
    except (KeyError, TypeError, AttributeError, RuntimeError):
        return False


def run_detail_scroll_probe(command, pid, percent, probe, save, capture):
    require(percent in (100, 200), "Unsupported detail text scale")
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 scope="actual Sheet body wheel and fixed actions", wheel=[], captures=[])
    save()
    last = {}

    def read():
        nonlocal last
        last = json.loads(command("reachability-list"))
        return read_state(last, pid, percent)

    def seek(state, target, phase):
        for step in range(MAX_STEPS + 1):
            if contains(state["clip"], state[target]):
                return state
            require(step < MAX_STEPS and needed_direction(state[target], state["clip"]) == phase,
                    "Detail body endpoint cannot be reached within wheel budget")
            post = json.loads(command("wheel", SHEET, phase))
            validate_post(post, state, pid, phase)
            event = {"phase": phase, "before": state, "posted": post}
            probe["wheel"].append(event)
            save()
            deadline = time.monotonic() + 8
            previous = None
            while True:
                after = read()
                if moved(state, after, phase) and previous == after:
                    break
                previous = after
                require(time.monotonic() < deadline, "Native detail wheel did not move content")
                time.sleep(0.2)
            event["after"] = after
            state = after
            save()
        raise RuntimeError("Unreachable detail scroll loop end")

    try:
        top = read()
        require(contains(top["clip"], top["start"]), "Detail did not open at readable body start")
        overflow = not contains(top["clip"], top["end"])
        require(percent != 200 or overflow, "200% detail fixture must exercise overflow")
        probe.update(top=top, overflow_observed=overflow)
        save()
        capture("top", probe["captures"])
        require(read() == top, "Detail body geometry changed during top capture")
        if overflow:
            bottom = seek(top, "end", "down")
            probe["bottom"] = bottom
            save()
            capture("bottom", probe["captures"])
            require(read() == bottom, "Detail body geometry changed during bottom capture")
            returned = seek(bottom, "start", "up")
            probe["returned"] = returned
        else:
            probe.update(bottom=top, returned=top)
        probe["status"] = "passed"
        require(detail_scroll_probe_passed({"requested_text_scale": percent,
                                            "detail_scroll_reachability": probe}),
                "Incomplete detail scroll receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
