"""清理预览原生收据的可移植回归测试。"""
import copy
import unittest

from macos_cleanup_preview import (
    ACTIONS, FIXED, NAV, SCROLL, START, preview_controls, preview_probe_passed,
    preview_sequence, preview_state, validate_focus, validate_reveal,
)


def fixture():
    controls = NAV + ["nav-overview"] + START + ACTIONS + [
        "cleanup-item-0", "cleanup-copy-0", "cleanup-item-1", "cleanup-copy-1",
        "cleanup-prev", "cleanup-next", "execute-cleanup", "load-direct-history", SCROLL, FIXED,
    ]
    nodes = [dict(id=ident, enabled=ident not in (
        "cleanup-prev", "cleanup-next", "execute-cleanup", "load-direct-history"),
        role="AXButton", bounds=[30, 150, 80, 40]) for ident in controls]
    for n in nodes:
        if n["id"] == SCROLL:
            n["bounds"] = [20, 100, 900, 450]
        if n["id"] == FIXED:
            n["bounds"] = [20, 30, 900, 60]
    return dict(nodes=nodes, pid=42, coordinate_space="macOS AX screen points",
                window_bounds=[0, 0, 980, 640], focused_id="cleanup-item-0",
                focus_observation=dict(candidates=["cleanup-item-0"]),
                window_state=dict(pid=42, frontmost_pid=42, application_active=True, window_focused=True))


class PreviewTests(unittest.TestCase):
    def test_order_and_disabled_controls(self):
        data = fixture()
        controls = preview_controls(data, 100)
        self.assertEqual(controls, ACTIONS + START + [
            "cleanup-item-0", "cleanup-copy-0", "cleanup-item-1", "cleanup-copy-1"])
        sequence = preview_sequence(controls)
        self.assertEqual(sequence[0], ("tab", NAV[0]))
        self.assertEqual(sequence[-1], ("shift-tab", "nav-overview"))
        self.assertNotIn("cleanup-next", controls)
        data["nodes"].append(dict(id="cleanup-next", enabled=True))
        with self.assertRaises(RuntimeError):
            preview_controls(data, 100)

    def test_focus_requires_real_owner_and_appropriate_clip(self):
        data = fixture()
        controls = preview_controls(data, 100)
        state = preview_state(data, 42, 100, controls)
        validate_focus(state, "cleanup-item-0", 100)
        state["controls"]["cleanup-item-0"][1] = 560
        with self.assertRaises(RuntimeError):
            validate_focus(state, "cleanup-item-0", 100)
        data["window_state"]["frontmost_pid"] = 43
        with self.assertRaises(RuntimeError):
            preview_state(data, 42, 100, controls)

    def test_reveal_requires_independent_anchor(self):
        data = fixture()
        controls = preview_controls(data, 200)
        before = preview_state(data, 42, 200, controls)
        before["controls"]["cleanup-item-0"][1] = 570
        after = copy.deepcopy(before)
        after["controls"]["cleanup-item-0"][1] = 510
        with self.assertRaises(RuntimeError):
            validate_reveal(before, after, "cleanup-item-0", 200)
        after["controls"]["cleanup-destination-0"][1] -= 60
        self.assertTrue(validate_reveal(before, after, "cleanup-item-0", 200))
        after["scroll"][1] += 10
        with self.assertRaises(RuntimeError):
            validate_reveal(before, after, "cleanup-item-0", 200)

    def test_incomplete_receipt_cannot_pass(self):
        self.assertFalse(preview_probe_passed(dict(status="passed", pid=42, text_scale_percent=100), 42, 100))


if __name__ == "__main__":
    unittest.main()
