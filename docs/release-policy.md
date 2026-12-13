# Volsift Release 发布规范

生效范围：Volsift 正式版本。当前版本为未发行的 0.1.0 开发基线。本文件规范发行，不表示现有签名、公证、打包自动化或发行已验收。日常功能 PR 仍遵循 AGENTS.md；不得提前发版或削减功能安全门槛。

## 1. 版本与权限

- 版本采用 SemVer `MAJOR.MINOR.PATCH`，正式 Git Tag 固定为 `vMAJOR.MINOR.PATCH`；发布前候选用提交 SHA、CI 产物和内部候选编号标识，不创建正式 Tag。未获得明确发版授权时，只执行准备与只读核验。
- Cargo.toml 的 workspace.package.version 是版本事实来源；所有工作区包继承或一致地声明该版本，Cargo.lock 对应本地包版本一致。应用包 CFBundleShortVersionString、CFBundleVersion、CLI 版本输出、DMG 文件名、CHANGELOG 冻结小节及 GitHub Release 标题与 Tag 保持一致。README 与部署手册明确支持平台、架构、安装方式及限制；不伪造已发行日期或版本。
- 只允许一个发行负责人处理同一版本；使用受控签名密钥、最小权限 GitHub 账号和受保护的发行环境。不把凭据、证书私钥、公证密钥或用户数据放入仓库、日志或产物。没有可信签名密钥则阻塞，不使用临时自签名代替正式签名。

## 2. R0：版本准备 PR

先读取最新 main、未合并 PR、最新 Tag 和 Release（包括草稿）、路线及验收记录，确定目标版本。当前 P7 仍未收口，不能进入正式发版。已知阻塞缺陷（含 macOS 和共享正确性、安全契约）必须解决。其他平台按 macOS 优先策略记录实际覆盖，未验收不声明正式支持。

独立版本准备 PR 必须同步 Cargo.toml/Cargo.lock、README、CHANGELOG、开发路线、部署手册与相关打包元数据。即使准备发行当前已声明的 0.1.0，不产生 Cargo 版本变更，也必须显式运行两项 macOS CI，不能依赖 Markdown 路径过滤。冻结发布说明并维护下一期 Unreleased；版本准备不标为已发布。完成审查，处理全部阻塞意见，满足仓库保护。不得把其他提交的 CI 成功移用至本 PR。

## 3. R1：合并及精确提交 CI 门禁（Tag 之前）

PR 的 macOS 必验任务均真实通过后才合并；回读远端 main，锁定最终完整 SHA。重新运行两个现有 workflow，均使用 macos 平台：

- `.github/workflows/p1-s4-native-acceptance.yml`：`macOS native build and regression`。
- `.github/workflows/p4-b1-cleanup-contract.yml`：`P4-B1 portable contract (macos-15)`。

两项 workflow 均支持 workflow_dispatch。自动 PR、普通 push、Markdown 路径过滤不能保证合并后的精确提交已验收。版本准备 PR 的人工触发运行应核对 PR head；合并后必须对最终 main SHA 手动触发且核对实际 headSha。参照部署手册。必验 workflow 与对应 job 都须 completed/success，核对最新运行及尝试；缺失、运行中、失败、跳过、取消或中立一律阻塞，不选择旧的成功运行掩盖更新失败。记录运行 ID、URL、head SHA、关键测试及原生证据；非 macOS 的跳过单独记载。

精确 SHA 的产品/安全门槛包括原生构建、工程回归、P7 已要求的原生交互和清理安全契约。签名前核对锁文件、包身份与授权模板。若 main 移动或候选代码、版本、打包配置发生变化，停止并重新锁定与验收；不以 PR merge ref 或另一 SHA 的证据替代。

## 4. R2：候选发行包验收（Tag 之前）

从锁定 SHA 干净构建默认 macOS 独立分发应用，不使用 ui-acceptance、调试包或 mas-sandbox 作为正式资产。明确架构及最低系统版本，核验 Bundle ID 归属和品牌授权。使用 Developer ID Application 签名、Hardened Runtime、安全时间戳、Apple notarytool 公证及 stapler；验证最终 DMG 和安装后的 app 签名、Gatekeeper 和公证票据。使用实际 macOS 目标机或干净用户环境测试安装、启动、版本、只读扫描、临时夹具隔离/恢复及权限拒绝；已有版本时验证升级且不清除用户设置/收据。不得用 Linux 类型检查替代真实 macOS 发行验证。

保存候选资产文件名、长度、SHA-256、源 SHA、架构、工具链、Developer ID Team ID、签名指纹、公证提交 ID 和 Accepted 结果、stapler/Gatekeeper 验证记录、测试报告；记录 SBOM 和构建来源（正式发行所需，生成机制尚待实现）。候选资产公证后冻结，任何改动均重新签名、公证并验收。没有有效资质、打包实现、构建来源或实际测试证据时停止。

## 5. R3：正式 Tag

R0—R2 全部成功，确认无并行发布、同名 Tag 或 Release（含草稿），最新 main 仍等于已验收 SHA，方可创建带可信签名的注释 Tag。必须核验签名及预期发布者身份，回读远端 Tag 对象 SHA 与本地签名对象一致，且 `refs/tags/<tag>^{}` 指向同一源 SHA。禁止轻量 Tag、自动从默认分支创建 Tag、强制更新/删除既有 Tag 或复用已正式分配的版本。

## 6. R4：GitHub Release 草稿、验证与公开

创建指向已存在 Tag 的 GitHub Release 草稿，使用冻结的发布说明，上传同一候选的签名/公证 DMG、覆盖全部发行资产的 SHA256SUMS、SBOM 和可验证来源/签名材料；单独记录 SHA256SUMS 自身摘要；支持架构如有多个，逐一核验。自动生成的源码归档不替代签名安装包。通过认证方式下载草稿资产至全新目录，逐字节核对摘要、大小、资产集合、签名和公证；任何缺失、额外未登记资产或不一致均阻塞。核验 Tag、版本、实际支持平台与说明一致后才将草稿公开。公开后从普通下载路径重新下载验证，并记录公开 URL、Release ID、Tag 和最终资产摘要。不得发布未签名调试包或声称未验平台已支持。

Volsift 当前无容器发布，OCI 镜像门禁为不适用。若未来明确增加容器，发行前验证候选不可变 digest 的烟测、SBOM、来源证明及可信签名（例如 Cosign）；正式版本标签指向相同 digest，公开后拉取并重新验签；不以可变镜像 Tag 代替 digest。

## 7. 失败与审计

R0—R2 失败：不创建正式 Tag。R3 后失败：保留 Tag 和草稿，不公开或覆盖资产；修复代码或重做冻结资产时开启新的版本准备 PR，采用新版本，不移动既有 Tag。R4 公开后发现问题：记录缺陷、停止推荐该版本并按需撤下有风险资产，发布新修复版本；不静默替换已公布资产。清理操作不可因发布测试扩大权限或使用真实用户数据。

发行记录至少包括版本、日期、准备 PR、最终 SHA、两个必验运行及 job、平台与架构、候选验收报告、资产 SHA-256、Tag 验签、Apple 公证记录、容器状态、GitHub Release URL、发布后回读及已知限制。未运行记录为未验收，非适用项注明原因。当前规范为人工强制操作门禁；自动签名打包、机器化 Tag 限制和发布流水线属于发行准备工作，尚未部署，不宣称由仓库自动强制。

操作命令见 [macOS 构建与部署手册](deployment.md)。Apple 公证要求以 [官方文档](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) 为准。
