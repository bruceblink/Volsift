"""Regression checks for the overview's native controls and Tab order."""
import copy
import unittest

import macos_overview_focus as focus
import macos_overview_reachability as overview
import macos_directory_entry as directory


CONTROLS = (
    "overview-choose-directory", "overview-copy-root-path",
    "overview-quick-scan", "overview-start-scan",
)


def native_snapshot(percent):
    """Build measured AX-style data with the four actions in their visual order."""
    window = [100, 100, 980, 640]
    viewport = [350, 340 if percent == 100 else 160, 680, 340 if percent == 100 else 520]
    y = 272 if percent == 100 else 370
    nodes = [
        dict(id=overview.VIEWPORT, bounds=viewport),
        dict(id=overview.HEADING, role="AXStaticText", labels=["磁盘概览"],
             bounds=[368, 230 if percent == 100 else 260, 600, 32]),
        dict(id=overview.START, role="AXButton", enabled=False,
             bounds=[368, 350 if percent == 100 else 520, 600, 44]),
        dict(id=overview.BOTTOM, role="AXGroup", labels=["扫描报告"],
             bounds=[368, 1020 if percent == 100 else 1300, 600, 80]),
    ]
    for ident, x, width in zip(CONTROLS, (370, 558, 648, 780), (180, 80, 124, 200)):
        nodes.append(dict(id=ident, role="AXButton", enabled=True, bounds=[x, y, width, 64]))
    return dict(pid=42, coordinate_space="macOS AX screen points", window_bounds=window,
                window_state=dict(pid=42, frontmost_pid=42, application_active=True,
                                  window_focused=True), nodes=nodes)


class OverviewControlsTests(unittest.TestCase):
    def test_primary_and_directory_tab_order_in_both_directions(self):
        self.assertEqual(overview.CONTROLS, CONTROLS)
        primary = focus.NAVIGATION + CONTROLS
        self.assertEqual(focus.ORDER, primary)
        self.assertEqual(directory.ORDER, primary + ("usage-keyboard-browser", "usage-keyboard"))
        self.assertEqual(focus.sequence(), [("setup", primary[0])]
                         + [("tab", ident) for ident in primary[1:]]
                         + [("shift-tab", ident) for ident in reversed(primary[:-1])])
        order = directory.ORDER
        self.assertEqual(directory.sequence(), [("inherited", order[0])]
                         + [("tab", ident) for ident in order[1:]]
                         + [("shift-tab", ident) for ident in reversed(order[:-1])])

    def test_each_action_requires_a_unique_enabled_button_with_valid_geometry(self):
        for percent in (100, 200):
            data = native_snapshot(percent)
            state = overview.read_state(data, 42, percent)
            self.assertEqual(set(state["controls"]), set(CONTROLS))
            for ident in CONTROLS:
                for defect in ("missing", "duplicate", "disabled", "role", "clipped"):
                    with self.subTest(percent=percent, ident=ident, defect=defect):
                        damaged = copy.deepcopy(data)
                        target = overview.node(damaged, ident)
                        if defect == "missing":
                            damaged["nodes"].remove(target)
                        elif defect == "duplicate":
                            damaged["nodes"].append(copy.deepcopy(target))
                        elif defect == "disabled":
                            target["enabled"] = False
                        elif defect == "role":
                            target["role"] = "AXStaticText"
                        else:
                            target["bounds"][3] = 1
                        with self.assertRaises(RuntimeError):
                            overview.read_state(damaged, 42, percent)

    def test_quick_scan_must_move_with_the_overview_body(self):
        before = overview.read_state(native_snapshot(200), 42, 200)
        data = native_snapshot(200)
        for ident in (overview.HEADING, overview.START, overview.BOTTOM) + CONTROLS:
            overview.node(data, ident)["bounds"][1] -= 40
        after = overview.read_state(data, 42, 200)
        self.assertTrue(overview.moved(before, after, "down", 200))
        after["controls"]["overview-quick-scan"][1] += 40
        with self.assertRaisesRegex(RuntimeError, "did not move together"):
            overview.moved(before, after, "down", 200)


if __name__ == "__main__":
    unittest.main()
