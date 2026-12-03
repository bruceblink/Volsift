# Diskloom Linux 原生 UI 阶段验收（2026-12-03）

## 范围与证据来源

基于 main `2a7f072d40b40ea439255a9a70cccc15018a61ab` 的隔离工作区。GPUI Kit 0.11.0、Rust 1.99.1、Cargo.lock 和扫描核心保持不变。以下记录从隔离环境的真实验收日志、截图和源文件 SHA-256 清单恢复；此前本地提交对象在当前会话不可访问，因此使用 GitHub Git Data API 重建提交，不声称提交 SHA 与原本地提交相同。

## 实现

- 原生窗口接入 GPUI Kit Root、主题与内置图标资源；详情抽屉显式重绘。
- 启动必须明确选择扫描目录；改选目录时清除旧报告和清理选择。容量显示卷与扫描根目录分离。
- 扫描参数在任务开始时冻结；有界事件通道按批处理，显式让出调度；取消请求不会被队列中的进度覆盖，关闭窗口请求取消。
- 全局状态、独立滚动页面、多行路径展示与复制、完整性标记；清理预览显示逻辑长度和部分统计数量，不执行任何清理。
- 合成数据只在非默认的 ui-acceptance feature 下启用，并永久显示验收标记。

## 实际结果

| 项目 | 结果 |
| --- | --- |
| 格式检查 | 通过 |
| 默认桌面构建 | 通过 |
| ui-acceptance 构建 | 通过 |
| workspace 测试 | 24 通过，0 失败，2 忽略 |
| 移除 Linux capabilities 后单独执行忽略的扫描器测试 | 2 通过，0 失败 |
| workspace Clippy（-D warnings） | 通过，退出码 0（13m 48s） |
| ui-acceptance Clippy（-D warnings） | 通过，退出码 0（1.25s） |

隔离环境重启后出现重复构建和文件系统切换，已恢复通过的构建、测试记录。2026-12-03 00:12:52 UTC，两套严格 Clippy 均取得退出码 0，未修改已验收源码。原始日志：[workspace Clippy](2026-12-03-ui-acceptance/final-clippy.log)、[ui-acceptance Clippy](2026-12-03-ui-acceptance/final-acceptance-clippy.log)。详见 [gate-results.json](2026-12-03-ui-acceptance/gate-results.json) 和 [源码指纹](2026-12-03-ui-acceptance/final-source-sha256.txt)。

## Linux 原生窗口

Linux Xvfb、软件 Vulkan lavapipe、Noto CJK，使用真实 GPUI 窗口和 LXQt 原生目录选择 portal，不是 Web 模拟图。

- 实际目录扫描：14 个文件、7 个候选目录、28 个目录项、0 警告；文件 SHA-256 前后相同。
- 980×640：详情打开不依赖调整窗口大小，关闭图标可用。Escape、遮罩关闭和目录改选清除报告在同一重绘实现的资源注册前版本验证通过。
- 1440×900：清理预览选中 1 项，131072 字节逻辑长度；执行器禁用。
- 合成部分统计：30 个候选，143 字符 Unicode 路径在列表和详情中完整折行，复制与原文相同且无新增换行；两项合计 402653184 字节（384 MiB），1 项部分统计。
- 合成警告：30 条警告，清除活动需确认；活动记录清空，当前报告仍显示 30 条警告，保留最近 24 条详情；滚动后固定操作区可见。

真实结果和合成结果的区别及截图映射见 [ui-results.json](2026-12-03-ui-acceptance/ui-results.json)。截图 18–27 原样保存。

## 未验收与边界

本轮验收仅覆盖上述 Linux 原生窗口和状态测试。保留 DESIGN.md 的原设计图为视觉基准；多层目录空间图仍未实现，不能声称 1:1 原型一致。未验证 macOS/Windows 原生窗口、完整键盘焦点顺序、屏幕阅读器、200% 缩放、极大结果集渲染性能。非 Unicode 路径原始字节可传入扫描器，剪贴板仅验证 Unicode 显示文本，不承诺无损复制任意平台原始路径字节。macOS App Sandbox、Security-Scoped Bookmark、持久授权、权限撤销和签名验收待独立完成。当前只读，不实现删除、移动、提权或真实释放空间估算。

## 合并门槛

两套 Clippy 已通过。合并前仍须完成 PR 审查，并确认无未处理的阻塞问题。
