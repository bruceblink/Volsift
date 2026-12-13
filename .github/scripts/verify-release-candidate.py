"""Promote only the immutable DMG from a successful candidate run.

A repository maintainer's real-Mac report is an explicit attestation, not
an automated proof that Gatekeeper approved an unnotarized app.
"""
import hashlib
import json
import os
import pathlib
import re
import subprocess

REQUIRED_JOBS = {
    "gate-tests", "intent", "candidate",
    "native / macOS native build and regression",
    "cleanup / P4-B1 portable contract (macos-15)",
}

def require(condition, message):
    if not condition:
        raise SystemExit(message)

def api(path):
    return json.loads(subprocess.check_output(["gh", "api", path], text=True))

def require_current_main(root, sha):
    require(api(root + "/git/ref/heads/main")["object"]["sha"] == sha, "main moved")

def receipt_fields(body):
    fields = {}
    for line in body.splitlines():
        match = re.fullmatch(r"([a-z_0-9]+): (.+)", line.strip())
        if match:
            key, value = match.groups()
            require(key not in fields, "duplicate receipt field: " + key)
            fields[key] = value
    return fields

def validate_receipt(comment, url, run_id, sha):
    require(comment.get("html_url", "").lower() == url.lower(), "receipt URL mismatch")
    require(comment.get("author_association") in {"OWNER", "MEMBER", "COLLABORATOR"},
            "receipt must be written by a repository maintainer")
    fields = receipt_fields(comment["body"])
    for key, expected in {"candidate_run_id": run_id, "source_sha": sha,
                          "download_quarantine": "present", "codesign": "passed",
                          "read_only_scan": "passed"}.items():
        require(fields.get(key) == expected, "missing or mismatched receipt field: " + key)
    require(re.fullmatch(r"[0-9a-f]{64}", fields.get("dmg_sha256", "")), "invalid tested DMG SHA-256")
    version = fields.get("macos_version", "")
    require(re.fullmatch(r"[0-9]+\.[0-9]+(?:\.[0-9]+)?", version) and int(version.split(".")[0]) >= 14,
            "missing actual supported macOS version")
    require(fields.get("architecture") in {"arm64", "x86_64"}, "missing tested architecture")
    require(fields.get("launch_result") in {"finder-open-and-reopen", "finder-approved-and-reopen"},
            "actual Finder first launch and relaunch must pass")
    return fields

def verify_candidate(run, workflow, jobs, artifacts, repo, sha):
    require(run.get("workflow_id") == workflow["id"], "wrong candidate workflow")
    require(run.get("head_sha") == sha and run.get("head_branch") == "main",
            "candidate is not current exact main")
    require(run.get("head_repository", {}).get("full_name", "").lower() == repo.lower(),
            "candidate must belong to this repository")
    require(run.get("event") in {"push", "workflow_dispatch"}, "candidate must not be a PR run")
    require(run.get("status") == "completed" and run.get("conclusion") == "success",
            "candidate run did not succeed")
    require(jobs.get("total_count") == len(jobs["jobs"]), "incomplete job listing")
    for name in REQUIRED_JOBS:
        matches = [job for job in jobs["jobs"] if job["name"] == name]
        require(len(matches) == 1 and matches[0]["status"] == "completed"
                and matches[0]["conclusion"] == "success", "missing successful candidate job: " + name)
    publishes = [job for job in jobs["jobs"] if job["name"] == "publish"]
    require(len(publishes) == 1 and publishes[0]["status"] == "completed"
            and publishes[0]["conclusion"] == "skipped", "source run must be candidate-only")
    require(artifacts.get("total_count") == len(artifacts["artifacts"]), "incomplete artifact listing")
    matches = [a for a in artifacts["artifacts"] if a["name"] == "development-release"]
    require(len(matches) == 1 and matches[0].get("expired") is False,
            "unique unexpired candidate artifact required")
    return matches[0]["id"]

def check_download(directory, fields, version):
    image = directory / ("Volsift-" + version + "-macos-" + fields["architecture"] + ".dmg")
    require(image.is_file(), "tested architecture does not match candidate")
    with image.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    require(digest == fields["dmg_sha256"], "downloaded DMG differs from tested DMG")

def main():
    repo = os.environ["GITHUB_REPOSITORY"]
    sha = os.environ["GITHUB_SHA"]
    version = os.environ["VERSION"]
    run_id = os.environ.get("CANDIDATE_RUN_ID", "")
    url = os.environ.get("TEST_RECEIPT_URL", "")
    require(re.fullmatch(r"[1-9][0-9]*", run_id), "candidate run ID required")
    match = re.fullmatch(r"https://github\.com/" + re.escape(repo)
                         + r"/(?:issues|pull)/[1-9][0-9]*#issuecomment-([1-9][0-9]*)", url, re.I)
    require(match, "same-repository issue or PR receipt comment required")
    root = "repos/" + repo
    require_current_main(root, sha)
    receipt_path = root + "/issues/comments/" + match.group(1)
    fields = validate_receipt(api(receipt_path), url, run_id, sha)
    def inspect():
        return verify_candidate(
            api(root + "/actions/runs/" + run_id),
            api(root + "/actions/workflows/release.yml"),
            api(root + "/actions/runs/" + run_id + "/jobs?filter=latest&per_page=100"),
            api(root + "/actions/runs/" + run_id + "/artifacts?per_page=100"),
            repo, sha)
    artifact_id = inspect()
    dest = pathlib.Path("dist")
    require(not dest.exists(), "download directory must not exist")
    subprocess.run(["gh", "run", "download", run_id, "--name", "development-release",
                    "--dir", str(dest)], check=True)
    subprocess.run(["bash", ".github/scripts/verify-development-assets.sh", str(dest)], check=True)
    check_download(dest, fields, version)
    require(inspect() == artifact_id, "candidate artifact changed during download")
    require(validate_receipt(api(receipt_path), url, run_id, sha) == fields,
            "real-Mac receipt changed during download")
    require_current_main(root, sha)
    report = (
        "Candidate run: https://github.com/" + repo + "/actions/runs/" + run_id + "\n"
        "Candidate artifact ID: " + str(artifact_id) + "\n"
        "Actual Mac test receipt: " + url + "\n"
        "Tested macOS: " + fields["macos_version"] + " (" + fields["architecture"] + ")\n"
        "Launch result: " + fields["launch_result"] + "\n"
        "Tested DMG SHA-256: " + fields["dmg_sha256"] + "\n"
        "Maintainer-reported first launch; not Apple notarization or universal Gatekeeper approval.\n"
    )
    pathlib.Path("launch-receipt.txt").write_text(report)
    print(report)

if __name__ == "__main__":
    main()
