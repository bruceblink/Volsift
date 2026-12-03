# macOS App Store 目录授权阶段：开发验证报告

日期：2026-12-03。
基线：f9d801a087adde836d74283a5d5ecebf2697380e（PR #3 合并后）。
分支：feat/macos-access-core。
环境：Linux x86_64，Rust 1.99.1，GPUI Kit 0.11.0。Apple Silicon Rust 目标已安装；无原生 macOS、Xcode Metal 工具链和签名身份。

## 已验证的内容

- 授权核心：21 项测试通过（包含假原生后端、真实临时目录只读扫描、私有文件持久化，以及撤销与刷新竞争）。
- 完整默认工作区：52 项测试通过，2 项要求非特权环境的扫描器测试默认忽略。随后移除进程 Linux capabilities 单独运行这 2 项，全部通过。
- cargo fmt、授权核心 Clippy、默认工作区 Clippy、ui-acceptance 配置 Clippy：通过，Clippy 拒绝警告。
- Apple Silicon 目标：diskloom-access-macos 全目标 cargo check，以及 diskloom-access 和 diskloom-access-macos 全目标 Clippy：通过。macOS 专属测试仅通过类型检查，未在 macOS 执行。
- Entitlement 模板静态校验：通过。候选打包脚本 Bash 语法校验通过；Linux 执行以预期退出码 2 拒绝生成候选包；Linux 启用 mas-sandbox 以预期编译错误拒绝。
- GPUI 商店授权适配层：独立 Linux 源码副本的严格 Clippy 通过。仅检查类型、接口与所有权约束，不执行原生授权或 GUI 验收。

新增 Cargo.lock 条目仅涉及两个新 workspace crate 及桌面可选依赖，不更新已有第三方依赖版本。

## 未通过或未执行的门槛

完整商店桌面配置 Apple Silicon 交叉检查退出码 101。GPUI 依赖 gpui-pre-apple 的构建阶段没有生成 stitched_shaders.metal。未篡改该依赖，未伪造着色器，也不将原生 bridge crate 的成功检查冒充完整桌面编译通过。

待在原生 macOS + Xcode 上完成全量构建、签名及运行时验证：真实 NSOpenPanel、书签恢复与撤销、stale 和移动、只读与越权拒绝、离线卷、scope 平衡、退出行为、原生窗口交互与视觉验收。尚未生成或签署 .app，也未提交 App Store。Developer ID 独立分发不在本轮实现范围内。

## 独立适配层检查的复现方法

复制本提交至新的临时工作目录，不含 .git 和 target。仅在副本中：
1. 桌面 src 下的 Rust 文件将 all(feature = "mas-sandbox", target_os = "macos") 替换为 feature = "mas-sandbox"，删除仅针对非 macOS 的编译拒绝两行。保留 mas-sandbox 与 ui-acceptance 互斥限制。
2. 桌面 Cargo.toml 将两个 macOS 可选授权依赖移入普通 dependencies；原生桥 Cargo.toml 将 diskloom-access 移入普通 dependencies，其他 Apple 依赖仍限定 macOS。
3. 用证据目录内的 adapter-probe-deny-stub.rs.txt 替换副本中 diskloom-access-macos/src/lib.rs。此 stub 拒绝所有授权请求，不扫描目录，不授予能力。
4. 使用 Linux 目标运行 cargo clippy -p diskloom-desktop --all-targets --features mas-sandbox --locked --offline -- -D warnings。

这些修改只存在于独立测试副本，绝不提交为生产路径。生产代码仍拒绝非 macOS 的 mas-sandbox 构建。

## 验收证据

- [实际门槛结果及退出码](2026-12-03-macos-access/gate-results.json)
- [验证源码 SHA-256 清单](2026-12-03-macos-access/source-sha256.txt)
- [授权核心测试日志](2026-12-03-macos-access/core-test.log)
- [工作区测试日志](2026-12-03-macos-access/workspace-test.log)
- [非特权扫描器测试日志](2026-12-03-macos-access/scanner-unprivileged.log)
- [macOS 原生桥类型检查](2026-12-03-macos-access/mac-bridge-check.log)
- [完整 macOS 桌面编译阻塞日志](2026-12-03-macos-access/mas-desktop-check.log)

实现及边界参见 [macOS 文件访问授权架构与实现](../macos-file-access.md)。本报告表示阶段开发及可执行门槛的真实状态，不表示 macOS 商店候选验收完成。
