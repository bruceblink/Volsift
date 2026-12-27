"""本机后台验收工具的收据与测试目录检查。"""
import importlib.util
from pathlib import Path
import tempfile
import unittest


spec = importlib.util.spec_from_file_location(
    "background_local", Path(__file__).with_name("check-local-macos-background.py"))
local = importlib.util.module_from_spec(spec)
spec.loader.exec_module(local)


class BackgroundAcceptanceTests(unittest.TestCase):
    def test_manifest_detects_changes_and_rejects_links(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            file = root / "artifact.bin"
            file.write_bytes(b"first")
            before = local.manifest(root)
            file.write_bytes(b"second")
            self.assertNotEqual(before, local.manifest(root))
            (root / "link").symlink_to(file)
            with self.assertRaisesRegex(RuntimeError, "链接"):
                local.manifest(root)

    def test_menu_receipt_requires_every_unique_control(self):
        ids = ("volsift-show-window", "volsift-background-status", "volsift-toggle-background",
               "volsift-show-results", "volsift-quit")
        items = [{"id": ident, "enabled": True, "title": ident} for ident in ids]
        self.assertEqual(set(local.menu_items({"items": items})), set(ids))
        with self.assertRaisesRegex(RuntimeError, "不完整"):
            local.menu_items({"items": items[:-1]})
        with self.assertRaisesRegex(RuntimeError, "重复"):
            local.menu_items({"items": items + [items[0]]})

    def test_controls_preserve_enabled_state_and_labels(self):
        state = {"window_controls": [{"id": "settings-login-status", "enabled": True,
                                     "labels": ["登录启动：未开启"]}]}
        self.assertEqual(local.controls(state)["settings-login-status"]["labels"], ["登录启动：未开启"])


if __name__ == "__main__":
    unittest.main()
