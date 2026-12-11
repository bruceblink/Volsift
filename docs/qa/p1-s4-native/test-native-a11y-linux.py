#!/usr/bin/env python3
"""Portable adapter/geometry regression tests; no native product claim."""
import importlib.util
from pathlib import Path
import unittest
import subprocess
from unittest import mock

spec = importlib.util.spec_from_file_location("native_linux", Path(__file__).with_name("native-a11y-linux.py"))
linux = importlib.util.module_from_spec(spec)
spec.loader.exec_module(linux)


class AdapterTests(unittest.TestCase):
    def test_owned_identity_is_unique(self):
        self.assertIsNone(linux.unique([], "window"))
        self.assertEqual(linux.unique(["123"], "window"), "123")
        with self.assertRaises(RuntimeError):
            linux.unique(["123", "456"], "window")

    def test_geometry_is_native_and_not_clamped(self):
        raw = "  Absolute upper-left X:  15\n  Absolute upper-left Y:  35\n  Width: 980\n  Height: 640\n"
        self.assertEqual(linux.client_geometry(raw), [15, 35, 980, 640])
        for broken in (raw.replace("Width: 980", "Width: 0"), raw + "  Width: 980\n",
                       raw.replace("Height: 640", "")):
            with self.subTest(broken=broken), self.assertRaises(RuntimeError):
                linux.client_geometry(broken)

    def test_geometry_rejects_clipping_and_offscreen_targets(self):
        self.assertEqual(linux.relative_rect([27, 70, 200, 60], [15, 35, 980, 640]),
                         [12, 35, 200, 60])
        for bounds in ([14, 70, 200, 60], [27, 30, 200, 60], [27, 650, 200, 60],
                       [27, 70, 0, 60]):
            with self.subTest(bounds=bounds), self.assertRaises(RuntimeError):
                linux.relative_rect(bounds, [15, 35, 980, 640])

    def test_rendered_blue_detector(self):
        self.assertEqual(linux.blue_samples(bytes([25, 90, 195]) * 100, 10, 10,
                                             [0, 0, 10, 10]), 12)
        self.assertEqual(linux.blue_samples(bytes([48, 55, 68]) * 100, 10, 10,
                                             [0, 0, 10, 10]), 0)
        with self.assertRaises(RuntimeError):
            linux.blue_samples(b"\x00", 10, 10, [0, 0, 10, 10])

    def test_button_needs_native_click_action(self):
        self.assertTrue(linux.enabled_control(True, True, 1))
        self.assertFalse(linux.enabled_control(True, True, 0))
        self.assertFalse(linux.enabled_control(False, True, 1))
        self.assertTrue(linux.enabled_control(True, False, 0))

    def test_foreground_requires_both_actual_x11_observations(self):
        adapter = object.__new__(linux.Adapter)
        adapter.pid = 42
        with mock.patch.object(adapter, "window", return_value="123"), \
                mock.patch.object(linux.subprocess, "run", side_effect=[subprocess.CompletedProcess([], 0, "123\n"), subprocess.CompletedProcess([], 0, "456\n")]):
            with self.assertRaises(RuntimeError):
                adapter.assert_foreground()
        with mock.patch.object(adapter, "window", return_value="123"), \
                mock.patch.object(linux.subprocess, "run", side_effect=[subprocess.CompletedProcess([], 0, "123\n"), subprocess.CompletedProcess([], 0, "123\n")]):
            self.assertEqual(adapter.assert_foreground(), "123")

    def test_no_input_outside_private_session(self):
        with mock.patch.dict(linux.os.environ, {}, clear=True):
            with self.assertRaises(RuntimeError):
                linux.Adapter(42)


if __name__ == "__main__":
    unittest.main()
