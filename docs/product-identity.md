# Volsift 产品身份与迁移

生效日期：2026-12-08。原开发名：Diskloom。项目与产品统一采用 Volsift，含义为 Volume + Sift。定位为本地优先、可视化、可核对的存储空间分析工具。清理功能必须具备独立授权和安全验收，不因更名而启用。

## 统一标识

- 产品显示名称、原生窗口与侧栏：Volsift。
- macOS 应用包及包内可执行文件：Volsift.app、Volsift。
- 公共命令行可执行文件：volsift；桌面原生构建文件：volsift-desktop（Windows 为 volsift-desktop.exe）。
- GitHub 仓库名称：Volsift。2026-12-08 已确认更名生效，当前地址为 https://github.com/bruceblink/Volsift ，仓库 ID 1476520434 与原仓库一致，保留原有提交历史及 PR。
- 统一仓库 Description 文案（GitHub About 设置需具有仓库管理权限的账号写入）：Local-first disk space analyzer and safe cleanup planner built with Rust and GPUI.
- 开发 Bundle ID：io.github.bruceblink.volsift。该标识未声明已在 Apple Developer 注册。

现有 Cargo 包名 diskloom-*、crate 路径、Rust 内部标识、QA 协议、已保存日志的文件格式与域分隔符、旧开发环境变量保留兼容。各包 Description、当前设计说明、开发计划及授权契约使用新产品名。现行文档内的 PR 和 CI 链接使用新仓库地址，保留原编号、提交 SHA 和验收事实。历史 QA 文件、原始日志、截图及其校验值不改写。旧命令文件名不再作为当前发行入口。

## 授权隔离

新应用包使用新的 Bundle ID；macOS 只读扫描授权目录使用 io.github.bruceblink.volsift.mas.authorization-v1。不得复制、解析或自动恢复旧身份的 com.diskloom.app.mas.authorization-v1 书签。旧开发身份的数据保留原位。用户必须在新身份下重新明确选择授权目录。

2026-12-09 确定独立分发、不上架 Mac App Store。保留原有只读 App Sandbox Entitlements 及兼容命名空间，不将沙箱构建与合成 UI 验收混用；取消专用独立沙箱清理进程计划，普通权限安全执行器保持私有收据命名空间。历史收据不得仅因更名或发行策略变化而移动、覆盖或删除。

## 发行边界

工作区当前版本仍为 0.1.0。更名本身不发布 Release、不创建 tag、不声称商店或签名验收完成。新名称的初步公开检索不是正式商标、域名、应用商店名称或 Apple App ID 的可用性证明。对照原同名商业软件：https://www.diskloom.com/ 。正式品牌发行前仍须核验近似名称和目标市场商标。

构建可使用 cargo run -p diskloom-cli --bin volsift -- scan /path/to/project，或 cargo run -p diskloom-desktop --bin volsift-desktop。macOS 打包脚本共用同一个 Info.plist 生成器，应用标识和二进制目标通过产品身份检查约束。原生 CI 必须重新验收新身份构建。
