# Volsift 原生软件截图

本目录保存 2026-12-11 P7 第三轮同一源版本原生验收的原始图片字节。均为实际软件窗口，不是设计图、正式发行版本或签名公证证据。验收构建禁用真实清理执行。

- 验收提交：[0da3724dfcb8515e507a0b7832c49ed9df923691](https://github.com/bruceblink/Volsift/commit/0da3724dfcb8515e507a0b7832c49ed9df923691)
- 合并提交：[069875b40a6af1bf0690227014f6acf5cfb9ce03](https://github.com/bruceblink/Volsift/commit/069875b40a6af1bf0690227014f6acf5cfb9ce03)（验收代码树一致）
- [PR #63](https://github.com/bruceblink/Volsift/pull/63)
- [原生 CI 48769655531](https://github.com/bruceblink/Volsift/actions/runs/48769655531)
- [清理契约 CI 48769655536](https://github.com/bruceblink/Volsift/actions/runs/48769655536)

## macOS 原生界面

1320 × 850 实际内容区，已有系统录屏权限下的 ScreenCaptureKit 单窗口原图。真实只读扫描临时夹具，真实目录树及候选；选择预览，不执行清理。源夹具不变。二进制 SHA-256：`e3fe803c6604a569b2b7360d8011e98223fbdb8656716862041b2d69d76cc506`。

[原生验收产物 16517180697](https://github.com/bruceblink/Volsift/actions/runs/48769655531/artifacts/16517180697)，ZIP SHA-256：`02a70aa63c011170f147f4dca29c3b2d7392955c75d0ef26a8ec8fcbc1ba0b23`。

### macos-overview.png

- 原始文件：`diskloom-macos-a11y/1320x850/03-overview-report.png`
- SHA-256：`56c4dc9a5dd62f3798b35c2205bc6a0f7de2148ce102e7c1e8ca031b334d3992`

### macos-findings.png

- 原始文件：`diskloom-macos-a11y/1320x850/04-findings.png`
- SHA-256：`c318f79376b54637d0be72eb309cd672f67f645ff0c638aa73180a2ef9c4629b`

### macos-cleanup-preview.png

- 原始文件：`diskloom-macos-a11y/1320x850/06-cleanup-preview.png`
- SHA-256：`20823d209e3dfeab09a28fc76d704ce62c91f083137fde85d18ac6ce28995a29`

## Linux 原生界面

1320 × 850 实际 X11 窗口。二进制 SHA-256：`c9433f61de03b0aca05c313d29af8c3a016382955fd81933d35c2b65fd9cc0b0`。

### real-scan.jpg

真实只读扫描 200,000 个临时夹具目录项，不使用合成报告；保留真实容量状态。

- 原始文件：`diskloom-native-200000/02-report.jpg`
- [实扫验收产物 16516340312](https://github.com/bruceblink/Volsift/actions/runs/48769655531/artifacts/16516340312)
- ZIP SHA-256：`a3b21ce10538f1d6a5f723f64a2dad179e94d82eb6570f8483f4628b2541f5a7`
- SHA-256：`0f1e372f28596c8f9f509e3e2f271f6516e639f2f088acabfb40cee4e12fd99b`

### overview.jpg

实际窗口，示例目录树报告；本轮收据与上一轮图片字节一致。

- 原始文件：`overview-tree-1320x850.jpg`
- [逐页验收产物 16516875114](https://github.com/bruceblink/Volsift/actions/runs/48769655531/artifacts/16516875114)
- ZIP SHA-256：`1490cabc7fb4e84a194024cc9decca464b12c67ae3860b6b6a0161974c7f7d13`
- SHA-256：`af49df4bd7a5d5c58c6a5724bf1a48dffab12b1747745fd471094c33fe1e95c9`

### cleanup-preview.jpg

实际窗口，示例候选报告；本轮收据与上一轮图片字节一致。

- 原始文件：`cleanup-1320x850.jpg`
- [逐页验收产物 16516875114](https://github.com/bruceblink/Volsift/actions/runs/48769655531/artifacts/16516875114)
- SHA-256：`f3f2fc2e79665dac91ef6d3f0a593d698b976f8e84751287648bf471a7b62295`

## 其他验收证据

[Windows 原生验收产物 16517035217](https://github.com/bruceblink/Volsift/actions/runs/48769655531/artifacts/16517035217)，ZIP SHA-256：`22592aa618b15362f215b2b280f01dcbc74b132b9eab1aeed3260d8e53eece48`；二进制 SHA-256：`4d664002dec85b824506643d837e0d45ee74c6a443f9f4358080763b8d922970`。三档实际内容区 980×640、1160×735、1320×850；原始 PrintWindow 图片包含系统窗口边框，不把外框像素当作 GPUI 内容区。

三平台 69 张逐页图片已经解码、核对尺寸、文件摘要及实际内容；21 张 Linux 实扫图核对摘要和解码尺寸（另审查 200000 项的七张图）。macOS 17 次旧帧/重复观察被拒绝，最终每档八张正确截图；Windows 每档八张正确截图。四个 ZIP 摘要与 GitHub 一致。macOS 和 Windows 原生键盘及各 12 次焦点几何、原显示模式恢复通过。当前结果不证明完整滚动、200% 文本放大或跨平台极端路径均通过。

## 更新规则

P7 布局、可访问性与跨平台视觉收口或后续发行版本发生界面变化时，使用同一已通过验收的实际原生构建重新采集并替换对应截图，同步更新版本、平台、窗口尺寸、来源及 SHA-256。优先 macOS 实际窗口截图；不得将设计图、离屏应用渲染或旧帧当作实际窗口截图，不得展示私人文件内容或路径。历史证据保留于 docs/qa、版本历史与 CI 记录中。
