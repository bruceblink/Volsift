import importlib.util
import os
import pathlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("release_check", pathlib.Path(__file__).with_name("release-check.py"))
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)

class ReleaseGateTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(temp.name)
        pathlib.Path("Cargo.toml").write_text('[workspace]\nmembers=["app"]\n[workspace.package]\nversion="0.1.0"\n')
        pathlib.Path("app").mkdir()
        pathlib.Path("app/Cargo.toml").write_text('[package]\nname="app"\nversion.workspace=true\n')
        pathlib.Path("Cargo.lock").write_text('[[package]]\nname="app"\nversion="0.1.0"\n')
        pathlib.Path("CHANGELOG.md").write_text("## 0.1.0\n")
        self.env = {"VERSION":"0.1.0","GITHUB_SHA":"abc","GITHUB_REPOSITORY":"owner/repo","GITHUB_REF":"refs/heads/main"}
        self.main_sha = "abc"
        self.run = {"id":2,"head_sha":"abc","status":"completed","conclusion":"success"}
        self.job = {"id":3,"status":"completed","conclusion":"success"}
        self.tags = self.releases = ""
        self.missing = self.older_success = False

    def api(self, path):
        if "/git/ref/" in path:
            return {"object":{"sha":self.main_sha}}
        if "/workflows/" in path:
            runs = [] if self.missing else [self.run]
            if self.older_success:
                runs.append(dict(self.run, id=1, conclusion="success"))
            return {"workflow_runs":runs}
        if "/jobs?" in path:
            return {"jobs":[dict(self.job, name=n) for n in ("macOS native build and regression","P4-B1 portable contract (macos-15)")]}
        raise AssertionError(path)

    def command(self, args, **kwargs):
        return self.tags if "/tags?" in args[3] else self.releases

    def execute(self, mode="manual"):
        with patch.dict(os.environ,self.env,clear=True), patch.object(gate,"api",side_effect=self.api), patch.object(subprocess,"check_output",side_effect=self.command):
            gate.main(mode)

    def reject(self):
        with self.assertRaises(SystemExit):
            self.execute()

    def test_success(self): self.execute()
    def test_same_run_success(self):
        self.env.update(NATIVE_ACCEPTED_SHA="abc", CLEANUP_ACCEPTED_SHA="abc")
        self.missing=True
        self.execute("same-run")
    def test_same_run_missing_proof(self):
        with self.assertRaises(SystemExit):
            self.execute("same-run")
    def test_same_run_wrong_cleanup_sha(self):
        self.env.update(NATIVE_ACCEPTED_SHA="abc", CLEANUP_ACCEPTED_SHA="old")
        with self.assertRaises(SystemExit):
            self.execute("same-run")
    def test_same_run_wrong_native_sha(self):
        self.env.update(NATIVE_ACCEPTED_SHA="old", CLEANUP_ACCEPTED_SHA="abc")
        with self.assertRaises(SystemExit):
            self.execute("same-run")
    def test_preflight_does_not_require_ci(self):
        self.missing=True
        self.execute("preflight")
    def test_current_main_allows_our_existing_tag(self):
        self.tags = "v0.1.0\n"
        self.execute("current-main")

    def test_current_main_rejects_change_after_preflight(self):
        self.execute("preflight")
        self.main_sha = "different"
        with self.assertRaisesRegex(SystemExit, "main moved"):
            self.execute("current-main")

    def test_preflight_rechecks_main_after_version_listing(self):
        with patch.dict(os.environ, self.env, clear=True), patch.object(
            gate, "api", side_effect=[{"object": {"sha": "abc"}}, {"object": {"sha": "different"}}]
        ), patch.object(subprocess, "check_output", side_effect=self.command):
            with self.assertRaisesRegex(SystemExit, "main moved"):
                gate.main("preflight")

    def test_wrong_branch(self):
        self.env["GITHUB_REF"]="refs/heads/other"
        self.reject()
    def test_main_moved(self):
        self.main_sha="different"
        self.reject()
    def test_bad_version(self):
        self.env["VERSION"]="01.1.0"
        self.reject()
    def test_missing_changelog(self):
        pathlib.Path("CHANGELOG.md").write_text("## Unreleased\n")
        self.reject()
    def test_lock_mismatch(self):
        pathlib.Path("Cargo.lock").write_text('[[package]]\nname="app"\nversion="0.2.0"\n')
        self.reject()
    def test_duplicate_tag(self):
        self.tags="v0.1.0\n"
        self.reject()
    def test_duplicate_release(self):
        self.releases="v0.1.0\n"
        self.reject()
    def test_missing_ci(self):
        self.missing=True
        self.reject()
    def test_wrong_sha(self):
        self.run["head_sha"]="different"
        self.reject()
    def test_latest_failure(self):
        self.run["conclusion"]="failure"
        self.older_success=True
        self.reject()
    def test_pending_ci(self):
        self.run["status"]="in_progress"
        self.reject()
    def test_skipped_job(self):
        self.job["conclusion"]="skipped"
        self.reject()
    def test_cancelled_job(self):
        self.job["conclusion"]="cancelled"
        self.reject()

if __name__ == "__main__":
    unittest.main()
