"""Fail closed unless the exact main commit has passed both macOS gates."""
import argparse
import json
import os
import pathlib
import re
import subprocess
import tomllib

def api(path):
    return json.loads(subprocess.check_output(["gh", "api", path], text=True))

def require(condition, message):
    if not condition:
        raise SystemExit(message)

def require_current_main(prefix, sha):
    require(api(f"{prefix}/git/ref/heads/main")["object"]["sha"] == sha, "main moved")

def main(mode="manual"):
    version = os.environ["VERSION"]
    sha = os.environ["GITHUB_SHA"]
    repo = os.environ["GITHUB_REPOSITORY"]
    prefix = f"repos/{repo}"
    require(os.environ["GITHUB_REF"] == "refs/heads/main", "release must run on main")
    require(re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version), "invalid version")
    if mode == "current-main":
        # Usable after the Tag exists: this intentionally does not recheck
        # version availability, which would reject our own newly created Tag.
        require_current_main(prefix, sha)
        return
    workspace = tomllib.loads(pathlib.Path("Cargo.toml").read_text())["workspace"]
    require(workspace["package"]["version"] == version, "workspace version mismatch")
    lock = tomllib.loads(pathlib.Path("Cargo.lock").read_text())["package"]
    for member in workspace["members"]:
        package = tomllib.loads(pathlib.Path(member, "Cargo.toml").read_text())["package"]
        declared = package["version"]
        require(declared == version or declared == {"workspace": True}, "member version mismatch")
        require(any(p["name"] == package["name"] and p["version"] == version and "source" not in p for p in lock), "lock mismatch")
    require(re.search(r"^## " + re.escape(version) + r"(?:\s|$)", pathlib.Path("CHANGELOG.md").read_text(), re.M), "missing prepared changelog heading")
    require_current_main(prefix, sha)
    # Paginated listing fails on API errors; no 404/network ambiguity.
    refs = subprocess.check_output(["gh", "api", "--paginate", f"{prefix}/tags?per_page=100", "--jq", ".[].name"], text=True).splitlines()
    releases = subprocess.check_output(["gh", "api", "--paginate", f"{prefix}/releases?per_page=100", "--jq", ".[].tag_name"], text=True).splitlines()
    require(f"v{version}" not in refs + releases, "version already allocated")
    require_current_main(prefix, sha)
    if mode == "preflight":
        return
    if mode == "same-run":
        require(os.environ.get("NATIVE_ACCEPTED_SHA") == sha, "native acceptance SHA missing or mismatched")
        require(os.environ.get("CLEANUP_ACCEPTED_SHA") == sha, "cleanup acceptance SHA missing or mismatched")
        return
    require(mode == "manual", "unknown acceptance mode")
    for workflow, job in [
        ("p1-s4-native-acceptance.yml", "macOS native build and regression"),
        ("p4-b1-cleanup-contract.yml", "P4-B1 portable contract (macos-15)"),
    ]:
        runs = api(f"{prefix}/actions/workflows/{workflow}/runs?head_sha={sha}&event=workflow_dispatch&per_page=100")["workflow_runs"]
        require(bool(runs), f"missing exact-SHA manual CI: {workflow}")
        run = max(runs, key=lambda r: r["id"])
        require(run["head_sha"] == sha and run["status"] == "completed" and run["conclusion"] == "success", f"CI not successful: {workflow}")
        jobs = api(f"{prefix}/actions/runs/{run['id']}/jobs?filter=latest&per_page=100")["jobs"]
        matches = [j for j in jobs if j["name"] == job]
        require(len(matches) == 1 and matches[0]["status"] == "completed" and matches[0]["conclusion"] == "success", f"required job not successful: {job}")
        print(f"Verified {workflow}: {run['id']} / {matches[0]['id']}")

if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=("manual", "preflight", "same-run", "current-main"), default="manual")
    main(parser.parse_args().mode)
