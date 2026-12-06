# P1-S3 目录导航及候选联动工程验收（2026-12-06）

基线：`a71a6dab1b33bc9e621bc46dcc00e792030870b6`（PR #20）。实际测试代码树：`e1f480f22ca826347166c184eae34b14e33c516a`。最终提交同时包含路线图、设计同步和本验收证据。

## 实现边界

- 复用 P1-S1 不可变树和 P1-S2 几何。报告版本、视图代际和焦点共同校验所有导航/路径复制/候选回调；聚合仅引用真实节点成员，候选还需核对原报告索引及原生路径。未知容量不算作零值，零字节目录可通过列表下钻。
- 布局及索引只随报告、焦点、宽/紧凑图尺寸变化重建；悬停不重新排序或扫描。每页最多 20 项；键盘选择自动切换页并滚动至可见位置。列表深层扇区关联到直接分支或聚合；跨页悬停显示对应页。离开概览后浏览器视图失效，再进入从报告根开始。缩放跨宽/紧凑布局时关闭当前聚合并重建展示，不改变原始树。
- 宽窗图与列表并排，紧凑窗纵向滚动；主要扫描操作置于固定页头，独立卷容量卡位于浏览区下方，避免与目录图比例或列表混用。没有新增授权、磁盘访问、清理执行、CLI 行为或 P4-B 功能。

## 工程检查

- Linux x86_64，Rust 1.99.1，隔离检出；`cargo fmt --all -- --check`、`git diff --check`、`cargo check --workspace --all-targets --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings` 通过。
- `setpriv --bounding-set=-all --inh-caps=-all --ambient-caps=-all --no-new-privs cargo test --workspace --locked -- --include-ignored`：139 项通过，0 失败、0 忽略。desktop 76、access 23、core 14、scanner 17、cleanup 7、CLI 1、rules 1。清理回归仅使用临时测试夹具。
- `cargo test --locked -p diskloom-desktop --features ui-acceptance`：77 项通过；该特性的严格 Clippy 和原生可执行文件构建通过。
- `cargo check --locked -p diskloom-desktop --all-targets --features mas-sandbox --target aarch64-apple-darwin` 通过。沿用 P1-S1 同版 GPUI 真实 shader 生成产物，未修改依赖；不是 macOS 链接、签名或真机沙箱运行证据。
- 导航测试覆盖报告更换、代际耗尽、焦点边界、聚合成员精确性、20 项分页、悬停来源交叉、尺寸缓存及未知值；桌面回归验证候选路径/索引不匹配时拒绝联动、换根/切页拒绝旧令牌，已冻结并确认的清理复核在浏览时保持有效；原有非 Unicode 路径编码回归继续通过。

## Linux 原生窗口实际观察

使用明确标注为合成验收的同一生产代码构建，在独立 Xvfb、Openbox、软件 Vulkan 环境执行鼠标、键盘和 X11 剪贴板交互。首次旧脚本窗口激活失败；调整窗口聚焦回退后成功。最终 23 次有效截图，18 张不同的原始截图；重复图像按 SHA-256 复用归档。所有截图均检查实际尺寸及非黑帧；关键画面人工核对。不是对真实用户目录扫描或实际清理。

- [根视图](01-root.jpg)、[图表悬停](02-chart-hover.jpg)、[目录下钻](03-drill.jpg)：根 1.2 GiB，聚焦分支 560 MiB，图内重新按聚焦权重分配；圆心/面包屑/Escape 回根后截图与根一致。
- [候选列表悬停](05-candidate-hover.jpg)、[候选焦点](06-candidate-focus.jpg)、[加入清理预览](07-preview.jpg)、[现有发现项抽屉](08-finding-detail.jpg)：真实候选原索引联动；操作仅改变清单选择，未执行清理。X11 剪贴板内容与完整夹具路径逐字符一致，见 [剪贴板记录](clipboard.json)。
- [80 个聚合成员](10-aggregate.jpg)、[键盘翻至第 2 页](11-keyboard-page.jpg)：4 页，每页最多 20 项。Down + Enter 下钻首个目录与鼠标下钻截图一致，Escape 返回。
- [1160×735 下钻](19-wide-drill.jpg)、[980×640 下钻](20-compact-drill.jpg)、[紧凑布局滚动](21-compact-scroll.jpg)：原生图表与列表在阈值尺寸可用，最小尺寸目录选择和扫描操作固定可见。
- [未统计目录键盘定位](22-unknown.jpg)、[空目录下钻](23-zero-drill.jpg)：未知不等于 0，显示占比不可用；零值目录不生成扇区。

尚未验证：原生 macOS/Windows 真机、辅助技术端到端、真实目录扫描后的完整原生交互、长路径极端窗口布局、10 万至 20 万规模时延/峰值内存和全量平台截图对照，统一由 P1-S4 完成。Linux 此轮仅在 1320×850 完整跑主要鼠标/键盘操作，1160×735 与 980×640 验证下钻/返回及紧凑滚动，不宣称所有操作在所有尺寸逐项全量通过。

## 复跑

在专用 Linux 测试环境安装 Xvfb、Openbox、xdotool、xclip、ImageMagick、DBus 和 lavapipe，使用显式合成验收构建：

```bash
cargo build --locked -p diskloom-desktop --features ui-acceptance
dbus-run-session -- python3 docs/qa/2026-12-06-sunburst-navigation/capture-interactions.py \
  --binary target/debug/diskloom-desktop --output /tmp/diskloom-navigation-qa
```

[23 次操作截图清单、对应归档名及 SHA-256](captures.json)。脚本固定合成数据和窗口坐标，需结合截图核对语义；剪贴板匹配、图像尺寸与非黑帧为自动断言。
