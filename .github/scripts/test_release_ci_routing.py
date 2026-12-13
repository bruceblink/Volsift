"""Regression fixtures for the repository's deliberately restricted CI path filters.

This models only the subset of GitHub path-glob syntax used by these workflows.
The hosted Actions runs remain authoritative; actionlint checks YAML syntax.
"""
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github" / "workflows"
NATIVE = "p1-s4-native-acceptance.yml"
CONTRACT = "p4-b1-cleanup-contract.yml"
RELEASE = "release.yml"


def section(text, event):
    match = re.search(r"^  " + re.escape(event) + r":\s*\n(.*?)(?=^  [a-z_]+:\s*$|^[a-z][a-z_-]*:|\Z)",
                      text, re.M | re.S)
    return match.group(1) if match else ""


def paths(text, event):
    block = section(text, event)
    return re.findall(r"^      - '([^']+)'\s*$", block, re.M)


def matches(pattern, path):
    # Only *, ** and **/ are needed here. A single * cannot cross '/'.
    if any(c in pattern for c in "?[]+"):
        raise AssertionError("unsupported path pattern: " + pattern)
    regex = ""
    while pattern:
        if pattern.startswith("**/"):
            regex += "(?:.*/)?"
            pattern = pattern[3:]
        elif pattern.startswith("**"):
            regex += ".*"
            pattern = pattern[2:]
        elif pattern.startswith("*"):
            regex += "[^/]*"
            pattern = pattern[1:]
        else:
            regex += re.escape(pattern[0])
            pattern = pattern[1:]
    return re.fullmatch(regex, path) is not None


def accepts(patterns, path):
    selected = False
    for pattern in patterns:
        if pattern.startswith("!"):
            if matches(pattern[1:], path):
                selected = False
        elif matches(pattern, path):
            selected = True
    return selected


class RoutingTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.texts = {name: (WORKFLOWS / name).read_text() for name in (NATIVE, CONTRACT, RELEASE)}

    def assert_route(self, changed, expected):
        actual = {name for name, text in self.texts.items()
                  if any(accepts(paths(text, "pull_request"), path) for path in changed)}
        self.assertEqual(actual, set(expected), changed)

    def test_documentation_only(self):
        for path in ("README.md", "CHANGELOG.md", "AGENTS.md",
                     "docs/deployment.md", "docs/release-policy.md", "docs/prototype-feature-roadmap.md",
                     "crates/diskloom-core/README.md", "docs/qa/p1-s4-native/README.md"):
            with self.subTest(path=path):
                self.assert_route([path], [])

    def test_shared_product_inputs_run_both(self):
        for path in ("Cargo.toml", "Cargo.lock", ".cargo/config.toml", "rust-toolchain.toml",
                     "apps/diskloom-desktop/src/main.rs", "crates/diskloom-access-macos/src/lib.rs",
                     "crates/diskloom-core/src/lib.rs", "crates/diskloom-cleanup/src/lib.rs",
                     "crates/diskloom-rules/src/lib.rs", "crates/diskloom-scanner/src/lib.rs",
                     "crates/diskloom-access/src/lib.rs", "crates/diskloom-cli/src/main.rs",
                     "packaging/macos/check-entitlements.py", "packaging/macos/entitlements/mas.plist",
                     ".github/actions/example/action.yml"):
            with self.subTest(path=path):
                self.assert_route([path], [NATIVE, CONTRACT])

    def test_release_request_runs_all(self):
        self.assert_route([".github/release-request.toml"], [NATIVE, CONTRACT, RELEASE])

    def test_release_only_scripts(self):
        for path in (".github/scripts/release-check.py", ".github/scripts/verify-release-candidate.py",
                     ".github/scripts/verify-development-assets.sh", ".github/scripts/test_release_check.py",
                     ".github/scripts/test_release_promotion.py", ".github/scripts/test_release_ci_routing.py",
                     ".github/workflows/release.yml"):
            with self.subTest(path=path):
                self.assert_route([path], [RELEASE])

    def test_mac_native_qa_only(self):
        for path in ("docs/qa/p1-s4-native/native-a11y-macos.swift",
                     "docs/qa/p1-s4-native/check-native-window-a11y.py",
                     "docs/qa/p1-s4-native/test-native-window-a11y.py",
                     "docs/qa/p1-s4-native/check-native-cleanup-macos.py",
                     "docs/qa/p1-s4-native/test-macos-mounted-volume.py",
                     "docs/qa/p1-s4-native/fixtures/example.md",
                     "packaging/macos/write-info-plist.py"):
            with self.subTest(path=path):
                self.assert_route([path], [NATIVE])

    def test_cleanup_qa_only(self):
        for path in ("docs/qa/p4-b1/check-plan-mounts.py", "docs/qa/p4-b1/test-plan-mounts.py",
                     "docs/qa/p4-b1/fixtures/example.md"):
            self.assert_route([path], [CONTRACT])

    def test_other_platform_drivers_do_not_schedule_mac(self):
        for path in ("docs/qa/p1-s4-native/native-a11y-linux.py",
                     "docs/qa/p1-s4-native/test-native-a11y-linux.py",
                     "docs/qa/p1-s4-native/preflight-linux-atspi.py",
                     "docs/qa/p1-s4-native/run-linux-text-scale.sh",
                     "docs/qa/p1-s4-native/check-bind-mount.py",
                     "docs/qa/p1-s4-native/capture-large-tree.py",
                     "docs/qa/p1-s4-native/capture-p7-pages.py",
                     "docs/qa/p1-s4-native/performance_gate.py",
                     "docs/qa/p1-s4-native/test-performance-gate.py",
                     "docs/qa/p1-s4-native/native-a11y-windows.ps1",
                     "docs/qa/p1-s4-native/with-windows-display-mode.ps1",
                     "docs/qa/x11_window.py", "docs/qa/test-x11-window.py"):
            with self.subTest(path=path):
                self.assert_route([path], [])

    def test_packaging_routing(self):
        self.assert_route(["packaging/macos/build-development-dmg.sh"], [NATIVE, RELEASE])
        self.assert_route(["packaging/macos/render-app-icon.py"], [NATIVE, RELEASE])
        self.assert_route(["packaging/macos/build-app-icon.sh"], [NATIVE, RELEASE])
        self.assert_route([".github/scripts/test_release_app_icon.py"], [RELEASE])
        self.assert_route(["packaging/macos/build-debug-app.sh"], [RELEASE])
        self.assert_route(["packaging/macos/build-mas-candidate.sh"], [RELEASE])

    def test_workflow_edits(self):
        self.assert_route([".github/workflows/" + NATIVE], [NATIVE, RELEASE])
        self.assert_route([".github/workflows/" + CONTRACT], [CONTRACT, RELEASE])

    def test_mixed_changes(self):
        self.assert_route(["README.md", ".github/scripts/release-check.py",
                           "crates/diskloom-core/src/lib.rs"], [NATIVE, CONTRACT, RELEASE])

    def test_push_only_release_request(self):
        self.assertFalse(section(self.texts[NATIVE], "push"))
        self.assertFalse(section(self.texts[CONTRACT], "push"))
        self.assertEqual(paths(self.texts[RELEASE], "push"), [".github/release-request.toml"])

    def test_release_mutations_are_guarded_by_current_main(self):
        lines = [line.strip() for line in self.texts[RELEASE].splitlines()]
        mutations = [index for index, line in enumerate(lines)
                     if line.startswith(('gh api "repos/$GITHUB_REPOSITORY/git/refs" -f',
                                         'gh release create "$tag"', 'gh release edit "$tag" --draft=false'))]
        self.assertEqual(len(mutations), 3)
        for index in mutations:
            self.assertEqual(lines[index - 1], "python3 .github/scripts/release-check.py --mode current-main")

    def test_manual_and_full_release_gates_remain(self):
        for name in (NATIVE, CONTRACT):
            self.assertTrue(section(self.texts[name], "workflow_call"))
            self.assertTrue(section(self.texts[name], "workflow_dispatch"))
        release = self.texts[RELEASE]
        self.assertIn("uses: ./.github/workflows/" + NATIVE, release)
        self.assertIn("uses: ./.github/workflows/" + CONTRACT, release)
        self.assertIn("prepare_release: true", release)
        self.assertIn("needs: [intent, native, cleanup]", release)
        self.assertIn("verify-release-candidate.py", release)
        self.assertIn("if: github.event_name != 'pull_request' && inputs.prepare_release != true",
                      self.texts[NATIVE])
        self.assertIn("test --locked -p diskloom-cleanup -p diskloom-access -p diskloom-core -p diskloom-scanner -p diskloom-cli -p diskloom-rules",
                      self.texts[CONTRACT])


if __name__ == "__main__":
    unittest.main()
