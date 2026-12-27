"""P7: native disk overview body scroll, not a scan execution or focus test."""
import json
import math
import re
import time

from macos_reachability import contains, needed_direction, node, rect, require

VIEWPORT = "overview-scroll-viewport"
START = "usage-back"
HEADING = "overview-heading"
BOTTOM = "overview-scan-report"
CONTROLS = ("overview-choose-directory", "overview-copy-root-path",
            "overview-quick-scan", "overview-start-scan")
MAX_STEPS = 24


def read_state(data, pid, percent):
    state = data["window_state"]
    require(data["pid"] == pid and data["coordinate_space"] == "macOS AX screen points"
            and state["pid"] == state["frontmost_pid"] == pid
            and state["application_active"] is True and state["window_focused"] is True,
            "Wrong overview fixture owner or foreground")
    start = node(data, START)
    require(start["role"] == "AXButton" and start["enabled"] is False, "Expected root usage browser")
    heading = node(data, HEADING)
    require("磁盘概览" in heading["labels"], "Missing overview heading")
    items = {}
    for ident in CONTROLS:
        target = node(data, ident)
        require(target["enabled"] is True and target["role"] == "AXButton",
                "Expected enabled overview control: " + ident)
        items[ident] = rect(target["bounds"])
    bottom = node(data, BOTTOM)
    require(bottom["role"] == "AXGroup" and "扫描报告" in bottom["labels"],
            "Missing overview scan report")
    return validate_state(dict(window=rect(data["window_bounds"]),
                               viewport=rect(node(data, VIEWPORT)["bounds"]),
                               start=rect(start["bounds"]), heading=rect(heading["bounds"]),
                               bottom=rect(bottom["bounds"]), controls=items), percent)


def validate_state(s, percent):
    window, viewport = rect(s["window"]), rect(s["viewport"])
    require(percent in (100, 200) and abs(window[2] - 980) <= 2
            and abs(window[3] - 640) <= 2 and viewport[2] >= 80
            and viewport[3] >= 80 and contains(window, viewport),
            "Invalid overview viewport")
    bounds = [rect(s[k]) for k in ("heading", "start", "bottom")]
    require(all(r[3] >= 12 * percent / 100 for r in bounds)
            and bounds[1][1] + bounds[1][3] <= bounds[2][1],
            "Invalid overview endpoints")
    require(set(s["controls"]) == set(CONTROLS), "Missing overview controls")
    for r in s["controls"].values():
        require(rect(r)[3] >= 24 * percent / 100, "Clipped overview control")
        if percent == 100:
            require(contains(window, r) and r[1] + r[3] <= viewport[1] + 1,
                    "Default overview controls must stay above the viewport")
    if percent == 100:
        require(contains(window, s["heading"])
                and s["heading"][1] + s["heading"][3] <= viewport[1] + 1,
                "Default overview heading must stay above the viewport")
    return s


def top_key(percent):
    return "start" if percent == 100 else "heading"


def moved(before, after, direction, percent):
    require(before["window"] == after["window"] and before["viewport"] == after["viewport"],
            "Overview viewport moved")
    pairs = [(before[k], after[k]) for k in ("start", "bottom")]
    if percent == 100:
        require(before["heading"] == after["heading"] and before["controls"] == after["controls"],
                "Fixed overview controls moved")
    else:
        pairs.append((before["heading"], after["heading"]))
        pairs.extend((before["controls"][k], after["controls"][k]) for k in CONTROLS)
    require(all(a[0] == b[0] and a[2:] == b[2:] for a, b in pairs),
            "Overview content changed shape")
    shifts = [b[1] - a[1] for a, b in pairs]
    require(max(shifts) - min(shifts) <= 1, "Overview content did not move together")
    return min(shifts) >= 2 if direction == "up" else max(shifts) <= -2


