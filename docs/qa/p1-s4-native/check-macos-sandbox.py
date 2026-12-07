#!/usr/bin/env python3
"""Sign an isolated QA probe with the exact production read-only entitlements.

CI runs only the no-grant OS denial test. --interactive adds real NSOpenPanel
cancel/select, 100 production worker cycles, fresh-process restore, active-scan
revocation and a final fresh-process empty catalog check. Use a disposable macOS
test account; no provisioning profile, production catalog or user files.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import shutil
import subprocess
import tempfile
import uuid

EXPECTED = {
    "com.apple.security.app-sandbox": True,
    "com.apple.security.files.user-selected.read-only": True,
    "com.apple.security.files.bookmarks.app-scope": True,
}
MARKERS = {"selected": b"1234567", "outside": b"outside-marker"}


def require(condition, message):
    if not condition:
        raise RuntimeError(str(message))


def run(args, timeout=120):
    return subprocess.run([str(a) for a in args], check=True, capture_output=True,
                          timeout=timeout)


def signature(path, expected):
    run(["codesign", "--verify", "--strict", path])
    result = run(["codesign", "-d", "--entitlements", ":-", path])
    data = result.stdout
    if expected:
        actual = plistlib.loads(data)
        require(actual == expected and all(type(v) is bool for v in actual.values()),
                "unexpected signed entitlements")
    else:
        require(not data.strip() or plistlib.loads(data) == {}, "control has entitlements")


def integrity(root):
    for name, expected in MARKERS.items():
        directory = root / name
        require((directory / "marker.bin").read_bytes() == expected, "marker changed")
        require(set(p.name for p in directory.iterdir()) == {"marker.bin"},
                "unexpected fixture mutation")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--interactive", action="store_true")
    args = parser.parse_args()
    require(platform.system() == "Darwin" and os.geteuid() != 0,
            "requires native non-root macOS")
    binary = args.probe.resolve(strict=True)
    entitlements = Path(__file__).resolve().parents[3] / "packaging/macos/entitlements/mas.plist"
    require(plistlib.loads(entitlements.read_bytes()) == EXPECTED,
            "production entitlement template changed")
    # The fixture must not be in the sandbox's container, /tmp or a statically
    # readable system directory. A preflight control proves ordinary OS access.
    root = Path(tempfile.mkdtemp(prefix="diskloom-sandbox-qa-", dir=Path.home())).resolve()
    bundle = "com.diskloom.qa.sandbox." + uuid.uuid4().hex
    evidence = {"status": "incomplete", "platform": platform.platform(),
                "bundle": bundle, "signature": "ad-hoc local QA only",
                "source_binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                "entitlements": EXPECTED, "interactive_requested": args.interactive,
                "modes": {}}
    args.output.parent.mkdir(parents=True, exist_ok=True)

    def save():
        args.output.write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8")

    try:
        for name, marker in MARKERS.items():
            (root / name).mkdir()
            (root / name / "marker.bin").write_bytes(marker)
        control = root / "control"
        shutil.copy2(binary, control)
        run(["codesign", "--force", "--sign", "-", control])
        signature(control, {})
        app = root / "DiskloomSandboxQA.app"
        executable = app / "Contents/MacOS/DiskloomSandboxQA"
        executable.parent.mkdir(parents=True)
        shutil.copy2(binary, executable)
        (app / "Contents/Info.plist").write_bytes(plistlib.dumps({
            "CFBundleIdentifier": bundle, "CFBundleName": "DiskloomSandboxQA",
            "CFBundleExecutable": "DiskloomSandboxQA", "CFBundlePackageType": "APPL",
            "CFBundleVersion": "1", "CFBundleShortVersionString": "1.0",
            "LSMinimumSystemVersion": "14.0",
        }))
        run(["codesign", "--force", "--sign", "-", "--entitlements", entitlements, app])
        signature(app, EXPECTED)
        signature(executable, EXPECTED)
        evidence["signed_binary_sha256"] = hashlib.sha256(executable.read_bytes()).hexdigest()
        save()

        def mode(name, program=executable, timeout=120):
            if name == "cancel":
                print("Cancel the real macOS directory selection panel.", flush=True)
            elif name == "select":
                print(f"Explicitly select this generated fixture directory: {root / 'selected'}",
                      flush=True)
            # Do not inject a bookmark, open a path on behalf of the panel,
            # change accessibility/TCC permissions, or automate consent.
            try:
                result = run([program, name, root, bundle], timeout=timeout)
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as exc:
                def decode(data):
                    return (data or b"").decode("utf-8", errors="replace")
                evidence["modes"][name] = {"status": "failed", "stdout": decode(exc.stdout),
                                          "stderr": decode(exc.stderr), "error": str(exc)}
                save()
                raise
            stdout = result.stdout.decode("utf-8")
            stderr = result.stderr.decode("utf-8", errors="replace")
            entry = {"status": "failed", "stdout": stdout, "stderr": stderr}
            evidence["modes"][name] = entry
            try:
                require(stdout.splitlines().count(f"P1_S4_SANDBOX_OK {name}") == 1,
                        f"missing successful mode receipt: {name}")
                integrity(root)
                if name == "deny":
                    require(sum(line.startswith("denied ") for line in stdout.splitlines()) == 4,
                            "expected four independent no-grant OS denials")
                if name == "select":
                    require("cycles=100" in stdout.splitlines(), "missing 100-cycle evidence")
                if name == "restore":
                    require("cycles=1" in stdout.splitlines(), "missing fresh-process restoration")
                entry["status"] = "passed"
            except Exception as exc:
                entry["error"] = str(exc)
                raise
            finally:
                save()

        mode("control", control)
        mode("deny")
        if args.interactive:
            mode("cancel", timeout=180)
            mode("select", timeout=300)
            mode("restore")
            mode("revoke")
            mode("empty")
        evidence["status"] = "passed"
        evidence["scope"] = "interactive lifecycle" if args.interactive else "no-grant denial only"
        save()
        print(json.dumps(evidence, indent=2))
    except Exception:
        evidence["status"] = "failed"
        save()
        raise
    finally:
        # Only our freshly generated fixture/app bundle. Do not delete or
        # mutate any app container or any existing user directory.
        shutil.rmtree(root)


if __name__ == "__main__":
    main()
