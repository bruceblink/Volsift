# Volsift

**Local-first disk space analyzer and safe cleanup planner built with Rust and GPUI.**

Volsift 面向 macOS、Windows 和 Linux。它帮助用户浏览磁盘空间、定位目录中的文件、识别开发产物，并在允许的平台上复核和执行安全清理。普通扫描只读取元数据。macOS 临时 Cargo 缓存专用查找限量读取 Cargo 缓存标记头。应用不提权，不上传数据。

项目采用 Rust 和 GPUI Kit 构建桌面界面，并提供只读命令行扫描。三平台是产品目标。macOS 是当前日常原生必验平台，Windows 和 Linux 按条件通过手动 CI 补验。平台适配代码存在不表示原生验收已经完成。

- [产品与界面设计](DESIGN.md)
- [开发计划](01-development-plan.md)
- [架构与安全设计](02-architecture-and-security.md)
- [三平台统一开发路线](docs/prototype-feature-roadmap.md)
- [产品身份与迁移](docs/product-identity.md)
- [macOS 菜单栏与后台运行](docs/03-macos-menu-bar-and-background.md)
- [macOS 文件访问授权](docs/macos-file-access.md)
- [变更日志](CHANGELOG.md)
- [macOS 构建与部署手册](docs/deployment.md)
- [Release 发布规范](docs/release-policy.md)

## 当前能力与规划

当前桌面提供概览、扫描、发现项、清理预览、活动和设置。扫描支持用户明确选择的单根目录，识别带项目标记的开发产物，并显示权限错误、取消及统计限制。目录逻辑大小不等于实际磁盘占用或可释放空间。扫描器不跟随符号链接，不修改文件。

开发产物快速检查对有项目标记的 `node_modules`、`target` 和 `.gradle` 只显示目录汇总节点。用户可统计单项或当前范围。没有大小时显示“待统计”，本会话同范围和设置下的旧值附时间并标为“待核验”。快查和单项报告仅供浏览。清理前须重新完整扫描并重新选择、复核。平台原生验收状态见开发路线。

| 平台 | 当前能力 | 未完成范围 |
| --- | --- | --- |
| macOS | 已接入真实目录树、同卷隔离与恢复、单项系统回收站。已有菜单栏和后台只读扫描代码。 | 原生交互、通知和登录启动按实际验收记录判断。商业签名与公证另行验收。 |
| Windows | 可显示卷容量、候选扫描及只读预览。 | 默认真实目录树尚不可用，未接入写操作。 |
| Linux | 已有同卷隔离与恢复代码。 | 文件管理器、系统回收站和后台能力须按发行版补验。 |

清理清单复核仅冻结报告，不授予写权限。受支持的隔离操作须重新选择原扫描根和独立同卷隔离根，实时核验并单独确认。单次最多 17 项，禁止覆盖目标，持久记录结果。隔离通常不会立即增加可用空间。恢复须核对收据和实际位置，并单独确认。Windows 和历史 macOS 沙箱配置保持只读。

私有收据保存在用户主目录的 `.volsift-cleanup-v1` 中，最多保留 42 个活动操作。配置损坏或身份变化时停止操作，不自动清除历史。应用不提权、不永久删除、不清空系统回收站。系统权限、文件占用或无法核验时显示原因并停止相关操作。规划在处理后重新读取同卷可用空间，不能用选中目录大小代替实际变化。

目标界面将整理为空间分析、清理清单、记录与恢复三个入口。按目录、大文件和开发项目三个视图共用单根报告。已识别产物默认只显示目录汇总，未知大小显示待统计。Windows 系统盘快查、可选本地索引与增量核验等能力按唯一开发队列推进，尚未实现的功能以路线图状态为准。

macOS 独立分发版可在概览打开“查找临时 Cargo 缓存”。先核对并确认系统临时目录范围，再从结果中选择一个构建根扫描。查找最多向下 5 层，跳过仍被进程使用的构建根。专用扫描只接受至少 24 小时未修改的缓存，并包括隐藏条目。单根最多统计 20 万项，实际数量也受扫描设置限制。扫描不完整时禁止清理。发现项仅包含该根下指定的编译缓存子目录。

