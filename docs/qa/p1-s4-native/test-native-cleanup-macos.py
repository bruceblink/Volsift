"""Portable fixture/receipt validation tests, not a native picker test."""
import hashlib
import importlib.util
import json
import pathlib
import tempfile
import unittest

path = pathlib.Path(__file__).with_name("check-native-cleanup-macos.py")
spec = importlib.util.spec_from_file_location("native_cleanup", path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

class ReceiptTests(unittest.TestCase):
    def test_exact_frame_and_fixture_file_digests(self):
        with tempfile.TemporaryDirectory(prefix="volsift-cleanup-qa-unit-") as directory:
            root = pathlib.Path(directory)
            target = root / "receipt"
            payload = json.dumps({"event": "fixture"}, separators=(",", ":")).encode()
            frame = hashlib.sha256(payload).hexdigest().encode() + b" " + payload + b"\n"
            target.write_bytes(frame)
            self.assertEqual(module.records(target), [{"event": "fixture"}])
            self.assertEqual(module.contents(root), {"receipt": hashlib.sha256(frame).hexdigest()})

    def test_empty_truncated_and_corrupt_receipts_rejected(self):
        with tempfile.TemporaryDirectory(prefix="volsift-cleanup-qa-unit-") as directory:
            path = pathlib.Path(directory) / "receipt"
            for invalid in (b"", b"truncated", b"0" * 64 + b" {}\n"):
                path.write_bytes(invalid)
                with self.assertRaises(RuntimeError):
                    module.records(path)

if __name__ == "__main__":
    unittest.main()
