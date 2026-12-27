#!/usr/bin/env python3
"""Portable tests of fixture integrity and accessibility node identity; no native UI claim."""
import copy
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from test_findings_header import FindingsHeaderTests
from unittest import mock

spec = importlib.util.spec_from_file_location("native_a11y", Path(__file__).with_name("check-native-window-a11y.py"))
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

class HarnessTests(unittest.TestCase):
    def test_console_receipt_preserves_unicode_on_cp1252(self):
        receipt = {"status": "passed", "label": "扫描完成；复制完整路径"}
        serialized = module.console_receipt(receipt)
        encoded = serialized.encode("cp1252")
        self.assertEqual(json.loads(encoded.decode("cp1252")), receipt)

    def test_unique_node_identity(self):
        node = {"id": "scan-phase", "labels": ["complete"]}
        self.assertEqual(module.identified([node], "scan-phase"), node)
        self.assertIsNone(module.identified([node], "unknown"))
        with self.assertRaises(RuntimeError):
            module.identified([node, node], "scan-phase")

    def test_foreground_requires_exact_pid_active_app_and_focused_window(self):
        pid = 42
        valid = {"pid": pid, "frontmost_pid": pid,
                 "application_active": True, "window_focused": True}
        module.require_foreground(valid, pid)
        for change in ({"pid": 43}, {"frontmost_pid": 43},
                       {"application_active": False}, {"window_focused": False},
                       {"application_active": 1}, {"window_focused": None}):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                module.require_foreground(dict(valid, **change), pid)
        with self.assertRaises(RuntimeError):
            module.require_foreground(None, pid)

    def test_activation_request_success_does_not_substitute_for_os_focus(self):
        activation = {"frontmost_result": 0, "raise_result": 0,
                      "after": {"pid": 42, "frontmost_pid": 99,
                                "application_active": False, "window_focused": False}}
        with self.assertRaises(RuntimeError):
            module.require_foreground(activation["after"], 42)

    def test_focus_must_match_native_control(self):
        module.require_focused({"focused_id": "finding-detail-0"}, "finding-detail-0")
        for data in ({}, {"focused_id": ""}, {"focused_id": "nav-findings"},
                     {"focused_id": "finding-detail-1"}):
            with self.subTest(data=data), self.assertRaises(RuntimeError):
                module.require_focused(data, "finding-detail-0")

    def test_usage_detail_probe_requires_keyboard_round_trip_and_focus_return(self):
        controls = (("setup", "usage-copy-path"),
                    ("tab", "usage-candidate-detail"),
                    ("tab", "usage-candidate-select"),
                    ("shift-tab", "usage-candidate-detail"))
        detail = [120, 500, 600, 160]
        viewport = [100, 100, 800, 540]
        buttons = {
            "usage-copy-path": [130, 510, 180, 40],
            "usage-candidate-detail": [130, 560, 180, 40],
            "usage-candidate-select": [320, 560, 180, 40],
        }
        focus = [dict(input=key, control=control, observed_focus_id=control,
                      detail_bounds=detail, viewport_bounds=viewport,
                      buttons=buttons, focused_control=control)
                 for key, control in controls]
        child = {"requested_text_scale": 100,
                 "usage_detail_reachability": {
                     "status": "passed", "text_scale_percent": 100, "pid": 42,
                     "focus": focus, "detail_bounds": detail,
                     "viewport_bounds": viewport,
                     "focus_return": {"observed_focus_id": "usage-candidate-detail",
                                      "detail_bounds": detail,
                                      "viewport_bounds": viewport,
                                      "buttons": buttons,
                                      "focused_control": "usage-candidate-detail"}}}
        self.assertTrue(module.usage_detail_probe_passed(child))
        child["usage_detail_reachability"]["focus_return"]["observed_focus_id"] = "usage-copy-path"
        self.assertFalse(module.usage_detail_probe_passed(child))

    def test_finding_id_uses_exact_path_suffix_and_unique_original_id(self):
        nodes = [
            {"id": "finding-detail-2", "enabled": True, "labels": ["查看详情：/tmp/project/target"]},
            {"id": "finding-detail-0", "enabled": True, "labels": [r"查看详情：C:\tmp\project\z-secondary\target"]},
        ]
        self.assertEqual(module.finding_id(nodes, "project/target"), "finding-detail-2")
        self.assertEqual(module.finding_id(nodes, "z-secondary/target"), "finding-detail-0")
        with self.assertRaises(RuntimeError):
            module.finding_id(nodes, "missing/target")
        with self.assertRaises(RuntimeError):
            module.finding_id(nodes + [dict(nodes[0], id="finding-detail-3")], "project/target")

    def test_capture_rejects_wrong_owner_dimensions_and_blank_evidence(self):
        data = {"pid": 42, "width": 1320, "height": 850, "sample_colors": 7}
        # Header-only synthetic bytes exercise the portable metadata gate,
        # not native screenshot production.
        raw = b"\x89PNG\r\n\x1a\n" + b"\0"*8 + (1320).to_bytes(4, "big") + (850).to_bytes(4, "big") + b"\0"*4096
        module.validate_capture(data, raw, 42)
        for change in ({"pid": 43}, {"width": 1300}, {"height": 840}, {"sample_colors": 1}):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                module.validate_capture(dict(data, **change), raw, 42)
        with self.assertRaises(RuntimeError):
            module.validate_capture(data, b"not a PNG", 42)

    def test_capture_rejects_stale_duplicate_or_wrong_rendered_navigation(self):
        prior = [{"sha256": "old", "visual_nav": ["nav-cleanup"]}]
        self.assertIsNone(module.capture_mismatch(
            {"visual_nav": ["nav-activity"]}, "new", prior, "nav-activity"))
        for data, digest in [
            ({"visual_nav": ["nav-activity"]}, "old"),
            ({"visual_nav": ["nav-cleanup"]}, "new"),
            ({"visual_nav": ["nav-activity", "nav-cleanup"]}, "new"),
            ({}, "new"),
        ]:
            with self.subTest(data=data, digest=digest):
                self.assertIsNotNone(module.capture_mismatch(data, digest, prior, "nav-activity"))
        self.assertIsNone(module.capture_mismatch({}, "new", prior, None))
        self.assertIsNotNone(module.capture_mismatch({}, "old", prior, None))

    def test_matrix_viewport_rejects_clamping_wrong_layout_and_nonfinite_scale(self):
        viewport = {"width": 1160.0, "height": 735.0, "compact": False, "scale_factor": 1.0,
                    "text_scale_percent": 100, "rem_size_px": 16.0}
        module.validate_viewport(viewport, (1160, 735))
        for changes in ({"width": 1024}, {"height": 681}, {"compact": True},
                        {"scale_factor": float("nan")}, {"scale_factor": 0}, {"width": True}):
            with self.subTest(changes=changes), self.assertRaises(RuntimeError):
                module.validate_viewport(dict(viewport, **changes), (1160, 735))

    def test_actual_text_scale_is_independent_of_window_size_and_native_dpi(self):
        base = {"width": 980, "height": 640, "compact": True, "scale_factor": 1.0,
                "text_scale_percent": 200, "rem_size_px": 32.0}
        module.validate_viewport(base, (980, 640), 200, 1.0)
        for changes in ({"rem_size_px": 16}, {"text_scale_percent": 100},
                        {"scale_factor": 2.0}, {"width": 1960},
                        {"rem_size_px": float("nan")}, {"compact": False}):
            with self.subTest(changes=changes), self.assertRaises(RuntimeError):
                module.validate_viewport(dict(base, **changes), (980, 640), 200, 1.0)

    def test_matrix_geometry_checks_actual_native_size_not_only_image_header(self):
        viewport = {"width": 1320.0, "height": 850.0, "scale_factor": 2.0, "compact": False}
        mac = {"width": 2640, "height": 1700, "native_width": 1320.0, "native_height": 850.0,
               "capture_scale_x": 2.0, "capture_scale_y": 2.0}
        module.validate_native_geometry(mac, viewport, "Darwin")
        for change in ({"native_width": 1024}, {"width": 1320}, {"capture_scale_x": 1.0}):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                module.validate_native_geometry(dict(mac, **change), viewport, "Darwin")
        windows = {"width": 2660, "height": 1750, "client_width": 2640,
                   "client_height": 1700, "window_dpi": 192}
        module.validate_native_geometry(windows, viewport, "Windows")
        for change in ({"client_height": 1600}, {"window_dpi": 96}, {"width": 2000}):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                module.validate_native_geometry(dict(windows, **change), viewport, "Windows")

    def test_linux_geometry_requires_unscaled_complete_drawable(self):
        viewport = {"width": 980.0, "height": 640.0, "scale_factor": 1.0}
        data = {"width": 980, "height": 640, "client_width": 980, "client_height": 640}
        module.validate_native_geometry(data, viewport, "Linux")
        for change in ({"width": 979}, {"height": 639}, {"client_width": 960},
                       {"width": 1960, "client_width": 1960}):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                module.validate_native_geometry(dict(data, **change), viewport, "Linux")

    def test_viewport_reader_uses_last_complete_actual_observation(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "desktop.log"
            log.write_text('noise\nP7_NATIVE_VIEWPORT {"width":980}\nP7_NATIVE_VIEWPORT {"width":1320}\nP7_NATIVE_VIEWPORT {', encoding="utf-8")
            self.assertEqual(module.observed_viewport(log), {"width": 1320})

    def test_focus_geometry_rejects_clipped_or_missing_actual_bounds(self):
        nodes = [{"id": "findings-list", "bounds": [200, 400, 700, 200]},
                 {"id": "finding-detail-0", "bounds": [220, 420, 100, 40]}]
        self.assertEqual(module.focus_geometry(nodes, "finding-detail-0")["button_bounds"],
                         [220, 420, 100, 40])
        for bounds in ([220, 580, 100, 40], [190, 420, 100, 40], [220, 420, 0, 40],
                       [220, 420, 100, float("inf")], [220, 420, 100, 2], None):
            with self.subTest(bounds=bounds), self.assertRaises(RuntimeError):
                module.focus_geometry([nodes[0], dict(nodes[1], bounds=bounds)], "finding-detail-0")
        with self.assertRaises(RuntimeError):
            module.focus_geometry(nodes[1:], "finding-detail-0")

    def test_matrix_requires_all_sizes_and_keeps_failure_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()
            attempted = []
            def fake_run(binary, helper, output, requested, text_percent=100):
                attempted.append((requested, text_percent))
                output.mkdir()
                passed = requested != (1160, 735)
                child = {"status": "passed" if passed else "failed", "binary_sha256": digest,
                         "exact_viewport_verified": passed, "scroll_focus_reachability_verified": passed,
                         "captures": [{}] * (8 if passed else 0),
                         "text_scale_verified": text_percent == 200 and passed}
                if not passed:
                    child["last_viewport"] = {"width": 1024, "height": 681}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")
                if not passed:
                    raise RuntimeError("host constrained window")
            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch.object(module, "settings_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_actions_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_scroll_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_entry_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_arrows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                    mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            self.assertEqual(attempted, [(size, 100) for size in module.WINDOW_SIZES]
                             + [(module.WINDOW_SIZES[0], 200)])
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual(result["status"], "failed")
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["passed", "failed", "passed"])
            self.assertEqual(result["sizes"][1]["last_viewport"], {"width": 1024, "height": 681})
            self.assertEqual(result["text_scale_200"]["status"], "passed")

    def test_matrix_rejects_failed_scaled_run_despite_baseline_success(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": False}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Windows"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual(result["status"], "failed")
            self.assertTrue(all(item["status"] == "passed" for item in result["sizes"]))
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_settings_probe_despite_old_gates_passing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": True,
                         "requested_text_scale": text_percent}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual(result["status"], "failed")
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["failed", "passed", "passed"])
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_detail_probe_even_when_settings_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": True,
                         "requested_text_scale": text_percent}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch.object(module, "settings_probe_passed", return_value=True), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual(result["status"], "failed")
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["failed", "passed", "passed"])
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_detail_scroll_when_old_probes_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": True,
                         "requested_text_scale": text_percent}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch.object(module, "settings_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_actions_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_entry_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_arrows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                    mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["failed", "passed", "passed"])
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_scan_scroll_when_old_probes_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": True,
                         "requested_text_scale": text_percent}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch.object(module, "settings_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_actions_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_scroll_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_entry_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_arrows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                    mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["failed", "passed", "passed"])
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_overview_scroll_when_old_probes_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": True,
                         "requested_text_scale": text_percent}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch.object(module, "settings_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_actions_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_scroll_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_entry_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_arrows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                    mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["failed", "passed", "passed"])
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_overview_focus_when_old_probes_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": True,
                         "requested_text_scale": text_percent}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch.object(module, "settings_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_actions_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_scroll_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_entry_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_arrows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                    mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["failed", "passed", "passed"])
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_directory_entry_when_old_probes_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": True,
                         "requested_text_scale": text_percent}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch.object(module, "settings_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_actions_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_scroll_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_focus_probe_passed", return_value=True), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["failed", "passed", "passed"])
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_scan_focus_when_old_probes_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "desktop"
            binary.write_bytes(b"test fixture")
            digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

            def fake_run(binary, helper, output, requested, text_percent=100):
                output.mkdir()
                child = {"status": "passed", "binary_sha256": digest,
                         "exact_viewport_verified": True,
                         "scroll_focus_reachability_verified": True,
                         "captures": [{}] * 8, "text_scale_verified": True,
                         "requested_text_scale": text_percent}
                (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

            with mock.patch.object(module.platform, "system", return_value="Darwin"), \
                    mock.patch.object(module, "run_test", side_effect=fake_run), \
                    mock.patch.object(module, "settings_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_actions_probe_passed", return_value=True), \
                    mock.patch.object(module, "detail_scroll_probe_passed", return_value=True), \
                    mock.patch.object(module, "scan_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_focus_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_entry_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_arrows_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                    mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                    mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                    mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                    mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                    mock.patch("builtins.print"):
                with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                    module.run_matrix(binary, root / "helper", root / "output")
            result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
            self.assertEqual([item["status"] for item in result["sizes"]],
                             ["failed", "passed", "passed"])
            self.assertEqual(result["text_scale_200"]["status"], "failed")

    def test_macos_matrix_rejects_missing_aggregate_probe_at_either_scale(self):
        for missing_percent in (100, 200):
            with self.subTest(missing_percent=missing_percent), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                binary = root / "desktop"
                binary.write_bytes(b"test fixture")
                digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

                def fake_run(binary, helper, output, requested, text_percent=100):
                    output.mkdir()
                    child = {"status": "passed", "binary_sha256": digest,
                             "exact_viewport_verified": True,
                             "scroll_focus_reachability_verified": True,
                             "captures": [{}] * 8, "text_scale_verified": True,
                             "requested_text_scale": text_percent}
                    (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

                old = ("settings_probe_passed", "detail_actions_probe_passed",
                       "detail_scroll_probe_passed", "scan_probe_passed", "scan_focus_probe_passed",
                       "overview_probe_passed", "overview_focus_probe_passed",
                       "directory_entry_probe_passed", "directory_rows_probe_passed",
                       "directory_arrows_probe_passed", "directory_navigation_probe_passed")
                with mock.patch.multiple(module, **{k: mock.Mock(return_value=True) for k in old}), \
                        mock.patch.object(module.platform, "system", return_value="Darwin"), \
                        mock.patch.object(module, "run_test", side_effect=fake_run), \
                        mock.patch.object(module, "aggregate_navigation_probe_passed",
                            side_effect=lambda child: child["requested_text_scale"] != missing_percent), \
                        mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                        mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                        mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                        mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                        mock.patch("builtins.print"):
                    with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                        module.run_matrix(binary, root / "helper", root / "output")
                result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
                self.assertEqual([item["status"] for item in result["sizes"]],
                                 ["failed" if missing_percent == 100 else "passed", "passed", "passed"])
                self.assertEqual(result["text_scale_200"]["status"],
                                 "failed" if missing_percent == 200 else "passed")

    def test_macos_matrix_rejects_missing_pagination_probe_at_either_scale(self):
        for missing_percent in (100, 200):
            with self.subTest(missing_percent=missing_percent), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                binary = root / "desktop"
                binary.write_bytes(b"test fixture")
                digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

                def fake_run(binary, helper, output, requested, text_percent=100):
                    output.mkdir()
                    child = {"status": "passed", "binary_sha256": digest,
                             "exact_viewport_verified": True,
                             "scroll_focus_reachability_verified": True,
                             "captures": [{}] * 8, "text_scale_verified": True,
                             "requested_text_scale": text_percent}
                    (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

                old = ("settings_probe_passed", "detail_actions_probe_passed",
                       "detail_scroll_probe_passed", "scan_probe_passed", "scan_focus_probe_passed",
                       "overview_probe_passed", "overview_focus_probe_passed",
                       "directory_entry_probe_passed", "directory_rows_probe_passed",
                       "directory_arrows_probe_passed", "directory_navigation_probe_passed")
                with mock.patch.multiple(module, **{k: mock.Mock(return_value=True) for k in old}), \
                        mock.patch.object(module.platform, "system", return_value="Darwin"), \
                        mock.patch.object(module, "run_test", side_effect=fake_run), \
                        mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                        mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                        mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                        mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                        mock.patch.object(module, "directory_pagination_probe_passed",
                            side_effect=lambda child: child["requested_text_scale"] != missing_percent), \
                        mock.patch("builtins.print"):
                    with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                        module.run_matrix(binary, root / "helper", root / "output")
                result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
                self.assertEqual([item["status"] for item in result["sizes"]],
                                 ["failed" if missing_percent == 100 else "passed", "passed", "passed"])
                self.assertEqual(result["text_scale_200"]["status"],
                                 "failed" if missing_percent == 200 else "passed")

    def test_directory_pagination_receipt_rejects_wrong_focus_page_and_clipping(self):
        from macos_directory_pagination import SEQUENCE
        for percent in (100, 200):
            steps = []
            for key, page, ident in SEQUENCE:
                slot = int(ident.rsplit("-", 1)[1]) if ident.startswith("usage-row-") else 0
                height = 48 * percent // 100
                state = dict(
                    window=[0, 0, 980, 640], outer=[100, 100, 800, 500],
                    inner=[110, 140, 780, 266], page=page,
                    rows=[[110, 140 + (i-slot)*height, 780, height] for i in range(20)],
                    labels=[[f"small-{page*20+i:03}；文件"] for i in range(20)],
                    selection=["键盘未选择"], header=[110, 110, 780, 30],
                    pagination={
                        "usage-prev": dict(bounds=[110, 425, 100, 30*percent//100], enabled=page > 0),
                        "usage-next": dict(bounds=[700, 425, 100, 30*percent//100], enabled=True),
                    })
                steps.append(dict(key=key, page=page, id=ident, focused=ident,
                                  candidates=[ident], state=state))
            child = dict(requested_text_scale=percent, directory_rows_reachability={"pid": 42},
                         directory_pagination_reachability=dict(status="passed", pid=42,
                             text_scale_percent=percent, steps=steps))
            self.assertTrue(module.directory_pagination_probe_passed(child))
            next_index = next(i for i, step in enumerate(steps) if step["id"] == "usage-next")
            for defect in ("focus", "clip", "disabled", "page", "missing"):
                with self.subTest(percent=percent, defect=defect):
                    bad = copy.deepcopy(child)
                    items = bad["directory_pagination_reachability"]["steps"]
                    step = items[next_index]
                    if defect == "focus":
                        step["focused"] = "usage-prev"
                    elif defect == "clip":
                        step["state"]["pagination"]["usage-next"]["bounds"][1] = 640
                    elif defect == "disabled":
                        step["state"]["pagination"]["usage-next"]["enabled"] = False
                    elif defect == "page":
                        step["state"]["page"] = 1
                    else:
                        items.pop(next_index)
                    self.assertFalse(module.directory_pagination_probe_passed(bad))

    def test_macos_matrix_rejects_missing_overview_lower_probe_at_either_scale(self):
        for missing_percent in (100, 200):
            with self.subTest(missing_percent=missing_percent), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                binary = root / "desktop"
                binary.write_bytes(b"test fixture")
                digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

                def fake_run(binary, helper, output, requested, text_percent=100):
                    output.mkdir()
                    child = {"status": "passed", "binary_sha256": digest,
                             "exact_viewport_verified": True,
                             "scroll_focus_reachability_verified": True,
                             "captures": [{}] * 8, "text_scale_verified": True,
                             "requested_text_scale": text_percent}
                    (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

                old = ("settings_probe_passed", "detail_actions_probe_passed",
                       "detail_scroll_probe_passed", "scan_probe_passed", "scan_focus_probe_passed",
                       "overview_probe_passed", "overview_focus_probe_passed",
                       "directory_entry_probe_passed", "directory_rows_probe_passed",
                       "directory_arrows_probe_passed", "directory_navigation_probe_passed")
                with mock.patch.multiple(module, **{k: mock.Mock(return_value=True) for k in old}), \
                        mock.patch.object(module.platform, "system", return_value="Darwin"), \
                        mock.patch.object(module, "run_test", side_effect=fake_run), \
                        mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                        mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                        mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                        mock.patch.object(module, "findings_rows_probe_passed", return_value=True), \
                        mock.patch.object(module, "overview_lower_probe_passed",
                            side_effect=lambda child: child["requested_text_scale"] != missing_percent), \
                        mock.patch("builtins.print"):
                    with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                        module.run_matrix(binary, root / "helper", root / "output")
                result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
                self.assertEqual([item["status"] for item in result["sizes"]],
                                 ["failed" if missing_percent == 100 else "passed", "passed", "passed"])
                self.assertEqual(result["text_scale_200"]["status"],
                                 "failed" if missing_percent == 200 else "passed")

    def test_macos_matrix_rejects_missing_findings_rows_probe_at_either_scale(self):
        for missing_percent in (100, 200):
            with self.subTest(missing_percent=missing_percent), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                binary = root / "desktop"
                binary.write_bytes(b"test fixture")
                digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()

                def fake_run(binary, helper, output, requested, text_percent=100):
                    output.mkdir()
                    child = {"status": "passed", "binary_sha256": digest,
                             "exact_viewport_verified": True,
                             "scroll_focus_reachability_verified": True,
                             "captures": [{}] * 8, "text_scale_verified": True,
                             "requested_text_scale": text_percent}
                    (output / "receipt.json").write_text(json.dumps(child), encoding="utf-8")

                old = ("settings_probe_passed", "detail_actions_probe_passed",
                       "detail_scroll_probe_passed", "scan_probe_passed", "scan_focus_probe_passed",
                       "overview_probe_passed", "overview_focus_probe_passed",
                       "directory_entry_probe_passed", "directory_rows_probe_passed",
                       "directory_arrows_probe_passed", "directory_navigation_probe_passed")
                with mock.patch.multiple(module, **{k: mock.Mock(return_value=True) for k in old}), \
                        mock.patch.object(module.platform, "system", return_value="Darwin"), \
                        mock.patch.object(module, "run_test", side_effect=fake_run), \
                        mock.patch.object(module, "aggregate_navigation_probe_passed", return_value=True), \
                        mock.patch.object(module, "usage_detail_probe_passed", return_value=True), \
                        mock.patch.object(module, "directory_pagination_probe_passed", return_value=True), \
                        mock.patch.object(module, "overview_lower_probe_passed", return_value=True), \
                        mock.patch.object(module, "findings_rows_probe_passed",
                            side_effect=lambda child: child["requested_text_scale"] != missing_percent), \
                        mock.patch("builtins.print"):
                    with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                        module.run_matrix(binary, root / "helper", root / "output")
                result = json.loads((root / "output" / "matrix.json").read_text(encoding="utf-8"))
                self.assertEqual([item["status"] for item in result["sizes"]],
                                 ["failed" if missing_percent == 100 else "passed", "passed", "passed"])
                self.assertEqual(result["text_scale_200"]["status"],
                                 "failed" if missing_percent == 200 else "passed")

    def test_overview_lower_sequence_skips_disabled_volume_buttons(self):
        from macos_overview_lower import sequence, COPY, CYCLE, REFRESH, ALL
        rows = ["overview-finding-7", "overview-finding-2"]
        for cycle in (False, True):
            for refresh in (False, True):
                controls = {CYCLE: {"enabled": cycle}, REFRESH: {"enabled": refresh}}
                volume = [ident for ident in (CYCLE, REFRESH) if controls[ident]["enabled"]]
                forward = volume + [ALL] + rows
                self.assertEqual(sequence(rows, controls),
                    [("seed", COPY)] + [("tab", ident) for ident in forward]
                    + [("shift-tab", ident) for ident in reversed(forward[:-1])]
                    + [("shift-tab", COPY)]
                    + [("tab", ident) for ident in volume + [ALL, rows[0]]])

    def test_overview_lower_receipt_rejects_wrong_focus_clipping_or_identity(self):
        from macos_overview_lower import sequence, COPY, CYCLE, REFRESH, ALL, SHEET
        rows = ["overview-finding-7", "overview-finding-2"]
        for percent in (100, 200):
            steps = []
            for key, ident in sequence(rows, {CYCLE: {"enabled": False}, REFRESH: {"enabled": False}}):
                controls = {
                    COPY: dict(bounds=[110, 100, 560, 30*percent//100], enabled=True, labels=["copy"], role="AXButton"),
                    CYCLE: dict(bounds=[110, 180, 80, 40*percent//100], enabled=False, labels=["cycle"], role="AXButton"),
                    REFRESH: dict(bounds=[210, 180, 80, 40*percent//100], enabled=False, labels=["refresh"], role="AXButton"),
                    ALL: dict(bounds=[110, 270, 100, 24*percent//100], enabled=True, labels=["all"], role="AXLink"),
                    rows[0]: dict(bounds=[110, 360, 560, 70*percent//100], enabled=True, labels=["/fixture/project/target"], role="AXButton"),
                    rows[1]: dict(bounds=[110, 680, 560, 70*percent//100], enabled=True, labels=["/fixture/project/z-secondary/target"], role="AXButton"),
                }
                shift = 250 if ident == rows[1] else 0
                for control in controls.values():
                    control["bounds"][1] -= shift
                state = dict(window=[0, 0, 980, 640], viewport=[100, 90, 800, 500],
                             rows=rows, controls=controls)
                steps.append(dict(key=key, id=ident, state=state, focused=ident, candidates=[ident]))
            # Row zero stays visible after the second-row forward reveal and reverse Tab.
            restored = copy.deepcopy(steps[-1])
            restored["key"] = "escape"
            child = dict(requested_text_scale=percent, aggregate_navigation_reachability={"pid": 42},
                         overview_lower_reachability=dict(status="passed", pid=42, text_scale_percent=percent,
                             steps=steps, restored=restored,
                             sheet=dict(open_key="enter", id=SHEET, close_key="escape")))
            link_source = copy.deepcopy(next(s for s in steps if s["key"] == "shift-tab" and s["id"] == ALL))
            destination = dict(pid=42, coordinate_space="macOS AX screen points",
                               window_bounds=link_source["state"]["window"],
                               window_state=dict(pid=42, frontmost_pid=42, application_active=True,
                                                 window_focused=True),
                               nodes=[dict(id="findings-list", labels=["发现项列表"])])
            for row in rows:
                index = row.rsplit("-", 1)[1]
                destination["nodes"].extend([
                    dict(id="finding-detail-" + index, enabled=True, role="AXButton",
                         labels=link_source["state"]["controls"][row]["labels"]),
                    dict(id="finding-preview-" + index, enabled=True, labels=["加入预览"]),
                ])
            child["overview_lower_reachability"]["link_navigation"] = dict(
                source=link_source, key="enter", destination=destination)
            self.assertTrue(module.overview_lower_probe_passed(child))
            for flaw in ("focus", "clip", "label", "missing", "restore", "sheet", "pid", "role", "disabled",
                         "link_missing", "link_key", "link_focus", "link_pid", "link_page",
                         "link_path", "link_selection", "link_member"):
                bad = copy.deepcopy(child)
                p = bad["overview_lower_reachability"]
                target = p["steps"][-1]
                if flaw == "focus":
                    target["focused"] = ALL
                elif flaw == "clip":
                    target["state"]["controls"][rows[0]]["bounds"][1] = 700
                elif flaw == "label":
                    target["state"]["controls"][rows[0]]["labels"] = ["other"]
                elif flaw == "missing":
                    p["steps"].pop()
                elif flaw == "restore":
                    p["restored"]["id"] = rows[1]
                elif flaw == "sheet":
                    p["sheet"]["close_key"] = "invoke"
                elif flaw == "role":
                    target["state"]["controls"][ALL]["role"] = "AXButton"
                elif flaw == "disabled":
                    target["state"]["controls"][CYCLE]["enabled"] = True
                elif flaw == "link_missing":
                    del p["link_navigation"]
                elif flaw == "link_key":
                    p["link_navigation"]["key"] = "invoke"
                elif flaw == "link_focus":
                    p["link_navigation"]["source"]["focused"] = rows[0]
                elif flaw == "link_pid":
                    p["link_navigation"]["destination"]["window_state"]["frontmost_pid"] = 99
                elif flaw == "link_page":
                    p["link_navigation"]["destination"]["nodes"].append(dict(id=ALL))
                elif flaw == "link_path":
                    p["link_navigation"]["destination"]["nodes"][1]["labels"] = ["wrong/path"]
                elif flaw == "link_selection":
                    p["link_navigation"]["destination"]["nodes"][2]["labels"] = ["移出预览"]
                elif flaw == "link_member":
                    p["link_navigation"]["destination"]["nodes"].pop(3)
                else:
                    p["pid"] = 99
                with self.subTest(percent=percent, flaw=flaw):
                    self.assertFalse(module.overview_lower_probe_passed(bad))

    def test_enabled_volume_receipt_requires_real_key_state_and_identity(self):
        from macos_volume_keyboard import (SEQUENCE, CYCLE, REFRESH, A, BEFORE,
                                          volume_keyboard_passed)
        for percent in (100, 200):
            controls = {ident: dict(bounds=[120 + i * 90, 450, 40 * percent // 100,
                                          40 * percent // 100], enabled=True, role="AXButton")
                        for i, ident in enumerate((CYCLE, REFRESH))}
            initial = dict(pid=42, native=dict(pid=42, frontmost_pid=42,
                                              application_active=True, window_focused=True),
                           coordinate_space="macOS AX screen points",
                           window=[0, 0, 980, 640], viewport=[100, 90, 800, 530],
                           controls=controls, name=[A], snapshot=[BEFORE], root=["/fixture"],
                           scan=["重新只读扫描"],
                           findings={"overview-finding-1": ["/fixture/project/target"],
                                     "overview-finding-0": ["/fixture/project/z-secondary/target"]})
            steps = []
            for key, ident, name, snapshot in SEQUENCE:
                state = copy.deepcopy(initial)
                state.update(name=[name], snapshot=[snapshot], focused=ident, candidates=[ident])
                steps.append(dict(key=key, id=ident, state=state))
            child = dict(status="passed", binary_sha256="digest", requested_text_scale=percent,
                         fixture_unchanged=True, exact_viewport_verified=True,
                         volume_keyboard=dict(status="passed", pid=42, text_scale_percent=percent,
                                              initial=initial, steps=steps))
            self.assertTrue(volume_keyboard_passed(child, "digest", percent))
            for flaw in ("key", "focus", "clip", "disabled", "pid", "root", "findings", "volume",
                         "refresh", "missing", "manifest", "foreground"):
                bad = copy.deepcopy(child)
                p = bad["volume_keyboard"]
                s = p["steps"][5]
                if flaw == "key":
                    s["key"] = "invoke"
                elif flaw == "focus":
                    s["state"]["focused"] = CYCLE
                elif flaw == "clip":
                    s["state"]["controls"][REFRESH]["bounds"][1] = 800
                elif flaw == "disabled":
                    s["state"]["controls"][REFRESH]["enabled"] = False
                elif flaw == "pid":
                    s["state"]["pid"] = 99
                elif flaw == "foreground":
                    s["state"]["native"]["frontmost_pid"] = 99
                elif flaw == "root":
                    s["state"]["root"] = ["wrong"]
                elif flaw == "findings":
                    s["state"]["findings"] = {}
                elif flaw == "volume":
                    s["state"]["name"] = [A]
                elif flaw == "refresh":
                    s["state"]["snapshot"] = [BEFORE]
                elif flaw == "missing":
                    p["steps"].pop()
                else:
                    bad["fixture_unchanged"] = False
                with self.subTest(percent=percent, flaw=flaw):
                    self.assertFalse(volume_keyboard_passed(bad, "digest", percent))

    def test_enabled_volume_matrix_preserves_failure_at_each_scale(self):
        for missing_percent in (100, 200):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                def fake_run(binary, helper, output, requested, percent, volume_keyboard_only=False):
                    self.assertTrue(volume_keyboard_only)
                    output.mkdir()
                    (output / "receipt.json").write_text(json.dumps({"percent": percent}))
                with mock.patch.object(module, "run_test", side_effect=fake_run), \
                        mock.patch.object(module, "volume_keyboard_passed",
                            side_effect=lambda child, digest, percent: child["percent"] != missing_percent):
                    result = module.run_volume_keyboard_matrix(root / "binary", root / "helper",
                                                               root, "digest")
                self.assertEqual([r["status"] for r in result],
                                 ["failed" if p == missing_percent else "passed" for p in (100, 200)])

    def test_passed_baseline_cannot_mask_failed_enabled_volume_case(self):
        for missing_percent in (100, 200):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                binary = root / "binary"
                binary.write_bytes(b"fixture")
                digest = module.hashlib.sha256(binary.read_bytes()).hexdigest()
                def fake_run(binary, helper, output, requested, text_percent=100):
                    output.mkdir()
                    child = dict(status="passed", binary_sha256=digest,
                                 exact_viewport_verified=True,
                                 scroll_focus_reachability_verified=True,
                                 captures=[{}] * 8, text_scale_verified=True,
                                 requested_text_scale=text_percent)
                    (output / "receipt.json").write_text(json.dumps(child))
                predicates = ("settings_probe_passed", "detail_actions_probe_passed",
                              "detail_scroll_probe_passed", "scan_probe_passed",
                              "scan_focus_probe_passed", "overview_probe_passed",
                              "overview_focus_probe_passed", "directory_entry_probe_passed",
                              "directory_rows_probe_passed", "directory_arrows_probe_passed",
                              "directory_pagination_probe_passed", "directory_navigation_probe_passed",
                              "aggregate_navigation_probe_passed", "usage_detail_probe_passed",
                              "overview_lower_probe_passed", "findings_rows_probe_passed")
                result = [dict(text_scale_percent=p,
                               status="failed" if p == missing_percent else "passed")
                          for p in (100, 200)]
                with mock.patch.multiple(module, **{k: mock.Mock(return_value=True) for k in predicates}), \
                        mock.patch.object(module.platform, "system", return_value="Darwin"), \
                        mock.patch.object(module, "run_test", side_effect=fake_run), \
                        mock.patch.object(module, "run_volume_keyboard_matrix", return_value=result), \
                        mock.patch("builtins.print"):
                    with self.assertRaisesRegex(RuntimeError, "Native three-size matrix failed"):
                        module.run_matrix(binary, root / "helper", root / "output")
                matrix = json.loads((root / "output" / "matrix.json").read_text())
                self.assertEqual(matrix["status"], "failed")
                self.assertEqual(matrix["volume_keyboard"], result)
                self.assertTrue(all(s["status"] == "passed" for s in matrix["sizes"]))
                self.assertEqual(matrix["text_scale_200"]["status"], "passed")

    def test_findings_rows_receipt_requires_bidirectional_complete_actions(self):
        from macos_findings_rows import action_ids, sequence, findings_rows_probe_passed
        primary, secondary = "finding-detail-7", "finding-detail-2"
        ids = action_ids(primary, secondary)
        for percent in (100, 200):
            steps = []
            for key, ident in sequence(primary, secondary):
                controls = {}
                for i, action in enumerate(ids):
                    labels = (["/fixture/project/target"] if i == 0 else
                              ["/fixture/project/z-secondary/target"] if i == 3 else
                              ["加入预览"] if i in (2, 5) else ["复制完整路径"])
                    y = 140 if i < 3 else 700
                    if ident in ids[3:]:
                        y -= 400
                    controls[action] = dict(bounds=[120 + (i % 3) * 100, y, 90,
                                                    40 * percent // 100],
                                            labels=labels, enabled=True, role="AXButton")
                state = dict(pid=42, native=dict(pid=42, frontmost_pid=42,
                                                application_active=True, window_focused=True),
                             coordinate_space="macOS AX screen points", window=[0, 0, 980, 640],
                             viewport=[100, 100, 800, 500], controls=controls,
                             focused=ident, candidates=[ident])
                steps.append(dict(key=key, id=ident, state=state))
            child = dict(requested_text_scale=percent, overview_lower_reachability=dict(pid=42),
                         findings_rows_reachability=dict(status="passed", pid=42,
                             text_scale_percent=percent, primary=primary, secondary=secondary,
                             steps=steps))
            self.assertTrue(findings_rows_probe_passed(child))
            for flaw in ("key", "focus", "clip", "owner", "label", "selection", "missing", "viewport"):
                bad = copy.deepcopy(child)
                p = bad["findings_rows_reachability"]
                step = p["steps"][3]
                state = step["state"]
                if flaw == "key":
                    step["key"] = "seed"
                elif flaw == "focus":
                    state["focused"] = ids[0]
                elif flaw == "clip":
                    state["controls"][ids[3]]["bounds"][1] = 800
                elif flaw == "owner":
                    state["native"]["frontmost_pid"] = 99
                elif flaw == "label":
                    state["controls"][ids[3]]["labels"] = ["wrong"]
                elif flaw == "selection":
                    state["controls"][ids[5]]["labels"] = ["移出预览"]
                elif flaw == "missing":
                    p["steps"].pop()
                else:
                    state["viewport"][3] -= 10
                self.assertFalse(findings_rows_probe_passed(bad), flaw)

    def test_findings_header_receipt_requires_real_bidirectional_focus(self):
        from macos_findings_header import HEADER_IDS, findings_header_probe_passed, sequence

        primary = "finding-detail-7"
        expected = sequence(primary)
        steps = []
        labels = {ident: (["搜索输入"] if ident == "findings-search" else [ident])
                  for ident in HEADER_IDS}
        labels[primary] = ["查看详情：/fixture/project/target"]
        for index, (key, ident) in enumerate(expected):
            controls = {}
            for offset, control in enumerate(HEADER_IDS + [primary]):
                role = "AXTextField" if control == "findings-search" else "AXButton"
                bounds = [120 + (offset % 4) * 150, 120 + (index % 2) * 20, 120, 40]
                if control == primary:
                    bounds = [120, 450, 180, 40]
                controls[control] = dict(bounds=bounds, labels=labels[control],
                                         enabled=True, role=role)
            state = dict(pid=42, native=dict(pid=42, frontmost_pid=42,
                            application_active=True, window_focused=True),
                         window=[0, 0, 980, 640], header=[100, 100, 800, 500],
                         list_viewport=[100, 100, 800, 500], controls=controls,
                         focused=ident, candidates=[ident])
            steps.append(dict(key=key, id=ident, state=state))
        child = dict(requested_text_scale=200,
                     overview_lower_reachability=dict(pid=42),
                     findings_header_reachability=dict(status="passed", pid=42,
                         text_scale_percent=200, primary=primary, steps=steps))
        self.assertTrue(findings_header_probe_passed(child))
        for flaw in ("key", "focus", "role", "missing", "owner"):
            bad = copy.deepcopy(child)
            probe = bad["findings_header_reachability"]
            step = probe["steps"][2]
            if flaw == "key":
                step["key"] = "tab"
            elif flaw == "focus":
                step["state"]["focused"] = HEADER_IDS[0]
            elif flaw == "role":
                step["state"]["controls"][step["id"]]["role"] = "AXStaticText"
            elif flaw == "missing":
                probe["steps"].pop()
            else:
                step["state"]["native"]["frontmost_pid"] = 99
            self.assertFalse(findings_header_probe_passed(bad), flaw)

    def test_findings_header_dynamic_receipt_cannot_omit_active_controls(self):
        from macos_findings_header import HEADER_IDS, findings_header_probe_passed, sequence

        primary = "finding-detail-7"
        header_ids = HEADER_IDS[:-1]  # disabled pagination is legitimately absent
        discovery = [dict(id=ident, enabled=ident in header_ids,
                          bounds=[120, 120, 120, 40]) for ident in HEADER_IDS]

        def receipt(ids, observed):
            controls = {
                ident: dict(bounds=[120, 120, 120, 40], labels=[ident],
                            enabled=True, role=("AXTextField" if ident == "findings-search"
                                                else "AXButton"))
                for ident in ids + [primary]
            }
            steps = []
            for key, ident in sequence(primary, ids):
                state = dict(pid=42, native=dict(pid=42, frontmost_pid=42,
                                application_active=True, window_focused=True),
                             window=[0, 0, 980, 640], header=[100, 100, 800, 500],
                             list_viewport=[100, 100, 800, 500],
                             controls=copy.deepcopy(controls), active_ids=ids.copy(),
                             focused=ident, candidates=[ident])
                steps.append(dict(key=key, id=ident, state=state))
            return dict(requested_text_scale=100,
                        overview_lower_reachability=dict(pid=42),
                        findings_header_reachability=dict(status="passed", pid=42,
                            text_scale_percent=100, primary=primary, steps=steps,
                            header_ids=ids, header_discovery=observed))

        self.assertTrue(findings_header_probe_passed(receipt(header_ids, discovery)))
        for ids in ([], header_ids[1:], header_ids[:-1], list(reversed(header_ids)),
                    header_ids + [header_ids[-1]]):
            self.assertFalse(findings_header_probe_passed(receipt(ids, discovery)), ids)
        malformed = copy.deepcopy(discovery)
        malformed.pop()
        self.assertFalse(findings_header_probe_passed(receipt(header_ids, malformed)))
        malformed = copy.deepcopy(discovery)
        malformed[0]["enabled"] = None
        self.assertFalse(findings_header_probe_passed(receipt(header_ids, malformed)))
        missing = receipt(header_ids, discovery)
        del missing["findings_header_reachability"]["header_discovery"]
        self.assertFalse(findings_header_probe_passed(missing))
        mismatched = receipt(header_ids, discovery)
        mismatched["findings_header_reachability"]["steps"][0]["state"]["active_ids"] = []
        self.assertFalse(findings_header_probe_passed(mismatched))

    def test_manifest_detects_modified_file_and_created_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "marker").write_bytes(b"original")
            before = module.manifest(root)
            (root / "marker").write_bytes(b"changed")
            self.assertNotEqual(module.manifest(root), before)
            (root / "marker").write_bytes(b"original")
            self.assertEqual(module.manifest(root), before)
            (root / "unexpected").mkdir()
            self.assertNotEqual(module.manifest(root), before)

if __name__ == "__main__":
    unittest.main()
