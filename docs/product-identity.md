# Volsift 产品身份与迁移

## 名称与标识

原开发名为 Diskloom。产品名称 Volsift 来自 Volume 和 Sift，表示存储卷分析与筛选。产品面向 macOS、Windows 和 Linux，定位为本地空间分析与安全清理工具。

- 原生窗口、侧栏和产品显示名称使用 Volsift。
- macOS 应用包及包内可执行文件使用 Volsift.app 和 Volsift。
- 命令行可执行文件为 `volsift`，桌面构建文件为 `volsift-desktop`。Windows 文件名带 `.exe`。
- 仓库地址为 [bruceblink/Volsift](https://github.com/bruceblink/Volsift)。更名保留原有提交和 PR。
- 仓库介绍使用 “Local-first disk space analyzer and safe cleanup planner built with Rust and GPUI.”
- macOS 开发 Bundle ID 为 `io.github.bruceblink.volsift`。该标识不表示已完成 Apple Developer 注册或商业签名。

## 兼容与授权

Cargo 包名、部分路径和 Rust 内部标识继续使用 `diskloom-*`，以保留工程兼容。历史日志格式、旧环境变量和验收记录中的标识保留原义。历史文件与截图不因更名改写。当前设计与发布说明使用 Volsift。

macOS 只读沙箱配置使用 `io.github.bruceblink.volsift.mas.authorization-v1`。旧身份的授权记录不自动复制或恢复，用户须在新身份下重新选择目录。默认独立分发使用普通系统权限，沙箱兼容配置继续禁止清理执行。私有清理收据保持原位置，不因更名移动、覆盖或删除。

## 发行边界

工作区为 `0.1.1` 开发候选。已公开版本及资产以 [GitHub Releases](https://github.com/bruceblink/Volsift/releases) 为准。更名和本地构建不创建 Tag 或 Release，也不证明签名、公证或首次启动已经验收。

正式品牌发行前仍须核验目标市场商标和近似名称。发行流程见 [Release 发布规范](release-policy.md)及 [macOS 构建与部署手册](deployment.md)。开发队列见[三平台统一开发路线](prototype-feature-roadmap.md)。

## 本地构建

使用 `cargo run -p diskloom-cli --bin volsift -- scan /path/to/project` 运行只读扫描，或使用 `cargo run -p diskloom-desktop --bin volsift-desktop` 启动桌面。macOS 打包脚本共用 Info.plist 生成器。原生验收须核对实际应用包标识、图标和启动结果。
