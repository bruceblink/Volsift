"""P7 fifth-round settings/primary navigation native reachability contract.

Only the actual macOS AX geometry and input helper can satisfy this probe.
The AX focus seed is setup, not a keyboard observation. A posted key or
wheel event without the expected observable state is a failure.
"""
import json
import math
import re
import time

VIEWPORT = "settings-scroll-viewport"
NAVIGATION = (
    "nav-overview", "nav-scan", "nav-findings", "nav-cleanup",
    "nav-activity", "nav-settings",
)
SETTINGS = (
    "settings-text-scale-100", "settings-text-scale-125",
    "settings-text-scale-150", "settings-text-scale-175",
    "settings-text-scale-200", "settings-choose-directory",
    "settings-include-hidden", "settings-exclude-hidden",
    "depth-down", "depth-up", "entries-down", "entries-up",
    "settings-open-activity",
)
DISABLED = (
    "settings-save", "settings-reload", "settings-set-default",
    "settings-clear-default",
)
MAX_WHEEL_STEPS = 12
MAX_SETUP_ATTEMPTS = 2
TOP = SETTINGS[0]
BOTTOM = SETTINGS[-1]

class ObservationTimeout(RuntimeError):
    """A valid native observation did not reach the requested state."""


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def rect(value):
    require(isinstance(value, list) and len(value) == 4 and
            all(type(v) in (int, float) and math.isfinite(v) for v in value) and
            value[2] > 0 and value[3] > 0,
            f"Invalid native rectangle: {value!r}")
    return value


def contains(outer, inner, tolerance=1.0):
    x, y, w, h = rect(outer)
    a, b, c, d = rect(inner)
    return (a >= x - tolerance and b >= y - tolerance and
            a + c <= x + w + tolerance and b + d <= y + h + tolerance)


def node(data, identifier):
    nodes = [n for n in data["nodes"] if n.get("id") == identifier]
    require(len(nodes) == 1, f"Missing/ambiguous native node: {identifier}")
    return nodes[0]


def validate_snapshot(data, pid, expected_window=None):
    require(isinstance(data, dict) and data.get("pid") == pid and
            data.get("coordinate_space") == "macOS AX screen points",
            "Wrong process or native coordinate space")
    state = data.get("window_state", {})
    require(state.get("pid") == pid and state.get("frontmost_pid") == pid and
            state.get("application_active") is True and state.get("window_focused") is True,
            "Reachability fixture is not the foreground window")
    window = rect(data.get("window_bounds"))
    require(abs(window[2] - 980) <= 2 and abs(window[3] - 640) <= 2,
            f"Wrong native minimum window: {window}")
    if expected_window is not None:
        require(window == expected_window, "Native window geometry changed")
    viewport = rect(node(data, VIEWPORT).get("bounds"))
    require(viewport[2] >= 80 and viewport[3] >= 80 and contains(window, viewport),
            f"Invalid bounded settings viewport: {viewport}")
    return window, viewport


def expected_controls(data):
    for ident in NAVIGATION + SETTINGS:
        require(node(data, ident).get("enabled") is True,
                f"Expected enabled fixture control: {ident}")
    for ident in DISABLED:
        require(node(data, ident).get("enabled") is False,
                f"Expected disabled fixture control: {ident}")
    return NAVIGATION + SETTINGS


def control_geometry(data, identifier, text_percent):
    target = node(data, identifier)
    require(target.get("enabled") is True, f"Disabled focused control: {identifier}")
    bounds = rect(target.get("bounds"))
    clip = (rect(data["window_bounds"]) if identifier in NAVIGATION
            else rect(node(data, VIEWPORT).get("bounds")))
    # Reject an offscreen/clipped sliver, even if the reported rect is
    # contained. The ordinary GPUI medium button exceeds this minimum.
    require(bounds[3] >= 24 * text_percent / 100,
            f"Control height clipped at {identifier}: {bounds}")
    require(contains(clip, bounds),
            f"Focused/target control outside viewport: {identifier} {bounds} vs {clip}")
    return {"control": identifier, "bounds": bounds, "clip": clip}


def visible(data, identifier, text_percent):
    try:
        control_geometry(data, identifier, text_percent)
        return True
    except RuntimeError:
        return False


def needed_direction(bounds, viewport):
    x, y, w, h = rect(bounds)
    vx, vy, vw, vh = rect(viewport)
    require(x >= vx - 1 and x + w <= vx + vw + 1 and h <= vh + 1,
            "Control cannot be fully revealed by vertical scrolling")
    if y < vy - 1:
        return "up"
    if y + h > vy + vh + 1:
        return "down"
    raise RuntimeError("Control is vertically visible but failed geometry validation")


