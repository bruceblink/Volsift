#!/usr/bin/env python3
"""Portable tests of fixture integrity and accessibility node identity; no native UI claim."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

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
