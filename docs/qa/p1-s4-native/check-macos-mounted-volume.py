#!/usr/bin/env python3
"""Verify a real different-device macOS mount using an owned read-only disk image.

No sudo, user files, cleanup executor, or sandbox entitlement changes.
This is a scanner integration test, not signed App Sandbox acceptance.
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

SCAN_KEYS = ("entries", "findings", "candidate_bytes", "scan_complete", "warnings")


def require(condition, message):
    if not condition:
        raise RuntimeError(str(message))


def run(args, timeout=120):
    return subprocess.run(args, check=True, capture_output=True, timeout=timeout).stdout


def parse_probe(output, mode):
    lines = output.decode("utf-8").splitlines()
    scan = [line.split("\t") for line in lines if line.startswith("scan\t")]
    require(len(scan) == 1 and len(scan[0]) == 10, "invalid scan record")
    s = scan[0]
    require(s[1] == mode and s[5] in ("true", "false"), "invalid scan mode/status")
    result = dict(mode=mode, entries=int(s[2]), findings=int(s[3]),
                  candidate_bytes=int(s[4]), scan_complete=s[5] == "true",
                  warnings=int(s[6]))
    records = [line.split("\t") for line in lines if line.startswith("tree\t")]
    if mode == "tree":
        require(len(records) == 1 and len(records[0]) == 5, "invalid tree record")
        ranks = [line.split("\t") for line in lines if line.startswith("rank\t")]
        require(len(ranks) == 1 and len(ranks[0]) == 4, "invalid ranking record")
        _, largest, omitted, boundary = ranks[0]
        require(largest.isdecimal() and omitted.isdecimal() and boundary in ("true", "false"),
                "invalid ranking fields")
        result.update(largest=int(largest), omitted=int(omitted), mount_boundary=boundary == "true")
        t = records[0]
        require(t[4] in ("true", "false"), "invalid tree status")
        result.update(nodes=int(t[1]), measured_bytes=int(t[3]), tree_complete=t[4] == "true")
    else:
        require(not records, "legacy probe unexpectedly published a tree")
    return result


def probe(binary, mode, root):
    output = subprocess.run([str(binary), mode, str(root)], check=True, capture_output=True,
                            timeout=120, env=dict(os.environ, VOLSIFT_MOUNT_RANKING="1"))
    return parse_probe(output.stdout, mode)


def check_results(legacy, tree, mounted_root):
    require(all(legacy[k] == tree[k] for k in SCAN_KEYS),
            ("legacy/tree candidate or completion regression", legacy, tree))
    require(legacy["scan_complete"] and legacy["warnings"] == 0, legacy)
    require(legacy["findings"] == 1 and legacy["candidate_bytes"] >= 13, legacy)
    require(tree["nodes"] == 3 and tree["measured_bytes"] == 7
            and not tree["tree_complete"], tree)
    require(tree["largest"] == 7 and tree["omitted"] == 0 and tree["mount_boundary"], tree)
    require(mounted_root["largest"] >= 13 and not mounted_root["mount_boundary"], mounted_root)
    # A real volume may contain additional filesystem-created metadata.
    # Its candidate length and explicit-root tree need not equal exactly 13.
    require(mounted_root["scan_complete"] and mounted_root["warnings"] == 0
            and mounted_root["tree_complete"] and mounted_root["nodes"] >= 2
            and mounted_root["measured_bytes"] >= 13, mounted_root)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    require(platform.system() == "Darwin" and os.geteuid() != 0,
            "requires a native, non-root macOS user")
    binary = args.probe.resolve(strict=True)
    root = Path(tempfile.mkdtemp(prefix="diskloom-macos-mount-qa-")).resolve()
    selected = root / "selected"
    selected.mkdir()
    local = selected / "local"
    local.write_bytes(b"1234567")
    mountpoint = selected / ".cache"
    mountpoint.mkdir()
    payload = root / "image-source"
    payload.mkdir()
    artifact = payload / "artifact"
    artifact.write_bytes(b"x" * 13)
    image = root / "fixture.dmg"
    original_device = selected.stat().st_dev
    attached = False
    attach_attempted = False
    result = None
    try:
        run(["hdiutil", "create", "-srcfolder", str(payload), "-fs", "HFS+",
             "-format", "UDRO", "-volname", "Diskloom-QA", str(image)])
        attach_attempted = True
        info = plistlib.loads(run(["hdiutil", "attach", "-readonly", "-nobrowse",
                                   "-noautoopen", "-mountpoint", str(mountpoint),
                                   "-plist", str(image)]))
        volumes = [e for e in info["system-entities"] if "mount-point" in e]
        require(len(volumes) == 1 and Path(volumes[0]["mount-point"]).resolve() == mountpoint,
                "image did not attach at the dedicated fixture mountpoint")
        attached = True
        mounted_device = mountpoint.stat().st_dev
        require(os.path.ismount(mountpoint) and mounted_device != original_device,
                "not an actual different-device mount")
        require(os.statvfs(mountpoint).f_flag & os.ST_RDONLY, "image is not read-only")
        require((mountpoint / "artifact").read_bytes() == artifact.read_bytes(),
                "mounted fixture contents differ from image source")
        legacy = probe(binary, "legacy", selected)
        tree = probe(binary, "tree", selected)
        mounted_root = probe(binary, "tree", mountpoint)
        check_results(legacy, tree, mounted_root)
        require(local.read_bytes() == b"1234567" and artifact.read_bytes() == b"x" * 13
                and (mountpoint / "artifact").read_bytes() == b"x" * 13,
                "fixture changed during read-only scans")
        result = {"platform": platform.platform(), "uid": os.geteuid(),
                  "image_filesystem": "HFS+", "read_only": True,
                  "different_device": True,
                  "selected_device": original_device, "mounted_device": mounted_device,
                  "probe_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                  "legacy": legacy, "tree": tree, "explicit_mount_root": mounted_root}
    finally:
        # On ambiguous attach failure retain the private directory rather than
        # traversing/removing a possibly mounted image. Never force-detach.
        if attached:
            try:
                run(["hdiutil", "detach", str(mountpoint)])
                require(not os.path.ismount(mountpoint)
                        and mountpoint.stat().st_dev == original_device,
                        "fixture mount remains attached")
            except Exception as exc:
                raise RuntimeError(f"Unmount failed; retained owned fixture: {root}") from exc
        elif attach_attempted:
            raise RuntimeError(f"Attach unverified; retained owned fixture: {root}")
        require(not os.path.ismount(mountpoint)
                and mountpoint.stat().st_dev == original_device,
                f"Unexpected mount; retained owned fixture: {root}")
        shutil.rmtree(root)
    result["detached"] = True
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
