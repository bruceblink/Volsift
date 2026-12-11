# Volsift 原生软件截图

本目录保存 2026-12-11 P7 第二轮同一源版本原生验收的原始图片字节。均为运行中的实际软件窗口，不是设计效果图、正式发行版本或签名公证证据。验收构建禁用真实清理执行。

- 验收提交：[0bb5db42f0ca3899bdbc005c6f86d1d6260530fe](https://github.com/bruceblink/Volsift/commit/0bb5db42f0ca3899bdbc005c6f86d1d6260530fe)
- 合并提交：[e9ad6a9c67caa9b31ff56d40b5470a8a0bd90f19](https://github.com/bruceblink/Volsift/commit/e9ad6a9c67caa9b31ff56d40b5470a8a0bd90f19)（与验收代码树一致）
- [PR #61](https://github.com/bruceblink/Volsift/pull/61)
- [原生 CI 48704651755](https://github.com/bruceblink/Volsift/actions/runs/48704651755)
- [清理契约 CI 48704651763](https://github.com/bruceblink/Volsift/actions/runs/48704651763)

## macOS 原生界面

1024 × 681 实际窗口，由已有系统录屏权限下的 ScreenCaptureKit 单窗口接口采集。实际只读扫描临时夹具，真实目录树与候选；测试选择预览，但不执行清理。源夹具不变。二进制 SHA-256：`79ba42b4eb293b655adc60b4ac5639c4e0c3a66d4b0d0446574cf7728e1c9eca`。

[原生验收产物 16482449142](https://github.com/bruceblink/Volsift/actions/runs/48704651755/artifacts/16482449142)，ZIP SHA-256：`8c34ac6a8bc5050bcca0735ef5d91769993f36262079c955e13a6a5a63e6baa9`。

### macos-overview.png

- 原始文件：`03-overview-report.png`
- SHA-256：`6d75a2c44b75530d7432326576ffc240dd2d62a4d93d1093e1e909990590b5ff`

### macos-findings.png

- 原始文件：`04-findings.png`
- SHA-256：`df006873c50bc706ab607c3661e3cca1316abc022c56e3b2d99ea464ef6aa702`

### macos-cleanup-preview.png

- 原始文件：`06-cleanup-preview.png`
- SHA-256：`60cb60178e42afa7cac0c9eebca5a011f184092c0630e85d8de937e7caa4f9c0`

## Linux 原生界面

1320 × 850 实际 X11 窗口。二进制 SHA-256：`e710a3ab887b6f94e256ad5f16929a9461bce5faf4d8aa7b0437eae84c05c8b1`。

### real-scan.jpg

真实只读扫描 200,000 个临时夹具目录项，不使用合成报告；保留实际容量状态。

- 原始文件：`diskloom-native-200000/02-report.jpg`
- [实扫验收产物 16482574877](https://github.com/bruceblink/Volsift/actions/runs/48704651755/artifacts/16482574877)
- ZIP SHA-256：`42b8d712ca4bed8dfec065e9dc2519a9f2426dbebcd269081602413a596ea748`
- SHA-256：`250cbc0801f100461cf0dc95a29d8dfdbda261ee5721c465f0a3489a8e0b646c`

### overview.jpg

实际窗口，示例目录树报告。

- 原始文件：`overview-tree-1320x850.jpg`
- [逐页验收产物 16483382155](https://github.com/bruceblink/Volsift/actions/runs/48704651755/artifacts/16483382155)
- ZIP SHA-256：`984937b0478b420e5bd76d9fbd838ae0877a245d150844cb3873c3f94024c583`
- SHA-256：`af49df4bd7a5d5c58c6a5724bf1a48dffab12b1747745fd471094c33fe1e95c9`

### cleanup-preview.jpg

实际窗口，示例候选报告。该原始图片与上一轮对应截图字节完全一致，本次收据再次验证。

- 原始文件：`cleanup-1320x850.jpg`
- [逐页验收产物 16483382155](https://github.com/bruceblink/Volsift/actions/runs/48704651755/artifacts/16483382155)
- SHA-256：`f3f2fc2e79665dac91ef6d3f0a593d698b976f8e84751287648bf471a7b62295`

## 其他验收证据

[Windows 原生验收产物 16483610232](https://github.com/bruceblink/Volsift/actions/runs/48704651755/artifacts/16483610232)：1040 × 759 实际窗口，八张不同截图及原生键盘/焦点收据。ZIP SHA-256：`ecf5a06e3341fcb9f1643d1f1280832306e10f27fa33526d4733667b23e29139`；二进制 SHA-256：`5f61eb30661fdae9eb133167928316b4a29ebaa9c75bbab4bd34ce41b2a1732f`。

三平台共 37 张逐页图片已经解码并核对尺寸、文件摘要和实际内容；macOS 拒绝五次旧帧或重复观察后取得八张不同截图。四个原始 ZIP 摘要与 GitHub 一致。当前结果不证明完整滚动、macOS/Windows 三档窗口尺寸、200% 文本放大或跨平台极端路径均通过。

## 更新规则

P7 布局、可访问性与跨平台视觉收口或后续发行版本发生界面变化时，使用同一已通过验收的实际原生构建重新采集并替换对应截图，同步更新版本、平台、窗口尺寸、来源及 SHA-256。优先 macOS 实际窗口截图；不得将设计图、离屏应用渲染或旧帧当作实际窗口截图，不得展示私人文件内容或路径。历史证据保留于 docs/qa、版本历史与 CI 记录中。
