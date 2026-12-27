#!/usr/bin/env python3
"""Run the portable reachability tests. Native GUI evidence is collected separately."""
import unittest

from test_macos_overview_controls import OverviewControlsTests
from test_macos_reachability_settings import (
    FakeNative,
    ReachabilityTests,
)
from test_macos_reachability_detail import (
    FakeDetail,
    DetailActionsTests,
    FakeDetailScroll,
    DetailScrollTests,
)
from test_macos_reachability_scan import (
    FakeScan,
    ScanReachabilityTests,
    FakeScanFocus,
    ScanFocusTests,
)
from test_macos_reachability_overview import (
    FakeOverview,
    OverviewReachabilityTests,
    FakeOverviewFocus,
    OverviewFocusTests,
    FakeDirectoryEntry,
    DirectoryEntryTests,
)
from test_macos_reachability_directory import (
    DirectoryRowsTests,
    DirectoryArrowsTests,
    DirectoryNavigationTests,
    AggregateNavigationTests,
)


if __name__ == "__main__":
    unittest.main()
