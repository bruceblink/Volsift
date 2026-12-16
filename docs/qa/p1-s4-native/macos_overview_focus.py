"""P7: primary overview actions, not the nested directory or findings controls."""
import json
import time

from macos_reachability import (
    NAVIGATION, MAX_SETUP_ATTEMPTS, ObservationTimeout, empty_focus_observation,
    contains, needed_direction, node, rect, require,
)
from macos_overview_reachability import (
    CONTROLS, VIEWPORT, moved, read_state, validate_post, validate_state,
)

ORDER = NAVIGATION + CONTROLS
MAX_WHEELS = 4


def sequence():
    # Stop at the last primary action; do not claim the dynamic browser/list
    # Tab order or wrap around the rest of the page.
    return ([("setup", ORDER[0])]
            + [("tab", ident) for ident in ORDER[1:]]
            + [("shift-tab", ident) for ident in reversed(ORDER[:-1])])


def snapshot(data, pid, percent):
    overview = read_state(data, pid, percent)
    require(not any(n.get("id") == "overview-cancel-scan" for n in data["nodes"]),
            "Completed overview must not expose a cancel control")
    nav = {}
    for ident in NAVIGATION:
        target = node(data, ident)
        require(target["enabled"] is True and target["role"] == "AXButton",
                "Missing enabled navigation control")
        nav[ident] = rect(target["bounds"])
    return validate(dict(overview=overview, nav=nav), percent)


def validate(state, percent):
    overview = validate_state(state["overview"], percent)
    require(set(state["nav"]) == set(NAVIGATION), "Missing navigation geometry")
    for bounds in state["nav"].values():
        require(rect(bounds)[3] >= 24 * percent / 100 and contains(overview["window"], bounds),
                "Navigation control clipped")
    return state


def geometry(state, ident, percent):
    overview = state["overview"]
    if ident in NAVIGATION:
        return state["nav"][ident], overview["window"]
    require(ident in CONTROLS, "Unexpected overview focus target")
    return overview["controls"][ident], overview["window"] if percent == 100 else overview["viewport"]


def visible(state, ident, percent):
    bounds, clip = geometry(state, ident, percent)
    return contains(clip, bounds)


def focus_geometry(state, ident, percent):
    bounds, clip = geometry(state, ident, percent)
    require(rect(bounds)[3] >= 24 * percent / 100 and contains(clip, bounds),
            "Focused overview control is clipped: " + ident)
    return bounds, clip


def transition(before, after, ident, percent):
    require(before["nav"] == after["nav"], "Navigation geometry changed")
    focus_geometry(after, ident, percent)
    if visible(before, ident, percent):
        require(before == after, "Visible focus shifted overview body")
        return None
    require(percent == 200 and ident in CONTROLS, "Fixed overview focus clipped")
    bounds, clip = geometry(before, ident, percent)
    direction = needed_direction(bounds, clip)
    require(moved(before["overview"], after["overview"], direction, percent),
            "No real overview focus-reveal displacement")
    return direction


def wheel_transition(event, before, direction, pid, percent):
    require(event["direction"] == direction and event["before"] == before,
            "Broken overview focus wheel chain")
    validate_post(event["posted"], before["overview"], pid, direction)
    after = validate(event["after"], percent)
    require(before["nav"] == after["nav"]
            and moved(before["overview"], after["overview"], direction, percent),
            "No real overview preparation/restore movement")
    return after