def validate_post(post, state, pid, direction):
    viewport, anchor = state["viewport"], state["bottom"]
    require(post.get("pid") == pid and post.get("viewport") == VIEWPORT
            and post.get("direction") == direction and post.get("posted") is True
            and post.get("window_bounds") == state["window"]
            and post.get("bounds") == viewport and post.get("anchor_bounds") == anchor
            and post.get("point_policy") == "measured-overview-left-padding"
            and anchor[0] - viewport[0] >= 10
            and anchor[0] + anchor[2] <= viewport[0] + viewport[2],
            "Wrong overview wheel receipt or padding")
    point = post.get("point")
    require(isinstance(point, list) and len(point) == 2
            and all(type(v) in (int, float) and math.isfinite(v) for v in point)
            and abs(point[0] - (viewport[0] + anchor[0]) / 2) <= 2
            and abs(point[1] - (viewport[1] + viewport[3] / 2)) <= 2,
            "Overview wheel outside measured padding")


def overview_probe_passed(child):
    try:
        percent = child["requested_text_scale"]
        p = child["overview_reachability"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] > 0, "Missing overview case")
        top, bottom, returned = [validate_state(p[k], percent)
                                 for k in ("top", "bottom", "returned")]
        key = top_key(percent)
        require(contains(top["viewport"], top[key])
                and contains(bottom["viewport"], bottom["bottom"])
                and contains(returned["viewport"], returned[key]), "Missing overview endpoints")
        overflow = not contains(top["viewport"], top["bottom"])
        require(p["overflow_observed"] is overflow and (percent == 100 or overflow),
                "Missing overview overflow")
        captures = p["captures"]
        names = ("top", "bottom") if overflow else ("top",)
        hashes = [c["sha256"] for c in captures]
        require([c["file"] for c in captures] == ["p7-overview-" + n + ".png" for n in names]
                and all(isinstance(h, str) and re.fullmatch(r"[0-9a-f]{64}", h) for h in hashes)
                and len(set(hashes)) == len(hashes), "Missing unique overview screenshots")
        events = p["wheel"]
        if not overflow:
            return not events and top == bottom == returned
        state = top
        phases = []
        for event in events:
            direction = event["direction"]
            require(direction in ("down", "up") and event["before"] == state,
                    "Broken overview wheel chain")
            target = "bottom" if direction == "down" else key
            require(needed_direction(state[target], state["viewport"]) == direction,
                    "Wrong overview wheel direction")
            validate_post(event["posted"], state, p["pid"], direction)
            state = validate_state(event["after"], percent)
            require(moved(event["before"], state, direction, percent), "No actual overview movement")
            phases.append(direction)
        down, up = phases.count("down"), phases.count("up")
        require(1 <= down <= MAX_STEPS and 1 <= up <= MAX_STEPS
                and phases == ["down"] * down + ["up"] * up
                and events[down - 1]["after"] == bottom and state == returned,
                "Incomplete overview wheel round trip")
        return True
    except (RuntimeError, KeyError, AttributeError, TypeError):
        return False


def run_overview_probe(command, pid, percent, probe, save, capture):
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
                    "Overview scroll target cannot be reached")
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
                require(time.monotonic() < deadline, "Native overview wheel did not move content")
                time.sleep(0.2)
            event["after"] = state = after
            save()
        raise RuntimeError("Overview wheel loop exhausted")

    try:
        key = top_key(percent)
        top = read()
        require(contains(top["viewport"], top[key]), "Overview did not open at body start")
        overflow = not contains(top["viewport"], top["bottom"])
        require(percent != 200 or overflow, "200% overview must exercise overflow")
        probe.update(top=top, overflow_observed=overflow)
        save()
        capture("top", probe["captures"])
        require(read() == top, "Overview changed during top capture")
        if overflow:
            bottom = seek(top, "bottom", "down")
            probe["bottom"] = bottom
            save()
            capture("bottom", probe["captures"])
            require(read() == bottom, "Overview changed during bottom capture")
            probe["returned"] = seek(bottom, key, "up")
        else:
            probe.update(bottom=top, returned=top)
        probe["status"] = "passed"
        require(overview_probe_passed({"requested_text_scale": percent, "overview_reachability": probe}),
                "Incomplete persisted overview receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
