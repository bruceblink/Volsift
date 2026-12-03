# 2026-12-03 清理计划与独立复核验收（P4-A）

## 验收结论

本轮完成只读清理计划与独立清单复核。7 项工程检查通过，109 项不同测试通过。Linux 原生窗口已验证真实扫描、跨页选择、冻结复核、取消、确认、目标与选择变更失效、重新扫描失效，以及 980 × 640 窗口滚动和完整路径复制。

本次没有清理执行器。系统回收站和隔离区仅为规划选项。“已复核”不提供文件写权限，也不是未来执行器的执行确认。整个 P4 尚未完成。

## 版本与环境

- 基线：`326a5bbf54acc09c22568bc4f210a6ecbf5fc2bf`。
- 本地功能提交：`6198f6efdb941d0781648f0e20d9929ff1af2af1`。
- 远端功能提交：`b4f22c4ea66df94d331c1ec54b7c07e69e6e974e`。
- 两个功能提交的完整源树相同：`6391aa406e7ed0f36f6d9cca4c1e112b44d5e511`。
- 原生二进制 SHA-256：`306a0f355c23832857ccca2b4ff3a07e132e59a4412616d620244f9f409da972`。
- Linux x86_64；Rust 1.99.1；GPUI Kit 0.11.0。
- 原生二进制使用 `ui-acceptance` 构建。真实目录流程未设置合成场景；部分报告流程单独启用合成场景并显示明确标识。
- 37 个源码和 Cargo 文件在工程检查、原生构建与隔离类型检查后按 SHA-256 复核一致。后续证据提交只增加验收资料和文档链接。

版本记录见 [native-version.json](2026-12-03-cleanup-review/native-version.json)，源码哈希见 [source-sha256.txt](2026-12-03-cleanup-review/source-sha256.txt)。

## 工程检查

[gate-results.json](2026-12-03-cleanup-review/gate-results.json) 记录实际命令、退出码和适用范围。

