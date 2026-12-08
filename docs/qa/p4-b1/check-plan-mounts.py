#!/usr/bin/env python3
"""Real mount-boundary acceptance for the read-only P4-B1 plan preflight.

Linux: owned same-device directory and file bind mounts, private user/mount
namespace, capability-free probe. macOS: owned, different-device read-only
HFS+ image. No sudo, permission grant, production cleanup or user data.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import select
import shutil
import subprocess
import sys
import tempfile

DROP = ["setpriv", "--bounding-set=-all", "--inh-caps=-all",
        "--ambient-caps=-all", "--no-new-privs"]
NAMESPACE = ["unshare", "--user", "--map-root-user", "--mount",
             "--propagation", "private"]


def require(condition, detail):
    if not condition:
        raise RuntimeError(str(detail))


def run(args, timeout=120):
    return subprocess.run(args, check=True, capture_output=True,
                          timeout=timeout).stdout


def mount_id(path):
    value = run(["findmnt", "--noheadings", "--raw", "--output", "ID",
                 "--target", str(path)]).decode("ascii").strip()
    require(value.isdecimal(), ("invalid mount identity", value))
    return int(value)


def check_ready(record, linux):
    require(record["stage"] == "ready" and record["revision"] == 1
            and record["selected"] == 1 and record["entries"] == 3
            and record["logical_bytes"] == 9, record)
    if linux:
        require(isinstance(record["cap_eff"], str)
                and int(record["cap_eff"], 16) == 0, record)
    else:
        require(record["cap_eff"] is None, record)


def check_result(record, expected):
    require(record["stage"] == "checked", record)
    require(record["fresh"] == {"status": expected}
            and record["revalidate"] == {"status": expected}, record)


def start_probe(binary, source, quarantine, linux):
    args = (DROP if linux else []) + [str(binary), str(source), str(quarantine)]
    process = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE)
    try:
        require(select.select([process.stdout], [], [], 30)[0],
                "timed out preparing real fixture plan")
        ready = json.loads(process.stdout.readline())
        check_ready(ready, linux)
        return process, ready
    except BaseException:
        stop_probe(process)
        raise


def stop_probe(process):
    if process.poll() is None:
        process.kill()
    process.communicate(timeout=10)


def finish_probe(process, expected):
    out, err = process.communicate(b"check\n", timeout=30)
    require(process.returncode == 0, err.decode("utf-8", errors="replace"))
    record = json.loads(out)
    check_result(record, expected)
    return record


def fixture(root):
    source = root / "selected"
    candidate = source / "project" / "target"
    nested = candidate / "nested"
    nested.mkdir(parents=True)
    (candidate.parent / "Cargo.toml").write_bytes(b"[package]\nname='fixture'\n")
    (nested / "artifact").write_bytes(b"alpha")
    (candidate / "bind-file").write_bytes(b"beta")
    (source / "sentinel").write_bytes(b"protected")
    quarantine = root / "quarantine"
    quarantine.mkdir()
    external = root / "external-dir"
    external.mkdir()
    (external / "artifact").write_bytes(b"gamma")
    external_file = root / "external-file"
    external_file.write_bytes(b"zeta")
    return source, candidate, quarantine, external, external_file


def verify_fixture(source, candidate, quarantine, external, external_file):
    require((source / "sentinel").read_bytes() == b"protected"
            and (candidate / "nested" / "artifact").read_bytes() == b"alpha"
            and (candidate / "bind-file").read_bytes() == b"beta"
            and (external / "artifact").read_bytes() == b"gamma"
            and external_file.read_bytes() == b"zeta"
            and not any(quarantine.iterdir()), "fixture changed")


def linux_case(binary, kind):
    root = Path(tempfile.mkdtemp(prefix="diskloom-plan-bind-")).resolve()
    source, candidate, quarantine, external, external_file = fixture(root)
    src, dst = ((external, candidate / "nested") if kind == "directory"
                else (external_file, candidate / "bind-file"))
    original_mount = mount_id(dst)
    original_stat = dst.stat()
    process = None
    attached = False
    mount_attempted = False
    try:
        process, ready = start_probe(binary, source, quarantine, True)
        baseline = finish_probe(process, "accepted")
        process, held_ready = start_probe(binary, source, quarantine, True)
        mount_attempted = True
        run(["mount", "--bind", str(src), str(dst)])
        attached = True
        mounted_id = mount_id(dst)
        mounted_stat = dst.stat()
        require(mounted_id != original_mount
                and mounted_stat.st_dev == original_stat.st_dev == src.stat().st_dev
                and mounted_stat.st_ino == src.stat().st_ino,
                "not a real same-device bind alias")
        rejected = finish_probe(process, "mount_boundary")
        result = {"kind": kind, "baseline": baseline, "baseline_ready": ready,
                  "held_ready": held_ready, "original_mount": original_mount,
                  "mounted_id": mounted_id, "device": mounted_stat.st_dev,
                  "original_inode": original_stat.st_ino,
                  "mounted_inode": mounted_stat.st_ino,
                  "alias_inode": src.stat().st_ino, "rejected": rejected}
    finally:
        if process is not None and process.poll() is None:
            stop_probe(process)
        if attached:
            run(["umount", str(dst)])
        # On ambiguous mount/umount state retain the fixture; never traverse
        # or remove a directory whose mount identity was not restored.
        require(mount_id(dst) == original_mount
                and dst.stat().st_dev == original_stat.st_dev
                and dst.stat().st_ino == original_stat.st_ino,
                f"Mount state uncertain; retained owned fixture: {root}")
        if mount_attempted and not attached:
            raise RuntimeError(f"Mount attempt unverified; retained owned fixture: {root}")
        verify_fixture(source, candidate, quarantine, external, external_file)
        shutil.rmtree(root)
    result["unmounted"] = True
    result["fixture_unchanged"] = True
    return result


def macos_case(binary):
    require(os.geteuid() != 0, "macOS probe requires a native non-root user")
    root = Path(tempfile.mkdtemp(prefix="diskloom-plan-image-")).resolve()
    source, candidate, quarantine, external, external_file = fixture(root)
    dst = candidate / "nested"
    image = root / "fixture.dmg"
    original_stat = dst.stat()
    process = None
    attached = False
    attach_attempted = False
    try:
        run(["hdiutil", "create", "-srcfolder", str(external), "-fs", "HFS+",
             "-format", "UDRO", "-volname", "Diskloom-P4-QA", str(image)])
        process, ready = start_probe(binary, source, quarantine, False)
        baseline = finish_probe(process, "accepted")
        process, held_ready = start_probe(binary, source, quarantine, False)
        attach_attempted = True
        info = plistlib.loads(run(["hdiutil", "attach", "-readonly", "-nobrowse",
                                   "-noautoopen", "-mountpoint", str(dst),
                                   "-plist", str(image)]))
        volumes = [e for e in info["system-entities"] if "mount-point" in e]
        require(len(volumes) == 1 and Path(volumes[0]["mount-point"]).resolve() == dst,
                "image attached at an unexpected path")
        attached = True
        mounted_stat = dst.stat()
        require(os.path.ismount(dst) and mounted_stat.st_dev != original_stat.st_dev
                and os.statvfs(dst).f_flag & os.ST_RDONLY
                and (dst / "artifact").read_bytes() == b"gamma",
                "not the expected real read-only different-device image")
        rejected = finish_probe(process, "mount_boundary")
        result = {"kind": "read_only_image", "baseline": baseline,
                  "baseline_ready": ready, "held_ready": held_ready,
                  "original_device": original_stat.st_dev,
                  "mounted_device": mounted_stat.st_dev, "read_only": True,
                  "rejected": rejected}
    finally:
        if process is not None and process.poll() is None:
            stop_probe(process)
        if attached:
            run(["hdiutil", "detach", str(dst)])
        elif attach_attempted:
            raise RuntimeError(f"Attach unverified; retained owned fixture: {root}")
        require(not os.path.ismount(dst)
                and dst.stat().st_dev == original_stat.st_dev
                and dst.stat().st_ino == original_stat.st_ino,
                f"Mount state uncertain; retained owned fixture: {root}")
        verify_fixture(source, candidate, quarantine, external, external_file)
        shutil.rmtree(root)
    result["unmounted"] = True
    result["fixture_unchanged"] = True
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--inside-namespace")
    args = parser.parse_args()
    binary = args.probe.resolve(strict=True)
    if platform.system() == "Linux":
        if args.inside_namespace:
            mapping = Path("/proc/self/uid_map").read_text().split()
            require(os.geteuid() == 0 and len(mapping) == 3
                    and mapping[0] == "0" and int(mapping[1]) != 0
                    and mapping[2] == "1",
                    "refusing mount without a single non-root UID mapping")
            require(os.readlink("/proc/self/ns/mnt") != args.inside_namespace,
                    "refusing mount outside the private namespace")
            result = {"status": "passed", "namespace_isolated": True,
                      "cases": [linux_case(binary, kind) for kind in ("directory", "file")]}
            print(json.dumps(result))
            return
        require(os.geteuid() != 0, "run from an unprivileged host user")
        original = os.readlink("/proc/self/ns/mnt")
        # A denied user namespace is an actual failure, never silently a pass.
        out = run(NAMESPACE + [sys.executable, str(Path(__file__).resolve()),
                  "--probe", str(binary), "--output", str(args.output.resolve()),
                  "--inside-namespace", original], timeout=180)
        result = json.loads(out)
        require(result["namespace_isolated"] and result["status"] == "passed", result)
    elif platform.system() == "Darwin":
        require(not args.inside_namespace, "invalid macOS namespace argument")
        result = {"status": "passed", "uid": os.geteuid(), "cases": [macos_case(binary)]}
    else:
        raise RuntimeError("requires Linux or native macOS")
    result["platform"] = platform.platform()
    result["probe_sha256"] = hashlib.sha256(binary.read_bytes()).hexdigest()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
