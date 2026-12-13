# Volsift macOS 构建与部署手册

macOS 14+ 为开发目标，实际发行支持范围以测试证据为准。当前仅开发预览，未获 Developer ID 签名或 Apple 公证。

## 本地开发

安装 Xcode Command Line Tools 和 Rust 1.99.1。使用 `cargo build --locked --release -p diskloom-desktop --no-default-features` 编译；使用 `packaging/macos/build-debug-app.sh --open` 启动调试包。真实清理测试仅使用临时夹具，不绕过 TCC、SIP 或文件权限。

## 开发版发行

按 [发布规范](release-policy.md) 完成版本准备 PR 和审查，合并后锁定 main SHA。使用已认证 GitHub CLI：

```bash
gh workflow run p1-s4-native-acceptance.yml --ref main -f platform=macos
gh workflow run p4-b1-cleanup-contract.yml --ref main -f platform=macos
```

核对两个工作流的实际 head SHA 与必验 macOS job 均成功。然后执行候选构建（版本仅为示例，须替换为已准备版本）：

```bash
gh workflow run release.yml --ref main -f version=0.1.0 -f publish=false
```

下载候选产物，核对 SOURCE_COMMIT、SHA256SUMS、DMG 架构及实际 macOS 安装启动和临时夹具回归。确认无阻塞且明确授权发行后：

```bash
gh workflow run release.yml --ref main -f version=0.1.0 -f publish=true
```

发布运行重新构建并校验自身资产，不能以此前候选替代本次校验。GitHub Pre-release 资产包含 DMG、SOURCE_COMMIT、SHA256SUMS。下载后执行 `shasum -a 256 -c SHA256SUMS`。不关闭 Gatekeeper，不声称已签名或公证。失败不重打 Tag 或覆盖资产。商业发行所需签名、公证和正式安装升级流程延期。
