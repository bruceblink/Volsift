"""Native completed-scan focus cycle, independent of the real wheel probe."""
import json
import time

from macos_reachability import (
    NAVIGATION, MAX_SETUP_ATTEMPTS, ObservationTimeout, empty_focus_observation,
    contains, needed_direction, node, rect, require,
)
from macos_scan_reachability import (
    BOTTOM, CONTROLS, read_state, validate_state, moved,
)

ORDER = NAVIGATION + CONTROLS + (BOTTOM,)
DISABLED = "view-scan-warnings"


def sequence():
    return ([("setup", ORDER[0])]
            + [("tab", ident) for ident in ORDER[1:] + ORDER[:1]]
            + [("shift-tab", ident) for ident in reversed(ORDER[1:])]
            + [("shift-tab", ORDER[0])])


def snapshot(data, pid, percent):
    scan = read_state(data, pid, percent)
    require(node(data, DISABLED).get("enabled") is False,
            "Warning control must be disabled in the completed fixture")
    require(not any(n.get("id") == "cancel-scan" for n in data["nodes"]),
            "Completed scan must not expose a cancel control")
    nav = {}
    for ident in NAVIGATION:
        n = node(data, ident)
        require(n.get("enabled") is True, "Disabled navigation control")
        nav[ident] = rect(n["bounds"])
    return validate({"scan": scan, "nav": nav}, percent)


def validate(state, percent):
    scan = validate_state(state["scan"], percent)
    nav = state["nav"]
    require(set(nav) == set(NAVIGATION), "Missing navigation geometry")
    for r in nav.values():
        require(rect(r)[3] >= 24 * percent / 100 and contains(scan["window"], r),
                "Navigation control clipped")
    return state


def geometry(state, ident, percent):
    scan = state["scan"]
    if ident in NAVIGATION:
        return state["nav"][ident], scan["window"]
    if ident in CONTROLS:
        return scan["controls"][ident], scan["window"] if percent == 100 else scan["viewport"]
    require(ident == BOTTOM, "Unexpected scan focus target")
    return scan["bottom"], scan["viewport"]


def focus_geometry(state, ident, percent):
    bounds, clip = geometry(state, ident, percent)
    require(rect(bounds)[3] >= 24 * percent / 100 and contains(clip, bounds),
            "Focused scan control is clipped: " + ident)
    return bounds, clip


def transition(before, after, ident, percent):
    """A focus target already visible must not move the body. A clipped
    target must have a real, consistent reveal displacement in its viewport."""
    require(before["nav"] == after["nav"], "Navigation geometry changed")
    focus_geometry(after, ident, percent)
    bounds, clip = geometry(before, ident, percent)
    if contains(clip, bounds):
        require(before["scan"] == after["scan"], "Visible focus shifted scan body")
        return None
    require(ident == BOTTOM or (ident in CONTROLS and percent == 200),
            "A fixed focus control is clipped")
    direction = needed_direction(bounds, clip)
    require(moved(before["scan"], after["scan"], direction, percent),
            "No real focus-reveal displacement")
    return direction


def scan_focus_probe_passed(child):
    try:
        percent = child["requested_text_scale"]
        p = child["scan_focus_reachability"]
        wheel = child["scan_reachability"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] == wheel["pid"] and p["pid"] > 0
                and p["expected_tab_order"] == list(ORDER)
                and p["disabled_controls"] == [DISABLED], "Missing scan focus case")
        setup = p["setup_attempts"]
        require(1 <= len(setup) <= MAX_SETUP_ATTEMPTS
                and setup[-1] == {"status": "observed", "focused_id": ORDER[0]}
                and all(a.get("status") == "unobserved" and a.get("focused_id") == ""
                        and empty_focus_observation(a.get("observation")) for a in setup[:-1]),
                "Invalid scan focus setup")
        focus = p["focus"]
        require([(s["input"], s["control"]) for s in focus] == sequence(),
                "Incorrect scan focus cycle")
        before = validate(p["initial"], percent)
        require(before["scan"] == wheel["returned"], "Scan focus did not start after wheel return")
        reveal = []
        for step in focus:
            ident = step["control"]
            after = validate(step["state"], percent)
            bounds, clip = focus_geometry(after, ident, percent)
            require(step["observed_focus_id"] == ident
                    and step["observation"]["candidates"] == [ident]
                    and step["bounds"] == bounds and step["clip"] == clip,
                    "Missing real scan focus geometry")
            direction = transition(before, after, ident, percent)
            require(step["reveal"] == direction, "Wrong scan focus reveal receipt")
            reveal.append(direction)
            before = after
        require("down" in reveal and (percent == 100 or "up" in reveal),
                "Missing automatic focus-driven scroll")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, IndexError):
        return False


def run_scan_focus_probe(command, pid, percent, wheel, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 expected_tab_order=list(ORDER), disabled_controls=[DISABLED],
                 focus=[], setup_attempts=[])
    save()
    last = {}

    def read():
        nonlocal last
        last = json.loads(command("reachability-list"))
        return snapshot(last, pid, percent)

    def observe(ident, seen=None):
        deadline = time.monotonic() + 8
        previous = None
        while True:
            state = read()
            if seen is not None:
                seen.add(last.get("focused_id") == "" and
                         empty_focus_observation(last.get("focus_observation")))
            if last.get("focused_id") == ident:
                try:
                    focus_geometry(state, ident, percent)
                    if previous == state:
                        return state
                except RuntimeError:
                    pass
            previous = state if last.get("focused_id") == ident else None
            if time.monotonic() >= deadline:
                raise ObservationTimeout("Expected reachable scan focus: " + ident)
            time.sleep(0.2)

    def append(state, before, key, ident):
        bounds, clip = focus_geometry(state, ident, percent)
        probe["focus"].append(dict(input=key, control=ident,
                                   observed_focus_id=last["focused_id"],
                                   observation=last["focus_observation"],
                                   state=state, bounds=bounds, clip=clip,
                                   reveal=transition(before, state, ident, percent)))
        save()

    try:
        initial = read()
        require(initial["scan"] == wheel["returned"], "Scan changed after wheel return")
        probe["initial"] = initial
        save()
        for attempt in range(MAX_SETUP_ATTEMPTS):
            require(command("seed-focus", ORDER[0]) == "seeded", "Scan focus setup failed")
            seen = set()
            try:
                state = observe(ORDER[0], seen)
            except ObservationTimeout:
                empty = seen == {True}
                probe["setup_attempts"].append(dict(
                    status="unobserved" if empty else "wrong-focus",
                    focused_id=last.get("focused_id"), observation=last.get("focus_observation")))
                save()
                if not empty or attempt + 1 == MAX_SETUP_ATTEMPTS:
                    raise
            else:
                probe["setup_attempts"].append(dict(status="observed", focused_id=ORDER[0]))
                append(state, initial, "setup", ORDER[0])
                break
        for key, ident in sequence()[1:]:
            require(read() == state, "Scan geometry changed before next key")
            require(command("key", key) == "keyed", "Missing native scan key posting")
            after = observe(ident)
            append(after, state, key, ident)
            state = after
        probe["status"] = "passed"
        require(scan_focus_probe_passed(dict(requested_text_scale=percent,
                scan_reachability=wheel, scan_focus_reachability=probe)),
                "Incomplete scan focus receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
