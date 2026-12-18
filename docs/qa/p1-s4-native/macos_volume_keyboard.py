"""Independent native enabled-volume focus and synthetic capacity actions."""
import json
import re
import time

from macos_reachability import contains, node, rect, require

CYCLE = "overview-cycle-volume"
REFRESH = "overview-refresh-volumes"
VIEWPORT = "overview-scroll-viewport"
NAME = "overview-volume-name"
SNAPSHOT = "overview-volume-snapshot"
ROOT = "overview-choose-directory"
SCAN = "overview-start-scan"
A = "验收卷 A"
B = "验收卷 B"
BEFORE = "合成容量快照 · 未刷新"
AFTER = "合成容量快照 · 已刷新"
SEQUENCE = (
    ("seed", CYCLE, A, BEFORE),
    ("tab", REFRESH, A, BEFORE),
    ("shift-tab", CYCLE, A, BEFORE),
    ("enter", CYCLE, B, BEFORE),
    ("tab", REFRESH, B, BEFORE),
    ("enter", REFRESH, B, AFTER),
    ("shift-tab", CYCLE, B, AFTER),
    ("enter", CYCLE, A, AFTER),
)


def read_state(data, pid):
    native = data.get("window_state", {})
    require(data.get("pid") == pid and native.get("pid") == pid
            and native.get("frontmost_pid") == pid
            and native.get("application_active") is True
            and native.get("window_focused") is True
            and data.get("coordinate_space") == "macOS AX screen points",
            "Volume fixture lost foreground ownership")
    controls = {}
    for ident in (CYCLE, REFRESH):
        item = node(data, ident)
        controls[ident] = dict(bounds=rect(item["bounds"]), enabled=item.get("enabled"),
                               role=item.get("role"))
    rows = [n["id"] for n in data["nodes"]
            if re.fullmatch(r"overview-finding-\d+", n.get("id", ""))]
    require(len(rows) == 2 and len(set(rows)) == 2, "Missing real scan findings")
    return dict(pid=pid, native=dict(native), coordinate_space=data["coordinate_space"],
                window=rect(data["window_bounds"]),
                viewport=rect(node(data, VIEWPORT)["bounds"]),
                controls=controls, name=node(data, NAME)["labels"],
                snapshot=node(data, SNAPSHOT)["labels"],
                root=node(data, ROOT)["labels"], scan=node(data, SCAN)["labels"],
                findings={row: node(data, row)["labels"] for row in rows},
                focused=data.get("focused_id"),
                candidates=data.get("focus_observation", {}).get("candidates"))


def validate_identity(state, initial, pid, percent):
    window, viewport = rect(state["window"]), rect(state["viewport"])
    native = state["native"]
    require(state["coordinate_space"] == "macOS AX screen points"
            and native.get("pid") == pid and native.get("frontmost_pid") == pid
            and native.get("application_active") is True and native.get("window_focused") is True,
            "Wrong native volume window ownership")
    require(percent in (100, 200) and state["pid"] == pid
            and abs(window[2] - 980) <= 2 and abs(window[3] - 640) <= 2
            and contains(window, viewport) and window == initial["window"]
            and viewport == initial["viewport"], "Wrong volume window or viewport")
    require(state["root"] == initial["root"] and state["scan"] == initial["scan"]
            and state["findings"] == initial["findings"]
            and len(state["findings"]) == 2
            and any("重新只读扫描" in s for s in state["scan"]),
            "Volume action changed scan identity")
    labels = [" ".join(v) for v in state["findings"].values()]
    require(any("/project/target" in s for s in labels)
            and any("/project/z-secondary/target" in s for s in labels),
            "Missing expected actual scan findings")
    require(set(state["controls"]) == {CYCLE, REFRESH}, "Incomplete enabled volume controls")
    for item in state["controls"].values():
        bounds = rect(item["bounds"])
        require(item["enabled"] is True and item["role"] == "AXButton"
                and min(bounds[2:]) >= 30 * percent / 100,
                "Disabled or undersized volume control")


def validate_step(step, expected, initial, pid, percent):
    key, ident, name, snapshot = expected
    require(step["key"] == key and step["id"] == ident, "Wrong volume key sequence")
    state = step["state"]
    validate_identity(state, initial, pid, percent)
    require(state["focused"] == ident and state["candidates"] == [ident]
            and contains(state["viewport"], state["controls"][ident]["bounds"]),
            "Wrong or clipped volume focus")
    require(name in state["name"] and snapshot in state["snapshot"],
            "Wrong synthetic capacity or refresh state")


def volume_keyboard_passed(child, digest, percent):
    try:
        probe = child["volume_keyboard"]
        pid = probe["pid"]
        require(child["status"] == "passed" and child["binary_sha256"] == digest
                and child["requested_text_scale"] == percent
                and child["fixture_unchanged"] is True
                and child["exact_viewport_verified"] is True
                and probe["status"] == "passed" and probe["text_scale_percent"] == percent
                and type(pid) is int and pid > 0, "Wrong volume receipt provenance")
        initial = probe["initial"]
        validate_identity(initial, initial, pid, percent)
        require(A in initial["name"] and BEFORE in initial["snapshot"],
                "Wrong initial volume fixture")
        steps = probe["steps"]
        require(len(steps) == len(SEQUENCE), "Incomplete volume keyboard sequence")
        for step, expected in zip(steps, SEQUENCE):
            validate_step(step, expected, initial, pid, percent)
        # If the initial control was clipped, focus must actually move it.
        if not contains(initial["viewport"], initial["controls"][CYCLE]["bounds"]):
            require(steps[0]["state"]["controls"][CYCLE]["bounds"] !=
                    initial["controls"][CYCLE]["bounds"], "Missing volume scroll reveal")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, ValueError, IndexError):
        return False


def run_volume_keyboard_probe(command, pid, percent, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent, steps=[])
    last = {}

    def read():
        nonlocal last
        last = json.loads(command("reachability-list"))
        return read_state(last, pid)

    try:
        initial = probe["initial"] = read()
        validate_identity(initial, initial, pid, percent)
        require(command("seed-focus", CYCLE) == "seeded", "Volume focus setup failed")
        for expected in SEQUENCE:
            key, ident, _, _ = expected
            if key != "seed":
                require(command("key", key) == "keyed", "Missing actual volume key")
            deadline = time.monotonic() + 15
            prior = None
            error = "geometry not stable"
            while time.monotonic() < deadline:
                try:
                    state = read()
                    step = dict(key=key, id=ident, state=state)
                    validate_step(step, expected, initial, pid, percent)
                    if state == prior:
                        probe["steps"].append(step)
                        save()
                        break
                    prior = state
                except RuntimeError as exc:
                    error = str(exc)
                    prior = None
                time.sleep(0.2)
            else:
                raise RuntimeError("Volume key did not reach expected state: " + key + "; " + error)
        probe["status"] = "passed"
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
