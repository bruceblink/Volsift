"""Native Tab reachability of the lower overview controls and finding rows."""
import json
import re
import time

from macos_reachability import contains, node, rect, require

VIEWPORT = "overview-scroll-viewport"
COPY = "usage-copy-path"
CYCLE = "overview-cycle-volume"
REFRESH = "overview-refresh-volumes"
ALL = "open-all-findings"
SHEET = "finding-detail-sheet"


def sequence(rows, controls):
    # The actual scan fixture deliberately never reads real volume capacity.
    # Start at the last enabled directory action; native Tab must skip any
    # disabled volume control rather than seeding a disabled AX button.
    volume = [ident for ident in (CYCLE, REFRESH) if controls[ident]["enabled"]]
    forward = volume + [ALL] + rows
    return ([("seed", COPY)] + [("tab", ident) for ident in forward]
            + [("shift-tab", ident) for ident in reversed(forward[:-1])]
            + [("shift-tab", COPY)]
            + [("tab", ident) for ident in volume + [ALL, rows[0]]])


def expected_role(ident):
    return "AXLink" if ident == ALL else "AXButton"


def validate_identity(state, percent):
    require(percent in (100, 200), "Unsupported overview text scale")
    window, viewport = rect(state["window"]), rect(state["viewport"])
    require(abs(window[2] - 980) <= 2 and abs(window[3] - 640) <= 2
            and contains(window, viewport), "Invalid overview window or viewport")
    rows = state["rows"]
    require(2 <= len(rows) <= 6 and len(set(rows)) == len(rows)
            and all(re.fullmatch(r"overview-finding-\d+", row) for row in rows),
            "Missing or duplicated overview finding rows")
    controls = state["controls"]
    require(set(controls) == set(rows) | {COPY, CYCLE, REFRESH, ALL},
            "Incomplete overview controls")
    require(all(type(controls[ident]["enabled"]) is bool for ident in (CYCLE, REFRESH)),
            "Unknown volume control state")
    for ident, control in controls.items():
        bounds = rect(control["bounds"])
        require(bounds[3] >= (60 if ident in rows else 16) * percent / 100
                and control["role"] == expected_role(ident)
                and (ident in (CYCLE, REFRESH) or control["enabled"] is True),
                "Invalid or disabled overview control: " + ident)
    require(rows == sorted(rows, key=lambda row: controls[row]["bounds"][1]),
            "Overview finding row order changed")
    labels = [" ".join(controls[row]["labels"]).replace("\\", "/") for row in rows]
    require(any("/project/target" in label for label in labels)
            and any("/z-secondary/target" in label for label in labels),
            "Missing known actual scan findings")


def read_state(data, pid, percent):
    native = data.get("window_state", {})
    require(data.get("pid") == pid and native.get("pid") == pid
            and native.get("frontmost_pid") == pid and native.get("application_active") is True
            and native.get("window_focused") is True
            and data.get("coordinate_space") == "macOS AX screen points",
            "Overview fixture lost foreground ownership")
    rows = sorted([n["id"] for n in data["nodes"]
                   if re.fullmatch(r"overview-finding-\d+", n.get("id", ""))],
                  key=lambda ident: rect(node(data, ident)["bounds"])[1])
    controls = {}
    for ident in [COPY, CYCLE, REFRESH, ALL] + rows:
        item = node(data, ident)
        require(item["role"] == expected_role(ident),
                "Unexpected overview control role: " + ident + " " + str(item["role"]))
        controls[ident] = dict(bounds=rect(item["bounds"]),
                               enabled=item.get("enabled"), labels=item["labels"], role=item["role"])
    state = dict(window=rect(data["window_bounds"]),
                 viewport=rect(node(data, VIEWPORT)["bounds"]),
                 rows=rows, controls=controls)
    validate_identity(state, percent)
    return state


def check_focus(step, first, percent):
    state = step["state"]
    validate_identity(state, percent)
    require(state["window"] == first["window"] and state["viewport"] == first["viewport"]
            and state["rows"] == first["rows"], "Overview geometry or identity changed")
    for ident in state["controls"]:
        require(state["controls"][ident]["enabled"] == first["controls"][ident]["enabled"]
                and state["controls"][ident]["labels"] == first["controls"][ident]["labels"]
                and state["controls"][ident]["role"] == first["controls"][ident]["role"],
                "Overview control identity changed")
    ident = step["id"]
    target = state["controls"][ident]
    require(step["focused"] == ident and step["candidates"] == [ident]
            and target["enabled"] is True and contains(state["viewport"], target["bounds"]),
            "Wrong or clipped overview focus: " + ident)


