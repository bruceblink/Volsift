#!/usr/bin/env python3
"""Portable acceptance-receipt predicates, not a native mount test."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "plan_mounts", Path(__file__).with_name("check-plan-mounts.py"))
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class MountEvidenceTests(unittest.TestCase):
    def test_baseline_needs_exact_actual_plan(self):
        baseline = {"stage": "ready", "revision": 1, "selected": 1,
                    "entries": 3, "logical_bytes": 9,
                    "cap_eff": "0000000000000000"}
        module.check_ready(baseline, True)
        for change in ({"selected": 0}, {"entries": 2}, {"logical_bytes": 8},
                       {"cap_eff": "0000000000000001"}, {"stage": "checked"}):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                module.check_ready(dict(baseline, **change), True)
        module.check_ready(dict(baseline, cap_eff=None), False)
        with self.assertRaises(RuntimeError):
            module.check_ready(baseline, False)

    def test_both_frozen_revalidation_and_fresh_preflight_must_reject(self):
        rejected = {"status": "mount_boundary"}
        module.check_result({"stage": "checked", "fresh": rejected,
                             "revalidate": rejected}, "mount_boundary")
        for field in ("fresh", "revalidate"):
            for result in ({"status": "accepted"}, {"status": "rejected_other"}):
                record = {"stage": "checked", "fresh": rejected,
                          "revalidate": rejected, field: result}
                with self.subTest(field=field, result=result), self.assertRaises(RuntimeError):
                    module.check_result(record, "mount_boundary")

    def test_clean_control_requires_two_successful_observations(self):
        accepted = {"status": "accepted"}
        module.check_result({"stage": "checked", "fresh": accepted,
                             "revalidate": accepted}, "accepted")
        with self.assertRaises(RuntimeError):
            module.check_result({"stage": "checked", "fresh": accepted,
                                 "revalidate": {"status": "mount_boundary"}}, "accepted")


if __name__ == "__main__":
    unittest.main()
