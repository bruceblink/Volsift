"""Portable fixture/receipt validation tests, not a native picker test."""
import hashlib
import importlib.util
import json
import pathlib
import os
import subprocess
import tempfile
import unittest

path = pathlib.Path(__file__).with_name("check-native-cleanup-macos.py")
spec = importlib.util.spec_from_file_location("native_cleanup", path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

class ReceiptTests(unittest.TestCase):
    def test_quick_report_requires_positive_evidence_and_no_cleanup_controls(self):
        scope = {"id": "artifact-measure-scope", "enabled": True}
        for invalid in ([], [scope, scope], [dict(scope, enabled=False)],
                        [scope, {"id": "execute-cleanup"}], [scope, {"id": "cleanup-item-0"}],
                        [scope, {"id": "begin-cleanup-review"}]):
            with self.subTest(invalid=invalid), self.assertRaises(RuntimeError):
                module.require_summary_only(invalid)
        module.require_summary_only([scope])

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

class NativeFixtureGuardTests(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("VOLSIFT_NATIVE_PICKER_TEST_BINARY"),
                         "actual compiled Swift helper required")
    def test_native_posix_canonical_guard_accepts_only_fixture_directories(self):
        helper = pathlib.Path(os.environ["VOLSIFT_NATIVE_PICKER_TEST_BINARY"]).resolve(strict=True)
        with tempfile.TemporaryDirectory(prefix="volsift-picker-guard-") as directory:
            base = pathlib.Path(directory).resolve()
            root = base / "fixture"
            source = root / "source"
            outside = base / "fixture-other"
            source.mkdir(parents=True)
            outside.mkdir()
            artifact = source / "artifact"
            artifact.write_bytes(b"fixture")
            alias = root / "alias"
            alias.symlink_to(outside, target_is_directory=True)
            internal_alias = root / "internal-alias"
            internal_alias.symlink_to(source, target_is_directory=True)

            def validate(candidate, expected, parent=root):
                result = subprocess.run(
                    [str(helper), "--validate-fixture-path", str(parent), str(candidate)],
                    capture_output=True, text=True, timeout=10)
                if expected:
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout.strip(), "validated")
                else:
                    self.assertNotEqual(result.returncode, 0, result.stdout)
                    self.assertNotIn("validated", result.stdout)

            validate(source, True)
            for invalid in (root, outside, artifact, alias, internal_alias,
                            root / "missing", str(source) + "/", str(source) + "/../source"):
                validate(invalid, False)
            # A root alias cannot silently move the trusted fixture boundary.
            root_alias = base / "fixture-root-alias"
            root_alias.symlink_to(root, target_is_directory=True)
            validate(source, False, parent=root_alias)


if __name__ == "__main__":
    unittest.main()
