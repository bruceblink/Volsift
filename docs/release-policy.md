# Volsift Release 发布规范

当前为开发阶段。开发版仅发布 GitHub Pre-release，不声称商业发行资质。可信签名、Developer ID、Hardened Runtime、Apple 公证、SBOM 和来源证明延期；现有清理安全与 macOS 原生验收不变。

## 开发版门禁

1. 独立版本准备 PR 同步 Cargo.toml、Cargo.lock、README、CHANGELOG、开发计划和部署手册；冻结 CHANGELOG 标题（如 `## 0.1.0`），不得提前登记已发布。明确本版范围，未合入或未验收功能不得纳入发行声明。已知影响发行范围、macOS 或共享安全的缺陷阻塞。
2. 版本准备 PR 的全部必验 CI 和审查成功后合并。仅在明确发行授权时，允许在该 PR 中更新 `.github/release-request.toml`（version、publish）；仅该文件变动合入 main 才自动启动发行。也可在 main 手动触发，publish 默认 false。普通开发 PR 不发布。
3. 工作流先检查 workspace/lock、冻结日志、重复 Tag/Release 及精确 main；再调用两套既有 macOS CI。不得用历史成功、跳过或失败的任务替代。非主线平台按需补验。
4. 原生 CI 将默认 Release 二进制打包为 DMG，挂载、复制到临时目录、核对应用身份、版本、架构和二进制，并对实际安装副本执行既有清理/恢复、系统回收站与设置回归；原有可访问性与其他安全验收全部保留。只有两套 CI 成功并返回同一 SHA，且候选完整性校验成功，才允许发布 job。
5. 发行 job 重新检查 main、版本唯一性、两项精确 SHA 证据与冻结资产。创建指向已验收 SHA 的 Tag，建立草稿 Pre-release，下载比对资产和摘要后公开并再次下载复验。开发包没有 Developer ID 签名及公证，不推荐绕过系统安全设置。
6. Tag 或草稿创建后失败时停止，保留证据，不移动 Tag、不覆盖已公开资产；修复后采用新版本。当前无容器，镜像检查不适用。

工作流是发行操作门禁，不是仓库级 Tag 保护规则。禁止从其他路径绕过。商业发行仍须独立验收签名、公证、安装升级及供应链证明。开发预览不等于完整 P7 验收。现行工作流首次托管执行尚待实际证据。

操作见 [部署手册](deployment.md)。
