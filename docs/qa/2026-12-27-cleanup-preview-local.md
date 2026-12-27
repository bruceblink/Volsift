# 清理预览键盘可达性本机验收

## 范围

在 macOS ARM64 27.2.1 上，以 980×640 内容区分别检查 100% 和 200% 文字大小。测试只扫描独立临时目录。测试用真实 Tab 和 Shift+Tab 遍历预览操作，并进入、取消清单复核。测试没有确认复核，没有执行清理或恢复。

100% 检查固定操作区和正文滚动区。200% 检查标题、操作和正文共用的滚动区。测试核对前台进程、窗口和视口、唯一焦点、控件角色及完整可见性。滚动证据要求裁切目标和独立正文锚点同向移动。测试核对禁用的分页和执行按钮，并检查临时目录文件摘要。

## 实际结果与限制

| 候选 | 结果 |
| --- | --- |
| 诊断二进制 `bc11bbc39340a61f34bb1bb87f754ede79199b29e97e909040221894496e19ea`，200% | 30 次按键通过，8 次真实滚动揭示。清单复核取消后保留选择，测试进程退出，临时目录不变。原生窗口截图成功。 |
| 同一诊断二进制，100% | 26 次按键观察通过后，原生助手检测到前台变化并停止。测试进程退出，临时目录不变。 |
| 最终候选二进制 `3a9b2bd672ee5bf13ddc5ba4f14546163090ece553a275d1df9b1ff22ff0dca1`，100% | 首次尝试未观察到首个预期焦点。加强种子焦点观察后，最后一次在 2 次按键观察后检测到前台变化，停止。测试进程退出，临时目录不变。 |
| 同一最终候选，200% | 一次独立尝试在 4 次按键观察后检测到前台变化。测试进程退出，临时目录不变。最后一轮未启动此档。 |
| 最终候选，同一 SHA，100% 独立复验 | 30 次按键、4 次真实滚动揭示通过。复核进入并取消后选择保留，进程退出，临时目录不变。原生窗口截图成功。 |
| 最终候选，同一 SHA，200% 独立复验 | 30 次按键、8 次真实滚动揭示通过。复核进入并取消后选择保留，进程退出，临时目录不变。原生窗口截图成功。 |

前台变化时只记录测试进程是否仍在前台。原生助手拒绝继续输入。后续两档以同一最终候选重新启动并各自通过。诊断版 200% 的通过结果不计入最终候选验收。

早先 `913ed6c…` 候选的 200% 测试在 `cleanup-show-all` 获焦后未满足完整可见性。此前窗口和视口仍稳定。该次未保存失败步的最终控件坐标。后续诊断版 200% 已完成整个序列。此记录保留该次失败边界。

诊断版 200% 完整收据、日志和截图位于 `/tmp/volsift-cleanup-diag-200-v2-20261227/`。收据 SHA-256 为 `329b11901c556662f3a829b607ed0415d283471bd07b201e3698ecb1e8a6538e`，截图 SHA-256 为 `fbe0d90faaf4f8fc92652f6224942a251db2b69ab8fa077bff38a65c39c8a551`。截图尺寸为 1960×1280 像素，原生窗口为 980×640 点。最终候选失败收据位于 `/tmp/volsift-cleanup-last-100-20261227/` 和 `/tmp/volsift-cleanup-verified-200-20261227/`。这些路径仅在本机有效。

最终候选通过收据位于 `/tmp/volsift-cleanup-resume-100-20261227/` 和 `/tmp/volsift-cleanup-resume-200-20261227/`。运行时仓库提交为 `cc67f176b856f666c077f19136eab7c8df26476b`，产品改动当时尚未提交。两档均使用上表最终候选的二进制摘要。100% 测试进程为 `83896`，收据 SHA-256 为 `587065536692a1df0e228abdbd22706b615eb3b3013e43a98456a267492e0921`，截图 SHA-256 为 `a943260f451efa452db9963e849e847dbef2165162a410c15caf50b800c9376d`。200% 测试进程为 `84170`，收据 SHA-256 为 `0ed19fd43a3c5767d0f9c7af3baf846f9878478ddcfe887b4ab8a9f5ed24b6b2`，截图 SHA-256 为 `fbe0d90faaf4f8fc92652f6224942a251db2b69ab8fa077bff38a65c39c8a551`。两张截图均为 1960×1280 像素，已检查窗口内容。截图记录的是复核取消后的页面。按键与滚动证据保存在各档收据中。

## 本机复验

在仓库根目录构建桌面和原生助手。助手需要已有辅助功能权限。输出目录必须不存在。每档独立启动测试进程。

```sh
cargo +stable build --locked -p diskloom-desktop --features ui-acceptance
qa_dir=$(mktemp -d)
swiftc docs/qa/p1-s4-native/native-a11y-macos.swift -o "$qa_dir/native-a11y"
PYTHONDONTWRITEBYTECODE=1 python3 docs/qa/p1-s4-native/test_macos_cleanup_preview.py
PYTHONDONTWRITEBYTECODE=1 python3 docs/qa/p1-s4-native/check-local-cleanup-preview.py \
  --binary target/debug/volsift-desktop --helper "$qa_dir/native-a11y" \
  --scale 100 --output "$qa_dir/100"
PYTHONDONTWRITEBYTECODE=1 python3 docs/qa/p1-s4-native/check-local-cleanup-preview.py \
  --binary target/debug/volsift-desktop --helper "$qa_dir/native-a11y" \
  --scale 200 --output "$qa_dir/200"
```

本轮 4 项可移植回归测试通过。每次运行的 `receipt.json` 单独记录二进制摘要和运行时仓库提交。没有手动触发或监听 GitHub CI。
