#!/usr/bin/env python3
"""Portable tests of the reachability verifier; not native GUI evidence."""
import copy
import hashlib
import itertools
import json
import unittest
from unittest import mock

import macos_reachability as reach
import macos_detail_reachability as detail
import macos_detail_scroll as detail_scroll
import macos_scan_reachability as scan_scroll
import macos_scan_focus as scan_focus
import macos_overview_reachability as overview_scroll
import macos_overview_focus as overview_focus
import macos_directory_entry as directory_entry
import macos_directory_rows as directory_rows
import macos_directory_arrows as directory_arrows
import macos_directory_navigation as directory_navigation
import macos_aggregate_navigation as aggregate_navigation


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


class FakeDetail:
    pid = 42

    def __init__(self, percent, key_moves=True):
        self.percent = percent
        self.key_moves = key_moves
        self.focused = ""
        self.calls = []
        h = 40 * percent // 100
        self.data = {
            "pid": self.pid, "coordinate_space": "macOS AX screen points",
            "window_state": {"pid": self.pid, "frontmost_pid": self.pid,
                             "application_active": True, "window_focused": True},
            "window_bounds": [100, 100, 980, 640],
            "nodes": [
                {"id": detail.SHEET, "bounds": [410, 200, 650, 900]},
                {"id": detail.ACTIONS, "bounds": [420, 620, 620, 100]},
                {"id": detail.CLOSE, "enabled": True, "bounds": [430, 630, 180, h]},
                {"id": detail.COPY, "enabled": True, "bounds": [620, 630, 260, h]},
            ],
        }

    def command(self, action, ident=None):
        self.calls.append((action, ident))
        if action == "reachability-list":
            return json.dumps(dict(self.data, focused_id=self.focused))
        if action == "seed-focus":
            self.focused = ident
            return "seeded"
        if action == "key":
            if self.key_moves:
                self.focused = detail.COPY if ident == "tab" else detail.CLOSE
            return "keyed"
        raise AssertionError(action)


