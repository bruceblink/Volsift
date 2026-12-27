"""发现项标题区验收器的可移植回归。"""
import copy
import unittest

import macos_findings_header as header

HEADER_IDS = header.HEADER_IDS


class FindingsHeaderTests(unittest.TestCase):
    def test_enabled_controls_require_valid_bounds(self):
        discovery = [dict(id=ident, enabled=True, bounds=[10, 10, 20, 30])
                     for ident in HEADER_IDS]
        for bounds in (None, [0, 0, 0, 30], [0, 0, 20, float('nan')],
                       [0, 0, float('inf'), 30]):
            damaged = copy.deepcopy(discovery)
            damaged[1]['bounds'] = bounds
            with self.assertRaises(RuntimeError):
                header.active_ids_from_discovery(damaged)
        discovery[1].update(enabled=False, bounds=None)
        self.assertNotIn(HEADER_IDS[1], header.active_ids_from_discovery(discovery))

    def test_reveal_requires_header_motion_toward_clipped_target(self):
        before = dict(header=[0, 0, 500, 100], controls={
            'findings-search': dict(bounds=[10, 75, 40, 20]),
            'sort-findings': dict(bounds=[10, 140, 40, 20]),
        })
        after = copy.deepcopy(before)
        after['controls']['findings-search']['bounds'][1] -= 70
        after['controls']['sort-findings']['bounds'][1] -= 70
        self.assertTrue(header.validate_reveal(before, after, 'sort-findings', 200))
        with self.assertRaises(RuntimeError):
            header.validate_reveal(before, after, 'sort-findings', 100)
        with self.assertRaises(RuntimeError):
            header.validate_reveal(before, after, 'finding-detail-7', 100)
        baseline = header.discovery_state(after, [
            dict(id='findings-search', bounds=[10, 75, 40, 20]),
        ])
        with self.assertRaises(RuntimeError):
            header.validate_reveal(baseline, after, 'sort-findings', 100)
        wrong = copy.deepcopy(after)
        wrong['controls']['findings-search']['bounds'][1] = 75
        with self.assertRaises(RuntimeError):
            header.validate_reveal(before, wrong, 'sort-findings', 200)
        self.assertFalse(header.validate_reveal(before, after, 'finding-detail-7', 200))


if __name__ == '__main__':
    unittest.main()
