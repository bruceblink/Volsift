# Volsift Release 发布规范

当前为开发阶段。开发版仅发布 GitHub Pre-release，不声称商业发行资质。可信签名、Developer ID、Hardened Runtime、Apple 公证、SBOM 和来源证明延期；现有清理安全与 macOS 原生验收不变。

## 开发版门禁

1. 独立版本准备 PR 同步 Cargo.toml、Cargo.lock、README、CHANGELOG、开发计划和部署手册；冻结 CHANGELOG 标题（如 `## 0.1.0`），不得提前登记已发布。明确本版范围，未合入或未验收功能不得纳入发行声明。已知影响发行范围、macOS 或共享安全的缺陷阻塞。
2. 版本准备 PR 的全部必验 CI 和审查成功后合并。版本准备 PR 更新 `.github/release-request.toml`（version、publish=false），仅该文件变动合入 main 自动构建候选。push 事件的 publish=true 被拒绝。普通开发 PR 不发布；main 手动运行默认也只生成候选。
3. 工作流先检查 workspace/lock、冻结日志、重复 Tag/Release 及精确 main；再调用两套既有 macOS CI。不得用历史成功、跳过或失败的任务替代。非主线平台按需补验。
4. 原生 CI 将默认 Release 二进制打包为 DMG，挂载、复制到临时目录、在完整应用包上使用 ad-hoc 签名（无 Developer ID、无可信时间戳），在打包前、DMG 挂载后及安装后严格核对签名、封印资源、应用身份、版本、架构和签名后二进制，并通过篡改副本拒绝测试；对实际安装副本执行既有清理/恢复、系统回收站与设置回归；原有可访问性与其他安全验收全部保留。只有两套 CI 成功并返回同一 SHA，且候选完整性校验成功，才产生可供真实 Mac 测试的 `development-release` artifact。
5. 真实 Mac 测试完成后，维护者在本仓库 Issue/PR 评论中提交部署手册规定的真实测试回执。只有明确发布授权、manual workflow_dispatch、publish=true、成功的 candidate_run_id 和 test_receipt_url 才允许晋级。验证候选运行属于当前 main SHA 和本仓库 release.yml、两项 macOS job 与候选 gate 均成功、发布 job 确实跳过、唯一未过期 artifact 及维护者回执中的实际架构、源 SHA 和 DMG SHA-256。复用同一候选产物，不重新构建；主线移动、回执不完整或 artifact 过期时停止，重新准备和测试。回执是维护者对真实 Mac 测试的声明，不是自动证明 Gatekeeper 放行。发行 job 在下载与验证候选后再次核对远端 main 和测试回执；在创建 Tag、建立草稿、公开 Release 前均紧邻实际写操作再次检查 main，公开前复核 Tag 指向。创建 Tag 与比较 main 属于独立 GitHub API 请求，并非跨引用原子事务；发行晋级期间禁止并行合入其他 PR。若任一检查发现 main 变化，立即停止后续操作；若已产生 Tag 或草稿，保留证据，不强制移动或删除 Tag，不公开未完成的草稿。创建指向已验收 SHA 的 Tag，建立草稿 Pre-release，下载比对资产和摘要后公开并再次下载复验。开发包仅有 ad-hoc 完整性签名，没有 Developer ID 签名及公证，不推荐绕过系统安全设置。
6. Tag 或草稿创建后失败时停止，保留证据，不移动 Tag、不覆盖已公开资产；修复后采用新版本。当前无容器，镜像检查不适用。

工作流是发行操作门禁，不是仓库级 Tag 保护规则。禁止从其他路径绕过。商业发行仍须独立验收签名、公证、安装升级及供应链证明。开发预览不等于完整 P7 验收。v0.1.0 已通过托管发行流水线，但用户报告下载后出现“已损坏，无法打开”，此前发行缺少包级签名及 Gatekeeper 路径证据。后续候选必须区分完整性签名、合成 quarantine 下的策略诊断与真实浏览器下载后的 Finder 首次启动验收：合成 quarantine、spctl 拒绝或直接执行 Mach-O 均不能算 Gatekeeper 通过。修复版不得覆盖 v0.1.0 资产；未在实际 Mac 上验证下载、拖入应用程序、首次打开（如有合法系统级单应用授权则记录）、再次启动前，不宣告问题修复或发布该修复版。Developer ID 及公证仍为延期事项。

操作见 [部署手册](deployment.md)。

### CI 触发与重复工作约束

- 普通产品 PR：共享 Rust 源码、Cargo 配置及授权模板触发 macOS 原生和清理契约；清理契约统一承担共享 scanner/core/CLI/access 默认回归，原生保留实际权限拒绝、挂载、桌面、DMG、清理恢复和可访问性验收。独立手动 native 运行仍包含 scanner/core/CLI/access 默认回归。Mac 原生 QA 与清理契约 QA 各自触发所属任务。
- 仅修改 Release 脚本或晋级逻辑：运行 Ubuntu 发行门禁及路由测试；不因通配 .github/scripts/** 调度两套 macOS CI。纯文档及明确的 Linux/Windows 专属驱动不自动调度 macOS；平台兼容测试仍可手动选择。
- 删除独立 native main-push 调度。版本准备合并后由 `.github/release-request.toml` 唯一触发候选构建，调用完整两套 macOS 验收（不重复共同默认回归）。手动晋级复用原候选；真实 Mac 回执、摘要和禁止提前 Tag 的门禁不变。
- 缓存由实际 main 候选或手动 native 运行刷新，不再单独消耗 macOS runner 为 main 缓存预热。依赖更新后的首个 PR 可能出现冷缓存，须据真实耗时评估。
- CI 路由回归通过才认可触发规则调整。修改 CI 工作流本身另运行轻量发行门禁测试；保留真实安全证据产物及必要的 macOS 安全测试，不以跳过代替通过。
