# Volsift 开发入口

功能顺序、当前状态和逐项验收只在[三平台统一开发路线](docs/prototype-feature-roadmap.md)维护。当前阶段及其完成条件以该文件为准。

- [界面设计](DESIGN.md)说明窗口、视觉和交互。 [产品功能与界面优化建议](docs/design/product-ui-polish-2026-12-28.md)记录本轮设计打磨方案。
- [架构与安全](02-architecture-and-security.md)说明组件职责、扫描范围和清理边界。
- [Release 发布规范](docs/release-policy.md)说明发行条件。[部署手册](docs/deployment.md)说明 macOS 构建与部署。

## 当前基线

工作区版本为 0.1.1，属于开发版本。GPUI Kit 锁定 1.1.0，使用 GPUI 0.3.0 后端和组件库。Rust 最低版本以工作区的 rust-version 为准，目前为 1.100。实际编译前检查本机工具链。

macOS、Windows、Linux 均为正式产品目标。现有 macOS ARM64 是日常 CI 平台，Windows 和 Linux 的平台测试按现有工作流手动选择。三端原生功能、安全与窗口验收分别记录，不把交叉编译或跳过的检查记为通过。已知共享正确性、可达性和清理安全问题须在对应阶段解决。

现有扫描使用普通用户权限，只读元数据，不跟随链接。macOS 和 Linux 已接入同卷隔离与恢复，macOS 另有单项同卷系统回收站。Windows 已有卷容量和候选预览，尚无真实目录树和写入能力。后台与菜单能力在 macOS 已有部分本机证据，剩余范围见统一路线。历史沙箱配置仅保留只读兼容能力。

## 开发与验证

开始前检查分支、工作树和远端，阅读统一路线的当前阶段。先为明确行为和缺陷建立回归测试，再实现本阶段范围。运行工具链检查和基础验证。

~~~bash
rustup run stable rustc -Vv
cargo -V
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo build --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
~~~

按改动补充原生窗口、键盘、权限拒绝、路径边界和清理恢复测试。真实写入测试只使用独立临时目录。记录候选提交、系统和架构、执行命令、结果及未运行项。macOS 日常 CI 不代表 Windows 和 Linux 已验收。具体检查与发行要求仍以仓库工作流及发布规范为准。

安全清理必须独立复核、重新选择所需目录、实时核验并明确确认。禁止覆盖、提权、永久删除或自动清空回收站。失败和结果不确定时停止，保留收据。正式发行须满足精确主线候选、必验 macOS CI、资产完整性及真实 Mac 下载和 Finder 启动回执等要求，不提前创建 Tag。

## 历史资料

旧版路线和展示资料保留在固定提交 [df788c5](https://github.com/bruceblink/Volsift/tree/df788c5d638b045097a00e433542dc8daac23c35)。历史观察记录中的截图和原型相对路径可在该提交的 [docs/qa](https://github.com/bruceblink/Volsift/tree/df788c5d638b045097a00e433542dc8daac23c35/docs/qa) 下回查。历史观察记录保留当时的证据。

当前视觉参考为[概览样式图](docs/design/diskloom-ui-overview-2026-12-05.png)。历史截图和旧流程不能作为当前功能通过的证据。
