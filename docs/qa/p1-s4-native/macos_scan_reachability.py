"""P7: native completed-scan body scroll, not a scan execution or focus test."""
import json
import math
import re
import time

from macos_reachability import contains, needed_direction, node, rect, require

VIEWPORT = "scan-scroll-viewport"
PHASE = "scan-phase"
SCOPE = "scan-scope-label"
BOTTOM = "view-scan-results"
CONTROLS = ("choose-directory", "start-scan")
MAX_STEPS = 12


def read_state(data, pid, percent):
    state = data["window_state"]
    require(data["pid"] == pid and data["coordinate_space"] == "macOS AX screen points"
            and state["pid"] == state["frontmost_pid"] == pid
            and state["application_active"] is True and state["window_focused"] is True,
            "Wrong scan fixture owner or foreground")
    phase = node(data, PHASE)
    require("扫描完成" in phase["labels"], "Expected completed scan")
    scope = node(data, SCOPE)
    require("当前扫描范围" in scope["labels"], "Missing scan scope label")
    items = {}
    for ident in CONTROLS + (BOTTOM,):
        target = node(data, ident)
        require(target["enabled"] is True and target["role"] == "AXButton",
                "Expected enabled scan control: " + ident)
        items[ident] = rect(target["bounds"])
    return validate_state(dict(window=rect(data["window_bounds"]),
                               viewport=rect(node(data, VIEWPORT)["bounds"]),
                               phase=rect(phase["bounds"]), scope=rect(scope["bounds"]),
                               bottom=items.pop(BOTTOM), controls=items), percent)


def validate_state(s, percent):
    window, viewport = rect(s["window"]), rect(s["viewport"])
    require(percent in (100, 200) and abs(window[2] - 980) <= 2
            and abs(window[3] - 640) <= 2 and viewport[2] >= 80
            and viewport[3] >= 80 and contains(window, viewport),
            "Invalid scan viewport")
    bounds = [rect(s[k]) for k in ("scope", "phase", "bottom")]
    require(all(r[3] >= 12 * percent / 100 for r in bounds)
            and bounds[1][1] + bounds[1][3] <= bounds[2][1],
            "Invalid scan endpoints")
    require(set(s["controls"]) == set(CONTROLS), "Missing scan controls")
    for r in s["controls"].values():
        require(rect(r)[3] >= 24 * percent / 100, "Clipped scan control")
        if percent == 100:
            require(contains(window, r) and r[1] + r[3] <= viewport[1] + 1,
                    "Default scan controls must stay above the viewport")
    return s


def top_key(percent):
    return "phase" if percent == 100 else "scope"


def moved(before, after, direction, percent):
    require(before["window"] == after["window"] and before["viewport"] == after["viewport"],
            "Scan viewport moved")
    pairs = [(before[k], after[k]) for k in ("phase", "bottom")]
    if percent == 100:
        require(before["scope"] == after["scope"] and before["controls"] == after["controls"],
                "Fixed scan controls moved")
    else:
        pairs.append((before["scope"], after["scope"]))
        pairs.extend((before["controls"][k], after["controls"][k]) for k in CONTROLS)
    require(all(a[0] == b[0] and a[2:] == b[2:] for a, b in pairs),
            "Scan content changed shape")
    shifts = [b[1] - a[1] for a, b in pairs]
    require(max(shifts) - min(shifts) <= 1, "Scan content did not move together")
    return min(shifts) >= 2 if direction == "up" else max(shifts) <= -2


def validate_post(post, state, pid, direction):
    viewport, anchor = state["viewport"], state["phase"]
    require(post.get("pid") == pid and post.get("viewport") == VIEWPORT
            and post.get("direction") == direction and post.get("posted") is True
            and post.get("window_bounds") == state["window"]
            and post.get("bounds") == viewport and post.get("anchor_bounds") == anchor
            and post.get("point_policy") == "measured-scan-left-padding"
            and anchor[0] - viewport[0] >= 10
            and anchor[0] + anchor[2] <= viewport[0] + viewport[2],
            "Wrong scan wheel receipt or padding")
    point = post.get("point")
    require(isinstance(point, list) and len(point) == 2
            and all(type(v) in (int, float) and math.isfinite(v) for v in point)
            and abs(point[0] - (viewport[0] + anchor[0]) / 2) <= 2
            and abs(point[1] - (viewport[1] + viewport[3] / 2)) <= 2,
            "Scan wheel outside measured padding")


