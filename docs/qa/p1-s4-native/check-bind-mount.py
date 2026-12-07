#!/usr/bin/env python3
"""Exercise actual same-device mount boundaries inside a private user/mount namespace.

The scanner receives no capabilities. The namespace exists only for this test;
all mount sources and targets are newly created fixtures owned by the caller.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

DROP = ["setpriv", "--bounding-set=-all", "--inh-caps=-all",
        "--ambient-caps=-all", "--no-new-privs"]


def run(args):
    return subprocess.run(args, check=True, text=True, capture_output=True, timeout=45).stdout


def probe(binary, mode, root):
    output = run(DROP + [str(binary), mode, str(root)])
    scan = next(line.split("\t") for line in output.splitlines() if line.startswith("scan\t"))
    result = {"mode": mode, "entries": int(scan[2]), "findings": int(scan[3]),
              "candidate_bytes": int(scan[4]), "scan_complete": scan[5] == "true",
              "warnings": int(scan[6])}
    if mode == "tree":
        tree = next(line.split("\t") for line in output.splitlines() if line.startswith("tree\t"))
        result.update(nodes=int(tree[1]), measured_bytes=int(tree[3]), tree_complete=tree[4] == "true")
    return result


def inside(binary, original_namespace):
    current = os.readlink("/proc/self/ns/mnt")
    if current == original_namespace:
        raise RuntimeError("Refusing mount outside the isolated namespace")
    caps = run(DROP + ["sh", "-c", "grep '^CapEff:' /proc/self/status"])
    assert int(caps.split()[1], 16) == 0
    # Never remove a fixture with a mount still attached.
    root = Path(tempfile.mkdtemp(prefix="diskloom-mount-qa-")).resolve()
    mounted = []
    try:
        selected = root / "selected"
        selected.mkdir()
        (selected / "local").write_bytes(b"1234567")
        source = root / "external-dir"
        source.mkdir()
        (source / "artifact").write_bytes(b"x" * 13)
        file_source = root / "external-file"
        file_source.write_bytes(b"x" * 19)
        dir_mount = selected / ".cache"
        dir_mount.mkdir()
        file_mount = selected / "bind file"
        file_mount.touch()
        for src, dst in [(source, dir_mount), (file_source, file_mount)]:
            run(["mount", "--bind", str(src), str(dst)])
            mounted.append(dst)
        devices = {p.name: p.stat().st_dev for p in (selected, source, file_source, dir_mount, file_mount)}
        assert len(set(devices.values())) == 1, devices
        assert source.stat().st_ino == dir_mount.stat().st_ino
        assert file_source.stat().st_ino == file_mount.stat().st_ino
        legacy = probe(binary, "legacy", selected)
        tree = probe(binary, "tree", selected)
        for key in ("entries", "findings", "candidate_bytes", "scan_complete", "warnings"):
            assert legacy[key] == tree[key], (key, legacy, tree)
        assert legacy["scan_complete"] and legacy["warnings"] == 0
        assert legacy["findings"] == 1 and legacy["candidate_bytes"] == 13, legacy
        assert tree["nodes"] == 4 and tree["measured_bytes"] == 7 and not tree["tree_complete"], tree
        # A mount selected as the root is a legitimate new scan scope.
        mounted_root = probe(binary, "tree", dir_mount)
        assert mounted_root["tree_complete"] and mounted_root["measured_bytes"] == 13, mounted_root
        result = {"namespace_isolated": True, "scanner_cap_eff": caps.split()[1],
                  "same_device": True, "devices": devices, "legacy": legacy,
                  "tree": tree, "explicit_mount_root": mounted_root}
    finally:
        unmounted = True
        for path in reversed(mounted):
            if subprocess.run(["umount", str(path)]).returncode:
                unmounted = False
        if not unmounted:
            raise RuntimeError(f"Fixture retained because unmount failed: {root}")
        import shutil
        shutil.rmtree(root)
    print(json.dumps(result, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--inside-namespace")
    args = parser.parse_args()
    binary = args.probe.resolve(strict=True)
    if args.inside_namespace:
        inside(binary, args.inside_namespace)
        return
    original = os.readlink("/proc/self/ns/mnt")
    # Namespace root is mapped to the existing caller UID; no sudo or host root.
    output = run(["unshare", "--user", "--map-root-user", "--mount", "--propagation", "private",
                  sys.executable, str(Path(__file__).resolve()), "--probe", str(binary),
                  "--output", str(args.output.resolve()), "--inside-namespace", original])
    result = json.loads(output)
    assert result["namespace_isolated"] and result["same_device"]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(output, end="")


if __name__ == "__main__":
    main()
