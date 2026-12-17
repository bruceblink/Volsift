"""P7: real Tab access to directory pagination and keyboard page changes."""
import json
import time

from macos_directory_arrows import snapshot, validate, row_id, PAGE_SIZE
from macos_reachability import contains, node, rect, require

BROWSER = "usage-keyboard-browser"
PREV = "usage-prev"
NEXT = "usage-next"
SEQUENCE = (
    [("inherited", 0, row_id(0, 0))]
    + [("tab", 0, row_id(0, i)) for i in range(1, PAGE_SIZE)]
    + [("tab", 0, NEXT), ("enter", 1, BROWSER)]
    + [("tab", 1, ident) for ident in ("usage-back", "usage-keyboard", "usage-close-group")]
    + [("tab", 1, row_id(1, i)) for i in range(PAGE_SIZE)]
    + [("tab", 1, PREV), ("tab", 1, NEXT), ("shift-tab", 1, PREV),
       ("enter", 0, BROWSER)]
)


def read_state(data, pid, percent):
    state = snapshot(data, pid, percent)
    state["pagination"] = {}
    for ident in (PREV, NEXT):
        button = node(data, ident)
        require(button["role"] == "AXButton", "Unexpected pagination role")
        state["pagination"][ident] = dict(bounds=rect(button["bounds"]),
                                          enabled=button.get("enabled"))
    state["header"] = rect(node(data, "usage-keyboard-anchor")["bounds"])
    return state


def check_step(state, page, ident, percent):
    validate(state, percent)
    require(state["page"] == page, "Unexpected directory page")
    buttons = state["pagination"]
    require(buttons[PREV]["enabled"] is (page > 0)
            and buttons[NEXT]["enabled"] is True, "Wrong pagination enabled state")
    for button in buttons.values():
        require(rect(button["bounds"])[3] >= 30*percent/100,
                "Invalid pagination button geometry")
    if ident in buttons:
        require(buttons[ident]["enabled"] is True
                and contains(state["outer"], buttons[ident]["bounds"]),
                "Focused pagination button clipped")
    elif ident.startswith("usage-row-"):
        slot = int(ident.rsplit("-", 1)[1])
        require(contains(state["outer"], state["inner"])
                and contains(state["inner"], state["rows"][slot]),
                "Focused page row clipped")
    elif ident == BROWSER:
        require(contains(state["outer"], state["header"])
                and "键盘未选择" in state["selection"],
                "Page change did not restore browser header and clear selection")


def directory_pagination_probe_passed(child):
    try:
        probe = child["directory_pagination_reachability"]
        percent = child["requested_text_scale"]
        require(probe["status"] == "passed" and probe["text_scale_percent"] == percent
                and type(probe["pid"]) is int and probe["pid"] > 0
                and probe["pid"] == child["directory_rows_reachability"]["pid"],
                "Wrong pagination receipt provenance")
        steps = probe["steps"]
        require([(s["key"], s["page"], s["id"]) for s in steps] == SEQUENCE,
                "Incomplete directory pagination sequence")
        first = steps[0]["state"]
        previous = first
        for step in steps:
            state = step["state"]
            check_step(state, step["page"], step["id"], percent)
            require(step["focused"] == step["id"] and step["candidates"] == [step["id"]]
                    and state["outer"] == first["outer"] and state["window"] == first["window"],
                    "Wrong native pagination focus or viewport")
            if step["key"] == "enter":
                require(state["page"] != previous["page"], "Page did not change")
            else:
                require(state["page"] == previous["page"]
                        and state["selection"] == previous["selection"],
                        "Tab unexpectedly changed page or selection")
            previous = state
        require(steps[-1]["state"]["labels"] == first["labels"],
                "Page round trip did not return the original members")
        return True
    except (RuntimeError, KeyError, TypeError, AttributeError, ValueError, IndexError):
        return False


def run_directory_pagination_probe(command, pid, percent, previous, probe, save):
    probe.update(status="failed", pid=pid, text_scale_percent=percent, steps=[])
    last = {}
    def observe(page, ident):
        nonlocal last
        deadline = time.monotonic() + 15
        prior = None
        while True:
            last = json.loads(command("reachability-list"))
            native = last.get("window_state", {})
            require(last.get("pid") == pid and native.get("pid") == pid
                    and native.get("frontmost_pid") == pid
                    and native.get("application_active") is True
                    and native.get("window_focused") is True,
                    "Pagination fixture lost foreground focus")
            try:
                state = read_state(last, pid, percent)
                check_step(state, page, ident, percent)
                focused = (last.get("focused_id") == ident
                           and last.get("focus_observation", {}).get("candidates") == [ident])
                if focused and state == prior:
                    return state
                prior = state if focused else None
            except RuntimeError:
                prior = None
            require(time.monotonic() < deadline, "Expected reachable pagination focus: " + ident)
            time.sleep(0.2)
    try:
        require(previous["pid"] == pid and previous["status"] == "passed",
                "Missing inherited directory row receipt")
        for key, page, ident in SEQUENCE:
            if key != "inherited":
                require(command("key", key) == "keyed", "Missing actual pagination key")
            state = observe(page, ident)
            probe["steps"].append(dict(key=key, page=page, id=ident, state=state,
                focused=last["focused_id"], candidates=last["focus_observation"]["candidates"]))
            save()
        probe["status"] = "passed"
        require(directory_pagination_probe_passed(dict(requested_text_scale=percent,
            directory_rows_reachability=previous, directory_pagination_reachability=probe)),
            "Incomplete persisted pagination receipt")
    except Exception as exc:
        probe.update(status="failed", error=str(exc), last_snapshot=last)
        raise
    finally:
        save()