- `cargo fmt --all -- --check`：通过。
- `cargo test --workspace --locked --offline`：107 通过，0 失败，2 个权限相关测试默认忽略。
- 两个忽略测试在移除文件访问能力的进程中单独执行：2 通过，0 失败。与工作区结果合计 109 项不同测试通过。
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`：通过。
- `cargo clippy -p diskloom-desktop --all-targets --features ui-acceptance --locked --offline -- -D warnings`：通过。
- `cargo build -p diskloom-desktop --features ui-acceptance --locked --offline`：通过。
- 隔离 Linux 副本中的 `mas-sandbox` adapter 类型与严格 Clippy 检查：最终退出码 0。

本轮包含 14 项核心清单回归和 12 项桌面复核生命周期及分页回归。测试覆盖完整/部分/失败/忙碌报告、重复和过期选择、根本身与范围外路径、重复和重叠目录、原生非 Unicode 路径、u128 合计、冻结快照、token 不复用、迟到确认、取消后重开、任务退出边界、浏览操作保持计划，以及 100,003 项结果的分页边界。

100,003 项测试验证索引和每页元素上限，不是原生大列表延迟测量。

## 隔离类型检查的范围与修正

探针使用失败关闭的 macOS bridge 替身，只检查适配代码的类型和 lint。它不运行 AppKit/Foundation，也不验证 macOS App Sandbox、安全书签或系统权限。

前两次探针退出 101。首次共享缓存没有重新检查 bridge 副本；刷新副本修改时间后，发现探针准备漏迁移了替身需要的单一依赖。按既有探针方法修正隔离副本后，最终检查重新编译所有相关工作区依赖并通过。生产源未修改，也未放宽 lint。

准确变换和输入哈希见 [adapter-probe-manifest.json](2026-12-03-cleanup-review/adapter-probe-manifest.json) 与 [adapter-probe-diff.patch](2026-12-03-cleanup-review/adapter-probe-diff.patch)。两次失败日志和最终通过日志均已保留。

## Linux 原生交互验收

实际操作记录见 [native-observations.json](2026-12-03-cleanup-review/native-observations.json)。

真实目录通过系统目录选择器明确选择。扫描得到 24 个候选目录、96 个目录项和 0 条警告。测试夹具含 12 个依赖目录和 12 个构建产物目录。

1. 空选择时，清单显示阻止原因，复核入口禁用。全部候选分为 2 页，每页最多 20 项。
2. 在第一页选择 `project-04/target`，在第二页选择 `project-18/target`。仅已选视图保留这两个原报告对象。
3. 独立复核页显示 2 项、22,528 字节，根目录、系统回收站规划目标和候选快照正确。
4. 返回修改不留下已复核状态。确认后回到清理预览，显示已复核状态和撤销入口。
5. 切换到隔离区规划目标，旧复核立即失效。再次复核显示隔离区目标。
6. 确认后移出一个候选，旧复核立即失效。撤销复核操作有效。
7. 在 980 × 640 窗口中，复核操作栏保持可见，正文可滚动。复制完整中文空格路径与预期逐字一致，见 [clipboard-result.json](2026-12-03-cleanup-review/clipboard-result.json)。
8. 重新扫描后，旧选择、计划和已复核状态均清空。
9. 单独的部分报告合成场景显示明确的“UI 验收夹具 · 合成数据”标识。报告不完整和单项部分统计的原因可见，复核入口禁用，点击不能进入第二步。长无空格路径在 980 × 640 窗口中完整换行显示。

测试目录的 48 个文件在操作前后路径、长度和 SHA-256 均保持不变。没有新增、丢失或变更文件，见 [fixture-integrity.json](2026-12-03-cleanup-review/fixture-integrity.json)。

代表性截图：

- [清理预览与空选择](2026-12-03-cleanup-review/cleanup-selection-empty.jpg)
- [第二页与跨页选择](2026-12-03-cleanup-review/cleanup-page2.jpg)
- [仅已选清单](2026-12-03-cleanup-review/cleanup-selected-only.jpg)
- [冻结清单复核](2026-12-03-cleanup-review/cleanup-review-trash.jpg)
- [确认已复核](2026-12-03-cleanup-review/cleanup-confirmed-trash.jpg)
- [规划目标变化使复核失效](2026-12-03-cleanup-review/cleanup-destination-invalidated.jpg)
- [隔离区规划目标复核](2026-12-03-cleanup-review/cleanup-review-quarantine.jpg)
- [选择变化使复核失效](2026-12-03-cleanup-review/cleanup-selection-invalidated.jpg)
- [980 × 640 复核页滚动](2026-12-03-cleanup-review/cleanup-review-compact-scrolled.jpg)
- [重新扫描清空旧计划](2026-12-03-cleanup-review/cleanup-rescan-invalidated.jpg)
- [部分报告阻止复核](2026-12-03-cleanup-review/cleanup-partial-blocked.jpg)
- [紧凑窗口长路径完整换行](2026-12-03-cleanup-review/cleanup-partial-compact-scrolled.jpg)

## 源码审查与剩余范围

独立源码审查未发现本增量的阻塞性问题，范围见 [source-review.md](2026-12-03-cleanup-review/source-review.md)。这不是 GitHub 人工批准，也不能替代原生平台验收。外部自动审查状态在合并前另行读取，未取得最终结果时不标记通过。

仍待独立实现或验证：

- 真实回收站或隔离区执行、显式写授权、专用执行确认、实时路径和文件身份检查、失败审计、恢复与清理后重新扫描。
- 原生 macOS、实际 App Sandbox 与 Windows 运行。
- 超过 20 项冻结清单的原生复核翻页，以及本轮未重复操作的换根和扫描 worker 活动期间取消。候选列表两页翻页已在原生窗口验证；其他相关状态由工程测试覆盖。
- 极大选择集的实际 UI 响应时间。
- 完整键盘和辅助功能验收，以及与设计原型的逐项视觉对照。

本轮没有创建 Release，也没有发布安装包。
