"""Boundary and evidence validation tests for the split performance policy."""
import math
import unittest

from performance_gate import evaluate_p95, validate_limits


class PerformanceGateTests(unittest.TestCase):
    counts = {"hover": 60, "expand": 30, "collapse": 30}

    def result(self, expand=50, hover=14, collapse=25):
        return {name: {"n": self.counts[name], "p95_ms": value}
                for name, value in (("hover", hover), ("expand", expand),
                                    ("collapse", collapse))}

    def evaluate(self, result):
        return evaluate_p95(result, self.counts, default_hard=50,
                            expand_hard=100, expand_target=50)

    def test_exact_boundaries(self):
        for value, expected in [(50, "passed"), (50.93947, "passed_with_warnings"),
                                (100, "passed_with_warnings"), (100.001, "failed")]:
            with self.subTest(value=value):
                verdict = self.evaluate(self.result(expand=value))
                self.assertEqual(verdict["status"], expected)
                self.assertEqual(verdict["checks"]["expand"]["p95_ms"], value)

    def test_previous_actual_ci_values(self):
        for hover, expand, collapse in [(14.486371, 32.542674, 23.807029),
                                        (14.561973, 31.386726, 25.930894),
                                        (14.707173, 50.93947, 25.181412)]:
            verdict = self.evaluate(self.result(expand, hover, collapse))
            self.assertFalse(verdict["failures"])
            self.assertEqual(bool(verdict["warnings"]), expand > 50)

    def test_other_action_limits_remain_strict(self):
        for result in (self.result(hover=50.001), self.result(collapse=50.001)):
            self.assertEqual(self.evaluate(result)["status"], "failed")

    def test_default_uniform_gate_is_unchanged(self):
        verdict = evaluate_p95(self.result(expand=50.93947), self.counts,
                               default_hard=50)
        self.assertEqual(verdict["status"], "failed")

    def test_missing_or_invalid_measurements_fail_closed(self):
        for broken in (None, {"n": 29, "p95_ms": 10},
                       {"n": 30, "p95_ms": math.nan}, {"n": 30, "p95_ms": math.inf},
                       {"n": 30, "p95_ms": -1}, {"n": 30, "p95_ms": "10"}):
            with self.subTest(broken=broken):
                result = self.result()
                if broken is None:
                    del result["expand"]
                else:
                    result["expand"] = broken
                self.assertEqual(self.evaluate(result)["status"], "failed")

    def test_invalid_limit_configuration(self):
        for limits in [(50, 100, 50, 0), (50, 100, 101, 30),
                       (50, 0, 50, 30), (math.nan, 100, 50, 30)]:
            with self.subTest(limits=limits), self.assertRaises(ValueError):
                validate_limits(*limits)


if __name__ == "__main__":
    unittest.main()
