"""Portable tests for native reachability: scan."""
import copy
import hashlib
import itertools
import json
import unittest
from unittest import mock
import macos_scan_reachability as scan_scroll
import macos_scan_focus as scan_focus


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
