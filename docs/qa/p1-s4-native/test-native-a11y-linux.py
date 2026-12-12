#!/usr/bin/env python3
"""Portable adapter/geometry regression tests; no native product claim."""
import importlib.util
from pathlib import Path
import unittest
import subprocess
import tempfile
from unittest import mock

spec = importlib.util.spec_from_file_location("native_linux", Path(__file__).with_name("native-a11y-linux.py"))
linux = importlib.util.module_from_spec(spec)
spec.loader.exec_module(linux)

preflight_spec = importlib.util.spec_from_file_location(
    "preflight_linux", Path(__file__).with_name("preflight-linux-atspi.py"))
preflight = importlib.util.module_from_spec(preflight_spec)
preflight_spec.loader.exec_module(preflight)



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

    def test_window_local_geometry_preserves_real_failure_coordinates(self):
        # Actual failed hosted-runner receipt: the AT-SPI provider's
        # local nav-settings bounds and nonzero X11 screen origin.
        bounds = [12, 339, 153, 44]
        self.assertEqual(linux.client_rect(bounds, [140, 82, 980, 640]), bounds)
        self.assertEqual(linux.client_rect(bounds, [650, 250, 980, 640]), bounds)
        self.assertEqual(linux.client_rect(bounds, [-140, -82, 980, 640]), bounds)

    def test_geometry_rejects_clipping_and_offscreen_targets(self):
        self.assertEqual(linux.client_rect([12, 35, 200, 60], [15, 35, 980, 640]),
                         [12, 35, 200, 60])
        for bounds in ([-1, 70, 200, 60], [27, -1, 200, 60], [27, 600, 200, 60],
                       [27, 70, 0, 60], [900, 70, 200, 60], None,
                       [12.5, 35, 200, 60]):
            with self.subTest(bounds=bounds), self.assertRaises(RuntimeError):
                linux.client_rect(bounds, [15, 35, 980, 640])

    def test_navigation_checks_window_identity_and_geometry_before_click(self):
        adapter = object.__new__(linux.Adapter)
        record = {"enabled": True, "offscreen": False, "bounds": [12, 339, 153, 44]}
        geometry = ("  Absolute upper-left X:  140\n  Absolute upper-left Y:  82\n"
                    "  Width: 980\n  Height: 640\n")
        with mock.patch.object(adapter, "lookup", return_value=(object(), record)), \
                mock.patch.object(adapter, "assert_foreground", return_value="123"), \
                mock.patch.object(linux, "run", side_effect=[geometry, "", geometry, ""]) as run:
            self.assertEqual(adapter.invoke("nav-settings"), "invoked")
            self.assertEqual(run.call_args_list[1],
                             mock.call("xdotool", "mousemove", "--window", "123", "88", "361"))
            self.assertEqual(run.call_args_list[-1], mock.call("xdotool", "click", "1"))
        for changed in (geometry.replace("Width: 980", "Width: 1160"),
                        geometry.replace("X:  140", "X:  141")):
            with mock.patch.object(adapter, "lookup", return_value=(object(), record)), \
                    mock.patch.object(adapter, "assert_foreground", return_value="123"), \
                    mock.patch.object(linux, "run", side_effect=[geometry, "", changed]) as run:
                with self.assertRaisesRegex(RuntimeError, "Window changed"):
                    adapter.invoke("nav-settings")
                self.assertNotIn(mock.call("xdotool", "click", "1"), run.call_args_list)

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

    def test_status_activation_requires_observed_enabled(self):
        setter = mock.Mock()
        self.assertEqual(preflight.enable_status(mock.Mock(side_effect=[False, True]), setter),
                         {"initial_is_enabled": False, "observed_is_enabled": True})
        setter.assert_called_once_with(True)
        setter.reset_mock()
        preflight.enable_status(mock.Mock(side_effect=[True, True]), setter)
        setter.assert_not_called()
        with self.assertRaises(RuntimeError):
            preflight.enable_status(mock.Mock(side_effect=[False, False]), setter)
        with self.assertRaises(RuntimeError):
            preflight.enable_status(mock.Mock(return_value=None), setter)

    def test_preflight_rejects_inherited_bus_and_persistent_settings(self):
        with tempfile.TemporaryDirectory() as tmp:
            env = {"DISPLAY": ":99", "DBUS_SESSION_BUS_ADDRESS": "unix:path=/private",
                   "GSETTINGS_BACKEND": "memory"}
            for key in ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME",
                        "XDG_DATA_HOME", "XDG_RUNTIME_DIR"):
                path = Path(tmp) / key
                path.mkdir(mode=0o700)
                env[key] = str(path)
            preflight.verify_profile(env)
            for changes in ({"AT_SPI_BUS_ADDRESS": "unix:path=/host"},
                            {"WAYLAND_DISPLAY": "wayland-0"},
                            {"GSETTINGS_BACKEND": "dconf"},
                            {"XDG_CONFIG_HOME": env["HOME"]}):
                with self.subTest(changes=changes), self.assertRaises(RuntimeError):
                    preflight.verify_profile(dict(env, **changes))
            Path(env["XDG_RUNTIME_DIR"]).chmod(0o755)
            with self.assertRaises(RuntimeError):
                preflight.verify_profile(env)

    def test_no_input_outside_private_session(self):
        with mock.patch.dict(linux.os.environ, {}, clear=True):
            with self.assertRaises(RuntimeError):
                linux.Adapter(42)


if __name__ == "__main__":
    unittest.main()
