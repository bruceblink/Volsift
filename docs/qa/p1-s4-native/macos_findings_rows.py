"""Native Tab traversal of actual findings card actions, without AX focus seeds."""
import json
import re
import time

from macos_reachability import contains, node, rect, require

VIEWPORT = "findings-list"


def action_ids(primary, secondary):
    ids = []
    for detail in (primary, secondary):
        index = detail.rsplit("-", 1)[1]
        ids.extend((detail, "finding-copy-" + index, "finding-preview-" + index))
    return ids


def sequence(primary, secondary):
    ids = action_ids(primary, secondary)
    return ([("inherited", ids[0])] + [("tab", ident) for ident in ids[1:]]
            + [("shift-tab", ident) for ident in reversed(ids[:-1])])


def read_state(data, pid, ids):
    native = data["window_state"]
    require(data.get("pid") == pid and native.get("pid") == pid
            and native.get("frontmost_pid") == pid
            and native.get("application_active") is True
            and native.get("window_focused") is True
            and data.get("coordinate_space") == "macOS AX screen points",
            "Findings fixture lost foreground ownership")
    require(not any(n.get("id") == "finding-detail-sheet" for n in data["nodes"]),
            "Unexpected modal detail")
    actual = [n["id"] for n in data["nodes"]
              if re.fullmatch(r"finding-(detail|copy|preview)-\d+", n.get("id", ""))]
    require(len(actual) == len(ids) and set(actual) == set(ids), "Unexpected action identities")
    controls = {}
    for ident in ids:
        n = node(data, ident)
        controls[ident] = dict(bounds=rect(n["bounds"]), labels=n["labels"],
                               enabled=n["enabled"], role=n["role"])
    return dict(pid=pid, native=native, coordinate_space=data["coordinate_space"],
                window=rect(data["window_bounds"]),
                viewport=rect(node(data, VIEWPORT)["bounds"]), controls=controls,
                focused=data.get("focused_id"),
                candidates=data.get("focus_observation", {}).get("candidates"))


def validate_step(step, expected, initial, ids, pid, percent):
    key, ident = expected
    state = step["state"]
    native = state["native"]
    window, viewport = rect(state["window"]), rect(state["viewport"])
    require(step["key"] == key and step["id"] == ident
            and state["pid"] == pid and native.get("pid") == pid
            and native.get("frontmost_pid") == pid
            and native.get("application_active") is True
            and native.get("window_focused") is True
            and state["coordinate_space"] == "macOS AX screen points",
            "Wrong input or native findings owner")
    require(percent in (100, 200) and abs(window[2] - 980) <= 2
            and abs(window[3] - 640) <= 2 and contains(window, viewport)
            and window == initial["window"] and viewport == initial["viewport"],
            "Findings viewport changed")
    require(set(state["controls"]) == set(ids), "Missing findings action")
    for action in ids:
        current = state["controls"][action]
        require(current["role"] == "AXButton" and current["enabled"] is True
                and current["labels"] == initial["controls"][action]["labels"]
                and rect(current["bounds"])[3] >= 30 * percent / 100,
                "Findings action identity or size changed")
    require(any(v.endswith("/project/target") for v in state["controls"][ids[0]]["labels"])
            and any(v.endswith("/project/z-secondary/target")
                    for v in state["controls"][ids[3]]["labels"])
            and all("加入预览" in state["controls"][i]["labels"] for i in (ids[2], ids[5])),
            "Report identity or cleanup selection changed")
    require(state["focused"] == ident and state["candidates"] == [ident]
            and contains(viewport, state["controls"][ident]["bounds"]),
            "Wrong or clipped findings focus")


def findings_rows_probe_passed(child):
    try:
        p = child["findings_rows_reachability"]
        pid, percent = p["pid"], child["requested_text_scale"]
        primary, secondary = p["primary"], p["secondary"]
        require(p["status"] == "passed" and type(pid) is int and pid > 0
                and p["text_scale_percent"] == percent
                and pid == child["overview_lower_reachability"]["pid"]
                and primary != secondary
                and all(re.fullmatch(r"finding-detail-\d+", i) for i in (primary, secondary)),
                "Wrong findings receipt provenance")
        ids = action_ids(primary, secondary)
        steps = p["steps"]
        expected = sequence(primary, secondary)
        require(len(steps) == len(expected), "Incomplete findings key sequence")
        initial = steps[0]["state"]
        prev = initial
        reveals = 0
        for step, target in zip(steps, expected):
            validate_step(step, target, initial, ids, pid, percent)
            state = step["state"]
            ident = step["id"]
            if not contains(prev["viewport"], prev["controls"][ident]["bounds"]):
                require(state["controls"][ident]["bounds"] != prev["controls"][ident]["bounds"],
                        "Missing findings scroll reveal")
                reveals += 1
            prev = state
        require(percent != 200 or reveals > 0, "Missing enlarged findings scroll reveal")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, ValueError, IndexError):
        return False


def run_findings_rows_probe(command, pid, percent, primary, secondary, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 primary=primary, secondary=secondary, steps=[])
    ids = action_ids(primary, secondary)
    last = {}
    initial = None
    try:
        for expected in sequence(primary, secondary):
            key, ident = expected
            if key != "inherited":
                require(command("key", key) == "keyed", "Missing actual findings key")
            deadline = time.monotonic() + 15
            prior = None
            error = "geometry not stable"
            while time.monotonic() < deadline:
                try:
                    last = json.loads(command("reachability-list"))
                    state = read_state(last, pid, ids)
                    step = dict(key=key, id=ident, state=state)
                    validate_step(step, expected, initial or state, ids, pid, percent)
                    if state == prior:
                        if initial is None:
                            initial = state
                        probe["steps"].append(step)
                        save()
                        break
                    prior = state
                except RuntimeError as exc:
                    error = str(exc)
                    prior = None
                time.sleep(0.2)
            else:
                raise RuntimeError("Findings keyboard focus failed: " + ident + "; " + error)
        probe["status"] = "passed"
        require(findings_rows_probe_passed(dict(requested_text_scale=percent,
                    overview_lower_reachability=dict(pid=pid),
                    findings_rows_reachability=probe)), "Incomplete findings receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
