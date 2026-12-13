# Volsift Release 发布规范

当前为开发阶段，版本 0.1.0 尚未发布。开发版仅发布 GitHub Pre-release，不声称商业发行资质。可信签名、Developer ID、Hardened Runtime、Apple 公证、SBOM 和来源证明延期；现有清理安全与 macOS 原生验收不变。

## 开发版门禁

1. 独立版本准备 PR 同步 Cargo.toml、Cargo.lock、README、CHANGELOG、开发计划和部署手册。CHANGELOG 冻结标题采用 `## 0.1.0` 形式；不得提前登记已发布。
2. PR 必验 CI 成功后合并。对最终 main SHA 手动运行现有两个 macOS 工作流，实际必验 job 均须成功。缺失、失败、取消、跳过均阻塞。Linux/Windows 按需验收。
3. 手动触发 Development release 工作流，输入准备版本。默认 publish=false，仅生成候选 DMG。检查精确 SHA、版本、重复 Tag、Release、两个最新手动 CI 及必验 job。
4. Release 编译、应用包版本与架构、DMG 校验、SHA-256 和 SOURCE_COMMIT 均成功后，才允许 publish=true 的运行创建 Tag。发布 job 再检查门禁及 main SHA。
5. Tag 指向已验收 SHA；创建草稿 Pre-release，下载比对所有资产及摘要，成功后公开并再次下载复验。开发包未获 Developer ID 签名及公证，不建议绕过系统安全设置。
6. Tag 或草稿创建后失败时停止，保留证据，不移动 Tag、不覆盖已公开资产；修复后使用新版本。当前无容器，镜像检查不适用。

工作流是发行操作门禁，不是仓库级 Tag 保护规则。禁止从其他路径绕过。正式商业发行另行制定签名、公证、安装升级和供应链证明门禁。当前工作流的托管执行及真实安装尚待验收。

操作见 [部署手册](deployment.md)。
