# P3：发现项搜索、组合筛选、排序与分页验收

基线：266a1ddbe8c96a9504f4968244dcfbffb112e282（PR #8）。
功能提交：7a4305b3359f2d974716d51dbc53439784a316df。
环境：Linux x86_64，Rust 1.99.1，GPUI Kit 0.11.0。

## 实现与工程检查

四种候选类别及全报告类别计数；路径、规则 ID、原因和类别文本搜索；可信度和完整性组合筛选；容量降序、升序、原生路径顺序和接收顺序。每页最多二十个列表卡片。搜索按 Enter 或按钮提交，原始报告不变；过滤只操作原始索引，详情与预览选择不会错位。超出查询长度限制时明确拒绝，不截断。新报告清空筛选、详情和预览；过滤不清除隐藏的预览选择。详情显示实际任务时间，不构造候选专属时间。

完整工作区测试（含文档测试）81 项通过、0 失败、2 项默认忽略；两项非特权扫描器专项测试单独通过，共 83 项不同测试。其中新增 8 项。100003 条合成发现项用于索引和分页逻辑测试，非 Unicode 原始路径编码搜索、稳定排序、筛选后详情与预览一致性均验证通过。格式、两套严格 Clippy、原生验收版本构建通过。独立 Linux 副本使用 PR #4 已归档的拒绝全部授权 stub 完成沙箱适配层类型与严格 Clippy 检查；这不是 macOS 原生验证。

## 原生 Linux 界面操作

通过实际系统目录选择器显式选择本轮独立测试夹具，扫描 96 个目录项、发现 24 个候选、无警告。依赖目录和构建产物各 12 个；默认容量降序首项 24 KiB，第二页首项 4 KiB。分类筛选正确返回 12 项。输入 project-07 并按 Enter，在依赖类别中返回唯一候选，实际大小 7168 字节。加入预览后打开详情抽屉，路径、大小、规则和实际任务时间与原报告一致；Escape 关闭。高可信度和完整组合条件仍匹配该项，切换部分统计后无匹配且旧详情不再显示。重置筛选并切换容量升序，首两项为 1 KiB、2 KiB；重新搜索原候选（搜索按钮提交），在 980×640 窗口滚动后仍显示移出预览，证明选择保留。全部 48 个夹具文件 SHA-256 一致。

本轮功能验收通过上述范围。实际超大报告渲染及检索延迟、完整键盘和辅助功能、macOS/Windows 原生运行与原型精确视觉一致性仍需专项验收。未引入真实清理、写权限或扫描器协议变化。

## 证据

- [工程门槛与退出码](2026-12-03-findings-browser/gate-results.json)
- [源码 SHA-256](2026-12-03-findings-browser/source-sha256.txt)
- [原生操作记录](2026-12-03-findings-browser/native-observations.json)
- [真实报告首页](2026-12-03-findings-browser/findings-default.jpg)
- [第二页](2026-12-03-findings-browser/findings-page2.jpg)
- [类别筛选](2026-12-03-findings-browser/findings-category.jpg)
- [组合筛选](2026-12-03-findings-browser/findings-combined.jpg)
- [真实详情](2026-12-03-findings-browser/findings-detail.jpg)
- [空匹配](2026-12-03-findings-browser/findings-empty-filter.jpg)
- [容量升序](2026-12-03-findings-browser/findings-ascending.jpg)
- [最小窗口与保留的预览选择](2026-12-03-findings-browser/findings-compact-scrolled.jpg)
- [夹具完整性](2026-12-03-findings-browser/fixture-integrity.log)

截图为原尺寸 JPEG 转存，无裁剪、重绘或标注；原始 PNG 指纹保留在原生操作记录中。
