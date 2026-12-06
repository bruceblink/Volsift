# P1-S2 旭日图工程及 Linux 原生窗口验收（2026-12-06）

代码测试树：`20da4e1702014773321d442f4c64cd9076351ebb`。基线：`2a344ba02e950a9353b0a062954075eeac41eefb`（P1-S1 收口）。代码和验收文档同 PR 提交；最终 Git tree 还包含本证据目录和路线图。

## 工程检查

- Rust 1.99.1，Linux x86_64，独立检出。
- `cargo fmt --all -- --check`、`git diff --check`、`cargo check --workspace --all-targets --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings` 通过。
- `setpriv --bounding-set=-all --inh-caps=-all --ambient-caps=-all --no-new-privs cargo test --workspace --locked -- --include-ignored`：136 通过，0 失败，0 忽略；其中 desktop 73、scanner 17、access 23、core 14、cleanup 7、CLI 1、rules 1。清理回归仅在新建临时夹具中执行。
- `cargo test --locked -p diskloom-desktop --features ui-acceptance`：74 项通过（最终测试代码只改变临时目录创建先于 RAII guard，之后 workspace 复测通过）；该特性严格 Clippy 与二进制构建通过。
- `cargo check --locked -p diskloom-desktop --all-targets --features mas-sandbox --target aarch64-apple-darwin`：使用 P1-S1 已记录的同版本 GPUI 实际 shader 生成产物，在 Linux 完成交叉类型检查；不证明 macOS 原生链接、Metal 或沙箱运行。
- 真实临时扫描测试：普通文件 36 B，候选文件 12 B，零字节文件；布局根 48 B、候选索引/路径一致、原文件长度不变。纯布局测试覆盖多级、同权重排序、父子角度及 u128 字节守恒、极端比例、预算聚合、未知及零值、命中间隙、尺寸和大树扇区上限；缓存测试覆盖版本及尺寸变化。

## Linux 原生窗口

同一 P1-S2 生产代码的 `ui-acceptance` 构建，显式合成树；不是实际用户磁盘报告。独立 Xvfb + Openbox + 软件 Vulkan (lavapipe)；首次捕获部分黑帧，复拍使用窗口激活、鼠标移动和非黑帧检查，最终 6 张尺寸及图像内容通过检查。紧凑布局品牌文字换行已修正。完整树在 1320×850 / 1160×735 / 980×640 检查目录图、独立卷容量、扫描入口；未扫描/零值无假扇区，部分树标注仅已统计数据。P1-S3 交互（下钻、列表、悬停、候选联动）尚未实现；P1-S4 真实跨平台运行、可访问性及性能未验收。未宣称原型 1:1。

复跑（专用无用户数据的测试环境，依赖 Xvfb、Openbox、xdotool、ImageMagick、DBus、Vulkan 软件 ICD）：

```bash
cargo build --locked -p diskloom-desktop --features ui-acceptance
dbus-run-session -- python3 docs/qa/2026-12-06-sunburst/capture-fixtures.py \
  --binary target/debug/diskloom-desktop --output /tmp/diskloom-sunburst-qa
```

[截图清单及 SHA-256](captures.json)

- [完整树 1320×850](tree-results-1320x850.jpg)
- [完整树 1160×735](tree-results-1160x735.jpg)
- [完整树 980×640](tree-results-980x640.jpg)
- [部分树 1320×850](tree-partial-1320x850.jpg)
- [零值树 1320×850](tree-zero-1320x850.jpg)
- [未扫描 1320×850](empty-1320x850.jpg)
