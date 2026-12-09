# Volsift CI 编译缓存与原生验收优化

日期：2026-12-09。用户要求删除冗余步骤，降低 CI 的关键路径耗时。此为独立工程优化，不扩大清理权限、不改变发布配置、不调整性能阈值。

## 实际历史基线

PR #37 的 [P1-S4 原生验收](https://github.com/bruceblink/Volsift/actions/runs/48218434219) 三个作业的原始 GitHub 日志均已读取。时间为首末作业日志时间戳之差，不包含排队。

| 作业 | 原始作业耗时 | 主要编译瓶颈 |
| --- | ---: | --- |
| macOS | 16 分 51 秒 | MAS Debug 测试构建 5 分 29 秒；MAS Release 构建 9 分 04 秒；AX 夹具 Release 重构建 15.59 秒 |
| Linux | 9 分 26 秒 | Release Clippy 1 分 26 秒；Release 桌面测试构建 5 分 12 秒 |
| Windows | 7 分 47 秒 | Debug 全目标 check 1 分 49 秒；Release 正常构建 5 分 06 秒；UIA 夹具重构建 8.84 秒 |

[专项 CI](https://github.com/bruceblink/Volsift/actions/runs/48218434215) 三个平台各约 33–43 秒。优化重点是原生 GPUI 依赖构建，而不是盲目增加每个短作业的缓存传输成本。

## 优化实施

1. 原生桌面构建统一采用 Release。macOS 保留 MAS 独立特性、完整原有库测试与正常 Release 构建，在相同特性和 profile 下复用依赖；不再额外编译一套桌面 Debug 依赖。Windows 以正常 Release 全目标 build 替代 Debug 全目标 check + Release build；继续独立编译 ui-acceptance 夹具。Linux 保留 Release 库测试、布局 probe、严格 Clippy 与真正运行的性能测量，先完成完整编译再 Clippy，实际复用情况由 CI 日志判定。普通轻量 core/scanner 测试保留原测试 profile。现有源码未使用 debug_assertions 条件分支；桌面 Debug 特定行为不是本自动化门禁的覆盖范围。
2. 三个原生作业分别使用固定 Swatinem/rust-cache v2.9.3 提交 d1527c8f67ef9af357290475d4af4b0fab8f12e0。缓存 Cargo registry/git 依赖和编译后的第三方依赖，不缓存 workspace crates 或 Cargo 工具二进制，失败不保存。键隔离 job、OS/架构、Rust 工具链、依赖清单/锁文件、编译环境、runner image 与原生 ABI（Linux 安装包版本；macOS 系统/Xcode/SDK 版本）。Cargo 仍须执行 locked 构建和全部测试，不将 cache hit 视为成功，不复用旧验收附件。主线在依赖或 CI 配置变更后通过 push 预热，普通源码合并不重复触发整套主线 CI。主线缓存可供后续 PR 读取；同仓库 PR 的新缓存只能供该 PR 复用。外部 fork 不保存缓存。不采用 pull_request_target。不缓存凭据或签名材料。Runner 镜像变化、缓存过期/驱逐或依赖变更可能重新冷编译；必要时在 main 手动运行现有 workflow_dispatch。缓存压缩/传输有成本，需要实测净收益。
3. 专项 workflow Linux 完整测试集合一次运行，去掉随后又会执行的 access/filesystem/plan/journal 定向重复测试。macOS 单次 libtest 多过滤器运行原四组测试，Windows 保留原 portable preflight。仅 Linux 安装专项所需的 Rustfmt/Clippy。Linux 私有挂载命名空间不可用时不构建无法实际运行的 probe，仍运行 Python 测试并保存 not_run_environment 证据；实际挂载可用时仍必须编译并执行探针。保留 Linux 严格 cleanup Clippy、格式、Entitlement 及完整相关回归。
4. 保留两个工作流及原六个 job 名称。普通 Markdown、历史截图及生成的 QA 证据不会单独触发原生构建；代码、依赖、锁文件、执行配置、原生验收脚本及 fixtures、相关打包与权限配置仍触发适用工作流。新增 CLI 和 Entitlement 等专项实际输入路径。相同 PR 的旧提交自动取消；不同 PR 和 main 不相互取消。当前 main 未配置 required status checks（公开分支元数据和现行 ruleset 仅显示删除/非快进规则）；未更改仓库保护配置。若后续启用强制状态检查，需改为始终触发的轻量门禁/条件作业，避免路径过滤导致文档 PR 的 required check 永久 Pending。
5. Linux 保留原 apt 包清单，只安装当前 runner 缺失的包，不对已具备的环境反复升级。不缓存系统包或跳过原生依赖确认。

## 不变的门禁

保留三平台原生构建，Linux 真窗口 1 万、10 万、20 万目录项、60 次 hover/30 次展开采样，P95 50 ms 目标与 100 ms 聚合展开阻断门槛；保留 X11、AX、UIA、macOS 实际只读挂载与已签名沙箱拒绝、非 root 权限回归、原专项真实挂载和进程中断场景。原生 Release 仍使用正常 Cargo release profile，不为 CI 更改生产编译参数。

## 本地检查与尚待验证

- actionlint 1.7.11 对两个工作流通过；17 个 Bash 多行脚本语法检查通过（PowerShell 仍由 Windows 原生 CI 验证）。
- 实际 cleanup 测试二进制列出的原四个测试过滤组并集与新单次多过滤器集合相等：107 个测试入口，包含 3 个由父测试调用的内部忽略子进程入口；完整 cleanup 清单 114 个入口。
- 新 Linux 专项完整命令 167 项相关 Rust 测试通过（111 项 cleanup、3 个内部忽略入口、3 个独立 scanner 权限测试保持原单独执行条件）；严格 Clippy、Rustfmt、Entitlement 检查通过。五组 QA Python 测试共 18 项通过。使用模拟 dpkg-query/sudo 验证全安装与缺失单包分支，不修改 Sprite 的系统依赖。
- 优化后 GitHub 冷缓存、缓存大小及命中率、同 head 暖缓存复跑和端到端时延尚待实际原生 CI；不以预计收益代替实测。应比较同一 head、相同 runner 镜像和等价功能门禁的两次运行，检查 cache restore/save 耗时、Cargo 编译耗时、作业总耗时和缓存是否跨主线/PR 生效，不能用已缓存产物跳过测试。初始首次保存可能抵消部分节省。

## 实际验收与合并（2026-12-09）

[PR #39](https://github.com/bruceblink/Volsift/pull/39) 已合并至 857a904dd170f7c5f74c39722df882d49aaf2d74，验收树 902206cc28b8a02da1034d29fb326f1f6d98199c 与 main 合并树一致。专项 CI 48229730069、原生 CI 48229730107 六项成功。以 [PR #38 同源代码原生 CI](https://github.com/bruceblink/Volsift/actions/runs/48226128249) 为基线，使用相同 runner image 版本；首末日志时间戳差，不含排队。

| 平台 | 原始（秒） | 冷缓存（秒） | 暖缓存（秒） | 暖缓存相对基线缩短 |
| --- | ---: | ---: | ---: | ---: |
| Linux | 497 | 576 | 210 | 57.7% |
| macOS | 731 | 536 | 89 | 87.8% |
| Windows | 632 | 440 | 105 | 83.4% |

三个独立暖缓存复跑日志：[Linux](https://github.com/bruceblink/Volsift/actions/runs/48229730107/job/148057230264)、[macOS](https://github.com/bruceblink/Volsift/actions/runs/48229730107/job/148056424539)、[Windows](https://github.com/bruceblink/Volsift/actions/runs/48229730107/job/148058846481)，均精确缓存命中且实际测试、原生安全和性能门禁通过。原始最长作业 731 秒、分平台暖缓存实测最长 210 秒，对应关键路径估算缩短 71.3%，不是同一次并发工作流总耗时。Linux 暖缓存 20 万项展开 P95 41.011728 ms；未改变生产编译配置或门禁。原始/冷缓存单次 runner 性能有波动。

main [自动预热运行 48232594949](https://github.com/bruceblink/Volsift/actions/runs/48232594949) 三个平台全部通过；三个 job 均报告冷缓存并完成上传，Linux 873897821、macOS 682563023、Windows 650118047 字节。后续新 PR 仍需以真实日志确认是否读取了 main 缓存，不能仅凭 main 上传成功登记跨分支命中。

### 首个后续功能 PR 的实际跨分支缓存验证（2026-12-09）

[PR #40](https://github.com/bruceblink/Volsift/pull/40) 的 [原生 CI 48235067869](https://github.com/bruceblink/Volsift/actions/runs/48235067869) 与专项 CI 48235067891 六项均成功。三个原生 job 均报告精确键 full match=true，恢复字节数与 main 48232594949 新上传的缓存一致（Linux 873897821、macOS 682563023、Windows 650118047），实际验证了 main→新 PR 缓存复用。首末日志差：Linux 200 秒、macOS 92 秒、Windows 132 秒；三者均实际执行原生构建、测试和安全/性能门禁。最长作业 200 秒，较 PR #38 同源基线最长作业 731 秒缩短约 72.6%，不含队列；并非未来每次 CI 耗时保证。PR #40 已合并至 95cb2a040846fa8b9f9bc1616f868ca310b88386。
