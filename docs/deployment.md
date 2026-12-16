# Volsift macOS 构建与部署手册

macOS 14+ 为开发目标，实际发行支持范围以测试证据为准。当前仅开发预览，未获 Developer ID 签名或 Apple 公证。

## 本地开发

安装 Xcode Command Line Tools 和 Rust 1.100.0（GPUI 0.3.0 的最低编译器要求），使用 `rustup override set 1.100.0` 固定当前 checkout。使用 `cargo build --locked --release -p diskloom-desktop --no-default-features` 编译；使用 `packaging/macos/build-debug-app.sh --open` 启动调试包。真实清理测试仅使用临时夹具，不绕过 TCC、SIP 或文件权限。

## 开发版发行（候选与晋级分离）

按 [发布规范](release-policy.md) 完成独立版本准备 PR，冻结版本与 CHANGELOG。版本准备只允许候选构建：

```toml
version = "0.1.1"
publish = false
```

合并后运行完整候选 CI。也可在 main 手动触发：

```bash
gh workflow run release.yml --ref main -f version=0.1.1 -f publish=false
```

确认候选运行成功，在该 GitHub Actions 运行的 Artifacts 下载 `development-release` ZIP。使用实际浏览器下载并解压到独立目录，记录运行 ID，检查：

```bash
shasum -a 256 -c SHA256SUMS
cat SOURCE_COMMIT
sw_vers -productVersion
uname -m
```

挂载 DMG，从 Finder 将应用复制到 Applications 中的独立测试位置（不覆盖现有安装）。在对应应用包路径检查：

```bash
codesign --verify --deep --strict --verbose=4 /Applications/Volsift.app
xattr -p com.apple.quarantine /Applications/Volsift.app
spctl --assess --type execute --verbose=4 /Applications/Volsift.app
```

仅在实际路径适用时使用上述命令；完整性失败、无下载隔离证据或“已损坏”时停止并报告。确认来源和摘要后，若只是未识别开发者警告，按 Apple 官方 [安全打开应用说明](https://support.apple.com/zh-cn/102445) 使用系统允许的单应用授权（如系统提供），不得清除 quarantine 或关闭 Gatekeeper。记录首次 Finder 打开、正常退出、再次打开和可丢弃测试目录只读扫描的实际结果。

只有真实测试通过，且有明确发布授权时，维护者才在本仓库 Issue 或 PR 评论提交以下回执字段。下列仅为格式说明，尖括号必须替换为实际测试值，不得伪造：

```text
candidate_run_id: <候选运行 ID>
source_sha: <SOURCE_COMMIT>
dmg_sha256: <实际 DMG SHA-256>
macos_version: <sw_vers 输出>
architecture: <uname -m 输出>
download_quarantine: present
codesign: passed
launch_result: <finder-open-and-reopen 或 finder-approved-and-reopen>
read_only_scan: passed
```

维护者复制真实回执评论链接后，手动运行：

```bash
gh workflow run release.yml --ref main -f version=0.1.1 -f publish=true \
  -f candidate_run_id="$CANDIDATE_RUN_ID" -f test_receipt_url="$TEST_RECEIPT_URL"
```

晋级从原候选运行下载同一 artifact，再验证摘要与真实回执；不重新构建 DMG。验证失败或 main 移动不创建 Tag。已创建的 Tag 与发行资产不移动、不覆盖。回执代表实际测试者的声明，不代表 Apple 认可发行身份；商业发行仍需签名、公证及正式安装升级验收。

## v0.1.0 开发预览范围

首版仅提供通过真实发行流水线验收的 macOS 架构 DMG。具体架构、下载文件、SHA-256 和源提交以实际 GitHub Pre-release 为准。未公开前没有可用的正式下载链接；此处不预先声明验收完成。用户仅应使用可丢弃测试目录，未纳入已验收范围的功能及商业签名、公证不作承诺。

## v0.1.0 下载后无法打开的已知问题

用户报告从 GitHub 下载首版后 Finder 显示“Volsift.app 已损坏，无法打开”。旧版 DMG 的 SHA-256 已复验，但打包脚本未对完整应用包签名，CI 直接启动了 Mach-O，未完成真实下载后首次启动验收。具体拒绝原因需结合用户 Mac 上的 codesign、spctl 与 quarantine 诊断确认；不能仅凭弹窗认定恶意软件或文件传输损坏。

应用已拖入“应用程序”时，可执行只读诊断：

```bash
codesign --verify --deep --strict --verbose=4 /Applications/Volsift.app
spctl --assess --type execute --verbose=4 /Applications/Volsift.app
xattr -p com.apple.quarantine /Applications/Volsift.app
```

仅在明确可信来源、摘要一致且系统提示属于可授权的未识别开发者时，使用 Apple 提供的“隐私与安全性 → 仍要打开”。若签名完整性校验失败，停止使用该安装包。不要关闭 Gatekeeper 或删除 quarantine 属性作为发行验收。可使用仓库的本地调试构建进行开发测试。

修复方向为无证书的应用包级 ad-hoc 签名、打包后封印校验与篡改负测试。CI 在独立副本保留合成 quarantine，记录 spctl 和 syspolicy_check 结果；该诊断不是实际浏览器下载或 Finder 首次启动。Developer ID 签名及公证仍延期，ad-hoc 不提供可信发行者身份。新候选需在实际 Mac 上完成真实下载与首次启动测试，未完成前不宣告修复或创建修复版 Tag。

### CI 触发与重复工作约束

- 普通产品 PR：共享 Rust 源码、Cargo 配置及授权模板触发 macOS 原生和清理契约；清理契约统一承担共享 scanner/core/CLI/access 默认回归，原生保留实际权限拒绝、挂载、桌面、DMG、清理恢复和可访问性验收。独立手动 native 运行仍包含 scanner/core/CLI/access 默认回归。Mac 原生 QA 与清理契约 QA 各自触发所属任务。
- 仅修改 Release 脚本或晋级逻辑：运行 Ubuntu 发行门禁及路由测试；不因通配 .github/scripts/** 调度两套 macOS CI。纯文档及明确的 Linux/Windows 专属驱动不自动调度 macOS；平台兼容测试仍可手动选择。
- 删除独立 native main-push 调度。版本准备合并后由 `.github/release-request.toml` 唯一触发候选构建，调用完整两套 macOS 验收（不重复共同默认回归）。手动晋级复用原候选；真实 Mac 回执、摘要和禁止提前 Tag 的门禁不变。
- 缓存由实际 main 候选或手动 native 运行刷新，不再单独消耗 macOS runner 为 main 缓存预热。依赖更新后的首个 PR 可能出现冷缓存，须据真实耗时评估。
- CI 路由回归通过才认可触发规则调整。修改 CI 工作流本身另运行轻量发行门禁测试；保留真实安全证据产物及必要的 macOS 安全测试，不以跳过代替通过。

### macOS 应用图标资源

所有应用包构建脚本统一先生成 `Contents/Resources/Volsift.icns`，并由 `CFBundleIconFile` 引用。渲染器无额外依赖；从 16×16 到 1024×1024 的十个 iconset 规格使用 `iconutil` 原生往返解码验证。发行 DMG 在 ad-hoc 签名前写入图标，挂载与安装后核对同一资源，篡改图标的临时副本必须被签名验证拒绝。真实 Finder 和 Dock 显示另作实际 Mac 验收，不以 ICNS 解码等同于首次打开通过。
