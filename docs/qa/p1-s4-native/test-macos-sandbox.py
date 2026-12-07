#!/usr/bin/env python3
"""Portable verification of signature/fixture predicates; not a native sandbox test."""
import importlib.util
from pathlib import Path
import plistlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "sandbox", Path(__file__).with_name("check-macos-sandbox.py"))
sandbox = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sandbox)


class SandboxPredicates(unittest.TestCase):
    def test_exact_entitlements_and_empty_control(self):
        def check(entitlements, expected):
            raw = b"" if entitlements is None else plistlib.dumps(entitlements)
            with patch.object(sandbox, "run", side_effect=[
                subprocess.CompletedProcess([], 0, b"", b""),
                subprocess.CompletedProcess([], 0, raw, b""),
            ]) as command:
                sandbox.signature(Path("/qa/probe"), expected)
                self.assertEqual(command.call_count, 2)

        check(None, {})
        check({}, {})
        check(sandbox.EXPECTED, sandbox.EXPECTED)
        for altered in [
            dict(sandbox.EXPECTED, extra=True),
            {k: 1 for k in sandbox.EXPECTED},
            {},
        ]:
            with self.assertRaises(RuntimeError):
                check(altered, sandbox.EXPECTED)
        with self.assertRaises(RuntimeError):
            check(sandbox.EXPECTED, {})

    def test_fixture_integrity_rejects_mutations(self):
        with tempfile.TemporaryDirectory(prefix="diskloom-sandbox-predicate-") as directory:
            root = Path(directory)
            for name, marker in sandbox.MARKERS.items():
                (root / name).mkdir()
                (root / name / "marker.bin").write_bytes(marker)
            sandbox.integrity(root)
            unexpected = root / "selected/write-probe"
            unexpected.touch()
            with self.assertRaises(RuntimeError):
                sandbox.integrity(root)
            unexpected.unlink()
            (root / "outside/marker.bin").write_bytes(b"wrong")
            with self.assertRaises(RuntimeError):
                sandbox.integrity(root)


if __name__ == "__main__":
    unittest.main()
