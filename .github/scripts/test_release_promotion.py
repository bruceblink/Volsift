import hashlib
import os
import importlib.util
import pathlib
import tempfile
import unittest
from copy import deepcopy
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("promotion", pathlib.Path(__file__).with_name("verify-release-candidate.py"))
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)

class PromotionTests(unittest.TestCase):
    def setUp(self):
        self.sha = "a" * 40
        self.repo = "owner/Volsift"
        self.url = "https://github.com/owner/Volsift/pull/72#issuecomment-1"
        self.fields = {"candidate_run_id":"42", "source_sha":self.sha,
                       "dmg_sha256":hashlib.sha256(b"accepted").hexdigest(),
                       "macos_version":"15.8.3", "architecture":"arm64",
                       "download_quarantine":"present", "codesign":"passed",
                       "launch_result":"finder-approved-and-reopen", "read_only_scan":"passed"}
        self.run = {"workflow_id":10, "head_sha":self.sha, "head_branch":"main",
                    "head_repository":{"full_name":self.repo}, "event":"push",
                    "status":"completed", "conclusion":"success"}
        items = [{"name":name,"status":"completed","conclusion":"success"} for name in gate.REQUIRED_JOBS]
        items.append({"name":"publish","status":"completed","conclusion":"skipped"})
        self.jobs = {"total_count":len(items),"jobs":items}
        self.artifacts = {"total_count":1,"artifacts":[{"id":7,"name":"development-release","expired":False}]}

    def receipt(self, association="OWNER", duplicate=False):
        body = "\n".join(k+": "+v for k,v in self.fields.items())
        if duplicate:
            body += "\nsource_sha: " + self.sha
        return gate.validate_receipt({"html_url":self.url,"author_association":association,
                                      "body":body}, self.url, "42", self.sha)

    def candidate(self):
        return gate.verify_candidate(self.run,{"id":10},self.jobs,self.artifacts,self.repo,self.sha)

    def test_success(self):
        self.assertEqual(self.receipt(), self.fields)
        self.assertEqual(self.candidate(), 7)
        with tempfile.TemporaryDirectory() as d:
            path=pathlib.Path(d)
            (path/"Volsift-0.1.1-macos-arm64.dmg").write_bytes(b"accepted")
            gate.check_download(path,self.fields,"0.1.1")

    def test_unknown_tester(self):
        with self.assertRaises(SystemExit): self.receipt("NONE")

    def test_duplicate_receipt(self):
        with self.assertRaises(SystemExit): self.receipt(duplicate=True)

    def test_wrong_receipt_sha(self):
        self.fields["source_sha"]="old"
        with self.assertRaises(SystemExit): self.receipt()

    def test_missing_launch(self):
        self.fields["launch_result"]="untested"
        with self.assertRaises(SystemExit): self.receipt()

    def test_no_quarantine(self):
        self.fields["download_quarantine"]="absent"
        with self.assertRaises(SystemExit): self.receipt()

    def test_bad_dmg_hash(self):
        self.fields["dmg_sha256"]="bad"
        with self.assertRaises(SystemExit): self.receipt()

    def test_wrong_workflow(self):
        self.run["workflow_id"]=11
        with self.assertRaises(SystemExit): self.candidate()

    def test_pr_run(self):
        self.run["event"]="pull_request"
        with self.assertRaises(SystemExit): self.candidate()

    def test_old_source(self):
        self.run["head_sha"]="old"
        with self.assertRaises(SystemExit): self.candidate()

    def test_wrong_repo(self):
        self.run["head_repository"]["full_name"]="other/Volsift"
        with self.assertRaises(SystemExit): self.candidate()

    def test_failed_candidate(self):
        self.run["conclusion"]="failure"
        with self.assertRaises(SystemExit): self.candidate()

    def test_failed_required_job(self):
        for job in self.jobs["jobs"]:
            if job["name"]=="candidate": job["conclusion"]="failure"
        with self.assertRaises(SystemExit): self.candidate()

    def test_published_source_run(self):
        self.jobs["jobs"][-1]["conclusion"]="success"
        with self.assertRaises(SystemExit): self.candidate()

    def test_expired_artifact(self):
        self.artifacts["artifacts"][0]["expired"]=True
        with self.assertRaises(SystemExit): self.candidate()

    def test_duplicate_artifact(self):
        self.artifacts["artifacts"].append(deepcopy(self.artifacts["artifacts"][0]))
        self.artifacts["total_count"]=2
        with self.assertRaises(SystemExit): self.candidate()

    def test_changed_dmg(self):
        with tempfile.TemporaryDirectory() as d:
            path=pathlib.Path(d)
            (path/"Volsift-0.1.1-macos-arm64.dmg").write_bytes(b"changed")
            with self.assertRaises(SystemExit): gate.check_download(path,self.fields,"0.1.1")

    def test_main_moved_during_candidate_download(self):
        self.assert_promotion_stops_after_download(main_moved=True)

    def test_receipt_changed_during_candidate_download(self):
        self.assert_promotion_stops_after_download(main_moved=False)

    def assert_promotion_stops_after_download(self, main_moved):
        downloaded = False
        def api(path):
            if path.endswith("/git/ref/heads/main"):
                return {"object": {"sha": "new" if downloaded and main_moved else self.sha}}
            if "/issues/comments/" in path:
                fields = dict(self.fields)
                if downloaded and not main_moved:
                    fields["launch_result"] = "finder-open-and-reopen"
                return {"html_url": self.url, "author_association": "OWNER",
                        "body": "\n".join(k + ": " + v for k, v in fields.items())}
            if path.endswith("/actions/runs/42"):
                return self.run
            if path.endswith("/actions/workflows/release.yml"):
                return {"id": 10}
            if "/jobs?" in path:
                return self.jobs
            if "/artifacts?" in path:
                return self.artifacts
            raise AssertionError(path)
        def run(args, **kwargs):
            nonlocal downloaded
            if args[:3] == ["gh", "run", "download"]:
                dest = pathlib.Path(args[-1])
                dest.mkdir()
                (dest / "Volsift-0.1.1-macos-arm64.dmg").write_bytes(b"accepted")
                downloaded = True
        env = {"GITHUB_REPOSITORY": self.repo, "GITHUB_SHA": self.sha, "VERSION": "0.1.1",
               "CANDIDATE_RUN_ID": "42", "TEST_RECEIPT_URL": self.url}
        with tempfile.TemporaryDirectory() as d, patch.dict(os.environ, env, clear=True), \
                patch.object(gate, "api", side_effect=api), patch.object(gate.subprocess, "run", side_effect=run):
            previous = os.getcwd()
            try:
                os.chdir(d)
                reason = "main moved" if main_moved else "receipt changed"
                with self.assertRaisesRegex(SystemExit, reason):
                    gate.main()
                self.assertTrue(downloaded)
                self.assertFalse(pathlib.Path("launch-receipt.txt").exists())
            finally:
                os.chdir(previous)

    def test_wrong_architecture(self):
        with tempfile.TemporaryDirectory() as d:
            path=pathlib.Path(d)
            (path/"Volsift-0.1.1-macos-x86_64.dmg").write_bytes(b"accepted")
            with self.assertRaises(SystemExit): gate.check_download(path,self.fields,"0.1.1")

if __name__ == "__main__":
    unittest.main()