class DetailActionsTests(unittest.TestCase):
    def run_case(self, native, probe):
        clock = itertools.count(step=10)
        with mock.patch.object(detail.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(detail.time, "sleep"):
            detail.run_detail_actions_probe(native.command, native.pid, native.percent,
                                            probe, lambda: None)

    def test_exact_bidirectional_focus_in_both_scales(self):
        for percent in (100, 200):
            with self.subTest(percent=percent):
                native = FakeDetail(percent)
                probe = {}
                self.run_case(native, probe)
                self.assertTrue(detail.detail_actions_probe_passed(
                    {"requested_text_scale": percent, "detail_actions_reachability": probe}))
                self.assertEqual([call for call in native.calls if call[0] != "reachability-list"],
                                 [("seed-focus", detail.CLOSE), ("key", "tab"), ("key", "shift-tab")])

    def test_posted_only_tab_rejected_without_retry(self):
        native = FakeDetail(200, key_moves=False)
        probe = {}
        with self.assertRaisesRegex(RuntimeError, "Expected fully visible detail focus"):
            self.run_case(native, probe)
        self.assertEqual(native.calls.count(("key", "tab")), 1)
        self.assertEqual(probe["status"], "failed")

    def test_offscreen_overlap_and_disabled_actions_rejected(self):
        for changes in ({"bounds": [620, 700, 260, 80]},
                        {"bounds": [600, 630, 260, 80]},
                        {"enabled": False}):
            native = FakeDetail(200)
            reach.node(native.data, detail.COPY).update(changes)
            with self.subTest(changes=changes), self.assertRaises(RuntimeError):
                self.run_case(native, {})

    def test_foreground_and_exact_window_required(self):
        for changes in ({"pid": 99}, {"window_bounds": [100, 100, 800, 640]},
                        {"window_state": {"pid": 42, "frontmost_pid": 99,
                                          "application_active": True, "window_focused": True}}):
            native = FakeDetail(200)
            native.data.update(changes)
            with self.subTest(changes=changes), self.assertRaises(RuntimeError):
                self.run_case(native, {})

    def test_receipt_tampering_rejected(self):
        native = FakeDetail(200)
        probe = {}
        self.run_case(native, probe)
        child = {"requested_text_scale": 200, "detail_actions_reachability": probe}
        for change in (
            lambda p: p["focus"].pop(),
            lambda p: p["focus"][1].update(observed_focus_id=detail.CLOSE),
            lambda p: p["focus"][1]["buttons"].update({detail.COPY: [620, 710, 260, 80]}),
            lambda p: p["focus"][1].update(actions_bounds=[420, 610, 620, 100]),
        ):
            damaged = copy.deepcopy(child)
            change(damaged["detail_actions_reachability"])
            self.assertFalse(detail.detail_actions_probe_passed(damaged))


class FakeDetailScroll(FakeDetail):
    def __init__(self, percent, overflow=True, moves=True, fixed=True):
        super().__init__(percent)
        self.moves = moves
        self.fixed = fixed
        rem = 16 * percent / 100
        top = 175 + rem * 0.5
        bottom = 620 - rem * 0.75
        height = 850 if overflow else 330
        self.offset = 0
        self.limit = max(0, top + height - bottom)
        reach.node(self.data, detail.SHEET)["bounds"] = [410, top, 650, height]
        self.data["nodes"] += [
            {"id": detail_scroll.HEADING, "bounds": [430, 135, 200, 40],
             "labels": [detail_scroll.LABELS[detail_scroll.HEADING]]},
            {"id": detail_scroll.START, "bounds": [426, top + 16, 615, 32],
             "labels": [detail_scroll.LABELS[detail_scroll.START]]},
            {"id": detail_scroll.END, "bounds": [426, top + height - 56, 615, 40],
             "labels": [detail_scroll.LABELS[detail_scroll.END]]},
        ]

    def snapshot(self):
        data = copy.deepcopy(self.data)
        for ident in (detail.SHEET, detail_scroll.START, detail_scroll.END):
            reach.node(data, ident)["bounds"][1] -= self.offset
        if not self.fixed and self.offset:
            reach.node(data, detail_scroll.HEADING)["bounds"][1] += 5
        return data

    def command(self, action, ident=None, direction=None):
        self.calls.append((action, ident, direction))
        if action == "reachability-list":
            return json.dumps(self.snapshot())
        if action == "wheel":
            g = detail_scroll.read_state(self.snapshot(), self.pid, self.percent)
            if self.moves:
                self.offset = min(self.limit, max(0, self.offset + (200 if direction == "down" else -200)))
            x, y, w, h = g["band"]
            return json.dumps({"pid": self.pid, "viewport": ident, "direction": direction,
                               "posted": True, "bounds": g["band"],
                               "window_bounds": g["window_bounds"],
                               "point": [x + w / 2, y + h / 2]})
        raise AssertionError(action)

    @staticmethod
    def capture(name, captures):
        captures.append({"file": f"p7-detail-body-{name}.png",
                         "sha256": hashlib.sha256(name.encode()).hexdigest()})


class DetailScrollTests(unittest.TestCase):
    def run_case(self, native, probe):
        clock = itertools.count(step=1)
        with mock.patch.object(detail_scroll.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(detail_scroll.time, "sleep"):
            detail_scroll.run_detail_scroll_probe(native.command, native.pid, native.percent,
                                                 probe, lambda: None, native.capture)

    def test_real_movement_and_fixed_geometry_required_at_both_scales(self):
        for percent in (100, 200):
            with self.subTest(percent=percent):
                probe = {}
                self.run_case(FakeDetailScroll(percent), probe)
                self.assertTrue(detail_scroll.detail_scroll_probe_passed(
                    {"requested_text_scale": percent, "detail_scroll_reachability": probe}))
                self.assertEqual(set(e["phase"] for e in probe["wheel"]), {"up", "down"})
                self.assertEqual(len(probe["captures"]), 2)

    def test_no_overflow_only_accepted_at_default_scale(self):
        probe = {}
        native = FakeDetailScroll(100, overflow=False)
        self.run_case(native, probe)
        self.assertFalse(probe["wheel"])
        self.assertTrue(detail_scroll.detail_scroll_probe_passed(
            {"requested_text_scale": 100, "detail_scroll_reachability": probe}))
        with self.assertRaisesRegex(RuntimeError, "must exercise overflow"):
            self.run_case(FakeDetailScroll(200, overflow=False), {})

    def test_post_without_movement_and_fixed_anchor_change_fail(self):
        for native in (FakeDetailScroll(200, moves=False), FakeDetailScroll(200, fixed=False)):
            probe = {}
            with self.assertRaises(RuntimeError):
                self.run_case(native, probe)
            self.assertEqual(probe["status"], "failed")
            self.assertEqual(sum(c[0] == "wheel" for c in native.calls), 1)

    def test_unreadable_or_missing_anchor_rejected(self):
        for patch in ({"labels": []}, {"bounds": [426, 100, 615, 40]},
                      {"bounds": [426, 207, 615, 2]}):
            native = FakeDetailScroll(200)
            reach.node(native.data, detail_scroll.START).update(patch)
            with self.subTest(patch=patch), self.assertRaises(RuntimeError):
                self.run_case(native, {})

    def test_missing_or_falsified_receipt_not_accepted(self):
        probe = {}
        self.run_case(FakeDetailScroll(200), probe)
        for change in (
            lambda p: p["wheel"].pop(),
            lambda p: p["wheel"][0]["posted"].update(pid=99),
            lambda p: p["wheel"][0]["posted"].update(point=[0, 0]),
            lambda p: p["wheel"][0]["after"].update(heading=[430, 140, 200, 40]),
            lambda p: p["wheel"][0]["after"].update(start=p["wheel"][0]["before"]["start"]),
            lambda p: p["captures"].pop(),
            lambda p: p["returned"].update(start=[426, 100, 615, 40]),
        ):
            damaged = copy.deepcopy(probe)
            change(damaged)
            self.assertFalse(detail_scroll.detail_scroll_probe_passed(
                {"requested_text_scale": 200, "detail_scroll_reachability": damaged}))


class FakeScan:
    def __init__(self, percent, moves=True, fixed=True):
        self.percent, self.moves, self.fixed = percent, moves, fixed
        self.pid = 42
        self.window = [100, 100, 980, 640]
        self.viewport = [350, 340 if percent == 100 else 160, 680,
                         340 if percent == 100 else 520]
        self.offset = 0
        self.calls = []
        self.positions = {
            scan_scroll.SCOPE: [368, 230 if percent == 100 else 260, 600, 32],
            scan_scroll.PHASE: [368, 350 if percent == 100 else 520, 600, 44],
            scan_scroll.BOTTOM: [368, 1020 if percent == 100 else 1300, 600, 80],
            "choose-directory": [370, 272 if percent == 100 else 370, 180, 64],
            "start-scan": [558, 272 if percent == 100 else 370, 200, 64],
        }
        self.limit = (self.positions[scan_scroll.BOTTOM][1] + 80
                      - self.viewport[1] - self.viewport[3])

    def snapshot(self):
        nodes = [{"id": scan_scroll.VIEWPORT, "bounds": self.viewport}]
        for ident, bounds in self.positions.items():
            labels = {scan_scroll.PHASE: ["扫描完成"], scan_scroll.SCOPE: ["当前扫描范围"]}
            r = list(bounds)
            if (ident in (scan_scroll.PHASE, scan_scroll.BOTTOM) or self.percent == 200
                    or not self.fixed):
                r[1] -= self.offset
            nodes.append({"id": ident, "bounds": r, "labels": labels.get(ident, []),
                          "role": "AXButton" if ident in scan_scroll.CONTROLS + (scan_scroll.BOTTOM,)
                          else "AXStaticText", "enabled": True})
        return dict(pid=self.pid, coordinate_space="macOS AX screen points",
                    window_state=dict(pid=self.pid, frontmost_pid=self.pid,
                                      application_active=True, window_focused=True),
                    window_bounds=self.window, nodes=nodes)

    def command(self, action, ident=None, direction=None):
        self.calls.append((action, ident, direction))
        if action == "reachability-list":
            return json.dumps(self.snapshot())
        if action == "wheel":
            a = scan_scroll.node(self.snapshot(), scan_scroll.PHASE)["bounds"]
            v = self.viewport
            if self.moves:
                self.offset = min(self.limit, max(0, self.offset +
                                  (180 if direction == "down" else -180)))
            return json.dumps(dict(pid=self.pid, viewport=ident, direction=direction,
                                   posted=True, bounds=v, window_bounds=self.window,
                                   anchor_bounds=a, point_policy="measured-scan-left-padding",
                                   point=[(v[0] + a[0]) / 2, v[1] + v[3] / 2]))
        raise AssertionError(action)

    def capture(self, name, captures):
        captures.append(dict(file=f"p7-scan-{name}.png",
                             sha256=hashlib.sha256(name.encode()).hexdigest()))


class ScanReachabilityTests(unittest.TestCase):
    def run_case(self, native, probe):
        clock = itertools.count(step=1)
        with mock.patch.object(scan_scroll.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(scan_scroll.time, "sleep"):
            scan_scroll.run_scan_probe(native.command, native.pid, native.percent,
                                       probe, lambda: None, native.capture)

    def test_round_trip_at_both_text_sizes(self):
        for percent in (100, 200):
            with self.subTest(percent=percent):
                p = {}
                self.run_case(FakeScan(percent), p)
                self.assertTrue(scan_scroll.scan_probe_passed(
                    {"requested_text_scale": percent, "scan_reachability": p}))

    def test_missing_movement_or_moving_fixed_controls_fails(self):
        for native in (FakeScan(100, moves=False), FakeScan(100, fixed=False)):
            p = {}
            with self.assertRaises(RuntimeError):
                self.run_case(native, p)
            self.assertEqual(p["status"], "failed")
            self.assertEqual(sum(c[0] == "wheel" for c in native.calls), 1)

    def test_content_extent_is_not_a_bounded_viewport(self):
        native = FakeScan(200)
        original = native.snapshot

        def snapshot():
            data = original()
            # GPUI Kit's convenience Scrollable attaches AX interactivity
            # to its scrolling content, whose height exceeds the window.
            scan_scroll.node(data, scan_scroll.VIEWPORT)["bounds"] = [350, 160, 680, 1300]
            return data

        native.snapshot = snapshot
        p = {}
        with self.assertRaisesRegex(RuntimeError, "Invalid scan viewport"):
            self.run_case(native, p)
        self.assertEqual(p["status"], "failed")
        self.assertFalse(any(c[0] == "wheel" for c in native.calls))

    def test_tampered_or_incomplete_receipt_rejected(self):
        p = {}
        self.run_case(FakeScan(200), p)
        for tamper in (
            lambda p: p["wheel"].pop(),
            lambda p: p["wheel"][0]["posted"].update(pid=99),
            lambda p: p["wheel"][0]["posted"].update(point=[0, 0]),
            lambda p: p["wheel"][0]["after"].update(phase=p["wheel"][0]["before"]["phase"]),
            lambda p: p["captures"].pop(),
        ):
            damaged = copy.deepcopy(p)
            tamper(damaged)
            self.assertFalse(scan_scroll.scan_probe_passed(
                {"requested_text_scale": 200, "scan_reachability": damaged}))


class FakeOverview:
    def __init__(self, percent, moves=True, fixed=True):
        self.percent, self.moves, self.fixed = percent, moves, fixed
        self.pid = 42
        self.window = [100, 100, 980, 640]
        self.viewport = [350, 340 if percent == 100 else 160, 680,
                         340 if percent == 100 else 520]
        self.offset = 0
        self.calls = []
        self.positions = {
            overview_scroll.HEADING: [368, 230 if percent == 100 else 260, 600, 32],
            overview_scroll.START: [368, 350 if percent == 100 else 520, 600, 44],
            overview_scroll.BOTTOM: [368, 1020 if percent == 100 else 1300, 600, 80],
            "overview-choose-directory": [370, 272 if percent == 100 else 370, 180, 64],
            "overview-copy-root-path": [558, 272 if percent == 100 else 370, 80, 64],
            "overview-start-scan": [648, 272 if percent == 100 else 370, 200, 64],
        }
        self.limit = (self.positions[overview_scroll.BOTTOM][1] + 80
                      - self.viewport[1] - self.viewport[3])

    def snapshot(self):
        nodes = [{"id": overview_scroll.VIEWPORT, "bounds": self.viewport}]
        for ident, bounds in self.positions.items():
            labels = {overview_scroll.HEADING: ["磁盘概览"], overview_scroll.BOTTOM: ["扫描报告"]}
            r = list(bounds)
            if (ident in (overview_scroll.START, overview_scroll.BOTTOM) or self.percent == 200
                    or not self.fixed):
                r[1] -= self.offset
            nodes.append({"id": ident, "bounds": r, "labels": labels.get(ident, []),
                          "role": "AXButton" if ident in overview_scroll.CONTROLS + (overview_scroll.START,)
                          else ("AXGroup" if ident == overview_scroll.BOTTOM else "AXStaticText"),
                          "enabled": ident != overview_scroll.START})
        return dict(pid=self.pid, coordinate_space="macOS AX screen points",
                    window_state=dict(pid=self.pid, frontmost_pid=self.pid,
                                      application_active=True, window_focused=True),
                    window_bounds=self.window, nodes=nodes)

    def command(self, action, ident=None, direction=None):
        self.calls.append((action, ident, direction))
        if action == "reachability-list":
            return json.dumps(self.snapshot())
        if action == "wheel":
            a = overview_scroll.node(self.snapshot(), overview_scroll.BOTTOM)["bounds"]
            v = self.viewport
            if self.moves:
                self.offset = min(self.limit, max(0, self.offset +
                                  (180 if direction == "down" else -180)))
            return json.dumps(dict(pid=self.pid, viewport=ident, direction=direction,
                                   posted=True, bounds=v, window_bounds=self.window,
                                   anchor_bounds=a, point_policy="measured-overview-left-padding",
                                   point=[(v[0] + a[0]) / 2, v[1] + v[3] / 2]))
        raise AssertionError(action)

    def capture(self, name, captures):
        captures.append(dict(file=f"p7-overview-{name}.png",
                             sha256=hashlib.sha256(name.encode()).hexdigest()))


class OverviewReachabilityTests(unittest.TestCase):
    def run_case(self, native, probe):
        clock = itertools.count(step=1)
        with mock.patch.object(overview_scroll.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(overview_scroll.time, "sleep"):
            overview_scroll.run_overview_probe(native.command, native.pid, native.percent,
                                       probe, lambda: None, native.capture)

    def test_round_trip_at_both_text_sizes(self):
        for percent in (100, 200):
            with self.subTest(percent=percent):
                p = {}
                self.run_case(FakeOverview(percent), p)
                self.assertTrue(overview_scroll.overview_probe_passed(
                    {"requested_text_scale": percent, "overview_reachability": p}))

    def test_missing_movement_or_moving_fixed_controls_fails(self):
        for native in (FakeOverview(100, moves=False), FakeOverview(100, fixed=False)):
            p = {}
            with self.assertRaises(RuntimeError):
                self.run_case(native, p)
            self.assertEqual(p["status"], "failed")
            self.assertEqual(sum(c[0] == "wheel" for c in native.calls), 1)

    def test_content_extent_is_not_a_bounded_viewport(self):
        native = FakeOverview(200)
        original = native.snapshot

        def snapshot():
            data = original()
            # GPUI Kit's convenience Scrollable attaches AX interactivity
            # to its scrolling content, whose height exceeds the window.
            overview_scroll.node(data, overview_scroll.VIEWPORT)["bounds"] = [350, 160, 680, 1300]
            return data

        native.snapshot = snapshot
        p = {}
        with self.assertRaisesRegex(RuntimeError, "Invalid overview viewport"):
            self.run_case(native, p)
        self.assertEqual(p["status"], "failed")
        self.assertFalse(any(c[0] == "wheel" for c in native.calls))

    def test_tampered_or_incomplete_receipt_rejected(self):
        p = {}
        self.run_case(FakeOverview(200), p)
        for tamper in (
            lambda p: p["wheel"].pop(),
            lambda p: p["wheel"][0]["posted"].update(pid=99),
            lambda p: p["wheel"][0]["posted"].update(point=[0, 0]),
            lambda p: p["wheel"][0]["after"].update(start=p["wheel"][0]["before"]["start"]),
            lambda p: p["captures"].pop(),
            lambda p: p["wheel"][0]["posted"].update(anchor_bounds=p["top"]["start"]),
        ):
            damaged = copy.deepcopy(p)
            tamper(damaged)
            self.assertFalse(overview_scroll.overview_probe_passed(
                {"requested_text_scale": 200, "overview_reachability": damaged}))


class FakeScanFocus(FakeScan):
    def __init__(self, percent, reveal=True, wrong=False):
        super().__init__(percent)
        self.focus = ""
        self.reveal = reveal
        self.wrong = wrong

    def snapshot(self):
        data = super().snapshot()
        data["nodes"] += [
            dict(id=ident, enabled=True, bounds=[120, 160 + i * 64, 200, 56],
                 role="AXButton")
            for i, ident in enumerate(scan_focus.NAVIGATION)
        ]
        data["nodes"].append(dict(id=scan_focus.DISABLED, enabled=False,
                                  role="AXButton"))
        data["focused_id"] = self.focus
        data["focus_observation"] = dict(candidates=[self.focus] if self.focus else [],
                                          focused_nodes=[self.focus] if self.focus else [])
        return data

    def command(self, action, ident=None, direction=None):
        if action == "seed-focus":
            self.calls.append((action, ident, direction))
            self.focus = ident
            return "seeded"
        if action == "key":
            self.calls.append((action, ident, direction))
            order = scan_focus.ORDER
            n = order.index(self.focus) + (1 if ident == "tab" else -1)
            self.focus = order[n % len(order)]
            if self.wrong:
                self.focus = order[0]
            if self.reveal:
                state = scan_focus.snapshot(self.snapshot(), self.pid, self.percent)
                bounds, clip = scan_focus.geometry(state, self.focus, self.percent)
                if not scan_focus.contains(clip, bounds):
                    if bounds[1] < clip[1]:
                        self.offset -= clip[1] - bounds[1]
                    else:
                        self.offset += bounds[1] + bounds[3] - clip[1] - clip[3]
            return "keyed"
        return super().command(action, ident, direction)


class ScanFocusTests(unittest.TestCase):
    def run_case(self, native, probe):
        wheel = dict(pid=native.pid, returned=scan_scroll.read_state(
            native.snapshot(), native.pid, native.percent))
        clock = itertools.count(step=1)
        with mock.patch.object(scan_focus.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(scan_focus.time, "sleep"):
            scan_focus.run_scan_focus_probe(native.command, native.pid, native.percent,
                                             wheel, probe, lambda: None)
        return dict(requested_text_scale=native.percent, scan_reachability=wheel,
                    scan_focus_reachability=probe)

    def test_exact_forward_and_reverse_native_focus(self):
        for percent in (100, 200):
            with self.subTest(percent=percent):
                native, p = FakeScanFocus(percent), {}
                child = self.run_case(native, p)
                self.assertTrue(scan_focus.scan_focus_probe_passed(child))
                self.assertEqual(len(p["focus"]), 19)
                self.assertEqual(sum(a[0] == "key" for a in native.calls), 18)
                self.assertFalse(any(a[0] == "wheel" for a in native.calls))

    def test_clipped_focus_and_wrong_focus_fail_without_key_replay(self):
        for native in (FakeScanFocus(200, reveal=False), FakeScanFocus(100, wrong=True)):
            p = {}
            with self.assertRaises(RuntimeError):
                self.run_case(native, p)
            self.assertEqual(p["status"], "failed")
            self.assertEqual(sum(a[0] == "key" for a in native.calls), len(p["focus"]))
            self.assertFalse(any(a[0] == "wheel" for a in native.calls))

    def test_tampered_focus_receipt_rejected(self):
        child = self.run_case(FakeScanFocus(200), {})
        for mutate in (
            lambda p: p["focus"].pop(),
            lambda p: p["focus"][1].update(observed_focus_id="nav-settings"),
            lambda p: p["focus"][1].update(bounds=[0, 0, 1, 1]),
            lambda p: p["focus"][8].update(reveal=None),
            lambda p: p["disabled_controls"].clear(),
        ):
            changed = copy.deepcopy(child)
            mutate(changed["scan_focus_reachability"])
            self.assertFalse(scan_focus.scan_focus_probe_passed(changed))


class FakeOverviewFocus(FakeOverview):
    def __init__(self, percent, reveal=True, wrong=False):
        super().__init__(percent)
        self.focus = ""
        self.reveal = reveal
        self.wrong = wrong

    def snapshot(self):
        data = super().snapshot()
        data["nodes"] += [
            dict(id=ident, enabled=True, bounds=[120, 160 + i * 64, 200, 56],
                 role="AXButton")
            for i, ident in enumerate(overview_focus.NAVIGATION)
        ]
        data["focused_id"] = self.focus
        data["focus_observation"] = dict(candidates=[self.focus] if self.focus else [],
                                          focused_nodes=[self.focus] if self.focus else [])
        return data

    def command(self, action, ident=None, direction=None):
        if action == "seed-focus":
            self.calls.append((action, ident, direction))
            self.focus = ident
            return "seeded"
        if action == "key":
            self.calls.append((action, ident, direction))
            order = overview_focus.ORDER
            n = order.index(self.focus) + (1 if ident == "tab" else -1)
            self.focus = order[n % len(order)]
            if self.wrong:
                self.focus = order[0]
            if self.reveal:
                state = overview_focus.snapshot(self.snapshot(), self.pid, self.percent)
                bounds, clip = overview_focus.geometry(state, self.focus, self.percent)
                if not overview_focus.contains(clip, bounds):
                    if bounds[1] < clip[1]:
                        self.offset -= clip[1] - bounds[1]
                    else:
                        self.offset += bounds[1] + bounds[3] - clip[1] - clip[3]
            return "keyed"
        return super().command(action, ident, direction)


class OverviewFocusTests(unittest.TestCase):
    def run_case(self, native, probe):
        wheel = dict(pid=native.pid, returned=overview_scroll.read_state(
            native.snapshot(), native.pid, native.percent))
        clock = itertools.count(step=1)
        with mock.patch.object(overview_focus.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(overview_focus.time, "sleep"):
            overview_focus.run_overview_focus_probe(native.command, native.pid, native.percent,
                                                    wheel, probe, lambda: None)
        return dict(requested_text_scale=native.percent, overview_reachability=wheel,
                    overview_focus_reachability=probe)

    def test_primary_actions_forward_and_reverse_both_text_sizes(self):
        for percent in (100, 200):
            with self.subTest(percent=percent):
                native, p = FakeOverviewFocus(percent), {}
                child = self.run_case(native, p)
                self.assertTrue(overview_focus.overview_focus_probe_passed(child))
                self.assertEqual(len(p["focus"]), 17)
                self.assertEqual(sum(a[0] == "key" for a in native.calls), 16)
                self.assertEqual(native.offset, 0)
                self.assertEqual([s["reveal"] for s in p["focus"] if s["reveal"]],
                                 ["up"] if percent == 200 else [])

    def test_clipped_or_wrong_focus_fails_without_key_replay(self):
        for native in (FakeOverviewFocus(200, reveal=False), FakeOverviewFocus(100, wrong=True)):
            p = {}
            with self.assertRaises(RuntimeError):
                self.run_case(native, p)
            self.assertEqual(p["status"], "failed")
            self.assertEqual(sum(a[0] == "key" for a in native.calls), len(p["focus"]))
            self.assertFalse(p["restore"])

    def test_unobserved_wheel_movement_fails_before_keyboard(self):
        native, p = FakeOverviewFocus(200), {}
        native.moves = False
        with self.assertRaises(RuntimeError):
            self.run_case(native, p)
        self.assertEqual(p["status"], "failed")
        self.assertEqual(sum(a[0] == "wheel" for a in native.calls), 1)
        self.assertFalse(p["focus"])

    def test_tampered_focus_wheel_or_restore_receipt_rejected(self):
        child = self.run_case(FakeOverviewFocus(200), {})
        for mutate in (
            lambda p: p["focus"].pop(),
            lambda p: p["focus"][1].update(observed_focus_id="nav-settings"),
            lambda p: p["focus"][1].update(bounds=[0, 0, 1, 1]),
            lambda p: p["focus"][6].update(reveal=None),
            lambda p: p["preparation"][0]["posted"].update(pid=99),
            lambda p: p["preparation"].pop(),
            lambda p: p["restore"].clear(),
            lambda p: p["returned"].update(nav={}),
        ):
            changed = copy.deepcopy(child)
            mutate(changed["overview_focus_reachability"])
            self.assertFalse(overview_focus.overview_focus_probe_passed(changed))


class FakeDirectoryEntry(FakeOverviewFocus):
    def __init__(self, percent, reveal=True, wrong=False, skip_reveal=None):
        super().__init__(percent, reveal, wrong)
        self.focus = directory_entry.ORDER[0]
        self.skip_reveal = skip_reveal

    def snapshot(self):
        data = super().snapshot()
        start = overview_scroll.node(data, overview_scroll.START)["bounds"]
        x, y, w, h = start
        anchor_h = h + 12 + int(20 * self.percent / 100)
        data["nodes"] += [
            dict(id=directory_entry.BROWSER, bounds=[x, y, w, 700],
                 role="AXGroup", enabled=True),
            dict(id=directory_entry.ANCHOR, bounds=[x, y, w, anchor_h],
                 role="AXGroup", enabled=True, labels=["目录浏览导航与选择"]),
            dict(id=directory_entry.SELECTION, bounds=[x, y+h+12, w, anchor_h-h-12],
                 role="AXStaticText", enabled=True, labels=["键盘未选择"]),
            dict(id="usage-crumb-0", enabled=False, role="AXButton"),
            dict(id=directory_entry.KEYBOARD, bounds=[x, y+480, 120, int(30*self.percent/100)],
                 role="AXButton", enabled=True, labels=["键盘浏览"]),
        ]
        return data

    def command(self, action, ident=None, direction=None):
        if action != "key":
            return super().command(action, ident, direction)
        self.calls.append((action, ident, direction))
        order = directory_entry.ORDER
        n = order.index(self.focus) + (1 if ident == "tab" else -1)
        self.focus = order[n % len(order)]
        if self.wrong and self.focus == directory_entry.BROWSER:
            self.focus = directory_entry.ORDER[0]
        if self.reveal and (ident, self.focus) != self.skip_reveal:
            state = directory_entry.snapshot(self.snapshot(), self.pid, self.percent)
            bounds, clip = directory_entry.geometry(state, self.focus, self.percent)
            if not directory_entry.contains(clip, bounds):
                if bounds[1] < clip[1]:
                    self.offset -= clip[1] - bounds[1]
                else:
                    self.offset += bounds[1] + bounds[3] - clip[1] - clip[3]
        return "keyed"


class DirectoryEntryTests(unittest.TestCase):
    def run_case(self, native, probe):
        previous = dict(pid=native.pid, returned=overview_focus.snapshot(
            native.snapshot(), native.pid, native.percent))
        clock = itertools.count(step=1)
        with mock.patch.object(directory_entry.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(directory_entry.time, "sleep"):
            directory_entry.run_directory_entry_probe(native.command, native.pid, native.percent,
                                                        previous, probe, lambda: None)
        return dict(requested_text_scale=native.percent, overview_focus_reachability=previous,
                    directory_entry_reachability=probe)

    def test_bounded_header_real_entry_and_roundtrip(self):
        for percent in (100, 200):
            with self.subTest(percent=percent):
                native, p = FakeDirectoryEntry(percent), {}
                child = self.run_case(native, p)
                self.assertTrue(directory_entry.directory_entry_probe_passed(child))
                self.assertEqual(len(p["focus"]), 21)
                self.assertEqual(sum(a[0] == "key" for a in native.calls), 20)
                self.assertFalse(any(a[0] == "seed-focus" for a in native.calls))
                self.assertEqual(p["focus"][9]["control"], directory_entry.BROWSER)
                self.assertEqual(p["focus"][9]["reveal"], "up")
                self.assertEqual(p["focus"][10]["control"], directory_entry.KEYBOARD)
                self.assertEqual(p["focus"][10]["reveal"], "down")
                self.assertEqual(p["focus"][11]["control"], directory_entry.BROWSER)
                self.assertEqual(p["focus"][11]["reveal"], "up")
                self.assertEqual(native.offset, 0)

    def test_clipped_or_wrong_focus_fails_without_key_replay(self):
        for native in (FakeDirectoryEntry(200, reveal=False), FakeDirectoryEntry(100, wrong=True)):
            p = {}
            with self.assertRaises(RuntimeError):
                self.run_case(native, p)
            self.assertEqual(p["status"], "failed")
            self.assertEqual(sum(a[0] == "key" for a in native.calls), len(p["focus"]))
            self.assertFalse(p["restore"])

    def test_list_entry_and_exact_ancestor_focus_reveal_are_both_required(self):
        for key, target, observed in (("tab", directory_entry.KEYBOARD, 10),
                                      ("shift-tab", directory_entry.BROWSER, 11)):
            with self.subTest(key=key, target=target):
                native = FakeDirectoryEntry(200, skip_reveal=(key, target))
                p = {}
                with self.assertRaisesRegex(RuntimeError, "Expected reachable directory focus"):
                    self.run_case(native, p)
                self.assertEqual(p["status"], "failed")
                self.assertEqual(len(p["focus"]), observed)
                self.assertEqual(sum(a[0] == "key" for a in native.calls), observed)
                self.assertFalse(p["restore"])

    def test_missing_wheel_motion_fails_before_browser_key(self):
        native, p = FakeDirectoryEntry(200), {}
        native.moves = False
        with self.assertRaises(RuntimeError):
            self.run_case(native, p)
        self.assertEqual(p["status"], "failed")
        self.assertEqual(sum(a[0] == "wheel" for a in native.calls), 1)
        self.assertEqual(sum(a[0] == "key" for a in native.calls), 8)

    def test_composite_extent_cannot_impersonate_visible_header(self):
        native = FakeDirectoryEntry(200)
        data = native.snapshot()
        directory_entry.node(data, directory_entry.ANCHOR)["bounds"] = directory_entry.node(
            data, directory_entry.BROWSER)["bounds"]
        with self.assertRaisesRegex(RuntimeError, "bounded real header"):
            directory_entry.snapshot(data, native.pid, 200)

    def test_tampered_receipts_rejected(self):
        child = self.run_case(FakeDirectoryEntry(200), {})
        for mutate in (
            lambda p: p["focus"].pop(),
            lambda p: p["focus"][9].update(reveal=None),
            lambda p: p["focus"][9].update(observed_focus_id="usage-keyboard-anchor"),
            lambda p: p["focus"][9]["state"].update(anchor=[0, 0, 1, 1]),
            lambda p: p["focus"][10].update(reveal=None),
            lambda p: p["focus"][11].update(observed_focus_id=directory_entry.KEYBOARD),
            lambda p: p["focus"][10]["state"].update(keyboard=[0, 0, 1, 1]),
            lambda p: p["preparation"][0]["posted"].update(pid=99),
            lambda p: p["preparation"][0].update(focus_id="nav-settings"),
            lambda p: p["restore"].clear(),
        ):
            changed = copy.deepcopy(child)
            mutate(changed["directory_entry_reachability"])
            self.assertFalse(directory_entry.directory_entry_probe_passed(changed))



class DirectoryRowsTests(unittest.TestCase):
    def receipt(self, percent):
        height = 48 * percent // 100
        outer = [100, 100, 700, 420]
        inner = [110, 142, 680, 266]
        labels = {ident: [f"small-{i:03}；文件"] for i, ident in enumerate(directory_rows.ROWS)}
        state = dict(window=[0, 0, 980, 640], outer=outer, inner=inner,
                     selection=["键盘已选择：其他小项"], labels=labels,
                     rows={ident: [110, 142+i*(height+4), 660, height]
                           for i, ident in enumerate(directory_rows.ROWS)})
        steps = []
        before = state
        for key, ident in directory_rows.SEQUENCE:
            after = copy.deepcopy(before)
            if ident in directory_rows.ROWS:
                row = after["rows"][ident]
                dy = (inner[1]-row[1] if row[1] < inner[1] else
                      min(0, inner[1]+inner[3]-row[1]-row[3]))
                for r in after["rows"].values():
                    r[1] += dy
            steps.append(dict(key=key, id=ident, observed=ident, candidates=[ident], state=after,
                delta=directory_rows.transition(before, after, ident, key)))
            before = after
        return dict(requested_text_scale=percent, directory_entry_reachability=dict(pid=7),
                    directory_rows_reachability=dict(status="passed", pid=7,
                        text_scale_percent=percent, focus=steps))

    def test_inner_scroll_roundtrip_both_scales(self):
        for percent in (100, 200):
            self.assertTrue(directory_rows.directory_rows_probe_passed(self.receipt(percent)))

    def test_reject_changed_focus_selection_clipping_and_fabricated_scroll(self):
        for mutate in (
            lambda p: p["focus"].pop(),
            lambda p: p["focus"][5].update(candidates=["usage-keyboard"]),
            lambda p: p["focus"][5]["state"].update(selection=["键盘未选择"]),
            lambda p: p["focus"][5]["state"]["rows"]["usage-row-0-1"].__setitem__(1, 700),
            lambda p: p["focus"][5]["delta"].update(inner_delta=30),
            lambda p: p["focus"][5]["state"]["inner"].__setitem__(1, 500),
        ):
            child = self.receipt(200)
            mutate(child["directory_rows_reachability"])
            self.assertFalse(directory_rows.directory_rows_probe_passed(child))


class DirectoryArrowsTests(unittest.TestCase):
    def receipt(self, percent):
        height = 48 * percent // 100
        stride = height + 4
        outer = [100, 100, 700, 420]
        initial = dict(window=[0, 0, 980, 640], outer=outer, inner=[110, 570, 680, 266],
                       page=0, rows=[[110, 570+i*stride, 660, height] for i in range(20)],
                       labels=[[f"small-{i:03}；文件"] for i in range(20)],
                       selection=["键盘已选择：其他小项"])
        before = initial
        steps = []
        scroll = 0
        for key, index in directory_arrows.SEQUENCE:
            after = copy.deepcopy(before)
            if index is not None:
                page, slot = divmod(index, 20)
                inner = [110, 254, 680, 266]
                top = slot*stride-scroll
                if top < 0:
                    scroll = slot*stride
                elif top+height > 266:
                    scroll = slot*stride+height-266
                after.update(page=page, inner=inner,
                    rows=[[110, inner[1]+i*stride-scroll, 660, height] for i in range(20)],
                    labels=[[f"small-{page*20+i:03}；文件"] for i in range(20)],
                    selection=[f"键盘已选择：small-{index:03}"])
            steps.append(dict(key=key, index=index, focus=directory_arrows.BROWSER,
                candidates=[directory_arrows.BROWSER], state=after,
                delta=directory_arrows.movement(before, after, key, index)))
            before = after
        return dict(requested_text_scale=percent, directory_rows_reachability=dict(pid=7),
                    directory_arrows_reachability=dict(pid=7, status="passed",
                        text_scale_percent=percent, steps=steps))

    def test_cross_page_and_reverse_at_both_scales(self):
        for percent in (100, 200):
            self.assertTrue(directory_arrows.directory_arrows_probe_passed(self.receipt(percent)))

    def test_reject_wrong_focus_page_identity_selection_or_displacement(self):
        for mutate in (
            lambda p: p["steps"].pop(),
            lambda p: p["steps"][21].update(focus="usage-row-1-0"),
            lambda p: p["steps"][21]["state"].update(page=0),
            lambda p: p["steps"][21]["state"]["labels"][0].__setitem__(0, "small-000；文件"),
            lambda p: p["steps"][21]["state"].update(selection=["键盘已选择：small-019"]),
            lambda p: p["steps"][21]["delta"].update(inner_delta=0),
            lambda p: p["steps"][21]["state"]["rows"][0].__setitem__(1, 950),
            lambda p: p["steps"][1]["delta"].update(outer_delta=0),
        ):
            child = self.receipt(200)
            mutate(child["directory_arrows_reachability"])
            self.assertFalse(directory_arrows.directory_arrows_probe_passed(child))

class DirectoryNavigationTests(unittest.TestCase):
    @staticmethod
    def receipt(percent):
        root = "返回目录 fixture"
        steps = []
        before = None
        for key, path, selected in directory_navigation.SEQUENCE:
            # Native geometry model: arrows reveal list, directory switches
            # return to the header. The real helper must supply these bounds.
            y = -150 if key == "down" else 115
            height = 45*percent/100
            def control(bounds, label, enabled=True):
                return dict(bounds=bounds, labels=[label], enabled=enabled)
            s = dict(window=[0, 0, 980, 640], outer=[100, 100, 800, 500],
                inner=[115, 310 if key == "down" else 680, 760, 266],
                anchor=[115, y, 760, height+24],
                back=control([115, y, 100, height], "返回上级", bool(path)),
                selection=control([115, y+height, 300, 24],
                    "键盘未选择" if selected is None else f"键盘已选择：{selected}"),
                row=control([115, 310 if key == "down" else 680, 750, 48*percent/100],
                    directory_navigation.FIRST_ROWS[path]+" · 8 KiB · 100%"),
                crumbs=[control([225+i*100, y, 95, height], label, i<len(path))
                    for i, label in enumerate([root]+[f"返回目录 {name}" for name in path])])
            steps.append(dict(key=key, path=list(path), selected=selected,
                focus=directory_navigation.BROWSER, candidates=[directory_navigation.BROWSER],
                state=s, delta=directory_navigation.movement(before or s, s, key)))
            before = s
        return dict(requested_text_scale=percent, directory_arrows_reachability=dict(pid=7),
            directory_navigation_reachability=dict(pid=7, status="passed",
                text_scale_percent=percent, steps=steps))

    def test_nested_navigation_and_return_at_both_scales(self):
        for percent in (100, 200):
            self.assertTrue(directory_navigation.directory_navigation_probe_passed(self.receipt(percent)))

    def test_reject_incomplete_or_false_navigation_evidence(self):
        for mutate in (
            lambda p: p["steps"].pop(),
            lambda p: p.update(pid=8),
            lambda p: p["steps"][2].update(focus="usage-back"),
            lambda p: p["steps"][2]["state"]["crumbs"][1].update(labels=["返回目录 other"]),
            lambda p: p["steps"][4]["state"]["crumbs"][2].update(enabled=True),
            lambda p: p["steps"][6]["state"]["selection"].update(labels=["键盘已选择：target"]),
            lambda p: p["steps"][2]["state"]["anchor"].__setitem__(1, -100),
            lambda p: p["steps"][4].update(delta=0),
            lambda p: p["steps"][5]["state"]["row"].update(labels=["other；文件；8 KiB"]),
            lambda p: p["steps"][7]["state"]["inner"].__setitem__(1, 700),
            lambda p: p["steps"][8]["state"]["back"].update(enabled=True),
        ):
            child = self.receipt(200)
            mutate(child["directory_navigation_reachability"])
            self.assertFalse(directory_navigation.directory_navigation_probe_passed(child))

class AggregateNavigationTests(unittest.TestCase):
    @staticmethod
    def receipt(percent):
        steps = []
        before = None
        for key, expanded, selected, slot in aggregate_navigation.SEQUENCE:
            y = -150 if slot is not None else 115
            h = 45*percent/100
            row_y = 310 if slot is not None else 680
            row_h = 48*percent/100
            def control(bounds, label, enabled=True):
                return dict(bounds=bounds, labels=[label], enabled=enabled)
            names = ["small-000；文件", "small-001；文件"] if expanded else [
                "project；目录", "其他小项；聚合项"]
            s = dict(window=[0, 0, 980, 640], outer=[100, 100, 800, 500],
                inner=[115, row_y, 760, 266], anchor=[115, y, 760, h+24],
                back=control([115, y, 100, h], "返回上级", expanded),
                crumb=control([225, y, 95, h], "返回目录 fixture", False),
                selection=control([115, y+h, 300, 24],
                    "键盘未选择" if selected is None else f"键盘已选择：{selected}"),
                rows=[control([115, row_y+i*row_h, 750, row_h], name+" · 8 KiB")
                    for i, name in enumerate(names)],
                close=control([115, y+h+40, 200, h], "返回目录列表") if expanded else None)
            steps.append(dict(key=key, expanded=expanded, selected=selected, slot=slot,
                focus=aggregate_navigation.BROWSER, candidates=[aggregate_navigation.BROWSER],
                state=s, delta=aggregate_navigation.movement(before or s, s, key)))
            before = s
        return dict(requested_text_scale=percent, directory_navigation_reachability=dict(pid=7),
            aggregate_navigation_reachability=dict(pid=7, status="passed",
                text_scale_percent=percent, steps=steps))

    def test_both_keyboard_exit_routes_and_root_noop(self):
        for percent in (100, 200):
            self.assertTrue(aggregate_navigation.aggregate_navigation_probe_passed(self.receipt(percent)))

    def test_reject_wrong_aggregate_identity_or_geometry(self):
        for mutate in (
            lambda p: p["steps"].pop(),
            lambda p: p.update(pid=8),
            lambda p: p["steps"][3].update(focus="usage-close-group"),
            lambda p: p["steps"][3]["state"].update(close=None),
            lambda p: p["steps"][4]["state"]["rows"][0].update(labels=["small-002；文件 · 8 KiB"]),
            lambda p: p["steps"][5]["state"]["crumb"].update(labels=["返回目录 child"]),
            lambda p: p["steps"][8]["state"]["back"].update(enabled=False),
            lambda p: p["steps"][10].update(delta=0),
            lambda p: p["steps"][11]["state"]["inner"].__setitem__(1, 700),
            lambda p: p["steps"][5]["state"]["selection"].update(labels=["键盘已选择：其他小项"]),
        ):
            child = self.receipt(200)
            mutate(child["aggregate_navigation_reachability"])
            self.assertFalse(aggregate_navigation.aggregate_navigation_probe_passed(child))

if __name__ == "__main__":
    unittest.main()
