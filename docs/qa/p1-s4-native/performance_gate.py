"""Pure P95 gate for native performance evidence.

The default hard limit is unchanged. Only the aggregate expansion action may
have an explicit hard-limit override and an independent warning-only target.
"""
import math


def validate_limits(default_hard, expand_hard, expand_target, expansion_samples):
    for value in (default_hard, expand_hard, expand_target):
        if value is not None and (not math.isfinite(value) or value <= 0):
            raise ValueError("P95 limits must be finite positive milliseconds")
    if (expand_hard is not None or expand_target is not None) and not expansion_samples:
        raise ValueError("Expansion limits require actual expansion samples")
    effective_expand = expand_hard if expand_hard is not None else default_hard
    if expand_target is not None and effective_expand is not None and expand_target > effective_expand:
        raise ValueError("Expansion target cannot exceed its hard limit")


def evaluate_p95(result, expected_counts, default_hard=None,
                 expand_hard=None, expand_target=None):
    validate_limits(default_hard, expand_hard, expand_target,
                    expected_counts.get("expand", 0))
    checks = {}
    failures = []
    warnings = []
    for action, expected in expected_counts.items():
        hard = (expand_hard if action == "expand" and expand_hard is not None
                else default_hard)
        target = expand_target if action == "expand" else None
        metric = result.get(action)
        p95 = metric.get("p95_ms") if isinstance(metric, dict) else None
        count = metric.get("n") if isinstance(metric, dict) else None
        check = {"expected_samples": expected, "actual_samples": count,
                 "p95_ms": p95, "target_ms": target, "hard_limit_ms": hard}
        if (type(count) is not int or count != expected
                or type(p95) not in (int, float)
                or not math.isfinite(p95) or p95 < 0):
            check["status"] = "invalid_evidence"
            # Keep invalid or missing numeric evidence JSON-safe.
            if type(p95) not in (int, float) or not math.isfinite(p95):
                check["p95_ms"] = None
            failures.append(f"{action}: missing/invalid P95 or incorrect sample count")
        elif hard is not None and p95 > hard:
            check["status"] = "hard_limit_exceeded"
            failures.append(f"{action}: P95 {p95:.6f} ms > {hard:g} ms")
        elif target is not None and p95 > target:
            check["status"] = "target_exceeded"
            warnings.append(f"{action}: P95 {p95:.6f} ms > target {target:g} ms")
        else:
            check["status"] = "passed"
        checks[action] = check
    return {"status": "failed" if failures else "passed_with_warnings" if warnings else "passed",
            "checks": checks, "warnings": warnings, "failures": failures}