def overview_focus_probe_passed(child):
    try:
        percent = child["requested_text_scale"]
        p = child["overview_focus_reachability"]
        wheel = child["overview_reachability"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] == wheel["pid"] and p["pid"] > 0
                and p["expected_tab_order"] == list(ORDER), "Missing overview focus case")
        initial = validate(p["initial"], percent)
        require(initial["overview"] == wheel["returned"], "Focus probe did not start after wheel return")
        state = initial
        preparation = p["preparation"]
        require(1 <= len(preparation) <= MAX_WHEELS
                and (percent == 200 or len(preparation) == 1), "Missing preparation wheel")
        for i, event in enumerate(preparation):
            if i:
                require(percent == 200 and visible(state, CONTROLS[0], percent),
                        "Unnecessary preparation wheel")
            state = wheel_transition(event, state, "down", p["pid"], percent)
        require(percent == 100 or not visible(state, CONTROLS[0], percent),
                "Preparation did not clip the enlarged first control")
        setup = p["setup_attempts"]
        require(1 <= len(setup) <= MAX_SETUP_ATTEMPTS
                and setup[-1] == {"status": "observed", "focused_id": ORDER[0]}
                and all(a.get("status") == "unobserved" and a.get("focused_id") == ""
                        and empty_focus_observation(a.get("observation")) for a in setup[:-1]),
                "Invalid overview focus setup")
        focus = p["focus"]
        require([(s["input"], s["control"]) for s in focus] == sequence(),
                "Incorrect overview primary focus sequence")
        reveals = []
        for step in focus:
            ident = step["control"]
            after = validate(step["state"], percent)
            bounds, clip = focus_geometry(after, ident, percent)
            require(step["observed_focus_id"] == ident
                    and step["observation"]["candidates"] == [ident]
                    and step["bounds"] == bounds and step["clip"] == clip,
                    "Missing real overview focus geometry")
            reveal = transition(state, after, ident, percent)
            require(step["reveal"] == reveal, "Wrong overview focus reveal receipt")
            if reveal:
                reveals.append((ident, reveal))
            state = after
        require(reveals == ([(CONTROLS[0], "up")] if percent == 200 else []),
                "Missing or unexpected automatic overview focus reveal")
        restore = p["restore"]
        require(len(restore) <= MAX_WHEELS, "Excessive restore wheel")
        for event in restore:
            require(state != initial, "Unnecessary restore wheel")
            state = wheel_transition(event, state, "up", p["pid"], percent)
        require(state == initial == p["returned"], "Overview top was not restored")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, IndexError):
        return False


def run_overview_focus_probe(command, pid, percent, wheel, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 expected_tab_order=list(ORDER), preparation=[], focus=[],
                 setup_attempts=[], restore=[])
    save()
    last = {}

    def read():
        nonlocal last
        last = json.loads(command("reachability-list"))
        return snapshot(last, pid, percent)

    def wheel_step(before, direction, events):
        require(read() == before, "Overview geometry changed before wheel")
        post = json.loads(command("wheel", VIEWPORT, direction))
        validate_post(post, before["overview"], pid, direction)
        event = dict(direction=direction, before=before, posted=post)
        events.append(event)
        save()
        previous = None
        deadline = time.monotonic() + 8
        while True:
            after = read()
            if (before["nav"] == after["nav"]
                    and moved(before["overview"], after["overview"], direction, percent)
                    and after == previous):
                event["after"] = after
                wheel_transition(event, before, direction, pid, percent)
                save()
                return after
            require(time.monotonic() < deadline, "Native overview focus wheel did not move")
            previous = after
            time.sleep(0.2)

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
                raise ObservationTimeout("Expected reachable overview focus: " + ident)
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
        require(initial["overview"] == wheel["returned"], "Overview changed after wheel return")
        probe["initial"] = initial
        save()
        state = initial
        for _ in range(MAX_WHEELS):
            state = wheel_step(state, "down", probe["preparation"])
            if percent == 100 or not visible(state, CONTROLS[0], percent):
                break
        require(percent == 100 or not visible(state, CONTROLS[0], percent),
                "Enlarged overview preparation did not clip first control")
        for attempt in range(MAX_SETUP_ATTEMPTS):
            require(command("seed-focus", ORDER[0]) == "seeded", "Overview focus setup failed")
            seen = set()
            try:
                after = observe(ORDER[0], seen)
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
                append(after, state, "setup", ORDER[0])
                state = after
                break
        for key, ident in sequence()[1:]:
            require(read() == state, "Overview geometry changed before next key")
            require(command("key", key) == "keyed", "Missing native overview key posting")
            after = observe(ident)
            append(after, state, key, ident)
            state = after
        for _ in range(MAX_WHEELS):
            if state == initial:
                break
            state = wheel_step(state, "up", probe["restore"])
        require(state == initial, "Overview top was not restored")
        probe.update(status="passed", returned=state)
        require(overview_focus_probe_passed(dict(requested_text_scale=percent,
                overview_reachability=wheel, overview_focus_reachability=probe)),
                "Incomplete overview primary focus receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
