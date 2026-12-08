# Volsift

**Local-first disk space analyzer and safe cleanup planner built with Rust and GPUI.**

Volsift 是一个本地优先的跨平台磁盘空间分析工具。通过目录容量可视化、开发产物识别和可复核的清理计划，帮助用户了解存储空间的使用情况。名称来自 Volume（存储卷）与 Sift（筛选、辨识）。

项目以 macOS 为优先平台，采用 Rust 和 GPUI Kit 实现原生桌面界面，并提供只读命令行扫描。安全清理执行需要独立写授权及验收，当前不属于 macOS 沙箱扫描版本的可用功能。

- [项目仓库](https://github.com/bruceblink/Volsift)
- [开发路线图](docs/prototype-feature-roadmap.md)
- [产品身份与迁移](docs/product-identity.md)

本项目采用独立实现，不复制或整合其他磁盘工具的受限源码、资源或品牌。原开发名为 Diskloom；正式商标及 Apple App ID 注册仍待核验。

## 当前范围

- CLI 支持只读扫描当前工作目录或用户明确选择的目录；桌面端必须先明确选择扫描目录。
- 识别带有项目标记的 `node_modules`、Rust `target`、Gradle 缓存和 Xcode `DerivedData`。
- 扫描器不读取文件内容、不跟随符号链接、不修改文件、不提权、不上传数据。macOS 沙箱扫描构建不提供实际清理执行。
- 通过目录深度和目录项数量限制扫描资源，并把权限错误作为可见警告。
- macOS 优先验证；Windows 和 Linux 保留平台适配边界。

当前字节数是普通文件的逻辑大小估算，候选目录内部按文件身份去重，不代表实际磁盘占用或可释放空间。扫描上限、权限错误、取消或身份不可用会显式标记部分结果。

## 项目结构

```text
crates/diskloom-core       领域类型、扫描事件和安全边界
crates/diskloom-cleanup    隔离的清理授权、预检和恢复日志契约
crates/diskloom-access     授权目录记录、扫描租约与撤销协调
crates/diskloom-access-macos  macOS 原生只读书签和目录选择桥
crates/diskloom-rules      纯规则匹配，不访问文件内容
crates/diskloom-scanner    有界、可取消、只读的文件系统扫描
crates/diskloom-cli        文本或 JSON 扫描入口
apps/diskloom-desktop      GPUI Kit 原生桌面界面
```

GUI 通过后台扫描服务获取报告。清理与恢复的独立安全契约仍在开发；macOS 沙箱扫描构建未接入写执行器。普通开发构建保留尚未完成安全验收的历史清理入口，不作为只读发布包。扫描事件通过有界通道按批更新界面，并显式让出调度，避免扫描线程阻塞窗口。

## GPUI Kit 版本

桌面层使用 `gpui-kit 0.11.0`，由 GPUI Kit 提供 GPUI、平台和组件库依赖。界面状态与扫描核心保持独立，当前已接入后台扫描、平台目录选择和卷级容量读取。

## 本地运行

Rust 内部包名和路径暂保留 diskloom-*，以维持既有工程、CI 和历史证据兼容。当前对外 CLI 可执行文件名为 `volsift`，桌面原生构建文件名为 `volsift-desktop`。

克隆当前仓库：

```bash
git clone https://github.com/bruceblink/Volsift.git
cd Volsift
```

已有旧 checkout 可在确认远端为同一仓库后更新地址：

```bash
git remote set-url origin https://github.com/bruceblink/Volsift.git
```

在 macOS 14 或更高版本上，先确认 Xcode Command Line Tools 可用，再运行：

```text
cargo run -p diskloom-cli --bin volsift -- scan /path/to/project
cargo run -p diskloom-cli --bin volsift -- scan --json /path/to/project
cargo run -p diskloom-desktop --bin volsift-desktop
```

本机窗口验收使用应用包入口。普通构建生成带 `Info.plist` 的未签名 `Volsift.app`（仅本地开发，不作为只读发布包），如果包已存在，脚本会停止以保护已有产物。使用 `--open` 时，脚本先构建最新调试二进制，再停止本 checkout 的调试包或直接运行的调试进程，等待它们退出后更新调试包并只启动一个实例。构建失败时不会停止旧进程或替换旧包。系统安装包和其他 checkout 不受影响：

```bash
packaging/macos/build-debug-app.sh --open
```

桌面启动会打开 GPUI Kit 原生窗口。当前窗口包含概览、扫描、发现项、清理预览、活动和设置页面。清理预览支持选择候选目录、精确汇总报告逻辑长度、规划目标和独立清单复核。全部候选、仅已选和冻结清单均分页显示。扫描入口复用独立 Rust 扫描核心。

### 发现项路径复制

普通 Unicode 路径直接显示并复制。非 Unicode 路径（或以以下保留前缀开头的路径）显示无损编码，按钮标明“复制无损编码路径”：

- Linux/macOS 等 Unix 平台：`unix-bytes-hex:` 后每两个小写十六进制字符表示一个原始路径字节。
- Windows：`windows-utf16-hex:` 后每四个小写十六进制字符表示一个原始 UTF-16 代码单元，包括未配对代理项。

编码保留原始单元的顺序和前导零，不是可直接粘贴至文件管理器的路径，也不是 Shell 命令。恢复时应按平台前缀解析固定宽度的单元，并在 Unix 使用 `OsStringExt::from_vec`，在 Windows 使用 `OsStringExt::from_wide`。应用不执行解码后的路径，也不增加任何文件操作权限。

## macOS 沙箱支持

默认桌面构建用于普通跨平台开发与扫描，仍保留尚未完成安全验收的历史清理入口。需要 macOS App Sandbox 时，在原生 macOS 上使用现有独立特性（历史名称 mas-sandbox）：

```text
cargo build --locked -p diskloom-desktop --features mas-sandbox
```

该配置仅接受保存的只读安全书签，支持显式添加目录、手动选择、重新授权、取消和移除本应用授权。不能与 ui-acceptance 合成夹具同时启用，不得给默认普通路径扫描版本使用沙箱 Entitlement。编译特性本身不启用操作系统沙箱；真实 App Sandbox 及授权生命周期仍需在带正确 Entitlement 的原生应用中验收。packaging/macos/build-mas-candidate.sh 生成未签名 Volsift.app 沙箱配置候选，不是已通过发行验收的应用。

详见 [macOS 文件访问授权架构与实现](docs/macos-file-access.md)。

## 验证

```text
cargo metadata --no-deps --format-version 1
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 后续清理计划

当前已提供只读清单计划与独立复核。计划冻结根目录、原报告索引、候选快照和回收站/隔离区规划选项；修改选择、报告、目标或授权后需要重新复核。不完整报告、失效索引、范围外或重叠路径等情况会阻止复核。确认只记录本会话“已复核”，不执行文件操作，也不提供写权限。

真实清理执行必须单独设计和验收：取得显式写权限，重新检查实时路径及文件身份，独立确认后移入系统回收站或隔离区，随后重新扫描并记录结果与审计事件。注册表、驱动、系统目录瘦身和任何提权操作不属于当前计划。详见[清理计划与复核契约](docs/prototype-feature-roadmap.md)。


## 原生界面阶段验收

详见 [2026-12-03 Linux 原生 UI 验收](docs/qa/2026-12-03-ui-acceptance.md)。这些历史记录使用原开发名及当时的文件名，保留以供追溯；不代表新身份的真实签名授权、最终视觉或发行验收已经完成。

清理计划与独立复核的本轮证据见 [2026-12-03 P4-A 验收记录](docs/qa/2026-12-03-cleanup-review.md)。该记录区分工程测试、真实 Linux 交互、合成边界场景和未验收平台。
