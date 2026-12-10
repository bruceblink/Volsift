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
