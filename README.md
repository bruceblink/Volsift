# Diskloom

Diskloom 是一个跨平台、本地优先的磁盘分析与安全清理工具。名称目前只是开发名称，公开发布前需要重新检查商标、包名和同名软件。GitHub 上已经存在多个 `Diskloom`/`DiskLoom` 项目，其中包含磁盘分析工具，因此本仓库暂不承诺这个名称可用于发布。

首个版本融合两类公开产品理念：识别开发产物与依赖目录的 `npkill` 能力，以及磁盘分析、应用缓存、AI 工具和模型存储目录的功能方向。实现使用独立 Rust 代码，不复制或整合 LightC 的受限源码、资源或品牌。LightC 的源码与资源不属于本项目输入。

## 当前范围

- 只读扫描用户明确选择的目录。
- 识别带有项目标记的 `node_modules`、Rust `target`、Gradle 缓存和 Xcode `DerivedData`。
- 默认不读取文件内容、不跟随符号链接、不删除文件、不提权、不上传数据。
- 通过目录深度和目录项数量限制扫描资源，并把权限错误作为可见警告。
- macOS 优先验证；Windows 和 Linux 保留平台适配边界。

当前字节数是普通文件的逻辑大小估算，候选目录内部按文件身份去重，不代表实际磁盘占用或可释放空间。扫描上限、权限错误、取消或身份不可用会显式标记部分结果。

## 项目结构

```text
crates/diskloom-core       领域类型、扫描事件和安全边界
crates/diskloom-rules      纯规则匹配，不访问文件内容
crates/diskloom-scanner    有界、可取消、只读的文件系统扫描
crates/diskloom-cli        文本或 JSON 扫描入口
apps/diskloom-desktop      NSH 原生桌面启动壳
```

GUI 只订阅扫描服务产生的事件。GUI 不直接执行文件系统操作，清理执行器尚未加入工作区。

## NSH 版本

桌面层固定使用官方稳定版 `NSH v0.7.2`，对应官方发布提交 `0c29b5e3351128f489fe53bfb167160801707191`。版本来源：

- [NSH v0.7.2 Release](https://github.com/longbridge/nsh/releases/tag/v0.7.2)
- [NSH Rust 文档](https://nsh.dev/docs/rust)
- [NSH Getting Started](https://nsh.dev/docs/getting-started)

NSH CLI 当前未安装。可以在以后安装 CLI 后使用 `nsh run apps/diskloom-desktop --target macos`；当前工作区直接使用官方 Rust 平台 API，因此不依赖 CLI 才能编译。

## 本地运行

在 macOS 14 或更高版本上，先确认 Xcode Command Line Tools 可用，再运行：

```text
cargo run -p diskloom-cli -- scan /path/to/project
cargo run -p diskloom-cli -- scan --json /path/to/project
cargo run -p diskloom-desktop
```

桌面启动会打开 NSH 原生窗口。首版窗口只展示产品范围和安全边界，扫描界面会在后续迭代接入独立 worker。

## 验证

```text
cargo metadata --no-deps --format-version 1
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 后续清理计划

清理功能必须单独设计和验收：先展示清单和二次确认，再把文件移入系统回收站或隔离区，随后重新扫描并记录实际释放空间和审计事件。注册表、驱动、系统目录瘦身和任何提权操作不属于当前计划。

