#!/usr/bin/env python3
"""Portable tests of fixture integrity and accessibility node identity; no native UI claim."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("native_a11y", Path(__file__).with_name("check-native-window-a11y.py"))
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

class HarnessTests(unittest.TestCase):
    def test_unique_node_identity(self):
        node = {"id": "scan-phase", "labels": ["complete"]}
        self.assertEqual(module.identified([node], "scan-phase"), node)
        self.assertIsNone(module.identified([node], "unknown"))
        with self.assertRaises(RuntimeError):
            module.identified([node, node], "scan-phase")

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
