#!/usr/bin/env python3
"""Portable checks of the macOS fixture probe parser and acceptance criteria."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "macos_mount", Path(__file__).with_name("check-macos-mounted-volume.py"))
mount = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mount)


class ProbeContract(unittest.TestCase):
    def test_real_probe_shape(self):
        legacy = mount.parse_probe(b"scan\tlegacy\t3\t1\t13\ttrue\t0\t15\t12\tnull\n", "legacy")
        tree = mount.parse_probe(
            b"scan\ttree\t3\t1\t13\ttrue\t0\t15\t12\tnull\ntree\t3\t512\t7\tfalse\nrank\t7\t0\ttrue\n", "tree")
        selected = mount.parse_probe(
            b"scan\ttree\t1\t0\t0\ttrue\t0\t15\t12\tnull\ntree\t2\t256\t13\ttrue\nrank\t13\t0\tfalse\n", "tree")
        mount.check_results(legacy, tree, selected)
        for invalid in [dict(tree, measured_bytes=20), dict(tree, tree_complete=True),
                        dict(tree, candidate_bytes=0), dict(tree, warnings=1),
                        dict(tree, largest=13), dict(tree, omitted=1),
                        dict(tree, mount_boundary=False)]:
            with self.assertRaises(RuntimeError):
                mount.check_results(legacy, invalid, selected)
        with self.assertRaises(RuntimeError):
            mount.check_results(legacy, tree, dict(selected, tree_complete=False))

    def test_reject_missing_duplicate_and_wrong_mode(self):
        scan = b"scan\tlegacy\t3\t1\t13\ttrue\t0\t15\t12\tnull\n"
        for data in [b"", scan + scan, scan.replace(b"true", b"maybe")]:
            with self.assertRaises(RuntimeError):
                mount.parse_probe(data, "legacy")
        with self.assertRaises(RuntimeError):
            mount.parse_probe(scan, "tree")
        with self.assertRaises(RuntimeError):
            mount.parse_probe(scan + b"tree\t3\t512\t7\tfalse\n", "legacy")


if __name__ == "__main__":
    unittest.main()
