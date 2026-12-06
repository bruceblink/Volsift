#!/usr/bin/env python3
"""P1-S4 reproducible scan/layout probe. Creates only owned temporary fixtures."""
import argparse
import hashlib
import json
import math
import os
import pathlib
import platform
import random
import statistics
import subprocess
import tempfile
import time


def fixture(root, count):
    """Exactly count observed entries, including two directory entries."""
    assert count >= 100
    nested = max(10, count // 20)
    cache = root / ".cache"
    branch = root / "branch"
    cache.mkdir()
    branch.mkdir()
    flat = count - 2 - 2 * nested
    rng = random.Random(64319 + count)
    logical = 0
    for directory, n in [(root, flat), (cache, nested), (branch, nested)]:
        for i in range(n):
            weight = rng.randrange(1, 8193)
            if i == 0:
                weight = n * 8192
            # Sparse logical lengths; no file contents are read by the probe.
            path = directory / f"file-{i:07d}.bin"
            with path.open("xb") as stream:
                stream.truncate(weight)
            logical += weight
    return logical


def parse(output):
    result = {"layout_us": [], "browser_cold_us": [], "hot_ns": [],
              "expand_us": [], "collapse_us": []}
    for line in output.splitlines():
        fields = line.split("\t")
        kind = fields[0]
        if kind == "scan":
            _, mode, entries, findings, size, complete, warnings, elapsed, terminal, peak = fields
            result.update(mode=mode, entries=int(entries), findings=int(findings),
                          candidate_bytes=int(size), scan_complete=complete == "true",
                          warnings=int(warnings), scan_us=int(elapsed), terminal_us=int(terminal),
                          peak_scan_kib=None if peak == "null" else int(peak))
        elif kind == "tree":
            _, nodes, index_bytes, measured, complete = fields
            result.update(nodes=int(nodes), index_bytes=int(index_bytes),
                          measured_bytes=int(measured), tree_complete=complete == "true")
        elif kind == "layout":
            result["layout_us"].append(int(fields[2]))
            result.setdefault("sectors", []).append(int(fields[3]))
        elif kind in ("browser_cold", "expand", "collapse"):
            result[kind + "_us"].append(int(fields[2]))
        elif kind == "hot_ns":
            result["hot_ns"].append(int(fields[2]))
        elif kind in ("hot_changed", "end_peak_kib"):
            result[kind] = None if fields[1] == "null" else int(fields[1])
        else:
            raise ValueError("Unexpected probe output: " + line)
    assert result["warnings"] == 0
    if result["mode"] == "tree":
        assert len(result["layout_us"]) == 31 and len(result["hot_ns"]) == 1000
        assert max(result["sectors"]) <= 512
        assert result["nodes"] <= 200001
        assert result["index_bytes"] <= 128 * 1024 * 1024
    return result


def distribution(values):
    if not values:
        return None
    return dict(n=len(values), median=statistics.median(values),
                p95=sorted(values)[math.ceil(0.95 * len(values)) - 1],
                maximum=max(values))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--probe", required=True, type=pathlib.Path)
    p.add_argument("--baseline", type=pathlib.Path)
    p.add_argument("--size", type=int, choices=[10000, 100000, 200000], required=True)
    p.add_argument("--pairs", type=int, default=3)
    p.add_argument("--output", required=True, type=pathlib.Path)
    args = p.parse_args()
    assert 1 <= args.pairs <= 20
    variants = [("candidate", args.probe.resolve())]
    if args.baseline:
        variants.insert(0, ("baseline", args.baseline.resolve()))
    host = {"platform": platform.platform(), "logical_cpus": os.cpu_count()}
    for name in ("cpu.max", "memory.max"):
        path = pathlib.Path("/sys/fs/cgroup") / name
        if path.is_file():
            host[name] = path.read_text().strip()
    payload = {"size": args.size, "pairs": args.pairs, "host": host,
               "probes": {name: hashlib.sha256(path.read_bytes()).hexdigest()
                          for name, path in variants}, "runs": []}
    with tempfile.TemporaryDirectory(prefix="diskloom-p1-s4-") as temp:
        root = pathlib.Path(temp) / "fixture"
        root.mkdir()
        start = time.monotonic()
        payload["fixture_logical_bytes"] = fixture(root, args.size)
        payload["fixture_create_seconds"] = time.monotonic() - start
        # Alternate both mode order and implementation order; don't drop caches.
        for pair in range(args.pairs):
            order = variants if pair % 2 == 0 else list(reversed(variants))
            for name, probe in order:
                modes = ("legacy", "tree") if pair % 2 == 0 else ("tree", "legacy")
                pair_results = {}
                for mode in modes:
                    cp = subprocess.run([str(probe), mode, str(root)], check=True,
                                        capture_output=True, text=True, timeout=180)
                    record = parse(cp.stdout)
                    record.update(variant=name, pair=pair + 1)
                    payload["runs"].append(record)
                    pair_results[mode] = record
                    print(name, args.size, pair + 1, mode, record["scan_us"], flush=True)
                legacy, tree = pair_results["legacy"], pair_results["tree"]
                for field in ("entries", "findings", "candidate_bytes", "scan_complete", "warnings"):
                    assert legacy[field] == tree[field], (name, pair, field)
                assert tree["entries"] == args.size
                if args.size < 200000:
                    assert tree["tree_complete"]
                    assert tree["measured_bytes"] == payload["fixture_logical_bytes"]
                    assert tree["nodes"] == args.size + 1
                else:
                    # The existing scanner conservatively reports the exact budget boundary partial.
                    assert not tree["scan_complete"] and not tree["tree_complete"]
                    assert tree["measured_bytes"] <= payload["fixture_logical_bytes"]
    summary = {}
    for name, _ in variants:
        selected = [r for r in payload["runs"] if r["variant"] == name]
        legacy = [r for r in selected if r["mode"] == "legacy"]
        tree = [r for r in selected if r["mode"] == "tree"]
        item = {"legacy_scan_us": distribution([r["scan_us"] for r in legacy]),
                "tree_scan_us": distribution([r["scan_us"] for r in tree]),
                "legacy_peak_kib": distribution([r["peak_scan_kib"] for r in legacy if r["peak_scan_kib"] is not None]),
                "tree_peak_kib": distribution([r["peak_scan_kib"] for r in tree if r["peak_scan_kib"] is not None]),
                "tree_end_peak_kib": distribution([r["end_peak_kib"] for r in tree if r["end_peak_kib"] is not None]),
                "nodes": [r["nodes"] for r in tree], "index_bytes": [r["index_bytes"] for r in tree],
                "tree_complete": [r["tree_complete"] for r in tree]}
        for key in ("layout_us", "browser_cold_us", "hot_ns", "expand_us", "collapse_us"):
            item[key] = distribution([x for r in tree for x in r[key]])
        summary[name] = item
    payload["summary"] = summary
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(payload, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
