# Volsift 原生软件截图

这三个 JPEG 文件直接取自 2026-12-10 实际原生窗口验收产物，保持原始字节不变。截图为开发中的软件，不是设计图、发行版本或签名公证证据。三张截图使用同一 Linux Release `ui-acceptance` 可执行文件，真实清理执行关闭。

- 验收提交：[624dc13164b60ffbb87f19d748b3335f4c2f4c69](https://github.com/bruceblink/Volsift/commit/624dc13164b60ffbb87f19d748b3335f4c2f4c69)
- 合并提交：[ddd01e3784bbd7d0752d5084e51ce7b8e393f7f9](https://github.com/bruceblink/Volsift/commit/ddd01e3784bbd7d0752d5084e51ce7b8e393f7f9)（与验收代码树一致）
- [PR #58](https://github.com/bruceblink/Volsift/pull/58)
- [原生 CI 48542693355](https://github.com/bruceblink/Volsift/actions/runs/48542693355)
- 二进制 SHA-256：`61ae63103e5234b170ad3ff686922856a4434fa27bed42d5e596501ed732f104`
- 所有窗口尺寸：1320 × 850；Linux X11。

## 截图来源

### overview.jpg

真实 GPUI Kit 窗口，示例目录树报告。

- 原始文件：`overview-tree-1320x850.jpg`
- [验收产物 16403653836](https://github.com/bruceblink/Volsift/actions/runs/48542693355/artifacts/16403653836)
- SHA-256：`485d2e0d4b0dbe3c1c4645789c567a81b9e415712fbf483fe13c4a6e8f3b01d4`

### real-scan.jpg

真实 GPUI Kit 窗口，扫描器实际扫描 200,000 个临时夹具目录项，不使用合成报告。卷级容量未知状态保留原样。

- 原始文件：`diskloom-native-200000/02-report.jpg`
- [验收产物 16403958696](https://github.com/bruceblink/Volsift/actions/runs/48542693355/artifacts/16403958696)
- SHA-256：`ea8e50da2e6b6622b5db9981431fc91543a6303aceeb387537a96a2cf37b6248`

### cleanup-preview.jpg

真实 GPUI Kit 窗口，示例候选报告；验收构建不允许真实清理操作。

- 原始文件：`cleanup-1320x850.jpg`
- [验收产物 16403653836](https://github.com/bruceblink/Volsift/actions/runs/48542693355/artifacts/16403653836)
- SHA-256：`f3f2fc2e79665dac91ef6d3f0a593d698b976f8e84751287648bf471a7b62295`

两个 ZIP 下载后已核对 GitHub 报告的 SHA-256；逐页截图与 receipt.json 摘要一致；真实扫描截图来自通过验收的性能证据 ZIP。已检查三张图片实际内容。仓库内保存原始文件，因此 README 显示不依赖有时效的 CI 产物链接。

## 更新规则

P7 布局、可访问性与跨平台视觉收口或后续发行版本发生界面变化时，使用同一已通过验收的实际原生构建重新采集并替换对应截图，同步更新版本、平台、窗口尺寸、来源及 SHA-256。优先补充 macOS 实际窗口截图；不得把设计图当作运行截图，不得展示私人文件内容或路径。历史验收证据保留在 docs/qa 与 CI 记录中。
