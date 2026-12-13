# Volsift macOS 构建与部署手册

macOS 14+ 为开发目标，实际发行支持范围以测试证据为准。当前仅开发预览，未获 Developer ID 签名或 Apple 公证。

## 本地开发

安装 Xcode Command Line Tools 和 Rust 1.99.1。使用 `cargo build --locked --release -p diskloom-desktop --no-default-features` 编译；使用 `packaging/macos/build-debug-app.sh --open` 启动调试包。真实清理测试仅使用临时夹具，不绕过 TCC、SIP 或文件权限。

## 开发版发行

按 [发布规范](release-policy.md) 完成独立版本准备 PR，冻结版本与 CHANGELOG。若已获得明确发版授权，可在版本准备 PR 中写入 `.github/release-request.toml`，例如：

```toml
version = "0.1.0"
publish = true
```

此文件仅用于已授权的版本准备；合并至 main 后触发完整发行流水线。普通 PR、其他文件变更不触发发布。也可在已认证 GitHub CLI 手动构建候选：

```bash
gh workflow run release.yml --ref main -f version=0.1.0 -f publish=false
```

明确发行授权后手动设置 publish=true。两种方式都必须在同一次运行中对最终 main 的精确 SHA 完成原生和清理 CI。候选包由通过真实原生测试的默认 Release 二进制生成，挂载、复制和完整性验收；不重新构建另一份资产用于发布。核对实际工作流、源 SHA、架构、临时夹具验收与 GitHub Pre-release 状态。下载资产后执行：

```bash
shasum -a 256 -c SHA256SUMS
cat SOURCE_COMMIT
```

仅支持实际验收架构。不能声明开发包已签名、公证或通过正式安装升级认证；不关闭 Gatekeeper，不对真实用户数据执行验收清理。失败不移动 Tag 或覆盖公开资产。商业发行所需签名、公证和正式安装升级流程延期。


## v0.1.0 开发预览范围

首版仅提供通过真实发行流水线验收的 macOS 架构 DMG。具体架构、下载文件、SHA-256 和源提交以实际 GitHub Pre-release 为准。未公开前没有可用的正式下载链接；此处不预先声明验收完成。用户仅应使用可丢弃测试目录，未纳入已验收范围的功能及商业签名、公证不作承诺。
