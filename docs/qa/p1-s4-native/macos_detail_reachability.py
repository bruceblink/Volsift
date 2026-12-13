"""Observe actual fixed drawer actions and their bidirectional native focus.

Only the initial AX seed is setup. A posted key without an observed focused,
enabled and fully visible target is a failure, not a retry opportunity.
"""
import json
import time

from macos_reachability import contains, node, rect, require

ACTIONS = "finding-detail-actions"
SHEET = "finding-detail-sheet"
CLOSE = "close-finding-detail"
COPY = "sheet-copy-path"
SEQUENCE = (("setup", CLOSE), ("tab", COPY), ("shift-tab", CLOSE))


def validate_geometry(window, actions, buttons, percent):
    window, actions = rect(window), rect(actions)
    require(abs(window[2] - 980) <= 2 and abs(window[3] - 640) <= 2,
            "Wrong native detail window size")
    require(contains(window, actions), "Detail action area outside window")
    require(isinstance(buttons, dict) and set(buttons) == {CLOSE, COPY},
            "Missing exact detail action geometry")
    for ident, bounds in buttons.items():
        require(rect(bounds)[3] >= 38 * percent / 100 and contains(actions, bounds),
                f"Detail action clipped or outside action area: {ident}")
    a, b = buttons[CLOSE], buttons[COPY]
    require(a[0] + a[2] <= b[0] + 1 or b[0] + b[2] <= a[0] + 1
            or a[1] + a[3] <= b[1] + 1 or b[1] + b[3] <= a[1] + 1,
            "Detail actions overlap")


def observe_geometry(data, pid, percent):
    require(data.get("pid") == pid and
            data.get("coordinate_space") == "macOS AX screen points",
            "Wrong detail process or coordinate space")
    state = data.get("window_state", {})
    require(state.get("pid") == pid and state.get("frontmost_pid") == pid and
            state.get("application_active") is True and state.get("window_focused") is True,
            "Detail fixture is not the foreground window")
    node(data, SHEET)
    group = node(data, ACTIONS)
    buttons = {}
    for ident in (CLOSE, COPY):
        action = node(data, ident)
        require(action.get("enabled") is True, f"Disabled detail action: {ident}")
        buttons[ident] = rect(action.get("bounds"))
    window, bounds = rect(data.get("window_bounds")), rect(group.get("bounds"))
    validate_geometry(window, bounds, buttons, percent)
    return {"window_bounds": window, "actions_bounds": bounds, "buttons": buttons}


def detail_actions_probe_passed(child):
    try:
        percent = child.get("requested_text_scale")
        probe = child.get("detail_actions_reachability", {})
        require(percent in (100, 200) and probe.get("status") == "passed"
                and probe.get("text_scale_percent") == percent,
                "Missing passing detail action probe")
        require(type(probe.get("pid")) is int and probe["pid"] > 0,
                "Missing detail process identity")
        focus = probe.get("focus", [])
        require([(item.get("input"), item.get("control")) for item in focus]
                == list(SEQUENCE), "Incomplete detail focus sequence")
        for item in focus:
            require(item.get("observed_focus_id") == item["control"]
                    and item.get("window_bounds") == probe.get("window_bounds")
                    and item.get("actions_bounds") == probe.get("actions_bounds"),
                    "Detail focus or geometry changed")
            validate_geometry(item["window_bounds"], item["actions_bounds"],
                              item["buttons"], percent)
        return True
    except (RuntimeError, TypeError, KeyError, AttributeError):
        return False


def run_detail_actions_probe(command, pid, percent, probe, save):
    require(percent in (100, 200), "Unsupported detail text scale")
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 scope="fixed drawer actions: setup, Tab, Shift+Tab", focus=[])
    save()
    last = {}

    def read():
        nonlocal last
        last = json.loads(command("reachability-list"))
        return observe_geometry(last, pid, percent)

    def observe(expected):
        deadline = time.monotonic() + 8
        while True:
            try:
                geometry = read()
                require(geometry["window_bounds"] == probe["window_bounds"] and
                        geometry["actions_bounds"] == probe["actions_bounds"],
                        "Detail geometry changed during keyboard input")
                if last.get("focused_id") == expected:
                    return geometry
            except RuntimeError as exc:
                probe["last_observation_error"] = str(exc)
            if time.monotonic() >= deadline:
                raise RuntimeError(f"Expected fully visible detail focus: {expected}")
            time.sleep(0.2)

    try:
        initial = read()
        probe["window_bounds"] = initial["window_bounds"]
        probe["actions_bounds"] = initial["actions_bounds"]
        save()
        for key, expected in SEQUENCE:
            if key == "setup":
                require(command("seed-focus", CLOSE) == "seeded", "Detail setup focus failed")
            else:
                require(command("key", key) == "keyed", f"Missing native detail key: {key}")
            geometry = observe(expected)
            probe["focus"].append(dict(geometry, input=key, control=expected,
                                       observed_focus_id=last.get("focused_id"),
                                       observation=last.get("focus_observation")))
            save()
        probe["status"] = "passed"
        require(detail_actions_probe_passed({"requested_text_scale": percent,
                                             "detail_actions_reachability": probe}),
                "Incomplete detail action receipt")
    except Exception as exc:
        probe["status"] = "failed"
        probe["error"] = str(exc)
        probe["last_snapshot"] = last
        raise
    finally:
        save()
