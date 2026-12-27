# macOS 菜单栏与后台运行本机验收

## 范围

在 macOS ARM64 27.2.1 上构建 `ui-acceptance` 桌面程序。测试使用独立的临时签名应用包、唯一 Bundle ID 和合成扫描目录。测试期间没有运行清理或恢复。登录项测试只注册并注销该临时包。测试没有修改现有 Volsift 安装或系统权限。

本轮输入二进制 SHA-256 为 `f73584053c9828e9e417b1e607b55fb14cd7b2e9c11bb54f1c76ab207892a37f`。测试包生成后重新进行 ad hoc 签名并通过 `codesign --verify --deep --strict`。输入二进制摘要与签名后包内文件摘要分别记录，便于核对。

## 实际结果

| 检查 | 结果 |
| --- | --- |
| 菜单栏图标 | 原生记录显示状态项可见，图标为模板图，名称和标识正确。MenuBarAgent 的 AX 树中找到属于测试 PID 的唯一 `volsift-status-item` 按钮。 |
| 关闭与后台扫描 | 点击窗口关闭按钮后，同一 PID 的窗口收起，状态项仍存在。收起后新启动的扫描完成，发现 1 项，记录提醒请求。测试目录摘要保持一致。 |
| Dock 恢复 | 通过精确匹配临时包路径的 Dock 项恢复窗口。原设置页和 PID 保留，系统退出后测试进程结束。 |
| 登录启动 | 独立关闭快速后台扫描，实际通过设置页完成未开启、已开启、未开启。系统原始状态依次为 3、1、0，分别表示未找到、已启用、未注册。最后已注销测试项。 |
| 菜单项操作 | 测试者实际点击显示窗口、暂停扫描、查看扫描结果。显示与查看结果均观察到同 PID 窗口变化。暂停后扫描日志持续静默，测试者确认已点击暂停。独立 AppKit 探测对生产菜单源码安装的 `NSMenuItem` 执行实际 target-action，显示、暂停或恢复、查看结果和退出均收到对应事件。菜单栏恢复和退出的真实点击仍待验证。 |
| 通知显示 | 验收构建记录了正数候选及提醒请求路径。系统通知展示和点击通知打开结果尚未实际验证。 |

Dock 恢复及系统退出使用实际系统接口。自动 AX 菜单操作在 MenuBarAgent 代理上返回 `-25204`，未找到已打开的菜单项。共享单项目分组和实际命中位置无法同时核验，测试未发送鼠标点击。真实注销后重新登录启动应用未执行。

## 本机证据

证据目录只在本机有效。截图由 ScreenCaptureKit 捕获测试应用窗口，尺寸为 1960 × 1280 像素。已查看设置页截图。

- Dock 恢复与隐藏扫描位于 `/private/tmp/volsift-background-qa-9f102b15-dfc1-42aa-8580-65234a0b6b1e/`。签名后可执行文件 SHA-256 为 `94d69c0a07421d339753922e091051d13da50ab33719046faa0a234506eea137`。`receipt.json` SHA-256 为 `8a3eadea4cf0ad10cbad2dd959913d4ccd51d862c42d328d7147abcd9901d11e`，`window.png` SHA-256 为 `6d33ce6031d93914374a486ef713ed761d2a770567a41acfcd4720ed83e18b27`。
- 登录项往返位于 `/private/tmp/volsift-background-qa-4acea197-bea5-4332-8c91-43534c4accd2/`。签名后可执行文件 SHA-256 为 `b4daec6353657f469c8ce3680811c026221cc510fd2bef110054612ee3e63d1c`。`login-receipt.json` SHA-256 为 `dc430d05f50d34179ae7948e4d791de7bcd3cc76b245df4f56e143a279ef84f0`，`desktop.log` SHA-256 为 `27ac84e81649899cb955d7e8654875c96307a1b2ef33218553220cf35bd374ec`。
- 自动菜单交互中断记录位于 `/private/tmp/volsift-background-qa-9a23baae-0128-483b-a6dd-bf8a58009814/`。该记录保留失败原因，测试进程已退出。
- AppKit 菜单命令探测位于 `/private/tmp/volsift-menu-routing.HOCyBV/`。`src/menu.rs` 复制生产源码并在末尾加入探测入口。运行 `target/debug/volsift-menu-routing-probe` 后，四个菜单项均发出预期事件。探测使用 AppKit 的菜单操作接口。
- 手动显示与暂停位于 `/private/tmp/volsift-background-qa-b49c7690-0f34-4fe2-a35e-6fc31755a614/`。`receipt.json` SHA-256 为 `b4f44d589d1d6f5b3845368dfa46d7806146ef35373915ea2377a8c26703ce88`。显示窗口后保留同一 PID 和原设置页。暂停后日志静默。脚本等待设置页标签超时，未记录该标签。
- 手动查看结果位于 `/private/tmp/volsift-background-qa-638fa329-5ff5-4f5e-b2e5-74ec64da807d/`。`receipt.json` SHA-256 为 `96a7316d96429e61fdd2705f12b5eab547c4eea0218438b0cec2534ae65ffa09`。测试者提供的 `manual-window.png` SHA-256 为 `8f46288f6d3e80fe9327de36fe7a6d1a9fe8527182499b34f7345e1e733e5cd5`。截图显示临时扫描目录的 1 个候选。测试进程已通过系统退出接口结束，目录内容不变。手动脚本因等待后续步骤未完成，原收据保留失败状态。

## 复验命令

在仓库根目录执行。辅助工具需要已有辅助功能权限，窗口截图需要已有屏幕录制权限。脚本创建唯一的临时应用包。登录项往返需要显式选择该模式，系统可能要求批准。

```sh
cargo +stable build --locked -p diskloom-desktop --features ui-acceptance
qa_dir=$(mktemp -d)
swiftc docs/qa/p1-s4-native/native-background-macos.swift -o "$qa_dir/native-background"
PYTHONDONTWRITEBYTECODE=1 python3 docs/qa/p1-s4-native/test_macos_background_local.py
PYTHONDONTWRITEBYTECODE=1 python3 docs/qa/p1-s4-native/check-local-macos-background.py \
  --binary target/debug/volsift-desktop --helper "$qa_dir/native-background" --dock-lifecycle
PYTHONDONTWRITEBYTECODE=1 python3 docs/qa/p1-s4-native/check-local-macos-background.py \
  --binary target/debug/volsift-desktop --helper "$qa_dir/native-background" --login-only
```

3 项验收工具回归测试通过。完整菜单测试可使用 `--manual-menu`。脚本逐项记录显示、暂停、恢复、查看结果和退出后的应用状态。测试不执行实际清理。未触发或监听 GitHub CI。
