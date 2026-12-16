"""P7: real Tab round trip between the composite header and list keyboard entry."""
import json
import time

import macos_overview_focus as primary
from macos_overview_reachability import VIEWPORT, moved, validate_post
from macos_reachability import contains, needed_direction, node, rect, require, ObservationTimeout

BROWSER = "usage-keyboard-browser"
ANCHOR = "usage-keyboard-anchor"
SELECTION = "usage-keyboard-selection"
KEYBOARD = "usage-keyboard"
ORDER = primary.ORDER + (BROWSER, KEYBOARD)
MAX_WHEELS = 4


def sequence():
    return ([("inherited", ORDER[0])]
            + [("tab", ident) for ident in ORDER[1:]]
            + [("shift-tab", ident) for ident in reversed(ORDER[:-1])])


def snapshot(data, pid, percent):
    state = primary.snapshot(data, pid, percent)
    browser, anchor, selection, keyboard = [node(data, ident) for ident in (BROWSER, ANCHOR, SELECTION, KEYBOARD)]
    require(browser["role"] == anchor["role"] == "AXGroup"
            and browser.get("enabled") is True
            and "目录浏览导航与选择" in anchor["labels"]
            and "键盘未选择" in selection["labels"]
            and keyboard["role"] == "AXButton" and keyboard.get("enabled") is True
            and any("键盘浏览" in label for label in keyboard["labels"]), "Wrong root directory header or list entry")
    require(node(data, "usage-crumb-0").get("enabled") is False,
            "Root breadcrumb must be disabled")
    return validate(dict(primary=state, browser=rect(browser["bounds"]),
                         anchor=rect(anchor["bounds"]), selection=rect(selection["bounds"]),
                         keyboard=rect(keyboard["bounds"])), percent)


def validate(state, percent):
    overview = primary.validate(state["primary"], percent)["overview"]
    browser, anchor, selection, keyboard = [rect(state[k]) for k in ("browser", "anchor", "selection", "keyboard")]
    viewport = overview["viewport"]
    require(browser[3] > viewport[3] and 30 * percent / 100 <= anchor[3] <= viewport[3]
            and contains(browser, anchor) and contains(anchor, overview["start"])
            and contains(anchor, selection) and selection[3] >= 12 * percent / 100
            and contains(browser, keyboard) and keyboard[3] >= 24 * percent / 100
            and keyboard[1] >= anchor[1] + anchor[3],
            "Directory anchor must be a bounded real header of the overflowing browser")
    return state


def geometry(state, ident, percent):
    if ident == BROWSER:
        return state["anchor"], state["primary"]["overview"]["viewport"]
    if ident == KEYBOARD:
        return state["keyboard"], state["primary"]["overview"]["viewport"]
    return primary.geometry(state["primary"], ident, percent)


def visible(state, ident, percent):
    bounds, clip = geometry(state, ident, percent)
    return contains(clip, bounds)


def focus_geometry(state, ident, percent):
    if ident not in (BROWSER, KEYBOARD):
        return primary.focus_geometry(state["primary"], ident, percent)
    bounds, clip = geometry(state, ident, percent)
    require(contains(clip, bounds), "Focused directory header is clipped")
    return bounds, clip


def same_displacement(before, after):
    delta = (after["primary"]["overview"]["start"][1]
             - before["primary"]["overview"]["start"][1])
    for k in ("browser", "anchor", "selection", "keyboard"):
        a, b = before[k], after[k]
        require(a[0] == b[0] and a[2:] == b[2:] and abs(b[1] - a[1] - delta) <= 1,
                "Composite header did not move with the real overview body")


def transition(before, after, ident, percent):
    same_displacement(before, after)
    if ident not in (BROWSER, KEYBOARD):
        return primary.transition(before["primary"], after["primary"], ident, percent)
    require(before["primary"]["nav"] == after["primary"]["nav"], "Navigation moved")
    focus_geometry(after, ident, percent)
    require(not visible(before, ident, percent), "Directory entry did not exercise clipping")
    bounds, clip = geometry(before, ident, percent)
    direction = needed_direction(bounds, clip)
    require(direction == ("down" if ident == KEYBOARD else "up")
            and moved(before["primary"]["overview"], after["primary"]["overview"], direction, percent),
            "No real directory list/header reveal in the required direction")
    return direction


def wheel_transition(event, before, direction, pid, percent):
    require(event["before"] == before and event["direction"] == direction,
            "Broken directory entry wheel chain")
    after = validate(event["after"], percent)
    internal = dict(direction=direction, before=before["primary"],
                    after=after["primary"], posted=event["posted"])
    primary.wheel_transition(internal, before["primary"], direction, pid, percent)
    same_displacement(before, after)
    expected = primary.ORDER[-1] if direction == "down" else ORDER[0]
    require(event["focus_id"] == expected and event["observation"]["candidates"] == [expected],
            "Wheel unexpectedly changed keyboard focus")
    return after


