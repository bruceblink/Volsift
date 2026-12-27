# Volsift

**Local-first disk space analyzer and safe cleanup planner built with Rust and GPUI.**

Volsift 是一个本地优先的跨平台磁盘空间分析工具。通过目录容量可视化、开发产物识别和可复核的清理计划，帮助用户了解存储空间的使用情况。名称来自 Volume（存储卷）与 Sift（筛选、辨识）。

项目以 macOS 为优先平台，采用 Rust 和 GPUI Kit 实现原生桌面界面，并提供只读命令行扫描。2026-12-09 确定采用 macOS 独立分发，不上架 Mac App Store。商业发行计划采用 Developer ID 签名、Hardened Runtime 和 Apple 公证；开发主线集中于安全清理与恢复。

- [项目仓库](https://github.com/bruceblink/Volsift)
- [开发路线图](docs/prototype-feature-roadmap.md)
- [产品身份与迁移](docs/product-identity.md)
- [变更日志](CHANGELOG.md)
- [macOS 构建与部署手册](docs/deployment.md)
- [Release 发布规范](docs/release-policy.md)

本项目采用独立实现，不复制或整合其他磁盘工具的受限源码、资源或品牌。原开发名为 Diskloom；正式商标及 Apple App ID 注册仍待核验。

## 软件界面

以下截图来自 2026-12-11 P7 第三轮已通过六项 CI 验收的同一源版本 Volsift 原生 GPUI Kit 窗口，不是设计效果图。macOS 使用实际扫描临时验收夹具的独立分发验收构建，实际内容区 1320 × 850；Linux 大规模真实扫描使用 1320 × 850 窗口。这些截图保留第三轮原始证据；第四轮已完成 macOS 三档尺寸与 200% 文本放大专项，见下文最新验收状态。极端路径与完整滚动可达性仍待验收。

### macOS 磁盘概览与目录空间旭日图

![Volsift macOS 原生磁盘概览与目录空间旭日图](docs/screenshots/macos-overview.png)

### macOS 发现项

![Volsift macOS 原生发现项列表](docs/screenshots/macos-findings.png)

### macOS 清理预览

![Volsift macOS 原生清理预览](docs/screenshots/macos-cleanup-preview.png)

三张截图来自同一次真实只读扫描及预览交互；验收构建禁用实际清理执行，夹具未被修改。

### Linux 大规模真实文件系统扫描

![Volsift 20 万目录项真实扫描结果](docs/screenshots/real-scan.jpg)

实际只读扫描 200,000 个目录项的临时验收夹具。逻辑长度不等同于实际磁盘占用或可释放空间。

[截图来源、文件摘要与验收记录](docs/screenshots/README.md) · [P7 逐页原生窗口验收](docs/prototype-feature-roadmap.md)

## 当前范围

- CLI 支持只读扫描当前工作目录或用户明确选择的目录；桌面端必须先明确选择扫描目录。
- 识别带有项目标记的 `node_modules`、Rust `target`、Gradle 缓存和 Xcode `DerivedData`。
- 扫描器不读取文件内容、不跟随符号链接、不修改文件、不提权、不上传数据。macOS 沙箱扫描构建不提供实际清理执行。
- 通过目录深度和目录项数量限制扫描资源，并把权限错误作为可见警告。
- macOS 是唯一日常必验平台；Windows 和 Linux 保留现有适配与测试，按条件和时间手动补验，不阻塞 macOS 主线。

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

GUI 通过后台扫描服务获取报告。P4 同卷隔离、受控恢复及 macOS 同卷单项系统回收站已验收；P5 会话活动与清理审计、P6 设置与重启恢复已验收。P7 第三轮三平台三档窗口尺寸、macOS/Windows 共 48 张实际窗口图及 24 次发现项焦点几何、Linux 三档 21 张窗口图均已验收并合并；P7 第四轮已通过 macOS 100%—200% 文字大小切换、设置持久化、三档窗口及 200% 最小窗口原生交互专项并合并（PR #65，32 张实际原生截图、16 次发现项焦点几何）；Linux/Windows 后续兼容性测试按需进行。完整滚动与 Tab 顺序、macOS 极端路径及路径复制精确性仍待第五、六轮验收。macOS 沙箱兼容配置保持只读。扫描事件通过有界通道按批更新界面，并显式让出调度，避免扫描线程阻塞窗口。

## 开发验收平台

自 2026-12-12 起，常规 PR 自动运行 macOS 原生验收及完整清理安全契约；Linux 和 Windows 不再默认消耗 CI 运行资源。两套 GitHub Actions 工作流的手动运行入口均提供 platform 参数（macos、linux、windows、all），默认 macos。其他平台的失败与未运行项目仍单独记录；任何影响 macOS 或共享正确性、安全契约的缺陷仍须修复。签名、公证与发行另行验收。

## v0.1.0 已知发行问题

首个预览版已发布，但收到 macOS 下载后“已损坏，无法打开”的报告。建议暂时不要使用该安装包进行真实清理。摘要验证不代表 Gatekeeper 认可；本地开发构建仍可使用。详见 [部署手册的诊断与修复说明](docs/deployment.md#v010-下载后无法打开的已知问题)。可信签名及公证延期不等于可以省略应用包完整性签名和首次启动验收。

## 版本与发布状态

Cargo 工作区当前版本为 `0.1.1`，为修复版开发候选；已发布的首版仍为 v0.1.0 Developer Preview。冻结版本说明见 [CHANGELOG.md](CHANGELOG.md)；实际发布状态及下载资产以 [GitHub Releases](https://github.com/bruceblink/Volsift/releases) 为准，不以版本标题代替发行验收。未完成的 P7 增量不纳入首版。P7 第四轮 macOS 原生验收已完成；第五轮设置页和六项主导航滚动及 Tab/Shift+Tab 键可达性已通过 macOS 原生验收并合并（PR #67）。详情抽屉固定操作栏及双向键盘焦点（PR #75）、正文首末滚动可达性（PR #76）均已通过 macOS 原生验收并合并。扫描页正文滚动（PR #77）已通过 macOS 原生验收并合并。第五轮仍需验收其余页面滚动及键盘可达性，当前候选针对扫描页正反向 Tab 及焦点自动揭示。第六轮极端路径、完整发布构建和签名、公证验收仍待完成。

开发预览发行必须先完成独立版本准备 PR，合并后对精确 `main` 提交运行两套 macOS CI 和 DMG 安装副本验收，生成候选产物。真实 Mac 下载、签名、首次打开及再次启动和只读扫描验收后，手动晋级同一候选 DMG；仅通过源提交、测试记录、摘要和产物门禁后才创建 Tag `vMAJOR.MINOR.PATCH`。GitHub Release 先保持草稿，核验下载资产及摘要，再公开为 Pre-release。当前不提供容器镜像；若未来增加镜像，须另验不可变 digest；可信签名和来源证明延期至商业发行。详见 [Release 发布规范](docs/release-policy.md) 与 [macOS 构建与部署手册](docs/deployment.md)。

## GPUI Kit 版本

桌面层使用 GPUI Kit 1.1.0（Cargo 约束为 `~1.1.0`，锁定当前稳定版本，后续稳定升级需独立验收），默认后端为官方 GPUI 0.3.0。GPUI Kit 统一提供 GPUI、平台和组件库依赖，未启用 GPUI Fast。桌面构建要求 Rust 1.100.0。界面状态与扫描核心保持独立，当前已接入后台扫描、平台目录选择和卷级容量读取。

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

## macOS 独立分发

Volsift 不上架 Mac App Store。正式版本使用默认桌面构建，不要求启用 App Sandbox。规划采用独立官网销售、Developer ID Application 签名、Hardened Runtime、Apple 公证和 DMG 分发；后续可接入 FastSpring 支付及 Homebrew Cask 安装。购买平台、正式发行打包自动化、签名凭据、公证和发布尚未验收；当前本地命令只构建二进制；发行工作流负责开发版 DMG，商业签名及公证延期。发行步骤及阻塞条件见 [macOS 构建与部署手册](docs/deployment.md)。

```bash
cargo build --locked --release -p diskloom-desktop --no-default-features
```

普通 OS 权限仍受 macOS TCC、SIP、文件所有权和 ACL 限制。安全清理必须独立选择源与同卷隔离区、明确执行确认、实时身份检查、禁止覆盖移动、持久化收据及重新确认恢复；不自动提权或删除。

历史 `mas-sandbox` 只读书签支持与 `packaging/macos/build-mas-candidate.sh` 保留为可选兼容/研究配置，不再作为发行路线或日常 CI 门槛；该配置继续禁止清理执行，不允许静默回退至普通路径权限。历史 ADR 和证据保留。详见 [macOS 文件访问授权架构与实现](docs/macos-file-access.md)。

## 验证

```text
cargo metadata --no-deps --format-version 1
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 安全清理与恢复（P4 已验收）

默认 Linux/macOS 桌面已接入受控同卷隔离与恢复。清单复核仅冻结报告，不授予写权限。实际执行重新选择原扫描根和独立同卷隔离根，通过实时身份、规则、完整统计及范围预检后，单独展示全部原位置和目标位置并请求确认。单次最多 17 个候选，原子禁止覆盖移动，持久记录意图及结果，取消或不确定状态停止后续条目。隔离不立即释放磁盘空间。

清理页支持读取持久收据、选择历史操作、重新选择双根并复核实际位置，以及独立确认后的 V1/V2 单项恢复。完成、失败或取消后，旧扫描报告不再用于执行；需要重新只读扫描。Windows 和历史 mas-sandbox 只读配置暂不接入实际操作，ui-acceptance 验收版本保持只读。默认 macOS 独立分发构建还支持单项同卷原生系统回收站：再次选择原扫描目录、独立确认、实时校验、保存独立意图及结果收据，不自动恢复、重试、清空回收站或回退到永久删除。

私有收据保存在用户主目录的 .volsift-cleanup-v1 中。已有配置不完整、损坏或被替换时失败关闭。当前配额最多保留 42 个活动操作，不自动回收历史；扫描范围不得包含私有收据存储，且必须与隔离区分离。默认独立分发不提权、不永久删除、不绕过 macOS TCC、SIP 和文件权限。三平台清理契约与原生 CI 已通过；默认 macOS 实际窗口已验证隔离、恢复、单项系统回收站、重新扫描及收据一致性。外置卷、批量系统回收站及应用内回收站恢复不在当前范围。详见 [原型功能开发路线](docs/prototype-feature-roadmap.md)。

## 原生界面阶段验收

详见 [2026-12-03 Linux 原生 UI 验收](docs/qa/2026-12-03-ui-acceptance.md)。这些历史记录使用原开发名及当时的文件名，保留以供追溯；不代表新身份的真实签名授权、最终视觉或发行验收已经完成。

清理计划与独立复核的本轮证据见 [2026-12-03 P4-A 验收记录](docs/qa/2026-12-03-cleanup-review.md)。该记录区分工程测试、真实 Linux 交互、合成边界场景和未验收平台。

开发阶段发行以 [Release 发布规范](docs/release-policy.md) 为准：可信签名、公证、SBOM 和来源证明不是开发版门禁；商业发行仍须另行验收。

### macOS 应用图标

原生应用包使用与侧栏一致的青蓝三层叠片标志。图标由仓库内 `packaging/macos/render-app-icon.py` 确定性生成，`build-app-icon.sh` 使用 macOS 自带 `iconutil` 转为多分辨率 `Volsift.icns`。完整资源在发行包签名前写入；实际 DMG 验收检查资源完整性及签名。不会修改现有 v0.1.1 候选包。