def scan_probe_passed(child):
    try:
        percent = child["requested_text_scale"]
        p = child["scan_reachability"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] > 0, "Missing scan case")
        top, bottom, returned = [validate_state(p[k], percent)
                                 for k in ("top", "bottom", "returned")]
        key = top_key(percent)
        require(contains(top["viewport"], top[key])
                and contains(bottom["viewport"], bottom["bottom"])
                and contains(returned["viewport"], returned[key]), "Missing scan endpoints")
        overflow = not contains(top["viewport"], top["bottom"])
        require(p["overflow_observed"] is overflow and (percent == 100 or overflow),
                "Missing scan overflow")
        captures = p["captures"]
        names = ("top", "bottom") if overflow else ("top",)
        hashes = [c["sha256"] for c in captures]
        require([c["file"] for c in captures] == ["p7-scan-" + n + ".png" for n in names]
                and all(isinstance(h, str) and re.fullmatch(r"[0-9a-f]{64}", h) for h in hashes)
                and len(set(hashes)) == len(hashes), "Missing unique scan screenshots")
        events = p["wheel"]
        if not overflow:
            return not events and top == bottom == returned
        state = top
        phases = []
        for event in events:
            direction = event["direction"]
            require(direction in ("down", "up") and event["before"] == state,
                    "Broken scan wheel chain")
            target = "bottom" if direction == "down" else key
            require(needed_direction(state[target], state["viewport"]) == direction,
                    "Wrong scan wheel direction")
            validate_post(event["posted"], state, p["pid"], direction)
            state = validate_state(event["after"], percent)
            require(moved(event["before"], state, direction, percent), "No actual scan movement")
            phases.append(direction)
        down, up = phases.count("down"), phases.count("up")
        require(1 <= down <= MAX_STEPS and 1 <= up <= MAX_STEPS
                and phases == ["down"] * down + ["up"] * up
                and events[down - 1]["after"] == bottom and state == returned,
                "Incomplete scan wheel round trip")
        return True
    except (RuntimeError, KeyError, AttributeError, TypeError):
        return False


def run_scan_probe(command, pid, percent, probe, save, capture):
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 wheel=[], captures=[])
    save()
    last = {}

    def read():
        nonlocal last
        last = json.loads(command("reachability-list"))
        return read_state(last, pid, percent)

    def seek(state, key, direction):
        for step in range(MAX_STEPS + 1):
            if contains(state["viewport"], state[key]):
                return state
            require(step < MAX_STEPS and needed_direction(state[key], state["viewport"]) == direction,
                    "Scan scroll target cannot be reached")
            post = json.loads(command("wheel", VIEWPORT, direction))
            validate_post(post, state, pid, direction)
            event = {"direction": direction, "before": state, "posted": post}
            probe["wheel"].append(event)
            save()
            deadline = time.monotonic() + 8
            previous = None
            while True:
                after = read()
                if moved(state, after, direction, percent) and after == previous:
                    break
                previous = after
                require(time.monotonic() < deadline, "Native scan wheel did not move content")
                time.sleep(0.2)
            event["after"] = state = after
            save()
        raise RuntimeError("Scan wheel loop exhausted")

    try:
        key = top_key(percent)
        top = read()
        require(contains(top["viewport"], top[key]), "Scan did not open at body start")
        overflow = not contains(top["viewport"], top["bottom"])
        require(percent != 200 or overflow, "200% scan must exercise overflow")
        probe.update(top=top, overflow_observed=overflow)
        save()
        capture("top", probe["captures"])
        require(read() == top, "Scan changed during top capture")
        if overflow:
            bottom = seek(top, "bottom", "down")
            probe["bottom"] = bottom
            save()
            capture("bottom", probe["captures"])
            require(read() == bottom, "Scan changed during bottom capture")
            probe["returned"] = seek(bottom, key, "up")
        else:
            probe.update(bottom=top, returned=top)
        probe["status"] = "passed"
        require(scan_probe_passed({"requested_text_scale": percent, "scan_reachability": probe}),
                "Incomplete persisted scan receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
