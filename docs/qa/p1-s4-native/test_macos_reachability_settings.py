"""Portable tests for native reachability: settings."""
import copy
import hashlib
import itertools
import json
import unittest
from unittest import mock
import macos_reachability as reach


class FakeNative:
    """Deterministic verifier fixture, never invoked by the native runner."""
    pid = 42
    window = [100, 100, 980, 640]
    viewport = [320, 200, 740, 480]

    def __init__(self, percent=200, wheel_moves=True, key_moves=True, reveal=True):
        self.percent = percent
        self.height = 56 if percent == 200 else 32
        self.spacing = 70 if percent == 200 else 45
        self.wheel_moves = wheel_moves
        self.key_moves = key_moves
        self.reveal = reveal
        self.offset = 0
        self.header_height = 0
        self.focused = ""
        self.order = reach.NAVIGATION + reach.SETTINGS
        self.tab_order = self.order
        self.calls = []
        self.limit = max(0, 220 + (len(reach.SETTINGS) - 1) * self.spacing
                         + self.height - (self.viewport[1] + self.viewport[3]) + 10)

    def bounds(self, ident):
        if ident in reach.NAVIGATION:
            return [112, 135 + reach.NAVIGATION.index(ident) * 65, 175,
                    60 if self.percent == 200 else 44]
        if ident in reach.SETTINGS:
            return [350, 220 + self.header_height + reach.SETTINGS.index(ident) * self.spacing - self.offset,
                    200, self.height]
        return [350, 204, 150, self.height]

    def snapshot(self):
        nodes = [{"id": reach.VIEWPORT, "bounds": list(self.viewport), "enabled": True}]
        nodes.extend({"id": ident, "bounds": self.bounds(ident),
                      "enabled": ident not in reach.DISABLED}
                     for ident in self.order + reach.DISABLED)
        return {"pid": self.pid, "coordinate_space": "macOS AX screen points",
                "window_state": {"pid": self.pid, "frontmost_pid": self.pid,
                                 "application_active": True, "window_focused": True},
                "window_bounds": list(self.window), "nodes": nodes,
                "focused_id": self.focused, "focus_observation": {
                    "candidates": [self.focused] if self.focused else [],
                    "focused_nodes": [self.focused] if self.focused else [],
                    "routes": {
                        "application": {"id": self.focused,
                                        "role": "AXButton" if self.focused else "AXWindow"},
                        "window": {"id": "", "role": ""},
                        "system": {"id": "", "role": ""},
                    },
                }}

    def command(self, action, ident=None, extra=None):
        self.calls.append((action, ident, extra))
        if action == "reachability-list":
            return json.dumps(self.snapshot())
        if action == "wheel":
            anchor = self.bounds(reach.TOP)
            if self.wheel_moves:
                self.offset = min(self.limit, max(0, self.offset + (220 if extra == "down" else -220)))
            return json.dumps({"pid": self.pid, "viewport": ident, "direction": extra,
                               "posted": True, "bounds": self.viewport, "window_bounds": self.window,
                               "point": [(self.viewport[0] + anchor[0]) / 2,
                                         self.viewport[1] + self.viewport[3] / 2],
                               "anchor_bounds": anchor,
                               "point_policy": "measured-settings-left-padding"})
        if action == "seed-focus":
            self.focused = ident
            return "seeded"
        if action == "key":
            if self.key_moves:
                delta = 1 if ident == "tab" else -1
                self.focused = self.tab_order[(self.tab_order.index(self.focused) + delta) % len(self.tab_order)]
                if self.reveal and self.focused in reach.SETTINGS:
                    _, y, _, h = self.bounds(self.focused)
                    top, bottom = self.viewport[1], self.viewport[1] + self.viewport[3]
                    self.offset = min(self.limit, max(0, self.offset
                                      + (y - top if y < top else max(0, y + h - bottom))))
            return "keyed"
        raise AssertionError(action)

    @staticmethod
    def capture(name, captures):
        captures.append({"file": f"p7-settings-{name}.png",
                         "sha256": hashlib.sha256(name.encode()).hexdigest()})