def movement(before, after, direction):
    delta = rect(after)[1] - rect(before)[1]
    return delta <= -2 if direction == "down" else delta >= 2


def validate_wheel(posted, pid, viewport, window, direction, anchor):
    anchor = rect(anchor)
    require(posted.get("point_policy") == "measured-settings-left-padding" and
            posted.get("anchor_bounds") == anchor and
            anchor[0] - viewport[0] >= 10 and
            anchor[0] + anchor[2] <= viewport[0] + viewport[2],
            "Missing measured settings wheel padding")
    expected_x = (viewport[0] + anchor[0]) / 2
    expected_y = viewport[1] + viewport[3] / 2
    require(posted.get("pid") == pid and posted.get("viewport") == VIEWPORT and
            posted.get("direction") == direction and posted.get("posted") is True and
            posted.get("bounds") == viewport and posted.get("window_bounds") == window,
            "Wheel posting receipt identity/geometry mismatch")
    point = posted.get("point")
    require(isinstance(point, list) and len(point) == 2 and
            all(type(v) in (int, float) and math.isfinite(v) for v in point) and
            abs(point[0] - expected_x) <= 2 and abs(point[1] - expected_y) <= 2,
            "Native wheel pointer outside measured settings padding")


def paired_movement(event):
    """Both body endpoints must translate together, without resizing."""
    before, after = rect(event["before"]), rect(event["after"])
    top_before, top_after = rect(event["anchor_before"]), rect(event["anchor_after"])
    bottom_before, bottom_after = rect(event["bottom_before"]), rect(event["bottom_after"])
    pairs = ((top_before, top_after), (bottom_before, bottom_after))
    target_pair = pairs[0] if event["target"] == TOP else pairs[1]
    return (event["target"] in (TOP, BOTTOM)
            and (before, after) == target_pair
            and all(a[0] == b[0] and a[2:] == b[2:] and movement(a, b, event["direction"])
                    for a, b in pairs)
            and abs((top_after[1] - top_before[1]) -
                    (bottom_after[1] - bottom_before[1])) <= 1)


def expected_focus_sequence():
    order = NAVIGATION + SETTINGS
    return ([("setup", order[0])]
            + [("tab", ident) for ident in order[1:] + order[:1]]
            + [("shift-tab", ident) for ident in reversed(order[1:])]
            + [("shift-tab", order[0])])


def empty_focus_observation(observation):
    """Distinguish no focused element from the helper's ambiguous empty ID."""
    if not isinstance(observation, dict):
        return False
    routes = observation.get("routes")
    return (observation.get("candidates") == []
            and observation.get("focused_nodes") == []
            and isinstance(routes, dict)
            and set(routes) == {"application", "window", "system"}
            and all(isinstance(route, dict) and route.get("id") == ""
                    and route.get("role") in ("", "AXWindow", "AXApplication")
                    for route in routes.values()))