def overview_lower_probe_passed(child):
    try:
        p = child["overview_lower_reachability"]
        percent = child["requested_text_scale"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] > 0
                and p["pid"] == child["aggregate_navigation_reachability"]["pid"],
                "Wrong overview lower receipt provenance")
        steps = p["steps"]
        first = steps[0]["state"]
        rows = first["rows"]
        require([(s["key"], s["id"]) for s in steps] ==
                sequence(rows, first["controls"]),
                "Incomplete lower overview focus sequence")
        revealed = 0
        previous = first
        for step in steps:
            check_focus(step, first, percent)
            current = step["state"]
            ident = step["id"]
            if step["key"] != "seed" and not contains(previous["viewport"],
                    previous["controls"][ident]["bounds"]):
                require(current["controls"][ident]["bounds"] !=
                        previous["controls"][ident]["bounds"], "Missing scroll reveal")
                revealed += 1
            previous = current
        require(percent != 200 or revealed > 0, "No actual enlarged overview reveal")
        require(p["sheet"] == {"open_key": "enter", "id": SHEET, "close_key": "escape"},
                "Missing sheet keyboard round trip")
        restored = p["restored"]
        require(restored["id"] == rows[0] and restored["key"] == "escape",
                "Wrong detail opener restoration")
        check_focus(restored, first, percent)
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, ValueError, IndexError):
        return False


def run_overview_lower_probe(command, pid, percent, previous, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent, steps=[])
    last = {}

    def read():
        nonlocal last
        last = json.loads(command("reachability-list"))
        return read_state(last, pid, percent)

    def observe(key, ident):
        deadline = time.monotonic() + 15
        prior = None
        last_error = "geometry not yet stable"
        while time.monotonic() < deadline:
            try:
                state = read()
                step = dict(key=key, id=ident, state=state, focused=last.get("focused_id"),
                            candidates=last.get("focus_observation", {}).get("candidates"))
                check_focus(step, state, percent)
                if state == prior:
                    return step
                prior = state
            except RuntimeError as exc:
                last_error = str(exc)
                prior = None
            time.sleep(0.2)
        raise RuntimeError("Expected reachable lower overview focus: " + ident + "; " + last_error)

    def wait_sheet(present):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            data = json.loads(command("reachability-list"))
            native = data.get("window_state", {})
            require(data.get("pid") == pid and native.get("pid") == pid
                    and native.get("frontmost_pid") == pid
                    and native.get("application_active") is True
                    and native.get("window_focused") is True,
                    "Overview sheet fixture lost foreground ownership")
            matches = [n for n in data["nodes"] if n.get("id") == SHEET]
            if present and len(matches) == 1 and any(
                    "发现项详情" in label for label in matches[0]["labels"]):
                return
            if not present and not matches:
                return
            time.sleep(0.2)
        raise RuntimeError("Overview sheet did not reach expected state")

    try:
        require(previous["pid"] == pid and previous["status"] == "passed",
                "Missing inherited aggregate navigation receipt")
        initial = read()
        require(command("seed-focus", COPY) == "seeded", "Overview lower focus setup failed")
        for key, ident in sequence(initial["rows"], initial["controls"]):
            if key != "seed":
                require(command("key", key) == "keyed", "Missing actual overview key")
            step = observe(key, ident)
            probe["steps"].append(step)
            save()
        require(command("key", "enter") == "keyed", "Missing actual detail open key")
        wait_sheet(True)
        require(command("key", "escape") == "keyed", "Missing actual detail close key")
        wait_sheet(False)
        probe["sheet"] = dict(open_key="enter", id=SHEET, close_key="escape")
        probe["restored"] = observe("escape", initial["rows"][0])
        probe["status"] = "passed"
        require(overview_lower_probe_passed(dict(requested_text_scale=percent,
            aggregate_navigation_reachability=previous, overview_lower_reachability=probe)),
            "Incomplete persisted lower overview receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