清理须在清单中选择、复核、重新选择源根并独立确认。执行前仍须通过现有预检的目录项、深度和路径预算。含硬链接的缓存须逐项移入系统废纸篓。废纸篓与隔离均可能不会立即增加可用空间。系统废纸篓的恢复由 macOS 管理。

## 项目结构

```text
crates/diskloom-core       领域类型和扫描事件
crates/diskloom-cleanup    清理授权、预检和恢复记录
crates/diskloom-access     授权目录记录和撤销协调
crates/diskloom-access-macos  macOS 只读书签和目录选择
crates/volsift-macos-native  macOS 原生菜单栏与系统接口
crates/diskloom-rules      纯规则匹配
crates/diskloom-scanner    有界、可取消的只读扫描
crates/diskloom-cli        文本或 JSON 扫描入口
apps/diskloom-desktop      GPUI Kit 桌面界面
```

Rust 内部包名和路径保留 diskloom-*，以维持工程和历史数据兼容。公开命令行名称为 `volsift`，桌面可执行文件为 `volsift-desktop`。

## 本地运行

桌面层使用 GPUI Kit 1.1.0，默认后端为 GPUI 0.3.0。桌面构建要求 Rust 1.100.0。按仓库声明安装工具链。

```bash
git clone https://github.com/bruceblink/Volsift.git
cd Volsift
cargo run -p diskloom-cli --bin volsift -- scan /path/to/project
cargo run -p diskloom-cli --bin volsift -- scan --json /path/to/project
cargo run -p diskloom-desktop --bin volsift-desktop
```

macOS 14 或更高版本需要可用的 Xcode Command Line Tools。真实 Dock 和菜单栏验收应启动应用包。以下脚本先构建本地调试版本，成功后停止本仓库调试实例，再更新调试包并打开一个窗口。构建失败时保留旧实例和应用包。其他工作目录的实例不受影响。

```bash
packaging/macos/build-debug-app.sh --open
```

窗口支持选择目录和只读扫描。发现项预览不直接修改文件。定位或复制路径不会增加文件访问权限。非 Unicode 路径以无损编码显示，编码前缀为 `unix-bytes-hex:` 或 `windows-utf16-hex:`。编码文本不能直接作为文件管理器路径使用。

## 工程验证

```text
cargo metadata --no-deps --format-version 1
cargo fmt --all -- --check
cargo check --workspace
cargo build --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

常规 PR 以 macOS 原生和清理安全检查为主。两套 GitHub Actions 工作流支持手动选择 macos、linux、windows 或 all。未运行或失败的其他平台检查须单独记录。影响共享正确性或清理安全的问题仍须修复。

## 版本与发行

工作区版本为 `0.1.1` 开发候选。已发布版本及资产以 [GitHub Releases](https://github.com/bruceblink/Volsift/releases) 为准。v0.1.0 Developer Preview 曾收到 macOS 下载后“已损坏，无法打开”的报告。建议暂时不要使用该安装包进行真实清理。摘要验证不能证明 Gatekeeper 已认可。详见[部署手册](docs/deployment.md#v010-下载后无法打开的已知问题)。

macOS 采用独立分发，不上架 Mac App Store。历史 `mas-sandbox` 配置保留只读兼容能力，不提供清理执行。开发版发行须先合并版本准备 PR，再对精确 main 提交完成两套 macOS CI、候选包和真实 Mac 下载、首次打开及再次启动验收。人工晋级同一候选后，按[发布规范](docs/release-policy.md)核验 Tag、草稿资产和摘要，再发布。商业发行的 Developer ID 签名、Hardened Runtime 和公证须另行验收。开发构建不能代替发行验收。

macOS 图标由仓库内脚本生成，应用包资源及签名随实际候选验收。具体操作见 [macOS 构建与部署手册](docs/deployment.md)。