def settings_probe_passed(child):
    """Validate the persisted case, not merely a status flag or event count."""
    try:
        percent = child.get("requested_text_scale")
        probe = child.get("settings_reachability", {})
        require(percent in (100, 200) and probe.get("text_scale_percent") == percent
                and probe.get("status") == "passed"
                and probe.get("tab_cycle_verified") is True,
                "Missing passing settings case")
        require(probe.get("expected_tab_order") == list(NAVIGATION + SETTINGS)
                and probe.get("disabled_controls") == list(DISABLED),
                "Missing explicit focus order or disabled controls")
        require(type(probe.get("pid")) is int and probe["pid"] > 0,
                "Missing fixture PID")
        window = rect(probe.get("window_bounds"))
        viewport = rect(probe.get("viewport_bounds"))
        require(abs(window[2] - 980) <= 2 and abs(window[3] - 640) <= 2
                and viewport[2] >= 80 and viewport[3] >= 80
                and contains(window, viewport), "Invalid persisted viewport")
        focus = probe.get("focus", [])
        setup = probe.get("focus_setup_attempts", [])
        require(1 <= len(setup) <= MAX_SETUP_ATTEMPTS
                and setup[-1] == {"status": "observed", "focused_id": NAVIGATION[0]}
                and all(attempt.get("status") == "unobserved"
                        and attempt.get("focused_id") == ""
                        and empty_focus_observation(attempt.get("observation"))
                        for attempt in setup[:-1]),
                "Missing or invalid native focus setup history")
        require([(step.get("input"), step.get("control")) for step in focus]
                == expected_focus_sequence(), "Incomplete or incorrect focus cycle")
        for step in focus:
            ident = step["control"]
            require(step.get("observed_focus_id") == ident
                    and step.get("clip") == (window if ident in NAVIGATION else viewport)
                    and rect(step.get("bounds"))[3] >= 24 * percent / 100
                    and contains(step["clip"], step["bounds"]),
                    f"Missing reachable native focus evidence: {ident}")
        overflow = probe.get("overflow_observed")
        require(type(overflow) is bool and (percent == 100 or overflow),
                "Missing overflow observation")
        for label, ident in (("top", TOP), ("bottom", BOTTOM)):
            geometry = probe.get(f"{label}_geometry", {})
            require(geometry.get("control") == ident and geometry.get("clip") == viewport
                    and rect(geometry.get("bounds"))[3] >= 24 * percent / 100
                    and contains(viewport, geometry["bounds"]),
                    f"Missing fully reachable {label} control")
        positions = ("top", "bottom") if overflow else ("top",)
        captures = probe.get("captures", [])
        require([item.get("file") for item in captures]
                == [f"p7-settings-{pos}.png" for pos in positions],
                "Missing settings capture positions")
        hashes = [item.get("sha256") for item in captures]
        require(all(isinstance(digest, str) and re.fullmatch(r"[0-9a-f]{64}", digest)
                    for digest in hashes) and len(set(hashes)) == len(hashes),
                "Invalid or duplicate settings capture evidence")
        wheel = probe.get("wheel", [])
        phases = {"seek-top": TOP, "seek-bottom": BOTTOM, "return-top": TOP}
        phase_order = list(phases)
        observed_phases = []
        for event in wheel:
            direction = event.get("direction")
            phase = event.get("phase")
            require(phase in phases and event.get("target") == phases[phase]
                    and direction == needed_direction(event.get("before"), viewport)
                    and paired_movement(event),
                    "Missing observed native wheel movement")
            observed_phases.append(phase_order.index(phase))
            validate_wheel(event["posted"], probe["pid"], viewport, window, direction,
                           event["anchor_before"])
        require(observed_phases == sorted(observed_phases), "Invalid wheel phase order")
        if overflow:
            require(probe.get("wheel_round_trip_verified") is True and
                    any(e["phase"] == "seek-bottom" and e["direction"] == "down" for e in wheel) and
                    any(e["phase"] == "return-top" and e["direction"] == "up" for e in wheel),
                    "Missing actual wheel round trip")
        else:
            require(all(e["phase"] == "seek-top" for e in wheel), "Unexpected wheel phase")
        return True
    except (RuntimeError, TypeError, KeyError, AttributeError):
        return False


