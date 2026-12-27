"""Portable tests for native reachability: detail."""
import copy
import hashlib
import itertools
import json
import unittest
from unittest import mock
import macos_reachability as reach
import macos_detail_reachability as detail
import macos_detail_scroll as detail_scroll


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
