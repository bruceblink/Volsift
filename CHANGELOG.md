# Volsift 变更日志

本文件记录实际合入主线的用户可见变更及重要工程变更。版本采用语义化版本（SemVer）。`Unreleased` 不代表已发布；正式版本小节仅在版本准备 PR 中按 [Release 发布规范](docs/release-policy.md) 冻结。原开发名 Diskloom 的 Git 历史和 QA 证据保留，不追造历史发行版本。

## Unreleased

截至 2026-12-13 的主线开发基线为 `0.1.0`；尚无正式 Tag 或公开 Release。

### 新增

- 本地只读扫描、真实目录层级旭日图、独立卷容量、可取消扫描、发现项筛选与详情，以及 CLI 文本/JSON 输出。
- 支持同卷隔离、持久化意图与结果收据、独立确认的单项恢复，以及 macOS 同卷单项系统回收站；不自动永久删除。
- 会话活动与清理审计、显式设置保存及重启恢复。
- macOS 原生窗口验收、三档窗口尺寸和 100% 至 200% 文字大小切换、设置持久化（P7 第四轮，[PR #65](https://github.com/bruceblink/Volsift/pull/65)）。
- 建立 macOS 构建与部署手册及 Release 发布规范；正式发行仍待验收。

### 变更

- 产品统一更名为 Volsift，公开 CLI 为 `volsift`，桌面构建文件为 `volsift-desktop`；保留内部 diskloom-* 包名和历史证据兼容。
- 发行策略采用 macOS 独立分发，不上架 Mac App Store；历史沙箱配置继续保持只读。
- macOS 为日常唯一必验平台；Linux 和 Windows 保留手动兼容性测试，延期或跳过不算通过。

### 已知限制和未合入工作

- 第五轮完整滚动、Tab/Shift+Tab 可达性仍待验收；PR #67 不是已交付功能。第六轮 macOS 极端路径与复制精确性仍待验收。
- 清理隔离不等同释放空间；扫描显示逻辑长度估算，不承诺物理磁盘占用或可释放容量。
- 正式 macOS 应用包、架构支持、Developer ID 签名、Hardened Runtime、Apple 公证、DMG 和安装/升级验收尚未完成。不声称有已发布安装包或容器镜像。

详细阶段、证据及边界见 [开发路线](docs/prototype-feature-roadmap.md)。

开发版发行支持手动触发或明确授权的版本准备 PR 合并触发；同次流水线运行两套 macOS CI，对 DMG 安装副本执行原生安全验收，校验 SHA-256 后发布 GitHub Pre-release；可信签名、公证及商业认证延期。
