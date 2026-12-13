# Volsift macOS 构建与部署手册

当前以 macOS 14 或更高版本为开发目标；正式支持的最低系统及架构必须按发行资产实测确认。使用 macOS 独立分发，不需要服务端、数据库、容器或 App Store 沙箱。当前没有正式 DMG 构建脚本或已验收签名/公证流水线。下列发行命令是受 [Release 发布规范](release-policy.md) 约束的操作模板，不是已验收的一键部署脚本。

## 1. 开发环境和调试

安装 Xcode Command Line Tools、Rust 工具链及 Git。现行 CI 固定 Rust 1.99.1；Cargo.toml 的 MSRV 为 1.97。使用锁文件。核对仓库和源版本：

```bash
git clone https://github.com/bruceblink/Volsift.git
cd Volsift
rustup toolchain install 1.99.1 --profile minimal --component rustfmt,clippy
cargo +1.99.1 metadata --locked --no-deps --format-version 1
cargo +1.99.1 run --locked -p diskloom-cli --bin volsift -- scan /path/to/test-fixture
packaging/macos/build-debug-app.sh --open
```

调试脚本使用当前默认 Rust 工具链，可先以 `rustup override set 1.99.1` 在本 checkout 固定工具链。调试包未签名，不得分发。历史 build-mas-candidate.sh 只用于沙箱只读研究。真实清理测试只在独立、可恢复临时夹具上执行，不使用用户目录；普通 OS 权限、TCC、SIP、ACL 等保持有效。

## 2. 版本准备和 CI

按规范冻结版本和 CHANGELOG，核对 workspace 版本、所有工作区包、Cargo.lock、CLI 版本、Info.plist 及文档。执行 cargo metadata、fmt、check、clippy、test 的相关锁定版本检查。完成版本准备 PR 审查与必验 CI 后，合并并锁定 main：

```bash
git fetch origin main --tags
git switch --detach origin/main
git status --porcelain
git rev-parse HEAD
```

在已认证且有 workflow_dispatch 权限的 GitHub CLI 中触发两项工作流。版本准备 PR 若未自动触发，可用其同仓库 head 分支替换 main；下面是合并后 main 的操作。触发时及运行结束时核对 main 仍为锁定 SHA。

```bash
sha=$(git rev-parse HEAD)
gh workflow run p1-s4-native-acceptance.yml --ref main -f platform=macos
gh workflow run p4-b1-cleanup-contract.yml --ref main -f platform=macos
gh run list --workflow p1-s4-native-acceptance.yml --commit "$sha" --event workflow_dispatch
gh run list --workflow p4-b1-cleanup-contract.yml --commit "$sha" --event workflow_dispatch
# 将 RUN_ID 替换为每个工作流本次实际运行 ID，分别查询：
gh run view RUN_ID --json headSha,status,conclusion,jobs,url
```

必须核对两个最新运行的 headSha 等于 sha，workflow 和必验 job 均为 completed/success（具体 job 名见发布规范）；其他平台跳过不算通过。任何缺失或失败不继续。普通 README/CHANGELOG 修改不触发全部原生 CI；不以文档检查替代版本准备 CI。

## 3. 候选应用包与签名

仅在真实 macOS 发行环境执行。先核验 Bundle ID `io.github.bruceblink.volsift` 的正式归属、目标架构、Apple Developer 资质、Developer ID Application 证书、独立分发 Entitlements 模板和公证凭据。禁止在构建日志中输出密钥。现有模板 `packaging/macos/entitlements/developer-id.plist` 为空，不能自动赋予额外访问权限。

以下为单架构候选模板。使用全新的工作目录；版本变量由 Cargo 元数据读取。若要支持多个架构，分别构建并逐架构验收，或实现并验证 universal 合并；不得把单架构包称为 universal。

```bash
set -euo pipefail
version=$(cargo +1.99.1 metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="diskloom-desktop"))')
cargo +1.99.1 build --locked --release -p diskloom-desktop --no-default-features
stage=$(mktemp -d)
app="$stage/Volsift.app"
mkdir -p "$app/Contents/MacOS"
install -m 755 target/release/volsift-desktop "$app/Contents/MacOS/Volsift"
python3 packaging/macos/write-info-plist.py "$app/Contents/Info.plist" "$version"
plutil -lint "$app/Contents/Info.plist"
lipo -archs "$app/Contents/MacOS/Volsift"
security find-identity -v -p codesigning
```

先核对实际二进制依赖、资源、Bundle 元数据、架构和最低系统要求。若需额外资源或嵌套可执行代码，先完成完整打包方案，自内向外签名；不得使用 `--deep` 递归签名代替明确签名顺序。以下变量由授权发行者设置：SIGN_IDENTITY 为预期 Developer ID Application 身份，NOTARY_PROFILE 为已配置的 Keychain 公证凭据，ARCH 为核对后的实际架构。未经核对不要执行。