def run_settings_probe(command, pid, text_percent, probe, save, capture):
    """Run one bounded native settings case. Persist diagnostics as they occur."""
    require(text_percent in (100, 200), "Unexpected settings test scale")
    probe.update(status="failed", pid=pid, text_scale_percent=text_percent,
                 scope="macOS settings and six primary navigation controls",
                 wheel=[], focus=[], captures=[], focus_setup_attempts=[])
    save()
    last = {}
    expected_window = None
    expected_viewport = None

    def read():
        nonlocal expected_window, expected_viewport, last
        raw = command("reachability-list")
        require(raw is not None, "Missing native reachability tree")
        data = json.loads(raw)
        window, viewport = validate_snapshot(data, pid, expected_window)
        if expected_window is None:
            expected_window = window
            expected_viewport = viewport
        require(viewport == expected_viewport, "Settings viewport changed during input")
        last = data
        return data

    def observe(predicate, reason, timeout=8):
        deadline = time.monotonic() + timeout
        while True:
            data = read()
            try:
                if predicate(data):
                    return data
            except RuntimeError as exc:
                probe["last_observation_error"] = str(exc)
            if time.monotonic() >= deadline:
                raise ObservationTimeout(reason)
            time.sleep(0.2)

    def scroll_to(identifier, phase):
        for _ in range(MAX_WHEEL_STEPS + 1):
            data = read()
            if visible(data, identifier, text_percent):
                return data
            require(_ < MAX_WHEEL_STEPS,
                    f"Native wheel budget exhausted: {identifier}")
            before = rect(node(data, identifier).get("bounds"))
            window, viewport = validate_snapshot(data, pid, expected_window)
            direction = needed_direction(before, viewport)
            anchor_before = rect(node(data, TOP).get("bounds"))
            posted = json.loads(command("wheel", VIEWPORT, direction))
            validate_wheel(posted, pid, viewport, window, direction, anchor_before)
            event = {"target": identifier, "phase": phase, "direction": direction,
                     "before": before, "anchor_before": anchor_before,
                     "bottom_before": rect(node(data, BOTTOM).get("bounds")),
                     "posted": posted}
            probe["wheel"].append(event)
            save()
            # Do not send another physical input until two consecutive
            # fresh AX observations agree on the translated geometry.
            previous = None

            def stable_movement(d):
                nonlocal previous
                current = (rect(node(d, identifier).get("bounds")),
                           rect(node(d, TOP).get("bounds")),
                           rect(node(d, BOTTOM).get("bounds")))
                candidate = dict(event, after=current[0], anchor_after=current[1],
                                 bottom_after=current[2])
                stable = paired_movement(candidate) and current == previous
                previous = current
                return stable

            observed = observe(
                stable_movement,
                f"Native wheel did not move content {direction}: {identifier}",
            )
            event["after"] = rect(node(observed, identifier).get("bounds"))
            event["anchor_after"] = rect(node(observed, TOP).get("bounds"))
            event["bottom_after"] = rect(node(observed, BOTTOM).get("bounds"))
            save()
        raise RuntimeError("Unreachable scroll loop end")

    def focused(identifier, label, seen=None):
        def predicate(data):
            if seen is not None:
                seen.add(data.get("focused_id") == "" and
                         empty_focus_observation(data.get("focus_observation")))
            return (data.get("focused_id") == identifier and
                    bool(control_geometry(data, identifier, text_percent)))

        data = observe(predicate,
                       f"{label}: expected reachable focus {identifier}")
        geometry = control_geometry(data, identifier, text_percent)
        probe["focus"].append(dict(geometry, input=label,
                                   observed_focus_id=data.get("focused_id"),
                                   observation=data.get("focus_observation")))
        save()

    try:
        initial = read()
        order = expected_controls(initial)
        probe["expected_tab_order"] = list(order)
        probe["disabled_controls"] = list(DISABLED)
        probe["window_bounds"] = initial["window_bounds"]
        probe["viewport_bounds"] = node(initial, VIEWPORT)["bounds"]
        save()

        top = scroll_to(TOP, "seek-top")
        probe["top_geometry"] = control_geometry(top, TOP, text_percent)
        overflow = not visible(top, BOTTOM, text_percent)
        require(text_percent != 200 or overflow,
                "200% fixture must exercise actual overflowing settings content")
        probe["overflow_observed"] = overflow
        save()
        capture("top", probe["captures"])
        if overflow:
            first = len(probe["wheel"])
            bottom = scroll_to(BOTTOM, "seek-bottom")
            require(len(probe["wheel"]) > first, "Missing downward wheel movement")
            probe["bottom_geometry"] = control_geometry(bottom, BOTTOM, text_percent)
            save()
            capture("bottom", probe["captures"])
            first = len(probe["wheel"])
            scroll_to(TOP, "return-top")
            require(len(probe["wheel"]) > first, "Missing upward wheel movement")
            probe["wheel_round_trip_verified"] = True
        else:
            probe["bottom_geometry"] = control_geometry(top, BOTTOM, text_percent)
        save()

        # AX can acknowledge the setup request without publishing any
        # focused control (observed in hosted 980x640 at 100%). Permit one
        # bounded repeat only for that empty observation, before any Tab.
        # Wrong focus, clipped focus, wrong owner and actual input failures
        # still fail without retry; never replay a physical input.
        for attempt in range(MAX_SETUP_ATTEMPTS):
            require(command("seed-focus", NAVIGATION[0]) == "seeded",
                    "Native focus setup failed")
            seen = set()
            try:
                focused(NAVIGATION[0], "setup", seen)
            except ObservationTimeout:
                empty = seen == {True}
                probe["focus_setup_attempts"].append({
                    "status": "unobserved" if empty else "wrong-focus",
                    "focused_id": last.get("focused_id"),
                    "observation": last.get("focus_observation"),
                })
                save()
                if not empty or attempt + 1 == MAX_SETUP_ATTEMPTS:
                    raise
            else:
                probe["focus_setup_attempts"].append({
                    "status": "observed", "focused_id": NAVIGATION[0]})
                save()
                break
        for key, ident in expected_focus_sequence()[1:]:
            require(command("key", key) == "keyed", f"Missing native {key} posting")
            focused(ident, key)
        require(len(probe["focus"]) == len(expected_focus_sequence()),
                "Incomplete native focus cycle")
        probe["status"] = "passed"
        probe["tab_cycle_verified"] = True
    except Exception as exc:
        probe["error"] = str(exc)
        probe["last_snapshot"] = last
        raise
    finally:
        save()