def directory_entry_probe_passed(child):
    try:
        percent = child["requested_text_scale"]
        p = child["directory_entry_reachability"]
        previous = child["overview_focus_reachability"]
        require(p["status"] == "passed" and p["text_scale_percent"] == percent
                and type(p["pid"]) is int and p["pid"] == previous["pid"] and p["pid"] > 0
                and p["expected_tab_order"] == list(ORDER), "Missing directory entry case")
        initial = validate(p["initial"], percent)
        require(initial["primary"] == previous["returned"], "Directory case did not inherit prior return")
        require(visible(initial, BROWSER, percent), "Directory header initially clipped")
        observations = p["focus"]
        require([(x["input"], x["control"]) for x in observations] == sequence(),
                "Wrong directory entry sequence")
        state = initial
        preparation = p["preparation"]
        require(1 <= len(preparation) <= MAX_WHEELS, "Missing clipping wheel evidence")
        for step in observations:
            ident = step["control"]
            if ident == BROWSER and step["input"] == "tab":
                for event in preparation:
                    require(visible(state, BROWSER, percent), "Unnecessary clipping wheel")
                    state = wheel_transition(event, state, "down", p["pid"], percent)
                require(not visible(state, BROWSER, percent), "Header not clipped before Tab")
            after = validate(step["state"], percent)
            bounds, clip = focus_geometry(after, ident, percent)
            require(step["observed_focus_id"] == ident and step["observation"]["candidates"] == [ident]
                    and step["bounds"] == bounds and step["clip"] == clip,
                    "Missing real directory entry focus observation")
            require(step["reveal"] == transition(state, after, ident, percent),
                    "Incorrect directory entry reveal receipt")
            state = after
        restore = p["restore"]
        require(len(restore) <= MAX_WHEELS, "Excessive directory restore")
        for event in restore:
            require(state != initial, "Unnecessary directory restore wheel")
            state = wheel_transition(event, state, "up", p["pid"], percent)
        require(state == initial == p["returned"], "Directory test did not restore exact geometry")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, IndexError):
        return False


def run_directory_entry_probe(command, pid, percent, previous, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent,
                 expected_tab_order=list(ORDER), preparation=[], focus=[], restore=[])
    save()
    last = {}

    def read():
        nonlocal last
        last = json.loads(command("reachability-list"))
        return snapshot(last, pid, percent)

    def focused(ident):
        return (last.get("focused_id") == ident
                and last.get("focus_observation", {}).get("candidates") == [ident])

    def observe(ident):
        deadline = time.monotonic() + 8
        prior = None
        while True:
            state = read()
            if focused(ident):
                try:
                    focus_geometry(state, ident, percent)
                    if state == prior:
                        return state
                except RuntimeError:
                    pass
            prior = state if focused(ident) else None
            if time.monotonic() >= deadline:
                raise ObservationTimeout("Expected reachable directory focus: " + ident)
            time.sleep(0.2)

    def append(before, after, key, ident):
        bounds, clip = focus_geometry(after, ident, percent)
        probe["focus"].append(dict(input=key, control=ident, observed_focus_id=last["focused_id"],
            observation=last["focus_observation"], state=after, bounds=bounds, clip=clip,
            reveal=transition(before, after, ident, percent)))
        save()

    def wheel_step(before, direction, events, ident):
        require(read() == before and focused(ident), "Wrong geometry or focus before directory wheel")
        post = json.loads(command("wheel", VIEWPORT, direction))
        validate_post(post, before["primary"]["overview"], pid, direction)
        event = dict(direction=direction, before=before, posted=post)
        events.append(event)
        save()
        prior = None
        deadline = time.monotonic() + 8
        while True:
            after = read()
            require(focused(ident), "Directory wheel changed focus")
            if moved(before["primary"]["overview"], after["primary"]["overview"], direction, percent) and after == prior:
                event.update(after=after, focus_id=last["focused_id"], observation=last["focus_observation"])
                wheel_transition(event, before, direction, pid, percent)
                save()
                return after
            require(time.monotonic() < deadline, "Native directory wheel did not move")
            prior = after
            time.sleep(0.2)

    try:
        initial = observe(ORDER[0])
        require(initial["primary"] == previous["returned"] and visible(initial, BROWSER, percent),
                "Directory entry did not inherit reachable top and actual nav focus")
        probe["initial"] = initial
        append(initial, initial, "inherited", ORDER[0])
        state = initial
        current = ORDER[0]
        for key, ident in sequence()[1:]:
            if ident == BROWSER and key == "tab":
                for _ in range(MAX_WHEELS):
                    if not visible(state, BROWSER, percent):
                        break
                    state = wheel_step(state, "down", probe["preparation"], primary.ORDER[-1])
                require(not visible(state, BROWSER, percent), "Native wheel did not clip header")
            require(read() == state and focused(current), "Directory geometry or focus changed before next key")
            require(command("key", key) == "keyed", "Missing native directory key event")
            after = observe(ident)
            append(state, after, key, ident)
            state = after
            current = ident
        for _ in range(MAX_WHEELS):
            if state == initial:
                break
            state = wheel_step(state, "up", probe["restore"], ORDER[0])
        require(state == initial, "Directory entry did not return to initial geometry")
        probe.update(status="passed", returned=state)
        require(directory_entry_probe_passed(dict(requested_text_scale=percent,
                overview_focus_reachability=previous, directory_entry_reachability=probe)),
                "Incomplete persisted directory entry receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
