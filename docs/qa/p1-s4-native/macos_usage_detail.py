"""P7: keyboard access to directory details and focus restoration after a sheet."""
import json
import time

from macos_reachability import contains, node, rect, require

DETAIL = "usage-detail"
COPY = "usage-copy-path"
CANDIDATE_DETAIL = "usage-candidate-detail"
CANDIDATE_SELECT = "usage-candidate-select"
SHEET = "finding-detail-sheet"
CLOSE = "close-finding-detail"
SEQUENCE = (
    ("setup", COPY),
    ("tab", CANDIDATE_DETAIL),
    ("tab", CANDIDATE_SELECT),
    ("shift-tab", CANDIDATE_DETAIL),
)


def observe_geometry(data, pid, percent, focused):
    require(data.get("pid") == pid
            and data.get("coordinate_space") == "macOS AX screen points",
            "Wrong directory detail process or coordinate space")
    state = data.get("window_state", {})
    require(state.get("pid") == pid and state.get("frontmost_pid") == pid
            and state.get("application_active") is True
            and state.get("window_focused") is True,
            "Directory detail fixture is not the foreground window")
    group = node(data, DETAIL)
    viewport = node(data, "overview-scroll-viewport")
    buttons = {}
    for ident in (COPY, CANDIDATE_DETAIL, CANDIDATE_SELECT):
        action = node(data, ident)
        require(action.get("enabled") is True, f"Disabled directory detail action: {ident}")
        buttons[ident] = rect(action.get("bounds"))
        require(buttons[ident][3] >= 30 * percent / 100
                and contains(rect(group.get("bounds")), action.get("bounds")),
                f"Directory detail action has invalid bounds: {ident}")
        if ident == focused:
            require(contains(rect(viewport.get("bounds")), action.get("bounds")),
                    f"Focused directory detail action clipped or outside its viewport: {ident}")
    return {
        "detail_bounds": rect(group.get("bounds")),
        "viewport_bounds": rect(viewport.get("bounds")),
        "buttons": buttons,
        "focused_control": focused,
    }


def usage_detail_probe_passed(child):
    try:
        percent = child.get("requested_text_scale")
        probe = child.get("usage_detail_reachability", {})
        require(percent in (100, 200) and probe.get("status") == "passed"
                and probe.get("text_scale_percent") == percent,
                "Missing passing directory detail probe")
        require(type(probe.get("pid")) is int and probe["pid"] > 0,
                "Missing directory detail process identity")
        focus = probe.get("focus", [])
        require([(item.get("input"), item.get("control")) for item in focus]
                == list(SEQUENCE), "Incomplete directory detail focus sequence")
        for item in focus:
            require(item.get("observed_focus_id") == item["control"]
                    and item.get("focused_control") == item["control"]
                    and item.get("viewport_bounds") == probe.get("viewport_bounds")
                    and contains(item["detail_bounds"], item["buttons"][item["control"]])
                    and contains(item["viewport_bounds"], item["buttons"][item["control"]]),
                    "Directory detail focus or geometry changed")
        restored = probe.get("focus_return", {})
        require(restored.get("observed_focus_id") == CANDIDATE_DETAIL
                and restored.get("focused_control") == CANDIDATE_DETAIL
                and restored.get("viewport_bounds") == probe.get("viewport_bounds")
                and contains(restored["detail_bounds"],
                             restored["buttons"][CANDIDATE_DETAIL])
                and contains(restored["viewport_bounds"],
                             restored["buttons"][CANDIDATE_DETAIL]),
                "Directory detail focus did not return to the opener")
        return True
    except (RuntimeError, TypeError, KeyError, AttributeError):
        return False


def run_usage_detail_probe(command, pid, percent, probe, save):
    require(percent in (100, 200), "Unsupported directory detail text scale")
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 scope="directory detail: path copy, candidate detail/select, sheet focus restoration",
                 focus=[], focus_return={})
    last = {}

    def read(focused):
        nonlocal last
        last = json.loads(command("reachability-list"))
        return observe_geometry(last, pid, percent, focused)

    def observe(expected):
        deadline = time.monotonic() + 15
        previous = None
        while time.monotonic() < deadline:
            geometry = read(expected)
            focused = last.get("focused_id") == expected
            stable = geometry == previous
            if focused and stable:
                return geometry
            previous = geometry if focused else None
            time.sleep(0.2)
        raise RuntimeError(f"Expected reachable directory detail focus: {expected}")

    def wait_node(identifier, absent=False):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            raw = command("reachability-list")
            data = json.loads(raw)
            present = any(item.get("id") == identifier for item in data.get("nodes", []))
            if present != absent:
                return data
            time.sleep(0.2)
        raise RuntimeError(f"Expected {'absent' if absent else 'present'} node: {identifier}")

    try:
        initial = observe(COPY) if command("seed-focus", COPY) == "seeded" else None
        require(initial is not None, "Directory detail focus setup failed")
        probe["detail_bounds"] = initial["detail_bounds"]
        probe["viewport_bounds"] = initial["viewport_bounds"]
        save()
        for key, expected in SEQUENCE:
            if key != "setup":
                require(command("key", key) == "keyed", f"Missing native directory detail key: {key}")
            geometry = initial if key == "setup" else observe(expected)
            probe["focus"].append(dict(geometry, input=key, control=expected,
                                        observed_focus_id=last.get("focused_id"),
                                        observation=last.get("focus_observation")))
            initial = geometry
            save()

        require(command("key", "enter") == "keyed", "Missing native candidate detail activation")
        wait_node(SHEET)
        require(command("invoke", CLOSE) == "invoked", "Missing native detail close action")
        wait_node(SHEET, absent=True)
        restored = observe(CANDIDATE_DETAIL)
        probe["focus_return"] = dict(restored, observed_focus_id=last.get("focused_id"),
                                     observation=last.get("focus_observation"))
        probe["status"] = "passed"
        require(usage_detail_probe_passed({"requested_text_scale": percent,
                                           "usage_detail_reachability": probe}),
                "Incomplete persisted directory detail receipt")
    except Exception as exc:
        probe["status"] = "failed"
        probe["error"] = str(exc)
        probe["last_snapshot"] = last
        raise
    finally:
        save()
