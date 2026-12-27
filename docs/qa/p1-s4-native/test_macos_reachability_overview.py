"""Portable tests for native reachability: overview."""
import copy
import hashlib
import itertools
import json
import unittest
from unittest import mock
import macos_overview_reachability as overview_scroll
import macos_overview_focus as overview_focus
import macos_directory_entry as directory_entry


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
            "overview-quick-scan": [648, 272 if percent == 100 else 370, 124, 64],
            "overview-start-scan": [780, 272 if percent == 100 else 370, 200, 64],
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
                self.assertEqual(len(p["focus"]), 19)
                self.assertEqual(sum(a[0] == "key" for a in native.calls), 18)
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

    def test_quick_scan_cannot_take_focus_before_directory_selection(self):
        native, p = FakeOverviewFocus(200), {}
        command = native.command

        def reordered_command(action, ident=None, direction=None):
            result = command(action, ident, direction)
            if action == "key" and ident == "tab" and native.focus == "overview-choose-directory":
                native.focus = "overview-quick-scan"
            return result

        native.command = reordered_command
        with self.assertRaisesRegex(RuntimeError, "Expected reachable overview focus: overview-choose-directory"):
            self.run_case(native, p)
        self.assertEqual(p["status"], "failed")
        self.assertEqual(sum(a[0] == "key" for a in native.calls), len(p["focus"]))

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
                self.assertEqual(len(p["focus"]), 23)
                self.assertEqual(sum(a[0] == "key" for a in native.calls), 22)
                self.assertFalse(any(a[0] == "seed-focus" for a in native.calls))
                self.assertEqual(p["focus"][10]["control"], directory_entry.BROWSER)
                self.assertEqual(p["focus"][10]["reveal"], "up")
                self.assertEqual(p["focus"][11]["control"], directory_entry.KEYBOARD)
                self.assertEqual(p["focus"][11]["reveal"], "down")
                self.assertEqual(p["focus"][12]["control"], directory_entry.BROWSER)
                self.assertEqual(p["focus"][12]["reveal"], "up")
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
        for key, target, observed in (("tab", directory_entry.KEYBOARD, 11),
                                      ("shift-tab", directory_entry.BROWSER, 12)):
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
        self.assertEqual(sum(a[0] == "key" for a in native.calls), 9)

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
            lambda p: p["focus"][10].update(reveal=None),
            lambda p: p["focus"][10].update(observed_focus_id="usage-keyboard-anchor"),
            lambda p: p["focus"][10]["state"].update(anchor=[0, 0, 1, 1]),
            lambda p: p["focus"][11].update(reveal=None),
            lambda p: p["focus"][12].update(observed_focus_id=directory_entry.KEYBOARD),
            lambda p: p["focus"][11]["state"].update(keyboard=[0, 0, 1, 1]),
            lambda p: p["preparation"][0]["posted"].update(pid=99),
            lambda p: p["preparation"][0].update(focus_id="nav-settings"),
            lambda p: p["restore"].clear(),
        ):
            changed = copy.deepcopy(child)
            mutate(changed["directory_entry_reachability"])
            self.assertFalse(directory_entry.directory_entry_probe_passed(changed))