```bash
: "${SIGN_IDENTITY:?missing authorized signing identity}"
: "${NOTARY_PROFILE:?missing notarization keychain profile}"
: "${ARCH:?missing verified architecture}"
codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" \
  --entitlements packaging/macos/entitlements/developer-id.plist "$app"
codesign --verify --deep --strict --verbose=2 "$app"
codesign -dv --verbose=4 "$app"
# 仅在独立、干净输出目录构造 DMG；不覆盖旧候选。
out=$(mktemp -d)
dmg="$out/Volsift-$version-macos-$ARCH.dmg"
hdiutil create -volname Volsift -srcfolder "$stage" -format UDZO "$dmg"
codesign --timestamp --sign "$SIGN_IDENTITY" "$dmg"
codesign --verify --strict --verbose=2 "$dmg"
xcrun notarytool submit "$dmg" --keychain-profile "$NOTARY_PROFILE" --wait --output-format json
```

确认 JSON 状态为 Accepted、保存提交 ID 和日志；拒绝、超时或无法核验都停止。再对同一个 DMG 执行：

```bash
xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
codesign --verify --strict --verbose=2 "$dmg"
spctl --assess --type open --context context:primary-signature --verbose=4 "$dmg"
hdiutil verify "$dmg"
hdiutil attach -readonly -nobrowse "$dmg"
```

检查挂载路径中的 Volsift.app 签名、预期 Team ID、Hardened Runtime；将实际发行包安装到干净测试环境并执行 `spctl --assess --type execute --verbose=4 /path/to/installed/Volsift.app`。核验 Gatekeeper、公证、启动、应用版本、只读扫描、临时夹具的隔离/恢复及权限拒绝；已有版本时验证升级及设置/收据完整性。不关闭 Gatekeeper、不修改 TCC 绕过授权、不在真实用户文件执行清理。实际挂载点确认后使用 hdiutil detach 卸载。记录全部证据、架构、Apple 公证 ID、构建来源与 SBOM。公证完成后才计算最终摘要：

```bash
(cd "$out" && shasum -a 256 "$(basename "$dmg")" > SHA256SUMS)
(cd "$out" && shasum -a 256 -c SHA256SUMS)
```

正式发行前补齐 CLI 版本输出、可复现构建记录、SBOM 及来源证明的生成和验证；当前 CLI 源码尚无显式版本参数。生成最终 SHA256SUMS 时必须覆盖除摘要清单本身外的全部冻结发行资产（DMG、SBOM、来源及独立签名材料），不能只保留上面用于候选包检查的 DMG 摘要。未完成打包/签名/公证/实际安装验收时，不创建正式 Tag。

## 4. 正式 Tag 与 GitHub Release

以下是人工操作顺序，不是无条件执行命令。只在 R0—R2 全部验收、存在明确发布授权、同名远端 Tag 和全部 Release（包括草稿）均不存在、无其他发行者且 main 仍为锁定 SHA 时执行。GitHub 账号必须具备发行权限和可信 Tag 签名密钥。若任何查询失败或权限不足，停止。不要把网络失败误判为版本不存在。

```bash
tag="v$version"
git fetch origin main --tags
test "$(git rev-parse origin/main)" = "$sha"
test "$(git rev-parse HEAD)" = "$sha"
git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}"
gh release list --limit 100
# 还需完整分页核对历史/草稿，确认无同名版本后：
git tag -s "$tag" "$sha" -m "Volsift $version"
git tag -v "$tag"
git push origin "refs/tags/$tag"
git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}"
```

确认签名来自预期可信发布者，远端 Tag 对象 SHA 等于本地 `git rev-parse "$tag"`，远端解引用 SHA 等于已验收的源 SHA。先创建草稿，显式要求 Tag 已存在，并上传冻结的候选资产。下列 NOTES_FILE、SBOM_FILE、PROVENANCE_FILE 指向已核验的实际文件；签名材料按发布规范一并上传。没有这些文件时停止。

```bash
gh release create "$tag" --verify-tag --draft --title "Volsift $version" \
  --notes-file "$NOTES_FILE" "$dmg" "$out/SHA256SUMS" "$SBOM_FILE" "$PROVENANCE_FILE"
gh release view "$tag" --json tagName,isDraft,isPrerelease,assets,url
download=$(mktemp -d)
gh release download "$tag" --dir "$download"
(cd "$download" && shasum -a 256 -c SHA256SUMS)
```

核对完整资产集合（包括 SHA256SUMS 自身的独立记录）及所有资产的冻结摘要（包括 SBOM、来源和签名材料）、大小、签名及实际 DMG 公证。所有架构均需验收。核验 Release 与已签名 Tag、源 SHA、发布说明一致；通过后才执行 `gh release edit "$tag" --draft=false`。公开后从普通下载路径在新目录重新下载，复验摘要、签名、公证和 Release 元数据，归档证据。当前无 OCI 镜像，因此无需镜像部署；未来若增加容器，先完成候选 digest 烟测、签名、SBOM 和来源验证后才公开同一 digest。禁止以重新打 Tag 或覆盖公开资产修复失败。

安装与升级：仅通过已经公开且核验的 GitHub Release 或与其摘要一致的独立官网资产安装。当前无此类资产。安装前核对版本及 SHA-256；升级不自动删除设置、扫描授权或清理收据。卸载仅删除用户明确选择的应用包，收据与隔离区保留供用户独立处理，不提供自动永久清理命令。

参照 [Apple 官方公证说明](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) 及 [GitHub CLI Release 命令](https://cli.github.com/manual/gh_release)。凭据与签名流程未实际验收，禁止把模板当作发行成功的证据。