class ReachabilityTests(unittest.TestCase):
    def run_case(self, native, probe):
        # Permit consecutive fresh samples, but advance the fake clock
        # without any real sleeps or native keyboard/scroll events.
        clock = itertools.count(step=1)
        with mock.patch.object(reach.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(reach.time, "sleep"):
            reach.run_settings_probe(native.command, native.pid, native.percent,
                                     probe, lambda: None, native.capture)

    def test_complete_bidirectional_cycle_and_real_movement_contract(self):
        for percent in (100, 200):
            with self.subTest(percent=percent):
                native = FakeNative(percent)
                probe = {}
                self.run_case(native, probe)
                self.assertTrue(reach.settings_probe_passed(
                    {"requested_text_scale": percent, "settings_reachability": probe}))
                self.assertEqual(len(probe["focus"]), 39)
                self.assertTrue(probe["wheel_round_trip_verified"])
                self.assertEqual(sum(action == "key" for action, _, _ in native.calls), 38)
                self.assertEqual(sum(action == "seed-focus" for action, _, _ in native.calls), 1)

    def test_first_control_below_viewport_requires_downward_seek(self):
        native = FakeNative(200)
        native.header_height = 550
        native.limit += native.header_height
        probe = {}
        self.run_case(native, probe)
        self.assertEqual(probe["wheel"][0]["direction"], "down")
        self.assertEqual(probe["wheel"][0]["phase"], "seek-top")
        child = {"requested_text_scale": 200, "settings_reachability": probe}
        self.assertTrue(reach.settings_probe_passed(child))
        damaged = copy.deepcopy(child)
        damaged["settings_reachability"]["wheel"] = [
            event for event in probe["wheel"] if event["phase"] != "return-top"
        ]
        self.assertFalse(reach.settings_probe_passed(damaged))

    def test_wheel_direction_is_derived_from_measured_geometry(self):
        viewport = [320, 200, 740, 480]
        self.assertEqual(reach.needed_direction([350, 150, 200, 56], viewport), "up")
        self.assertEqual(reach.needed_direction([350, 670, 200, 56], viewport), "down")
        with self.assertRaises(RuntimeError):
            reach.needed_direction([100, 300, 200, 56], viewport)

    def test_posted_wheel_without_observed_movement_fails_without_retry(self):
        native = FakeNative(wheel_moves=False)
        probe = {}
        with self.assertRaisesRegex(RuntimeError, "Native wheel did not move"):
            self.run_case(native, probe)
        self.assertEqual(probe["status"], "failed")
        self.assertEqual(sum(action == "wheel" for action, _, _ in native.calls), 1)
        self.assertNotIn("after", probe["wheel"][0])

    def test_only_one_moving_endpoint_fails_without_reposting(self):
        native = FakeNative()
        original_bounds = native.bounds
        top = original_bounds(reach.TOP)

        def bounds(ident):
            return list(top) if ident == reach.TOP else original_bounds(ident)

        native.bounds = bounds
        probe = {}
        with self.assertRaisesRegex(RuntimeError, "Native wheel did not move"):
            self.run_case(native, probe)
        self.assertEqual(sum(a == "wheel" for a, _, _ in native.calls), 1)
        self.assertNotIn("after", probe["wheel"][0])

    def test_successful_wheel_requires_consecutive_matching_observations(self):
        native = FakeNative()
        original_command = native.command
        snapshot_counts = []
        reads = 0

        def command(action, ident=None, extra=None):
            nonlocal reads
            if action == "reachability-list":
                reads += 1
            elif action == "wheel":
                if snapshot_counts:
                    self.assertGreaterEqual(reads, 3)
                snapshot_counts.append(reads)
                reads = 0
            return original_command(action, ident, extra)

        native.command = command
        probe = {}
        self.run_case(native, probe)
        self.assertTrue(reach.settings_probe_passed(
            {"requested_text_scale": 200, "settings_reachability": probe}))
        self.assertGreater(len(snapshot_counts), 1)

    def test_posted_key_without_focus_change_fails_without_reposting(self):
        native = FakeNative(key_moves=False)
        probe = {}
        with self.assertRaisesRegex(RuntimeError, "expected reachable focus nav-scan"):
            self.run_case(native, probe)
        self.assertEqual(probe["status"], "failed")
        self.assertEqual(sum(action == "key" for action, _, _ in native.calls), 1)

    def test_unobserved_setup_can_repeat_once_before_real_keys(self):
        native = FakeNative(100)
        command = native.command

        def first_seed_lost(action, ident=None, extra=None):
            result = command(action, ident, extra)
            if action == "seed-focus" and sum(
                    item[0] == action for item in native.calls) == 1:
                native.focused = ""
            return result

        native.command = first_seed_lost
        probe = {}
        self.run_case(native, probe)
        self.assertEqual([a["status"] for a in probe["focus_setup_attempts"]],
                         ["unobserved", "observed"])
        self.assertEqual(sum(a == "seed-focus" for a, _, _ in native.calls), 2)
        self.assertEqual(sum(a == "key" for a, _, _ in native.calls), 38)
        self.assertEqual(len(probe["focus"]), 39)
        self.assertTrue(reach.settings_probe_passed(
            {"requested_text_scale": 100, "settings_reachability": probe}))
        damaged = copy.deepcopy(probe)
        damaged["focus_setup_attempts"][0]["observation"]["candidates"] = ["nav-overview", "nav-settings"]
        self.assertFalse(reach.settings_probe_passed(
            {"requested_text_scale": 100, "settings_reachability": damaged}))
        self.assertLess(max(i for i, call in enumerate(native.calls) if call[0] == "seed-focus"),
                        next(i for i, call in enumerate(native.calls) if call[0] == "key"))

    def test_unobserved_setup_exhaustion_and_wrong_focus_fail_without_keys(self):
        for focus, expected_attempts in (("", 2), ("nav-settings", 1)):
            with self.subTest(focus=focus):
                native = FakeNative(100)
                command = native.command

                def failed_seed(action, ident=None, extra=None):
                    result = command(action, ident, extra)
                    if action == "seed-focus":
                        native.focused = focus
                    return result

                native.command = failed_seed
                probe = {}
                with self.assertRaisesRegex(RuntimeError, "setup: expected reachable focus"):
                    self.run_case(native, probe)
                self.assertEqual(probe["status"], "failed")
                self.assertEqual(len(probe["focus_setup_attempts"]), expected_attempts)
                self.assertFalse(any(a == "key" for a, _, _ in native.calls))

    def test_ambiguous_or_unidentified_native_focus_cannot_repeat_setup(self):
        for patch in ({"candidates": ["nav-overview", "nav-scan"]},
                      {"focused_nodes": ["nav-settings"]},
                      {"routes": {"application": {"id": "", "role": "AXButton"},
                                  "window": {"id": "", "role": ""},
                                  "system": {"id": "", "role": ""}}}):
            with self.subTest(patch=patch):
                native = FakeNative(100)
                command, snapshot = native.command, native.snapshot

                def failed_seed(action, ident=None, extra=None):
                    result = command(action, ident, extra)
                    if action == "seed-focus":
                        native.focused = ""
                    return result

                def conflicting_snapshot():
                    data = snapshot()
                    data["focus_observation"].update(patch)
                    return data

                native.command, native.snapshot = failed_seed, conflicting_snapshot
                probe = {}
                with self.assertRaisesRegex(RuntimeError, "setup: expected reachable focus"):
                    self.run_case(native, probe)
                self.assertEqual(len(probe["focus_setup_attempts"]), 1)
                self.assertFalse(any(a == "key" for a, _, _ in native.calls))

    def test_disabled_control_in_actual_tab_cycle_is_rejected(self):
        native = FakeNative()
        native.tab_order = (reach.NAVIGATION + (reach.DISABLED[0],) + reach.SETTINGS)
        probe = {}
        with self.assertRaisesRegex(RuntimeError, "expected reachable focus settings-text-scale-100"):
            self.run_case(native, probe)
        self.assertEqual(probe["status"], "failed")
        self.assertEqual(probe["last_snapshot"]["focused_id"], reach.DISABLED[0])

    def test_focus_outside_scroll_clip_fails_even_if_focused_id_matches(self):
        native = FakeNative(reveal=False)
        probe = {}
        with self.assertRaisesRegex(RuntimeError, "expected reachable focus"):
            self.run_case(native, probe)
        self.assertEqual(probe["status"], "failed")
        self.assertIn("outside viewport", probe["last_observation_error"])

    def test_reject_wrong_owner_viewport_duplicate_node_and_disabled_control(self):
        native = FakeNative()
        data = native.snapshot()
        for patch in ({"pid": 43}, {"coordinate_space": "logical pixels"},
                      {"window_bounds": [100, 100, 800, 640]},
                      {"window_state": dict(data["window_state"], frontmost_pid=43)}):
            with self.subTest(patch=patch), self.assertRaises(RuntimeError):
                reach.validate_snapshot(dict(data, **patch), native.pid)
        bad = copy.deepcopy(data)
        reach.node(bad, reach.VIEWPORT)["bounds"] = [100, 100, 2000, 640]
        with self.assertRaises(RuntimeError):
            reach.validate_snapshot(bad, native.pid)
        bad = copy.deepcopy(data)
        bad["nodes"].append(dict(reach.node(bad, reach.TOP)))
        with self.assertRaises(RuntimeError):
            reach.expected_controls(bad)
        bad = copy.deepcopy(data)
        reach.node(bad, reach.DISABLED[0])["enabled"] = True
        with self.assertRaises(RuntimeError):
            reach.expected_controls(bad)

    def test_reject_wrong_wheel_posting_receipt_and_clipped_geometry(self):
        native = FakeNative()
        anchor = native.bounds(reach.TOP)
        posted = json.loads(native.command("wheel", reach.VIEWPORT, "down"))
        for patch in ({"pid": 43}, {"point": [0, 0]}, {"direction": "up"},
                      {"posted": False}, {"bounds": [320, 200, 1, 1]},
                      {"anchor_bounds": [350, 221, 200, 56]},
                      {"point_policy": "center"}, {"point": [600, 440]}):
            with self.subTest(patch=patch), self.assertRaises(RuntimeError):
                reach.validate_wheel(dict(posted, **patch), native.pid,
                                     native.viewport, native.window, "down", anchor)
        data = native.snapshot()
        target = reach.node(data, reach.TOP)
        for bounds in ([350, 220, 200, 2], [350, 670, 200, 56], [350, 220, 0, 56],
                       [350, 220, 200, float("nan")]):
            target["bounds"] = bounds
            with self.subTest(bounds=bounds), self.assertRaises(RuntimeError):
                reach.control_geometry(data, reach.TOP, 200)

    def test_matrix_receipt_requires_exact_focus_and_movement_not_only_counts(self):
        probe = {}
        self.run_case(FakeNative(), probe)
        child = {"requested_text_scale": 200, "settings_reachability": probe}
        self.assertTrue(reach.settings_probe_passed(child))
        mutations = (
            lambda p: p.pop("focus_setup_attempts"),
            lambda p: p["focus_setup_attempts"].insert(0, {"status": "wrong-focus", "focused_id": "nav-settings"}),
            lambda p: p["focus"][1].update(control="nav-findings"),
            lambda p: p["focus"][1].update(observed_focus_id="nav-settings"),
            lambda p: p["wheel"][0].pop("after"),
            lambda p: p["wheel"][0].update(anchor_after=p["wheel"][0]["anchor_before"]),
            lambda p: p["wheel"][0].update(bottom_after=p["wheel"][0]["bottom_before"]),
            lambda p: p["wheel"][0]["posted"].update(point=[600, 440]),
            lambda p: p["wheel"][0]["posted"].update(pid=999),
            lambda p: p["captures"][1].update(sha256=p["captures"][0]["sha256"]),
            lambda p: p["bottom_geometry"].update(bounds=[350, 670, 200, 56]),
            lambda p: p.update(overflow_observed=False),
            lambda p: p.update(text_scale_percent=100),
        )
        for change in mutations:
            damaged = copy.deepcopy(child)
            change(damaged["settings_reachability"])
            self.assertFalse(reach.settings_probe_passed(damaged))
        self.assertFalse(reach.settings_probe_passed({"requested_text_scale": 200}))
