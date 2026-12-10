# Volsift 原型功能开发路线

2026-12-08：产品统一更名为 Volsift。原 Diskloom 的历史阶段、PR、收据及 QA 证据保留；新身份与授权隔离以 [产品身份与迁移](product-identity.md) 为准。更名不改变开发顺序或安全验收门槛。

更新于 2026-12-10。产品容量、目录和扫描结果来自运行时数据。概览和共享窗口采用 2026-12-05 样式图。[界面设计](../DESIGN.md) · [最新概览样式图](design/diskloom-ui-overview-2026-12-05.png)

## 唯一线性执行计划（2026-12-09，现行）

项目所有者确认：P1-S 优先于目前最新开发进度。下列顺序是唯一执行队列；旧阶段表仅保留页面范围、现有基础和验收要求，不再用于调度。保持历史阶段编号，不重复已经实现且有证据通过的工作。

| 顺位 | 阶段 | 交付目标 | 初始状态 |
| --- | --- | --- | --- |
| 01 | P1-S1 | 真实扫描树、有界快照、候选与 CLI 回归、只读授权生命周期 | PR #17 已合并；本阶段工程门槛通过；原生平台和性能验收归 P1-S4 |
| 02 | P1-S2 | 旭日图布局、绘制和独立卷容量 | 已实现，工程门槛及 Linux 合成原生窗口验收通过 |
| 03 | P1-S3 | 目录下钻、面包屑、聚合、键盘和候选联动 | 已实现，工程门槛及 Linux 合成原生交互验收通过 |
| 04 | P1-S4 | 性能测量、跨平台及原生窗口验收 | PR #29 原生 AX/UIA 自动化通过；默认独立分发构建为日常验收目标；macOS 原生性能及最终视觉验收保留，旧沙箱授权生命周期移出主线 |
| 05 | P4-B1 | 清理执行器安全门槛与独立双授权契约 | PR #46 已合并并通过六项 CI；额外耐久及回收增强延期；本阶段工程交付完成（非完整生产清理验收） |
| 06 | P4-B2 | 独立分发的安全同卷隔离执行器、持久收据及受控恢复 | PR #48 已合并，六项 CI 通过 |
| 07 | P4-B3 | 桌面清理页接入、同卷隔离与恢复、真机验收 | PR #49、#50 已合并；六项 CI 与默认 macOS 原生清理、恢复及重新扫描验收通过；本阶段完成 |
| 08 | P4 系统回收站增量 | 独立适配原生系统回收站；不使用普通路径或永久删除回退 | macOS 同卷单项候选已实现；核心与交叉类型检查通过，真实原生 CI 待验收 |
| 09 | P5 | 活动历史、详情、过滤、清除确认及清理审计 | 待实施 |
| 10 | P6 | 设置、持久化、默认范围及隐藏目录策略 | 待实施 |
| 11 | P7 | 整体原型对照、原生交互、可访问性与跨平台收口 | 待实施 |

P1 基础、P2、P3、P4-A 及既有本地执行器已经形成实现基础，保留现行契约及未完成验收项；不将代码存在或历史合并视为已全面验收。P1-S1 至 P1-S4 依次核对与其依赖的既有扫描、发现项、清理预览契约，P7 完成整体验收。P4-B1 前重新核对 P4-A 及执行器已有实现和未完成的安全验收。

### 调度和完成条件

- 任一时刻只允许一个功能阶段作为当前开发阶段，不开并行写入分支。2026-12-09 项目所有者明确放弃 Mac App Store，正式产品走 Developer ID 独立分发。历史 mas-sandbox 只读兼容配置与证据保留；取消独立沙箱清理进程和专用 XPC 前置要求。P4-B1 截至 PR #46 的工程契约已通过验收，OS 重启、物理掉电、外部防回滚、历史自动回收与配额释放作为后续增强，不阻塞 P4-B2/P4-B3；未验证项不登记为通过。保留原生窗口、性能、文件身份/范围、明确执行确认、禁止覆盖、持久收据、失败关闭及实际临时目录验收。
- 阶段完成条件：代码审查、相关编译、格式、Clippy、回归测试及该阶段所需实际运行证据齐全；无阻塞缺陷；独立 PR 合并并回读主线。P1-S4 集中进行跨平台原生窗口和性能验收，不把发行、公证或 App Store 审核作为日常开发门槛。
- 如当前阶段存在必需工程验证缺口，先补齐缺口，不把已推送、已合并、待验收混为完成，不启动下一阶段。允许提交未通过验收的候选 PR 用于真实 CI 验证，不绕过门禁。
- 每阶段开始前核对最新主线、当前开放 PR 和依赖阶段证据；完成后按 AGENTS.md 交付，删除本阶段已合并的开发分支，保留主线提交及审计记录。已有设计分支及未合并分支不在本阶段自动删除范围内。
- 只有项目所有者明确调整优先级时才更新本队列。P4-B 权限与发行策略以 macOS 文件访问 ADR 的 2026-12-09 独立分发调整为准，旧沙箱要求仅用于兼容配置。

## 页面功能范围与验收标准（非调度队列）

| 阶段 | 页面/用户流程 | 当前基础与必须补齐的功能 | 本阶段验收条件 |
| --- | --- | --- | --- |
| P1 | 概览 | 已有卷容量、快照时间、扫描入口、真实目录层级旭日图、独立候选汇总和重点发现。P1-S1/S2 已实现数据层与根视图；P1-S3 负责交互，P1-S4 负责最终性能与跨平台验收。 | 实际卷快照和报告驱动。检查未知、零值和部分报告状态。核验默认 1320×850、宽布局起点 1160×735、最低 980×640，以及原生窗口与样式图的差异；P1-S 另验收层级权重、导航、真实数据及性能。 |
| P2 | 扫描 | 基于真实任务事件实现准备、读取统计、取消、退出和终止结果状态，展示冻结的任务资源上限、实际耗时、最近警告及手动恢复入口。 | 实际目录、权限失败、取消、再次扫描；不虚构百分比，不自动继续已取消任务。 |
| P3 | 发现项 | 已有路径、类别、规则、原因、逻辑长度、完整性、详情；类别计数与分类筛选、关键词搜索、可信度和完整性组合筛选、四种排序、每页最多 20 项、原报告索引选择及详情任务时间。 | 对大量结果测试，保持原始路径无损，详情与当前报告一致；无虚构可信度百分比。 |
| P4 | 清理预览与执行 | 已实现清单复核与历史本地执行入口；独立分发安全执行器尚待接入。P4-B1 工程契约通过，P4-B2 当前实现同卷隔离与恢复，P4-B3 接入桌面。 | 清单与执行确认分离；实时身份、范围、权限及规则检查；不覆盖、提权或永久删除；持久收据、失败关闭、恢复重新确认及实际临时目录验收。 |
| P5 | 活动 | 已有当前会话扫描历史和警告；补齐明确事件类型、查看详情、过滤、清除确认及清理审计。 | 操作与实际任务一致，保留失败原因；不记录内容、凭据或书签，不上传。 |
| P6 | 设置 | 已有扫描范围、最大深度/目录项数和 macOS 授权列表；补齐隐藏目录策略、默认范围和持久设置、活动清除入口。 | 设置在新任务开始时冻结；重启恢复不自动扫描；沙箱默认范围必须使用有效授权，不回退普通路径。 |
| P7 | 整体产品体验 | 逐页消除原型差异，补齐键盘与焦点、可访问性、列表性能、窗口适配及跨平台原生交互。 | 同一源版本的实际窗口截图和操作结果；与原型逐项对照；独立标记每个平台实际验收状态。 |

已有基础功能不重复开发。每个阶段仅在其验收证据齐全时标记完成；代码实现、编译/测试、原生 UI 操作、平台运行验收和合并状态分别记录。开发采用独立分支和可回滚提交，进入下一阶段前核对上一阶段未完成项，禁止以合并代替验收。

## 历史容量图说明（P1，P1-S2 已替换）

内环以选中卷的 OS 容量快照为分母。青绿渐变表示已用容量，石墨灰表示可用容量。中环以当前报告的候选逻辑长度合计为分母，并按候选类别聚合。外环与中环共用候选逻辑长度分母，按类别排列，每类最多单列六个最大目录，其余合并。目录段只使用实际候选长度；颜色、跨度和排序不能生成虚构候选。不存在非零候选长度时不绘制中、外环。卷未知时不绘制内环。卷选择与扫描根互相独立，候选环不能解释为当前显示卷的真实物理占用或可释放空间。部分报告、扫描中、失败后的已收到数据必须明确标注；总量使用宽整数避免 u64 溢出。重点发现按逻辑长度降序选取最多六项，同值保持报告索引顺序。

## 真实目录层级旭日图（P1-S，实施中）

2026-12-06 补充开发计划。参考 DaisyDisk 的 [Understanding the disk map](https://daisydiskapp.com/guide/4/en/UnderstandingSunburst) 和 [Disk overview, scanning](https://daisydiskapp.com/guide/4/en/DisksOverview)。参考交互和数据表达，不复制其品牌、视觉资源或实现。保留 GPUI Kit、2026-12-05 窗口布局及 Volsift 的候选规则、授权与清理复核流程。P1-S 保留 P1 的子阶段编号；工程主线交付后的实施调度见本文件唯一线性执行计划。P4-B1/B2/B3 的设计与安全边界不变。每个子阶段独立 PR，不与其他功能阶段并行开发，不绕过现行验收门槛。

### 当前缺口和数据契约

PR #15 设计时的缺口：旧 overview.rs 用 OverviewSummary 聚合 Finding 构成混合三环，不能重建真实层级。P1-S1 已通过原有遍历收集独立 DiskUsageTree 并在任务退出后发布，P1-S2 已改用该树绘制根视图；原 ScanEvent、候选摘要及卷容量契约保留。

目标界面将卷容量和目录旭日图分开显示：

- 卷容量：继续使用 VolumeInfo 的 OS 快照、显示卷身份和真实时间。已用与可用以同一卷总容量为分母。未知显示未知，切换显示卷不改变扫描授权、目录树或清单。
- 目录旭日图：只使用用户明确选择的扫描根内已测得的目录/普通文件层级。每次聚焦一个目录，以其已统计逻辑长度为分母；每个子扇区在父扇区范围内按比例分割。部分报告的比例仅针对已统计数据，不表示整个目录的真实占用比例。禁止将卷已用空间、目录逻辑长度和候选合计放在同一比例图；禁止用卷已用减目录逻辑长度推算隐藏、系统或可清理空间。
- 候选：保留 OverviewSummary、分类和重点发现，作为独立的候选摘要及图上标记。候选字节数继续使用现行候选内文件身份去重契约，不能代替目录树的节点权重。候选与普通目录分离，只有原报告中的有效 Finding 能进入现有清理预览；普通文件、目录或“其他小项”不能自动成为清理目标。

P1-S 首版目录树采用按路径统计普通文件逻辑字节数（metadata.len），每个已测得的路径出现一次；硬链接的不同目录项可能重复计数。明确标记为“文件逻辑长度（按路径）”，不宣称唯一文件字节、物理占用或可释放容量。候选原有按身份去重语义不变。APFS 克隆、稀疏文件、压缩、快照、共享卷空间、文件系统元数据和受限目录使逻辑大小与卷容量不可直接相减。以后若增加实际分配字节或身份去重视图，须另行定义平台能力、跨目录归属和一致性测试，不混用首版度量。

### P1-S1：真实扫描树与有界快照（已合并，工程门槛通过）

- 在 diskloom-core 新增只读树快照类型（建议 DiskUsageTree、UsageNodeId、UsageNode、UsageMetric、TreeCompleteness）。根及节点 ID 仅在该报告内有效，保存父 ID、原生名称/路径组件、节点类型、逻辑字节 u128、完整性、直接子节点和候选关联；目录权重来自子节点和明确定义的已统计聚合项，不叠加父目录自己的汇总值。零字节目录、未读取/部分目录和聚合项仍能通过列表访问；未知字节不等于零。
- 复用 diskloom-scanner 的发现遍历和候选测量遍历，提取共享的元数据观察与自底向上聚合；普通目录和文件同样进入树，候选子树通过已有测量路径收集结构。保持原候选发现、规则上下文、候选内身份去重、警告、取消、深度与全局目录项预算，不为旭日图执行第二次全量扫描，不重复收取同一观察的预算，不扩大授权。默认 CLI 的现有接口及 JSON 事件语义不变；桌面按需启用树快照结果，macOS 经现有 Broker 和 Job worker 同一只读租约返回，未验证兼容前不替换现有接口。
- 树节点/路径存储与队列均有独立显式上限。初版建议节点上限不超过已配置 max_entries 加根节点、树索引内存预算暂设 128 MiB（须按实际分配/峰值内存验证并修订）；预算耗尽时以明确原因降级或停止树采集，标记树为部分统计，不虚构剩余大小，不改变现有候选预算与结果。不得在 GUI 主线程遍历文件系统。保留原生路径字节，拒绝跟随符号链接/重解析点；首次实现不主动跨挂载边界，跳过时显式标记树范围限制，不能隐式改变候选扫描原有边界。
- 树快照绑定扫描任务 ID、报告版本、实际根、度量、时间和授权上下文。仅在 worker 退出并释放租约后提交最终快照；扫描中继续现有进度/候选展示，不发布伪造的完整树。取消/失败只展示已安全得到且明确标注的部分数据，否则显示不可用。换根、重扫、撤销、清理结果变化时按现有机制使快照失效，迟到事件不得复活旧树。

验收：使用临时合成目录测试普通文件、嵌套目录、候选子树、零字节、硬链接、稀疏文件、非 Unicode、符号链接、权限失败、预算、取消、树存储耗尽及部分报告；父子权重守恒；候选原报告索引与现行字节/完整性回归；默认 CLI 输出回归；沙箱不增加读取范围。

#### P1-S1 实际工程证据（2026-12-06）

- [PR #17](https://github.com/bruceblink/Volsift/pull/17) 已合并，主线提交为 [f22eacca10eb2feee88fcc705e71861799f9a544](https://github.com/bruceblink/Volsift/commit/f22eacca10eb2feee88fcc705e71861799f9a544)，代码树 `bd0b28d4cf0d7ad534e40eaed43113e940747c0d` 与实际测试版本一致。
- Linux x86_64 / Rust 1.99.1：core 14 项、scanner 14 项、CLI 1 项、access 23 项、desktop 65 项通过；去除全部 Linux capabilities 后，另有 3 项权限回归通过（共 120 项，无失败）。格式检查、差异检查、核心/扫描器/CLI/授权严格 Clippy 及 desktop 模块独立严格 Clippy（--no-deps）通过。
- macOS aarch64 原生授权桥接 crate 与 Windows x86_64 GNU 扫描器交叉类型检查通过；Windows 当前仅保留候选扫描，目录树明确返回不可用。未执行 Windows 原生运行测试。
- 完整 desktop 严格 Clippy 受主线既有 diskloom-cleanup/src/lib.rs:621 的 needless_return 警告阻塞；macOS 完整桌面交叉编译受 GPUI 的 Metal shader 构建产物限制，未取得成功证据。需补齐必要的工程检查，不修改 P4-B 授权契约。
- 原生 macOS 沙箱运行、同设备挂载边界、真实窗口和峰值内存仍待验证；按 P1-S4 统一完成跨平台原生窗口与性能验收，不将代码合并等同于完整阶段验收。未扩大读取授权，未执行清理。
- P1-S1 后续工程收口：Linux x86_64 / Rust 1.99.1 完整 workspace 测试（含 ignored，UID 1001 且移除全部 Linux capabilities）128 项通过；workspace 格式、all-targets check、严格 Clippy 通过。复测发现已有 Unix 清理执行器在极短间隔删除重建目录时可能遇到设备号、inode、长度、mtime 同时复用，原身份回归实际失败。最小修复保留确认时的只读 no-follow 目录句柄（根及候选），防止对象生命周期内 inode 回收复用；原测试及新增回归通过。没有扩大授权或改变收据格式；不解决祖先替换、rename 竞争、恢复阶段身份和跨平台 P4-B 安全问题，P4-B 仍暂停。
- macOS aarch64 mas-sandbox 完整桌面 all-targets 交叉类型检查通过。Linux 宿主上的 gpui-pre-apple 0.3.14 build.rs 跳过 Apple shader 生成；使用同版 build.rs 的实际 cbindgen 0.28.0 生成逻辑和 Metal 源码，在隔离 target 中生成 stitched_shaders.metal（SHA-256 7dff3c2698a8a1a4f2f4f1383ff1705286326a712d918071b1e200bfb6df83dc），未改仓库依赖或伪造占位 shader。此证据仅为类型检查，不证明原生链接、签名、Metal 或沙箱运行。
- P1-S1 相关工程门槛已补齐，允许推进 P1-S2；原生平台运行、真实窗口和性能统一在 P1-S4 验收，不视为已完成。未执行真实用户文件清理，回归操作仅使用新建临时夹具。

### P1-S2：旭日图布局与原生绘制（已实现，工程门槛通过）

- 新增纯布局模块（建议 apps/diskloom-desktop/src/sunburst.rs），输入不可变树、聚焦节点、图半径与显示预算，输出带节点/聚合身份的扇区列表；角度计算使用 f64 和 u128 权重，原生 GPUI Kit canvas/PathBuilder 负责绘制。只复用现有 sector 等绘图基础，不把 category ring 伪装为目录深度。
- 一级子目录占内侧第一层，后代逐层向外。按逻辑大小降序，同值按原生名称稳定排序；各级颜色继承一级分支色调，普通文件为中性色，候选使用独立标记而非改变权重。初版按可用半径显示 3–6 层，先设全图可见扇区预算 512；窄于约 3 逻辑像素弧长或超出绘制预算的兄弟项合并为该父节点下“其他小项”，保存成员映射和精确字节合计。预算/深度限制只影响显示，不丢弃已记录节点；无法绘制的下一层仍可下钻或经列表访问。零权重不绘制最小假扇区。
- 扇区原始角度来自真实权重，细小间隙只改变着色区域，不重新分配比例；父子区间嵌套且不重叠，最后子段终点与父段对齐。角度、半径和命中测试共享同一几何模型。起始角统一为十二点方向；命中考虑缩放、圆心、环间间隙与角度跨界，不把不可见项映射为其他文件。
- 图中心显示当前聚焦目录名称、逻辑长度及完整性；尚未得到树时保留独立卷容量及空/扫描中提示，不生成示意数据。当前候选组成图在过渡期间仅作明确标注的独立候选摘要，真实旭日图上线后移除混合三环主图。

验收：固定树输入覆盖空/全零/极端比例/超大 u128/多级/聚合/窗口缩放；逐层区间和字节守恒；命中与绘制一致；大树渲染扇区数受限，不能凭动画掩盖延迟或错误。

#### P1-S2 实际工程证据（2026-12-06）

- 新增纯布局 sunburst.rs 和原生 sunburst_chart.rs。采用真实 u128 权重、f64 累积角度、3–6 层、512 扇区预算、同级聚合成员映射及共用的绘制/命中几何；零值不伪造扇区。根视图独立显示卷容量和候选摘要，部分树明确标注，布局缓存绑定报告、焦点和半径。旧混合三环已移除；P1-S3 尚未接入交互。
- Linux workspace 136 项测试通过（包括权限测试），严格 Clippy、fmt、all-targets check 通过；ui-acceptance 桌面 74 项通过。真实 48 B 临时目录扫描到布局的端到端回归通过。macOS mas-sandbox 完整桌面交叉类型检查通过（沿用 P1-S1 实际 shader 生成方法，非真机运行）。
- [实际工程记录、6 张 Linux 原生窗口合成树截图及复跑脚本](qa/2026-12-06-sunburst/README.md)。完整树三种窗口尺寸、未扫描、零值、部分树已核对；原生 macOS/Windows、真实窗口扫描/下钻及性能验收仍按 P1-S3/S4 执行。未扩大权限、未执行真实用户清理。
- 本阶段相关工程门槛完成，合并并回读后推进 P1-S3；P4-B 仍暂停。

### P1-S3：目录导航和候选联动（已实现，工程门槛通过）

- 悬停图扇区与右侧对应列表互相高亮，显示名称、类型、逻辑长度、当前聚焦目录中的占比、完整性和候选标记；鼠标离开恢复稳定状态。点击目录下钻，点击圆心返回上级，面包屑支持回到任意当前根内祖先；文件只显示元数据，聚合项展开成员列表，不把虚拟聚合项当作真实路径。
- 右侧按当前焦点列出直接子项和可展开的小项聚合，分页或虚拟化，默认每页 20 项。支持键盘焦点、上下选择、Enter 下钻、Escape/返回键回上级和可访问名称。任何交互只读取当前不可变树，不发起磁盘访问、不创建授权、不改变扫描根。切换视图不影响冻结清理计划。
- 发现项联动使用原报告索引和当前报告版本，允许从真实候选标记打开现有详情并加入清理预览；不直接执行清理。普通目录和文件只有浏览与详情，无删除按钮，无自动候选生成。宽屏图和列表并排，紧凑屏幕上下布局，扫描按钮与目录选择保持可达；具体视觉约定见 DESIGN.md。

验收：在 1320×850、1160×735、980×640 真实原生窗口操作悬停、下钻、面包屑、键盘、聚合和候选联动；长路径无损显示/复制；换根、重扫、授权撤销后旧焦点和回调失效；清理授权流程不受影响。

#### P1-S3 实际工程证据（2026-12-06）

- 新增 usage_browser.rs 与 usage_browser_view.rs。复用真实树和几何；报告、焦点及视图代际校验；原生图/列表悬停、下钻、面包屑、圆心返回、聚合、20 项分页、键盘及候选联动。聚合不具备路径或清理身份；真实候选再次核对原报告索引与无损路径。浏览不改变扫描范围、授权、清理清单或冻结复核。宽窗图与列表并排、紧凑窗纵向滚动，扫描操作固定，独立卷容量卡移到浏览区下方；不在 hover 重算树。
- Linux workspace 139 项测试通过（包含权限回归），ui-acceptance 桌面 77 项通过；fmt、all-targets check、严格 Clippy 通过。macOS mas-sandbox 完整桌面交叉类型检查通过（非原生运行）。
- [工程及 Linux 原生窗口实际验收记录](qa/2026-12-06-sunburst-navigation/README.md)：23 次有效捕获、18 张不同原图，原生剪贴板精确匹配；1320×850 主要交互，1160×735 和 980×640 下钻与紧凑滚动。旧回调拒绝及冻结复核保持由回归测试验证。原生 macOS/Windows、真实扫描的完整原生交互、极端长路径、完整辅助技术和性能尚未验收，不以合并替代 P1-S4。
- 本阶段相关工程门槛完成，合并并回读后推进 P1-S4；P4-B 仍暂停。

### P1-S4：性能、平台验证及交付（工程已合并，剩余原生验收保留）

- 分别测量同一合成数据集的原有候选扫描和启用树快照后的扫描时长、峰值内存、节点数、树构建/布局耗时和交互延迟。建议 1 万、10 万及默认 20 万目录项规模，在实际机器记录数据；初始目标为稳定交互 P95 ≤ 50 ms、热布局 P95 ≤ 16.7 ms（仅目标，实际硬件与测量方法需记录），不能靠提高目录项预算或扩大权限达成。绘制预算和索引缓存依据实际结果调整，至少按报告/焦点/尺寸失效，不在每次 hover 全量重算树。
- 运行 workspace fmt/check/clippy/test、扫描器与 CLI 回归、原生布局单元测试、macOS 特性编译及真实窗口交互。Linux、macOS 和 Windows 分别记录实际证据；未运行的测试不宣称通过。截图应来自同一源版本，检查无扫描、完整树、部分树、下钻、聚合和最小窗口。实际 macOS 仍复用现有只读沙箱验证，不要求 Full Disk Access、提权或 App Store 发行。
- 实现、编译/测试、原生 UI、沙箱运行验收、性能测量与合并分别登记；各子阶段以本文件唯一线性执行计划记录的状态和实际验收证据为准。后续若增加物理占用/隐藏空间、整卷分析或 APFS 专项适配，先独立设计度量和权限边界。

#### P1-S4 实际工程证据（2026-12-06）

- [基准、原始数据、复现脚本及原生窗口证据](qa/p1-s4-benchmark/README.md)：同一合成目录的 Release A/B 实测覆盖 1 万、10 万和 20 万目录项。布局 P95 分别从 0.768、23.485、51.566 ms 降至 0.170、1.369、3.353 ms；20 万项模型首次构建 P95 7.029 ms、聚合展开 P95 46.979 ms。延迟聚合排序仍保持显示顺序和成员精确性，稠密索引在报告失效时释放。未改变扫描器预算、CLI 语义、授权或清理契约。20 万项仍保守标记部分统计。
- Linux workspace 141 项、桌面 ui-acceptance 79 项测试通过，workspace 格式、严格 Clippy 和全目标类型检查通过；macOS MAS 桌面及 Windows 扫描器/CLI 交叉类型检查通过，不是原生运行验收。
- 同版本 Linux 原生窗口：真实 104 项临时目录扫描、完成报告、下钻、返回、紧凑窗口及长名称/非 Unicode 名称显示，另重跑 23 次合成窗口交互（剪贴板路径匹配）。真实扫描用专用验收夹具，不执行清理；没有实测大树原生窗口 input-to-present P95。
- [Linux 原生窗口测量与挂载边界补充验收](qa/p1-s4-native/README.md)：Debug、单 CPU 配额、Xvfb/软件 Vulkan 的 1 万、10 万、20 万真实文件扫描，每组 60 次 XTEST 到 XGetImage 可观察图像状态变化。P95 分别 56.508、54.786、54.695 ms，均未达 50 ms 目标；GPUI 进程峰值 RSS 分别约 260.86、283.26、309.11 MiB。不是物理显示器或 Release 真机呈现时延。真实极端路径剪贴板 300 字节 UTF-8 及 161 字符无损编码验证通过。新增 Linux 同设备挂载拓扑识别，仅调整树边界而不改变原候选扫描；三项回归通过，实际 bind mount 被环境拒绝且未提权。Linux workspace 144 项、桌面 ui-acceptance 79 项通过，严格 Clippy、格式、全目标检查及 macOS MAS/Windows scanner/CLI 交叉类型检查通过。
- 2026-12-07 补充验收：[实际 Linux 同设备目录及文件 bind mount 测试和 Debug 聚合交互测量](qa/p1-s4-native/README.md#follow-up-acceptance-2026-12-07)。独立用户/挂载命名空间成功创建并卸载两个真实同设备挂载，扫描进程 CapEff 为零；原候选扫描和树扫描事件一致，树仅计本地 7 字节且为部分统计，显式选择挂载目录为根后 13 字节完整统计。新增实际聚合点击与 Escape 返回测量，1 万项 Debug 环境各 20 次，P95 分别为 55.726、76.750、103.075 ms（hover/展开/返回），未通过 50 ms 门槛。新增跨平台 CI 入口不等于 CI 运行成功。
- 2026-12-07 实际 CI 证据：[原生验收运行 47731926454](https://github.com/bruceblink/Volsift/actions/runs/47731926454) 三个平台任务均成功，测试代码树与 PR #24 合并树一致。Linux Release 的 1 万、10 万、20 万项悬停、聚合展开和返回共九组 P95 均不超过 50 ms，其中 20 万项展开 P95 48.112127 ms；macOS 原生构建及 90 项测试（3 项权限测试忽略）、Windows 原生构建及 22 项测试通过。实际数值、范围及日志见[验收记录](qa/p1-s4-native/README.md#github-actions-actual-native-results-2026-12-07)。新增 macOS 真实只读挂载卷与非 root 权限测试入口，必须获得实际原生 CI 结果后才可登记通过。
- 2026-12-07 [PR #25](https://github.com/bruceblink/Volsift/pull/25) 已合并，实际 [CI 47778231068](https://github.com/bruceblink/Volsift/actions/runs/47778231068) 三个平台任务通过；合并树与测试树一致。macOS 15.8.2 非 root 实际异设备 HFS+ 只读挂载、父树 7 字节部分统计、显式挂载根 13 字节完整统计及卸载均通过；补跑 3 项权限回归，macOS 合计 93 项、Windows 22 项测试通过。Linux Release 九组窗口 P95 再次达标，20 万项展开 44.475970 ms。[证据与范围](qa/p1-s4-native/README.md#pr-25-native-ci-follow-up-2026-12-07)。
- 新增独立 QA 签名沙箱探针及实际原生 CI 拒绝测试入口；复用原生选择器、Broker、worker 和原 Entitlement，非交互 CI 验证无授权访问拒绝；独立交互模式需要真实用户选择，验证 100 次租约、重启及撤销。新入口及交叉检查不等于原生沙箱通过。
- 2026-12-07 [PR #26](https://github.com/bruceblink/Volsift/pull/26) 已合并，[CI 47792845974](https://github.com/bruceblink/Volsift/actions/runs/47792845974) 全部通过。独立签名 QA 应用采用原三个只读 Entitlement，未授权两个目录的读取与创建均被 macOS 实际拒绝（四项 EPERM），普通对照程序可访问，夹具未修改；Linux Release P95 再次达标。此结果不代表签名生产窗口、真实选择器和持久书签生命周期已验收。
- 新增 macOS AX 与 Windows UI Automation 原生交互验收候选，使用真实临时目录、正常扫描入口、真实状态和稳定可访问标识。macOS 验证下钻、返回及聚合；Windows 验证目录树不可用时的候选保留。脚本不能代替实际原生执行证据；不申请辅助功能权限，不执行清理。
- [PR #27 首轮 CI 47810467203](https://github.com/bruceblink/Volsift/actions/runs/47810467203) 失败：macOS 实际扫描及真实目录树已观察到，但 AX 导航未切换页面；Windows 静态文本 UIA Name 为空，尚未启动扫描。两端夹具未修改。补充真实状态文本值及独立语义点击回调，保留原有禁用和报告校验，等待原生复验。
- [PR #27 第二轮 CI 47815549538](https://github.com/bruceblink/Volsift/actions/runs/47815549538)：Windows 实际 UIA 全流程和夹具完整性通过，最终 CP1252 控制台输出失败；macOS AX 扫描、下钻、返回及聚合通过，仅发现项详情抽屉未观察到。修复控制台 Unicode 序列化和详情抽屉打开时序，保留真实报告身份校验，并显式预检既有 AX 信任，不申请权限、不跳过验收。等待原生复验。
- [PR #27 第三轮 CI 47823597829](https://github.com/bruceblink/Volsift/actions/runs/47823597829)：Windows 原生 UIA 完整流程通过；Linux Release 与 macOS 原生回归、挂载、签名拒绝通过；macOS AX 在返回上级时未更新目录状态，未到达详情抽屉。补充视图代次隔离、令牌校验后的语义动作分发、回归及诊断，等待真实复验。
- [PR #27 第四轮 CI 47831906562](https://github.com/bruceblink/Volsift/actions/runs/47831906562)：Linux 严格 Clippy、81 项桌面测试、13 项共享布局测试与九组 Release P95 通过；Windows UIA 通过；macOS AX 返回概览动作后仍停留扫描页，尚未进入下钻。本轮补充语义动作后的显式重绘、夹具专用动作回调诊断及页面转换断言，未确认故障根因，等待原生复验。
- 2026-12-07 项目所有者确认调整共享 CI 性能门禁：聚合展开 P95 ≤ 50 ms 保留为优化目标，50 < P95 ≤ 100 ms 记录警告但不阻止合并，P95 > 100 ms 阻止合并；悬停及 Escape 返回仍要求 P95 ≤ 50 ms。所有原始采样、样本数、功能断言及安全门槛保持不变。第五轮 CI 47837547032 的 20 万项展开实测 50.939470 ms 按新规则为目标警告，历史运行仍为原门禁下的失败；Windows 通过，macOS 任务取消，不能据此登记完整原生验收通过。
- [PR #27](https://github.com/bruceblink/Volsift/pull/27) 按项目所有者单次复验豁免合并，主线 [20e987eb33dc9c76027e3da00c5ec48fb67f8623](https://github.com/bruceblink/Volsift/commit/20e987eb33dc9c76027e3da00c5ec48fb67f8623)，实际合并树与 PR 头一致；2026-12-08 回读确认只保留 main、无开放 PR。[第六轮 CI 47841592922](https://github.com/bruceblink/Volsift/actions/runs/47841592922) Linux、Windows 成功，macOS 取消，整体失败。Linux 20 万项展开 P95 49.407274 ms；新版性能门禁通过。[原始证据](https://github.com/bruceblink/Volsift/actions/runs/47841592922/artifacts/16069852254)。[单次豁免记录](https://github.com/bruceblink/Volsift/pull/27#issuecomment-7485154091)不等于全平台验收。
- [PR #29 原生 CI 47963686461](https://github.com/bruceblink/Volsift/actions/runs/47963686461)：Linux、Windows 通过；macOS 原生构建、38 项桌面测试、挂载及签名拒绝通过。AX 下钻、返回及聚合通过，但发现项导航回调已执行后系统仍暴露概览树，所有记录动作均为非活动窗口。补充仅验收夹具的启动激活、真实前台 PID/焦点检查及发现项页面转换断言，保留原有全部验收要求；未证明根因或实际复验通过。
- [PR #29 前台复验 CI 47968827302](https://github.com/bruceblink/Volsift/actions/runs/47968827302)：Linux、Windows 通过，macOS 原生构建及签名拒绝通过；[实际回执](https://github.com/bruceblink/Volsift/actions/runs/47968827302/artifacts/16128131081)确认窗口真实前台，扫描完成并进入扫描页，返回概览回调已执行但系统仍暴露扫描页 AX 树。前台激活有效但未解决问题。补充 macOS 语义动作完成后的实际视图重建及内部 AX 树诊断，保留真实系统树断言，待新原生 CI。
- [PR #29](https://github.com/bruceblink/Volsift/pull/29) 最终 [原生 CI 47972448564](https://github.com/bruceblink/Volsift/actions/runs/47972448564) 与 [专项 CI 47972448621](https://github.com/bruceblink/Volsift/actions/runs/47972448621) 六个任务全部通过。macOS 38 项桌面测试、实际 AX 扫描、导航、下钻、返回、聚合和详情自动化通过，[原始 AX 回执](https://github.com/bruceblink/Volsift/actions/runs/47972448564/artifacts/16129490573)；Windows UIA 通过。Linux 81 项桌面及 13 项布局探针测试通过，20 万项聚合展开 P95 27.249632 ms。合并主线 [4489cbab224cf4782bd5d2d584f62bb52950a627](https://github.com/bruceblink/Volsift/commit/4489cbab224cf4782bd5d2d584f62bb52950a627)，树 12618ee8493bc912ca785448e033e4de376c3fd2 与已验收提交一致。此前失败为历史证据，不能删除，也不能据此宣称完整原生授权及真机性能通过。
- 尚未执行或未充分验证：macOS 原生性能、签名生产应用交互授权及书签生命周期、适用的同设备挂载别名、最终平台视觉和辅助技术验收（Windows 目录树仍不可用）。Linux Debug 大树内存、极端路径剪贴板及静态同设备目录/文件 bind mount 已测，不代表其他平台和并发挂载替换安全。后续依调度条款保留这些待办，不再重复阻塞不涉及原生窗口的 B1-a；清理域启用之前的真实安全与授权验收不豁免。

## 容量刷新和任务计时说明（P1）

启动只读取一次卷快照，用户可在概览页显式刷新。刷新使用后台执行器，同一时刻最多一个读取任务；正在刷新时标记当前数据仍是上一份快照。新快照按挂载点、系统报告名称和文件系统匹配当前展示卷（仅为显示身份，不是权限或文件身份）。卷不再出现时取消选中，不能沿用旧索引误指其他卷。未取得容量时显示未知，不清空扫描报告或改变目录授权。快照时间为系统读取完成的 UTC 时间；合成验收报告没有真实容量时间。

任务开始时间记录用户发起有效扫描任务的墙钟 UTC 时间（含授权获取和排队）；耗时采用单调时钟。仅后台任务实际返回且授权使用期限结束后冻结结束时间和耗时；扫描器的 Completed/Cancelled 事件本身不是 worker 已退出。活动任务每秒刷新显示；新报告、换根或撤销导致报告清除时，旧计时失效。错误和取消的任务也记录实际耗时。合成验收报告不伪造扫描时间。

## 概览布局与详情交互说明（P1）

默认窗口为 `1320 × 850`；达到 `1160 × 735` 后进入宽布局。最低窗口尺寸为 `980 × 640`。品牌只显示在左侧栏；概览标题右侧显示 `只读 · 安全`。宽布局将空间图和扫描控制并列，右侧显示容量信息、卷切换和独立的目录选择器。紧凑窗口保持目录选择和主要扫描操作固定可见，空间图、容量详情和发现列表可滚动。只提供一个主要任务动作：空闲时开始或重新扫描，任务活动时取消，终止事件收到后等待任务退出。目录选择和授权仍走已有入口，不能由容量卷切换隐式改变。导航保留可访问的文字名称和图标。

点击重点发现行时，应用按原报告索引打开详情抽屉。重新扫描或更换目录会清空旧报告。概览行显示路径摘要、逻辑长度、可信度、类别和规则原因。详情保留完整性、完整路径和复制入口。非 Unicode 路径使用无损编码。

## 扫描任务状态说明（P2）

扫描控制统一依据任务是否活动、终止事件与取消请求。目录选择和任务准备阶段不等同于扫描器已读取目录；Started 后才显示正在读取与统计。Completed/Cancelled 先进入等待退出阶段，只有 worker 返回（沙箱模式同时释放沙箱访问权）后才允许重新启动。终止事件后不再接收进度、发现或警告；worker 失败优先于已收到的终止事件，正常返回却缺失终止事件也属于失败。取消不会自动启动后续任务。目录项上限与深度在发起任务时冻结，显示值不是预计总工作量，不使用伪造百分比或 ETA。

扫描页保留真实任务开始、结束和单调时钟耗时，明确完整、部分、取消和失败结果。失败后的已收到候选仅供查看，不标为完整报告。最近警告按接收顺序逆序显示最多三条，活动页保存最近二十四条警告详情，总计数独立保留；清除操作历史不清除当前报告警告。路径采用无损表示。普通 worker 的 Rust unwind 转为任务失败，不承诺恢复进程 abort 或强制中断系统 I/O。macOS 仍采用既有授权和撤销机制，不回退到普通路径。

## 发现项浏览说明（P3）

原始报告追加顺序和 Finding 数据不变。分类计数统计全部已收到候选，不受筛选影响；搜索、类别、可信度和完整性同时满足才匹配。搜索词按空白分隔，各词可匹配完整无损路径、规则 ID、规则原因或类别名称；使用 Unicode 小写转换，不执行文件系统查询、正则表达式或路径身份解析。输入后按搜索或 Enter 应用，不在每次键入时重新排序；超过 4096 字节明确拒绝，不截断或替换上次查询。

默认容量降序，支持容量升序、原生路径顺序、报告接收顺序，相同排序键以原报告索引确定顺序。每页最多构建 20 个发现项卡片，缓存匹配索引，报告追加或条件变化才重新计算；筛选、排序、分页操作重新定位滚动区。类别数为全报告数量，匹配数单独显示。切换条件或页后，若详情选中项不在当前页则清空详情选择，不能隐式选择另一目录。详情、复制及加入/移出清理预览均使用原报告索引。筛选不会清除隐藏项的预览选择；新扫描和换根同时使旧索引、预览、搜索和筛选失效。概览的查看全部入口重置筛选。详情标注所属任务的真实计时，不伪造单个候选扫描时间。

此阶段仅增加报告浏览和只读预览选择，不添加清理执行权限。大报告使用分页约束原生元素数量，但尚不承诺异步索引、全量虚拟列表或任意规模下的搜索延迟；需依据实际性能测试进一步优化。

## 清理计划与复核说明（P4-A）

清理预览分为选择清单和独立复核两步。生成计划时冻结当前根目录、原报告索引、完整候选快照、规划目标和会话内版本。确认动作只记录“已复核清单”，不授予写权限、不调用文件系统操作，也不是未来执行器的执行确认。回收站与隔离区目前仅为规划选项；没有选择实际隔离位置，也没有检查系统回收站的可用性。

只有后台扫描已退出、报告完整、目录授权可用且清单一致时，才能进入复核。重复或过期索引、根目录本身、相对路径、父级遍历、范围外路径、重复或父子重叠路径、部分统计、低可信度和用户管理目录都会阻止复核。路径检查基于原生路径组件，不读取文件系统；不能证明实时身份、硬链接或大小写别名一致。逻辑长度使用 u128 精确相加，不等于可释放空间。

选择、报告、根目录、规划目标或授权上下文变化会丢弃旧计划。开始目录选择也会使旧复核失效。每次进入、取消或失效都会推进版本；计数耗尽后拒绝复核，不能环绕后复用。确认回调必须匹配当前版本和冻结内容。终止事件之后被忽略的迟到扫描事件不改变报告。发现项搜索、筛选、排序、分页，以及容量刷新和清除活动历史，不改变有效计划。

清理预览的全部候选、仅已选候选和冻结复核清单都每页最多构建 20 张卡片。冻结复核页保留独立的返回与确认操作栏；返回修改或按 Escape 取消复核，保留候选选择。路径与规则原因完整显示并可复制，不把分页位置当作报告身份。清单确认和取消只记录当前会话的复核活动；P4-A 本身不启用执行入口，后续本地执行增量仍须独立确认，macOS 沙箱执行入口在 P4-B 验收门槛满足前保持禁用。

本节保留 P4-A 的只读计划与复核契约；本地执行器现已接入（见阶段表），后续执行授权与安全增量不改变 P4-A 的复核语义。原生平台实际运行验收仍须独立完成。

## macOS 独立清理写授权（P4-B）

2026-12-06 设计增量。唯一授权契约见 [macOS 文件访问 ADR](macos-file-access.md#p4独立清理写授权2026-12-06待实现与验收)，本路线图仅记录实施顺序与验收状态。按唯一线性执行计划，2026-12-08 开始 P4-B1 的可移植安全契约增量。B1-a 不接入清理执行器，不改变主进程或独立清理进程的 Entitlement。

- P4-B1（当前）：先实施 B1-a 双授权预检契约，再推进 B1-b 目录句柄相对操作、原子禁止覆盖、实时身份与范围验证，以及 B1-c 重新授权恢复和结果不确定收据。B1-a 新增 diskloom-cleanup::access，绑定完整 CleanupPlan、GrantRef 世代、会话/请求 ID；两次独立选择、独立最终确认、取得双租约、实时验证并释放，结果不携带写权限。单会话最多 4096 次请求、不淘汰重放历史；单次最多 4096 项，后续 IPC 必须另设字节预算。假后端新增 13 项回归（含 100 次获取/释放循环、断线封闭、错误、取消、重放及 panic），原执行器 7 项临时夹具测试通过；相关回归共 75 项并补跑 3 项无特权权限测试，合计 78 项通过。Linux 严格 Clippy 及 macOS ARM64/Windows GNU 交叉类型检查通过；Windows 既有执行器三项未使用警告仍在。此增量不执行真实清理，不将假后端或跨编译等同 OS 写授权。详细契约及剩余安全门槛见 ADR。
- B1-a 实际交付：[PR #28](https://github.com/bruceblink/Volsift/pull/28) 已合并，主线 [48aec5ad70a9ed3fd1a562842350db8631a9ad58](https://github.com/bruceblink/Volsift/commit/48aec5ad70a9ed3fd1a562842350db8631a9ad58)，合并树与本地验证树一致。[专项 CI 47959178932](https://github.com/bruceblink/Volsift/actions/runs/47959178932) 三平台各 13 项通过，Linux 相关 75 项通过；此前本地补跑 3 项权限测试已通过。[原生 CI 47959178767](https://github.com/bruceblink/Volsift/actions/runs/47959178767) Linux 和 Windows 成功，macOS 构建、原生权限、挂载及签名拒绝成功，AX 聚合展开交互未通过；保留 [实际失败附件](https://github.com/bruceblink/Volsift/actions/runs/47959178767/artifacts/16123955441)，不等同于全平台验收。
- B1-b1：新增 Linux/macOS 单目录只读句柄预检，复用已锁定 rustix 1.1.6，逐级 O_NOFOLLOW、128 路径组件预算、固定父目录及候选身份、根重叠与挂载检查、原生路径保真；只有临时目录测试调用原子禁止覆盖 renameat_with，不增加生产移动入口。测试证明目标在最后检查后出现仍不覆盖，并明确复现源替换竞态只能发现不确定结果、不能保证未移动错误对象。B1-b2 仍须实现全计划身份去重、规则再核对、同设备别名及并发威胁模型下的安全执行契约；B1-c 完成恢复与持久化不确定状态前不得启用生产清理。本地 32 项 cleanup、相关 90 项回归（含 3 项权限测试）、严格 Clippy、macOS ARM64/Windows GNU 交叉类型检查通过；[专项 CI 47963686478](https://github.com/bruceblink/Volsift/actions/runs/47963686478) 三平台授权契约各 13 项、Linux 文件系统 12 项、macOS 原生文件系统 11 项通过；macOS 原生文件系统拒绝非法非 Unicode 名称（EILSEQ），未作有损回退。PR #29 最终三平台原生及专项 CI 已通过并合并；不把 B1-b1 登记为 B1-b 全部完成。详细边界见 ADR。
- B1-b2（当前）：新增 PreparedCleanupPlan，复用两根目录的句柄链及扫描规则；逐候选检查当前规则、无链接实际项目标记、目录身份/嵌套挂载与原生路径元数据清单，并与原报告 item_count、bytes 核对。候选内硬链接按扫描器语义去重；跨候选文件身份、重复目录、观察到的挂载跨越、符号链接和特殊文件保守拒绝。默认且不可提高的初始预算为 512 个持有目录句柄、20 万后代条目、16 MiB 计量路径字节、候选相对深度 64；预算/取消/权限失败不产生部分通过。该预算不是总 RSS 或 OS 句柄数保证，临时遍历资源另有有界开销。真实扫描夹具与负向回归新增 14 项，cleanup 46 项，相关本地回归 105 项（含 3 项非特权权限回归），严格 cleanup Clippy、macOS ARM64/Windows GNU 交叉类型检查通过；PR #30 原生专项 CI 已通过并合并。仍不接入生产移动；原扫描报告未保存完整身份清单，不能证明从扫描以来内容未变，实际同设备别名及最后检查后的源/祖先竞态、恢复/持久化安全仍须收口。见 ADR。
- B1-b2 实际交付：[PR #30](https://github.com/bruceblink/Volsift/pull/30) 已合并至 [d3416066aaadfccceb8fb1be265dccdb678897d6](https://github.com/bruceblink/Volsift/commit/d3416066aaadfccceb8fb1be265dccdb678897d6)，主线树 aa3b5a33ba398527745cc5386e1f59519d7a0f98 与验收树相同。[专项 CI 47985220228](https://github.com/bruceblink/Volsift/actions/runs/47985220228) 与 [原生 CI 47985220161](https://github.com/bruceblink/Volsift/actions/runs/47985220161) 六项均通过；Linux 新计划 14 项、macOS 新计划 13 项，三平台授权各 13 项。macOS AX/Windows UIA 实际通过，Linux 20 万项展开 P95 41.641698 ms。
- B1-b2 挂载证据补充（当前）：独立用户及挂载命名空间中的真实同设备目录/文件 bind mount 均已验证。正常冻结计划为 1 项候选、3 个后代条目、9 逻辑字节；在准备对象仍存活期间插入相同设备、不同挂载 ID 的目录或文件别名，重新准备及旧计划重新校验均明确返回 MountBoundary。探针 CapEff=0、两个夹具成功卸载且内容不变。保存 [Linux 实际回执](qa/p4-b1/linux-plan-bind-evidence-20261208.json)、复跑入口、macOS 真实只读映像及同 inode 大小写别名测试；macOS 实际结果待新 CI。Linux CI 若无法建立私有用户/挂载命名空间，单独记录未运行环境原因，不声称实际挂载通过，不启用提权回退。残余并发源/祖先替换及 B1-c 安全仍开放。
- B1-b2 挂载验收实际交付：[PR #31](https://github.com/bruceblink/Volsift/pull/31) 已合并至 [07291a7de9e46168b31d955ebb7295bdfe94ba42](https://github.com/bruceblink/Volsift/commit/07291a7de9e46168b31d955ebb7295bdfe94ba42)，[专项 CI 47988784881](https://github.com/bruceblink/Volsift/actions/runs/47988784881) 和 [原生 CI 47988784903](https://github.com/bruceblink/Volsift/actions/runs/47988784903) 六项通过。macOS 实际 HFS+ 只读映像异设备、重新准备和重新校验均返回 MountBoundary、卸载后夹具不变，[回执](https://github.com/bruceblink/Volsift/actions/runs/47988784881/artifacts/16134774011)；真实大小写同设备/inode 别名拒绝，14 项计划测试通过。Linux CI 命名空间建立受限，[回执](https://github.com/bruceblink/Volsift/actions/runs/47988784881/artifacts/16136285652) 为 not_run_environment，采用已保存的独立真实绑定挂载证据，不宣称该 CI 重跑通过。原生 AX/UIA 通过，20 万项展开 P95 45.293510 ms。
- B1-c1（已合并）：新增 Linux/macOS DurableCleanupJournal V1 追加日志，冻结操作/会话/请求身份、扫描授权世代、报告版本、实际根与候选对象身份及原生源/目标路径；使用独立 0700 私有目录、0600 唯一日志、句柄相对 no-follow 打开和独占锁。每次先持久化 MoveIntent，之后仅记录 VerifiedMoved、VerifiedNotMoved 或 Unknown，单条在途、固定顺序；不确定或失败停止后续，任何追加/同步失败封闭写入器。重启仅只读解析，未完成意图必须显示 NeedsReconciliation；损坏、截断、版本/顺序/校验链错误拒绝，不自动截断或继续。初始硬上限 512 项及 8 MiB 日志，预留全部结果记录空间；sha2 0.10.9 和 rustix 1.1.6 已在锁文件中，无新外部依赖版本。本地新增 15 项日志测试通过（内部子进程入口单独忽略、由父测试实际调用），累计 cleanup 61 项及相关 Rust 120 项（含 3 项无特权权限回归）；两个实际进程退出夹具（移动前、临时目录原子移动后未记录结果）均恢复为不确定。严格 Clippy、macOS ARM64/Windows GNU 交叉类型检查通过，待原生 CI。仅新增独立日志，不迁移旧收据、不接通生产执行器、不保存写授权。
- B1-c1 实际交付：[PR #32](https://github.com/bruceblink/Volsift/pull/32) 已合并至 [c7cee36255ec9e78d7b3e5b10da17b19d1d0a3e3](https://github.com/bruceblink/Volsift/commit/c7cee36255ec9e78d7b3e5b10da17b19d1d0a3e3)，主线树 3f7aed2aef0abefe9a951d97d8ad3a0aa65f3c63 一致。[专项 CI 47998327814](https://github.com/bruceblink/Volsift/actions/runs/47998327814) 和 [原生 CI 47998327769](https://github.com/bruceblink/Volsift/actions/runs/47998327769) 六项通过，Linux/macOS 原生日志各 15 项，两个实际子进程退出场景均为 needs_reconciliation；Linux 61 项 cleanup、117 项相关 CI 回归，另有本地 3 项非特权权限回归。AX/UIA 通过，Linux 20 万项展开 P95 46.176434 ms。Linux CI 私有挂载命名空间未运行，已有独立实际挂载回执；不等同掉电验证。
- B1-c2-a（已合并）：新增 RecoveryRequest、RecoveryAccessBackend 和 CleanupSession::probe_recovery。复用同一连接防重放历史，拒绝原请求 ID、实时日志及过期请求。对已重开的 V1 历史日志绑定完整字节 SHA-256，整个核对期间保持只读锁；两根目录均重新选择并取得租约，核对实际根与历史设备/inode，逐项句柄相对 no-follow 观察原位和隔离位置、源/目标父链和状态。对占用、缺失父链、矛盾日志等保守分类。独立用户复核后再次比较历史字节和当前端点证据；释放全部租约后返回非授权 RecoveryReview。禁止实际恢复、创建目标、重放、修改历史日志或接入生产执行器。初始单次观察硬上限 16384 路径组件。新增 13 项恢复测试，本地 cleanup 74 项、相关 Rust 133 项（含 3 项无特权权限回归）通过；严格 cleanup Clippy、格式、Entitlement、YAML/Shell 语法检查通过。macOS ARM64 与 Windows GNU 交叉类型检查在依赖编译/缓存等待阶段超时，未登记通过，待实际原生 CI。
- B1-c2-a 锁生命周期修正：[首轮专项 CI 48037560342](https://github.com/bruceblink/Volsift/actions/runs/48037560342/job/147378133551) Linux 在 drop(writer) 后重新打开日志失败（Unavailable，27 项通过、1 项失败）；macOS、Windows 专项及跨平台 CI 48037560362 通过。新增复制描述符确定性用例实际复现故障，FileSink Drop 显式释放已取得的独占锁，保留 CLOEXEC 和全部既有安全检查。修复后专项 29 项、16 线程 30 轮共 870 次测试通过（60 次中断场景），cleanup 75 项、完整相关 Rust 134 项（含 3 项无特权权限回归）通过，严格 Clippy、格式、Entitlement 通过。新 CI 待核对；未放宽门禁、不修改历史收据或生产执行器。
- B1-c2-a 实际交付：[PR #33](https://github.com/bruceblink/Volsift/pull/33) 已合并至 [e71390dba91877e4093fb9d30f769337111edec0](https://github.com/bruceblink/Volsift/commit/e71390dba91877e4093fb9d30f769337111edec0)，验收树 5d5e0a25f67b75511105bd17d50023b4572cab0f 一致。[专项 CI 48041977728](https://github.com/bruceblink/Volsift/actions/runs/48041977728) 与 [原生 CI 48041977577](https://github.com/bruceblink/Volsift/actions/runs/48041977577) 六项通过；Linux/macOS 日志与恢复各 29 项、锁回归、实际进程中断、macOS 只读映像及大小写别名、AX/UIA 通过。Linux 20 万项展开 P95 48.567620 ms；Linux CI 真实 bind mount 因私有命名空间受限未重跑，保留独立实证。
- B1-c2-b1（已合并）：新增 RestoreRequest、RestoreAccessBackend、RestoreAttempt、RestoreInFlight、DurableRestoreReport。首版只允许每个历史操作一次、单个候选的独立恢复尝试，固定 operation UUID.restore-v1，原 V1 日志始终只读；已存在的 sidecar（含空/损坏）阻止重建。重新选择双根并持有新租约、再次明确复核恢复操作，绑定历史字节摘要与当前有界规则/元数据清单、精确目标及新请求 ID。验证原位空闲、父链与对象身份、观察到的挂载、项目标记、原扫描逻辑字节/条目数；保守拒绝链接、特殊对象、普通文件硬链接及冲突。完整复核后先持久化 Create，begin 消费准备并再次检查、同步 Intent；finish 仅观察实际结果与元数据、成功恢复观察同步候选及两父目录后记录 Result；不能调用恢复 syscall。错误/断线/取消不自动重试，未完成意图恢复为不确定，原日志不变。新增 12 项测试、日志专项 41 项、cleanup 87 项、相关 Rust 146 项（含三项无特权权限回归），十轮 16 线程共 410 次专项测试通过（40 次子进程中断场景）。严格 Clippy、格式、Entitlement、YAML/Shell 语法通过；macOS ARM64/Windows GNU 交叉类型检查超时，待实际 CI。无生产恢复能力。
- B1-c2-b1 实际交付：[PR #34](https://github.com/bruceblink/Volsift/pull/34) 已合并至 [507bfe136e915cc07afbf500ff527dc639c8a99a](https://github.com/bruceblink/Volsift/commit/507bfe136e915cc07afbf500ff527dc639c8a99a)，[专项 CI 48049470754](https://github.com/bruceblink/Volsift/actions/runs/48049470754) 与 [原生 CI 48049470680](https://github.com/bruceblink/Volsift/actions/runs/48049470680) 六项通过。Linux/macOS 各 41 项日志专项、实际恢复进程中断、macOS 只读映像、AX/UIA 均通过。Linux 20 万项展开 P95 39.2859 ms，真实 bind mount 保留独立实证，CI 命名空间未运行。
- 产品更名实际交付：[PR #35](https://github.com/bruceblink/Volsift/pull/35) 已合并至 [ee4b7fa0ebc297cc5ec8bbcad70a40427dcf760c](https://github.com/bruceblink/Volsift/commit/ee4b7fa0ebc297cc5ec8bbcad70a40427dcf760c)，[专项 CI 48207093182](https://github.com/bruceblink/Volsift/actions/runs/48207093182) 与 [原生 CI 48207093160](https://github.com/bruceblink/Volsift/actions/runs/48207093160) 六项全部通过；实际 Linux 20 万项展开 P95 42.901935 ms，macOS AX、Windows UIA 和新产品名称/PID 窗口识别均通过。真实生产签名沙箱交互授权与发布仍有独立门槛。
- B1-c2-b2a（已合并）：RecoveryReview 在原移动日志独占只读锁内发现并锁定固定恢复 sidecar，绑定完整字节摘要；无 sidecar 也须重复核对。明确区分记录已恢复且原位匹配、停止且仍在隔离、未完成恢复意图的双位置观察、矛盾/缺失及其他候选。保留原历史移动状态；新协调结果及隔离项索引队列仅用于显示，不是可执行列表。有任意 sidecar 时禁止当前 V1 的再次 RestoreRequest。拒绝损坏、合法前缀截断、符号链接/硬链接、相同字节但身份被替换、核对期间出现的 sidecar。两把日志锁保持至双租约释放后的最后复验；拒绝时也释放锁与租约。不写历史文件。迁移至更名后的实际 main，六项新增临时夹具回归、日志专项 47 项、cleanup 93 项、相关 Rust 152 项（含 3 项无特权权限回归）、16 线程十轮共 470 次专项通过（40 次原移动/恢复中断场景）；严格 Clippy、格式、Entitlement 及 Cargo.lock 不变检查通过，原生 CI 待验收。
- B1-c2-b2a 实际交付：[PR #36](https://github.com/bruceblink/Volsift/pull/36) 已合并至 [0916525b642b4e5288f2927cb80708857fd0a629](https://github.com/bruceblink/Volsift/commit/0916525b642b4e5288f2927cb80708857fd0a629)，验收树 50ab3954cbd3b7a1955bab4905c2a9b51febd0b4 一致。[专项 CI 48210892604](https://github.com/bruceblink/Volsift/actions/runs/48210892604) 与 [原生 CI 48210892479](https://github.com/bruceblink/Volsift/actions/runs/48210892479) 六项通过，非强制自动审查尚未取得最终结果时未登记为通过，已保存独立代码审查回执。
- B1-c2-b2b（已合并）：新增 ReconciliationRequest、ReconciliationAccessBackend、DurableReconciliationReceipt 与 CleanupSession::reconcile_uncertain_restore。仅允许当前无缺失/冲突的 Uncertain 恢复记录，绑定原复核及两个历史日志摘要；新请求重新选择双根、持有双租约、独立确认和重复观察，原日志保持只读。双租约释放并复验后仅在独立私有日志目录以 create-new、0600、单帧不超过 2048 字节写入 .reconcile-v1 收据，sync 文件和目录并回读。任意已有收据文件禁止再次记录，检查失败不自动修复；收据仅证明当时已复核的观察，不改变 Uncertain、不批准恢复或后续多项执行。明确区分原位、原位且隔离父链缺失、隔离位三种观察。只读检查按移动、恢复、复核收据顺序取得锁，拒绝损坏、截断、错绑定和链接。新增 6 项测试，日志专项 53 项、cleanup 99 项、相关 Rust 155 项及 3 项 UID 非零 / CapEff=0 权限回归（合计 158）通过；16 线程十轮共 530 次专项通过，严格 cleanup Clippy、格式、Entitlement 检查通过。原生 CI 待验收。
- B1-c2-b2b 实际交付：[PR #37](https://github.com/bruceblink/Volsift/pull/37) 已合并至 [a27481767d0a12e84380532ab1e866d1d4cf3d76](https://github.com/bruceblink/Volsift/commit/a27481767d0a12e84380532ab1e866d1d4cf3d76)，验收树 dad09cedb249197c581818e2d0d54ce1658503de 一致。[专项 CI 48218434215](https://github.com/bruceblink/Volsift/actions/runs/48218434215) 与 [原生 CI 48218434219](https://github.com/bruceblink/Volsift/actions/runs/48218434219) 六项通过；非强制自动审查尚未取得最终结果时未登记为通过，独立审查记录已保存。
- B1-c2-b2c（已合并）：保留固定 .restore-v1 首次尝试及原字节格式，新增 RestoreRequest::continuation、RecoveryReview::continuation_history/continuation_indices 和 DurableRestoreReport::inspect_continuation。后续每项以独立双根授权及明确确认记录 .restore-next-v2-01 至 -16，绑定原移动日志摘要、前一份恢复日志完整字节摘要、原条目及新的会话/请求 ID，禁止重复条目或历史请求 ID。仅在全部历史尝试均记录 Restored 且当前端点一致、没有冲突/缺失时接受新请求；任何停止、未确定、损坏、间断、重放或冲突阻断后续。单操作至多 1 份 V1 加 16 份 V2，恢复历史累计 16 MiB、单日志 8 MiB、保留历史句柄预算 512；预算耗尽不淘汰记录。原移动日志先加锁，按顺序持有所有已存在恢复日志，检查固定槽位的缺失状态，确认前后及在途复验；实时写入前后比对确切日志字节摘要，不向已变化日志追加 Unknown。无生产移动方法，V1 原构造仍只接受首次尝试，原 .reconcile-v1 只用于 V1 不确定观察，V2 不确定结果目前只能阻断，不能复核后自动继续。Linux 新增 9 项测试（另有内部子进程入口），日志专项 62 项、cleanup 108 项、相关 Rust 164 项及非特权权限回归 3 项（合计 167）通过；十轮 16 线程共 620 次日志专项通过。严格 cleanup Clippy、格式、Entitlement 检查通过；Cargo.lock、桌面和打包配置不变。原生 CI 待验收。
- B1-c2-b2c 验收缺陷修正（PR #38）：独立复核发现，V1 恢复日志意外缺失而 .reconcile-v1 收据仍存在时，旧实现将操作误判为首次恢复；新增临时夹具测试在修复前实际失败。统一历史命名空间校验：只有存在 Uncertain 的 V1 恢复日志且无 V2 历史、无在途恢复写入器时，才允许存在 V1 观察收据；孤立收据、成功历史旁的异常收据、首次恢复确认期间出现的收据均失败关闭，不删除或覆盖任何记录。新增 3 项回归；最终日志专项 65 项、cleanup 111 项、相关 Rust 167 项及 3 项 UID 1001 / CapEff=0 权限回归（合计 170）通过，十轮 16 线程共 650 次专项通过。严格 cleanup Clippy、格式、Entitlement 检查通过。新提交的完整原生及专项 CI 待重新验收，旧提交的通过结果不能替代新代码验收。
- B1-c2-b2c 实际交付：[PR #38](https://github.com/bruceblink/Volsift/pull/38) 已合并至 [6f0dab7a38de116847183806f7a2b97fa76412ad](https://github.com/bruceblink/Volsift/commit/6f0dab7a38de116847183806f7a2b97fa76412ad)，最终验收树 c108ece82a9a6e9a198845f6af3793e5fa2d7c2d 一致。[专项 CI 48226128204](https://github.com/bruceblink/Volsift/actions/runs/48226128204) 与 [原生 CI 48226128249](https://github.com/bruceblink/Volsift/actions/runs/48226128249) 六项均通过，独立验收记录已保存；非强制自动审查未登记为通过。2026-12-09 项目所有者要求先独立优化 CI；保留原三平台功能及安全验收，不开启并行功能开发。具体缓存、路径过滤、性能基线与验收规则见 [CI 优化记录](qa/ci-optimization.md)。
- CI 优化独立交付：[PR #39](https://github.com/bruceblink/Volsift/pull/39) 已合并至 [857a904dd170f7c5f74c39722df882d49aaf2d74](https://github.com/bruceblink/Volsift/commit/857a904dd170f7c5f74c39722df882d49aaf2d74)，六项 CI 及三平台同 head 暖缓存复验通过；Linux/macOS/Windows 暖缓存实测分别 210/89/105 秒。main [预热运行 48232594949](https://github.com/bruceblink/Volsift/actions/runs/48232594949) 三项通过并上传缓存；后续新 PR 尚须核验跨分支缓存实际命中。
- B1-c2-b2d（已合并）：新增 ReconciliationRequest::continuation 与 DurableReconciliationReceipt::inspect_continuation，显式选择连续 V2 恢复历史最后一项 Uncertain 记录；拒绝错误序号、成功或停止状态、冲突/缺失和已使用的历史请求身份。复用双目录选择、独立复核、全候选重复观察及完整锁序，原 .reconcile-v1 字节格式与 API 保持不变。V2 固定 .reconcile-next-v2-01 至 -16，版本 2 增加精确 continuation_sequence，绑定原移动日志与末尾恢复日志的完整摘要，末尾恢复日志通过前序摘要绑定整个历史前缀。收据限制单帧 2048 字节、create-new、同步回读；新增收据句柄计入历史句柄预算。每操作最多一份 V1 或 V2 不确定观察收据。检查有效 V2 槽位的孤立、错位、不兼容或恢复在途期间意外出现的名称，拒绝继续恢复；既有合法位置的收据不自动应用，显式只读检查校验字节与历史绑定。观察收据不改变 Uncertain、不恢复写入器、不授权下一项。新增七项临时夹具回归，日志专项 72 项、cleanup 118 项、相关 Rust 174 项及 3 项 UID 1001 / CapEff=0 权限回归（合计 177）通过；三个内部忽略入口由父测试实际调用。十轮 16 线程日志专项共 720 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 和 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 配置不变。原生 CI 待验收。
- B1-c2-b2d 实际交付：[PR #40](https://github.com/bruceblink/Volsift/pull/40) 已合并至 [95cb2a040846fa8b9f9bc1616f868ca310b88386](https://github.com/bruceblink/Volsift/commit/95cb2a040846fa8b9f9bc1616f868ca310b88386)，合并树 dce73341fffccdd6e1c6d865c3b319b4e84cb443 与本地验收一致。[专项 CI 48235067891](https://github.com/bruceblink/Volsift/actions/runs/48235067891) 与 [原生 CI 48235067869](https://github.com/bruceblink/Volsift/actions/runs/48235067869) 六项通过；三平台实际命中 main 预热缓存，Linux/macOS/Windows 原生作业 200/92/132 秒。独立审查无阻塞，非强制自动审查未登记为通过。
- B1-c2-b3a（已合并）：新增 JournalStoreInventory、JournalStoreEntry、JournalStoreReceiptKind，在专用私有日志目录中有界、句柄相对、非递归发现 V1 移动、V1/V2 恢复和 V1/V2 观察收据名称，按操作 UUID 和类别稳定排序。逐项验证文件身份、0600、所有者、单链接、同挂载、单文件长度及规范名称，检查 0700 目录身份与目录元数据变化；不打开源/隔离目录，不回放内容。空或损坏但名称和文件元数据合法的日志仍计入额度；孤立/间断/不兼容槽位及恢复累计长度超限标记命名空间不一致，拒绝新创建，未知或不安全对象与超过 1024 个直接条目失败关闭。所有新移动/恢复/观察日志共享目录级非阻塞独占锁，锁内枚举、配额检查与 O_EXCL 创建；不在锁内获取历史收据锁、不阻断已接纳写入器追加结果。每操作固定预留 8 MiB 移动 + 16 MiB 恢复历史 + 2048 字节观察收据，总逻辑预留额度 1 GiB（当前至多 42 个操作）；已接纳操作的合法后续收据无需新增操作预留，未完成或空日志不释放额度。超过总额度的既有存储仍可有界发现和原有逐项只读检查，拒绝新创建。本初始固定额度为保守工程决策，非物理磁盘空间预留、不覆盖旧 FileReceiptStore 或其他目录，不提供自动回收。Linux 新增 8 项回归，日志专项 80 项、cleanup 126 项、相关 Rust 182 项及 3 项 UID 1001 / CapEff=0 权限回归（合计 185）通过；十轮 16 线程日志专项共 800 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 不变。原生 CI 待验收。
- B1-c2-b3a 实际交付：[PR #41](https://github.com/bruceblink/Volsift/pull/41) 已合并至 [6a62cfc9aaa6c1334061f58ea89f5e02f1f21790](https://github.com/bruceblink/Volsift/commit/6a62cfc9aaa6c1334061f58ea89f5e02f1f21790)，验收树 4dbc8371b2d6488850ac3f13ab610902b741991c 一致。[专项 CI 48241337332](https://github.com/bruceblink/Volsift/actions/runs/48241337332) 与 [原生 CI 48241337301](https://github.com/bruceblink/Volsift/actions/runs/48241337301) 六项成功；macOS 118 项专项通过，Linux cleanup 126 项通过，Linux/macOS/Windows 原生作业 191/113/115 秒且均完整缓存命中。独立审查无阻塞，非强制自动审查未登记通过。
- B1-c2-b3b-a（已合并）：新增 RetentionRequest、RetentionAccessBackend、DurableRetentionSeal、CleanupSession::seal_retention。只有原移动日志终态 Completed/Stopped、所有 Moved 条目都有对应 Restored 历史且当前独立双根复核全部在原位、未移动条目与历史一致、无不确定或缺失冲突时，允许专门确认并创建 .retain-v1。新请求不可复用历史操作/恢复/复核身份；锁内复验全部历史与端点，双租约释放后只在私有目录 create-new、同步回读单帧 4096 字节封印，绑定原移动日志完整 SHA-256、按顺序的 V1/V2 恢复摘要、条目数及新/旧复核身份。封印存在（含空、损坏、链接）即阻断普通恢复、日志追加和旧操作 ID 的再次创建；专用只读检查验证完整历史而非当前端点。封印不删除、不归档、不授权回收、不释放额度；历史丢失时保留的封印仍阻断重用。将每操作逻辑预留增加 4096 字节至 25,171,968 字节，全局仍为 1 GiB、最多 42 操作。本封印依赖可信私有目录，不是外部防篡改锚；封印与历史共同丢失、物理磁盘耗尽、恶意同 UID 写入仍不能保证。Linux 新增 8 项回归，日志专项 88 项、cleanup 134 项、相关 Rust 190 项及 3 项 UID 1001/CapEff=0 权限回归（合计 193）通过；十轮 16 线程专项共 880 次通过；严格 cleanup Clippy、Rustfmt、Entitlement 及 Git Diff 检查通过，Cargo.lock、桌面、打包与 CI 配置不变。原生 CI 待验收。
- B1-c2-b3b-a 实际交付：[PR #42](https://github.com/bruceblink/Volsift/pull/42) 已合并至 [0d2a930e5ba2a2e635c11427e68fdb547cbbc396](https://github.com/bruceblink/Volsift/commit/0d2a930e5ba2a2e635c11427e68fdb547cbbc396)，验收树 2ee8fb8af426925949a0ad73a4f7b8f7e4952cc0 一致。[专项 CI 48244509948](https://github.com/bruceblink/Volsift/actions/runs/48244509948) 与 [原生 CI 48244509924](https://github.com/bruceblink/Volsift/actions/runs/48244509924) 六项成功；macOS 126 项专项、Linux cleanup 134 项通过，Linux/macOS/Windows 原生作业 201/121/141 秒且均完整缓存命中。独立审查无阻塞，非强制自动审查未登记为通过。
- B1-c2-b3b-b（已合并）：新增 DurableJournalArchive::create / inspect_existing，接受已验证保留封印及独立预置的 0700 私有归档目录，仅显式复制完整、锁定并重新校验的移动日志、按序恢复日志和封印原始字节。拒绝与活动日志目录、历史源/隔离根重叠的目标，禁止链接与非规范文件，目标不通过生产授权、IPC 或用户文件接口接入。固定 UUID.archive-v1 单文件，VOLSIFT-ARCHIVE-V1 标识、UUID、网络序 u32 部件数及各部件长度、原字节及尾部 64 字节小写 SHA-256；最大 19 部件、25,170,099 字节。独立归档目录按 1 GiB 全额预留逻辑上限最多 42 个包，空/部分包同样占额；目录锁内有界枚举与 create-new，锁定新文件、同步文件和目录并回读，拒绝覆盖、继续部分写入或自动删除。归档独立检查必须提供已独立保存的整包 SHA-256，再解析所有内部原始日志、顺序、身份、封印绑定和严格边界，无需活动日志或源/隔离根。保留全部原历史、活动配额及封印阻断；无外部可信摘要存储与防回滚机制、物理掉电证明，归档成功不等于回收许可。Linux 新增 6 项回归，日志专项 94 项、cleanup 140 项、相关 Rust 196 项及 3 项 UID 1001/CapEff=0 权限回归（合计 199）通过；十轮 16 线程专项共 940 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 不变。原生 CI 待验收。
- B1-c2-b3b-b 实际交付：[PR #43](https://github.com/bruceblink/Volsift/pull/43) 已合并至 [2fbb7eeb4300a7e27230364149134537c2b4d1a1](https://github.com/bruceblink/Volsift/commit/2fbb7eeb4300a7e27230364149134537c2b4d1a1)，验收树 976ce110d913d439e50f71431a6a9bb06aa289a0 一致。[专项 CI 48251115582](https://github.com/bruceblink/Volsift/actions/runs/48251115582) 与 [原生 CI 48251115543](https://github.com/bruceblink/Volsift/actions/runs/48251115543) 六项通过；macOS 132 项专项、Linux cleanup 140 项通过，Linux/macOS/Windows 原生作业 179/121/106 秒且均完整缓存命中。独立审查无阻塞，非强制自动审查未登记为通过。
- B1-c2-b3b-c（已合并）：新增 DurableArchiveIndex::register / inspect_existing / verify_archive 与 DurableCleanupJournal::create_indexed。独立预置第三个 0700 私有索引目录，拒绝与活动/归档目录及历史用户根重叠；索引注册要求活动封印重新验证、已验证归档对象及归档完整原始字节复验，在归档文件锁内创建独立 UUID.archive-index-v1，版本 1 单帧绑定操作 UUID、整包 SHA-256/长度、原移动日志 SHA-256、精确保留封印 SHA-256、封印会话及请求身份。共享有界目录级锁、规范名称、create-new、同步与回读，单条 2048 字节，最多 4096 条，逻辑额度 8 MiB；部分/损坏名称仍保留。索引本身的只读验证与索引绑定的完整归档验证明确分离；后者不依赖活动日志目录。新 create_indexed 在独立索引目录锁内检查规范目标 UUID 名称的不存在性，使用固定活动目录完成原准入后再次检查；有效、损坏、部分或链接索引均阻断同 UUID 重用。旧 create 仍保留兼容性，不自动查询索引，生产接入必须固定可信索引根并统一强制索引感知路径；本地索引不是可信外部防回滚锚，全部索引/历史共同丢失不受保护。注册只读复核活动历史后释放其锁，持有归档锁完成登记；不是跨目录原子回收事务。活动历史、归档与活动配额保持不变。Linux 新增 6 项回归，日志专项 100 项、cleanup 146 项、相关 Rust 202 项及 3 项 UID 1001/CapEff=0 权限回归（合计 205）通过；十轮 16 线程专项共 1000 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 不变。原生 CI 待验收。
- B1-c2-b3b-c 实际交付：[PR #44](https://github.com/bruceblink/Volsift/pull/44) 已合并至 [b9ba607de235e0fedb24f27de7e348db36c3325b](https://github.com/bruceblink/Volsift/commit/b9ba607de235e0fedb24f27de7e348db36c3325b)，验收树 d9f00654460ed1353981df5f52604c66579c5606 一致。[专项 CI 48255437003](https://github.com/bruceblink/Volsift/actions/runs/48255437003) 与 [原生 CI 48255437106](https://github.com/bruceblink/Volsift/actions/runs/48255437106) 六项通过；macOS 138 项专项、Linux cleanup 146 项通过，Linux/macOS/Windows 原生作业 210/116/144 秒且均完整缓存命中。独立审查无阻塞，非强制自动审查未登记为通过。
- B1-c2-b3b-d（已合并）：新增 ConfiguredJournalStore::open / revalidate，要求可信启动配置一次性绑定活动、归档、索引三个已预置、互不重叠的 0700 私有目录；持有全部祖先目录句柄，按身份、挂载证据和模式复验，拒绝缺失、别名、祖先重叠及替换；不自动创建或重新绑定。DurableCleanupJournal::create 改为唯一公开移动日志创建入口，必须接受该配置对象，旧路径参数 create 和 create_indexed 已移除。归档复制及索引登记也必须接受同一类型配置对象；不再接收逐次指定的存储路径。日志创建在索引目录锁内检查 UUID 名称不存在，复验全部配置和活动准入，返回前再次核对；配置任一目录与选定源/隔离树重叠均拒绝。封印及历史只读检查契约保持，归档/索引格式与活动额度不变。新建、复制、登记前后检查配置身份，失败关闭，不自动重试或删除。配置对象是进程内固定身份，不是跨重启持久可信根或生产权限；可信调用方仍必须始终使用统一启动配置，任意可信代码选择另一组目录、配置或全部历史同时丢失、外部防回滚仍不受本增量保护。Linux 新增 6 项回归，日志专项 106 项、cleanup 152 项、相关 Rust 208 项及 3 项 UID 1001/CapEff=0 权限回归（合计 211）通过；十轮 16 线程专项共 1060 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 不变。原生 CI 待验收。
- B1-c2-b3b-d 实际交付：[PR #45](https://github.com/bruceblink/Volsift/pull/45) 已合并至 [6f49083ab1d2d33cde76088cf77d0978436be867](https://github.com/bruceblink/Volsift/commit/6f49083ab1d2d33cde76088cf77d0978436be867)，验收树 e6205db720990f8d1cf4b8db495549c7bf61145d 一致。[专项 CI 48258465556](https://github.com/bruceblink/Volsift/actions/runs/48258465556) 与 [原生 CI 48258465544](https://github.com/bruceblink/Volsift/actions/runs/48258465544) 六项通过；macOS 144 项专项、Linux cleanup 152 项通过，Linux/macOS/Windows 原生作业 198/103/138 秒且均完整缓存命中。独立审查无阻塞，非强制自动审查未登记为通过。
- B1-c2-b3b-e（已合并）：新增 ConfiguredJournalStore::enroll 与 open_bound；旧未绑定 open 改为私有，仅内部初始化及现有测试夹具使用。显式一次性登记到第四个独立预置 0700 私有目录的固定 store-binding-v1，严格规范单帧最大 2048 字节，按角色绑定活动/归档/索引/绑定目录原生路径与全部祖先 device/inode 的 SHA-256、平台与 UID。create-new、目录/文件锁、0600、无链接、同挂载检查、同步及回读；enroll 仅返回完整记录摘要，不返回可用配置。唯一公开可用配置构造器 open_bound 必须接受可信调用方先前独立持久化的精确摘要，重新观测四根并比较规范记录；不从当前不可信记录推导期望值，不自动补建或重登记。配置持有第四根句柄与记录，revalidate 同时验证绑定记录；日志创建、归档复制、索引登记前后复验，第四根与选定或历史用户树重叠时拒绝。跨进程持久比较不使用 Linux 临时 mount ID；进程内继续检查完整挂载身份。实际独立子进程重新打开通过，不代表实际操作系统重启或掉电验证；device/inode 仍可能变化或重用，缺失及不一致均失败关闭，不能抵御可信配置被替换或同 UID 恶意修改。外部摘要提供者、单调防回滚锚及跨崩溃回收尚未接入。Linux 新增 6 项回归及 1 个父测试实际调用的内部子进程入口；日志专项 112 项、cleanup 158 项、相关 Rust 214 项及 3 项 UID 1001/CapEff=0 权限回归（合计 217）通过；十轮 16 线程专项共 1120 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 不变。原生 CI 待验收。
- B1-c2-b3b-e 实际交付：[PR #46](https://github.com/bruceblink/Volsift/pull/46) 已合并至 [9209db5daef4010454ebe06ee3c48618a93c004d](https://github.com/bruceblink/Volsift/commit/9209db5daef4010454ebe06ee3c48618a93c004d)，验收树 9f6c825b74aea1dbfd93a9ea366356f86bc284d5 一致。[专项 CI 48265191718](https://github.com/bruceblink/Volsift/actions/runs/48265191718) 与 [原生 CI 48265191588](https://github.com/bruceblink/Volsift/actions/runs/48265191588) 六项成功；217 项相关本地测试、1120 次专项重复测试通过。非强制自动审查未登记通过。
- P4-B1 收口（项目所有者 2026-12-09 决策）：将实际 OS 重启、物理掉电证明、外部可信防回滚检查点和安全历史回收移至后续增强；未实现项目不登记为通过，不再继续细分日志基础设施，不释放已有历史配额，不自动删除记录。保留现有安全日志、恢复、配置绑定和明确威胁边界。
- 独立分发路线实际交付：[PR #47](https://github.com/bruceblink/Volsift/pull/47) 已合并至 [8d176b4cc9407d1ccf7dcda09badafc0fd08bc14](https://github.com/bruceblink/Volsift/commit/8d176b4cc9407d1ccf7dcda09badafc0fd08bc14)，验收树 95617235d83194e8ba5f3b634868cbc790edbaf2 一致。[原生 CI 48268656451](https://github.com/bruceblink/Volsift/actions/runs/48268656451) 三项通过；macOS 默认 Release 81 项桌面测试、原生辅助功能及挂载边界通过，Linux/macOS/Windows 作业 209/139/113 秒且均完整缓存命中。非强制自动审查未登记为通过。
- P4-B2（已合并）：独立分发不要求独立沙箱清理进程、临时书签租约或专用 XPC。使用当前用户的普通 OS 权限，在明确选择源与隔离目录、独立最终确认、现有安全预检、持久移动意图/结果与句柄相对原子禁止覆盖的约束下接通真实同卷隔离移动与受控恢复。取消后停止下一项；结果不确定不得自动重试或回滚；TCC、SIP、ACL、权限错误直接失败，不请求提权。原生实际测试仅用自建临时夹具。不得将历史 WriteGrant::confirm 或普通路径直接当作本轮安全验收。
- P4-B2 实现与验收候选：新增 CleanupSession::execute_quarantine 与 execute_restore；可信本地交互适配器必须独立选择实际源/隔离根、持有两个进程内选择守卫、验证当前冻结计划、配置与身份、在完整预检后单独执行确认。普通 OS 权限不等同于沙箱写租约，未接入桌面授权适配器。单次至多 17 个候选（V1 加 16 次 V2 恢复历史容量）；不自动分批。先持久化原移动 manifest，再以句柄相对 create-new 0700 建立 UUID/原索引隔离父目录；不复用已存在目录。逐项复验已冻结候选身份、规则、完整有界元数据、源/目标父链、独立存储配置与索引屏障，持久化意图及精确日志字节验证后使用 Linux/macOS renameat_with(NOREPLACE)。重命名返回后不因取消丢弃有界结果核对：仅确认实际位置、身份、统计、父链及同步后才记录 Moved；未移动且原位及目标缺失核对一致记录 NotMoved；任何冲突或不确定记录 Unknown 或保留不可确认的意图，停止后续条目。不会覆盖、自动重试、回滚、永久删除、跨卷复制删除或提权。恢复消耗已有独立 V1/V2 复核及单项确认，真实禁止覆盖重命名至原位置，原移动日志保持不变，实际返回位置与 syscall 结果矛盾时拒绝成功。已存在索引、封印、篡改日志和不确定历史阻断对应准入。日志仍不证明敌对同 UID 写入或最后检查到 syscall 间源身份原子性；应用层安全边界、已延期的外部防回滚/掉电证明不改变。
- P4-B2 实际本地证据：Linux Rust 1.99.1 新增 10 项回归（9 项默认、1 项独立权限测试）；日志专项 121 项，清理模块 167 项加独立原生权限拒绝 1 项（168），相关 Rust 223 项加 UID 1001 / CapEff=0 权限测试 4 项（227）通过。真实三候选隔离移动和逐项 V1/V2 恢复保留数据及身份；拒绝确认、取消、陈旧统计、既有操作目录、迟到目标冲突、同长度日志篡改、恢复目标冲突、超过 17 项及实际 OS 源/目标权限拒绝。五轮 16 线程默认日志专项累计 605 次通过，严格 Clippy、Rustfmt、Entitlement、actionlint 和 Git Diff 检查通过。权限测试首次运行发现 Sprite 非零 UID 仍有 DAC-bypass Capabilities；改为独立无特权进程并实际通过，CI 单独要求非 root，Linux CapEff=0，不将忽略测试登记为通过。所有文件操作限合成私有夹具。未修改依赖、桌面或 Entitlement 模板。跨平台 CI 待验收；Windows 仅继续可移植契约，不宣称新 Unix 执行器已移植。P4-B3 必须以独立分发本地 UI 适配器接入 Core（包括明确区分普通扫描上下文与真实安全书签、可信私有配置初始化、冻结选择、后台取消/收据/恢复/重新扫描），不接回未验收的历史普通路径执行器。
- P4-B2 实际交付：[PR #48](https://github.com/bruceblink/Volsift/pull/48) 已合并至 [8a6f39e3adb242efcd1ab6b4b587d34d89977c3b](https://github.com/bruceblink/Volsift/commit/8a6f39e3adb242efcd1ab6b4b587d34d89977c3b)，验收树 f08cafd56cf60bdefd5d426f0353535c1603889c 一致。[专项 CI 48273013360](https://github.com/bruceblink/Volsift/actions/runs/48273013360) 与 [原生 CI 48273013273](https://github.com/bruceblink/Volsift/actions/runs/48273013273) 六项成功；macOS 159 项及 Linux 167 项专项加各自独立非特权权限拒绝测试通过。三平台原生作业 Linux/macOS/Windows 181/110/129 秒，均完整缓存命中。非强制自动审查未登记通过。
- P4-B3（已验收）：默认 Linux/macOS 桌面替换历史 WriteGrant/CleanupExecutor 普通路径执行入口。默认规划目标为同卷隔离；系统回收站保留为未接入规划选项，Windows、mas-sandbox 与 ui-acceptance 真实清理入口关闭。新增可信本地 picker/独立可见确认与单任务后台桥；实际选择目录后在 Core 固定每一祖先及根身份，不生成安全书签权限。执行前冻结报告、候选及上下文，重新选择原扫描根和独立隔离根，实时预检后展示准确原位置/隔离位置、逻辑长度、操作编号、规则及不立即释放空间提示，再独立确认。运行时禁止变更扫描根/清单、并行扫描和新操作；取消、Escape、窗口销毁、陈旧回调及上下文失效停止后续工作，退出后重新读取持久日志，错误不解释为未修改。重新扫描绑定本次实际操作源根，不被历史选择改变；只读扫描后保留持久收据，旧恢复复核失效。
- P4-B3 本地存储：使用启动时用户主目录的固定 .volsift-cleanup-v1 命名空间；显式新操作可初始化新建 0700 目录，内含 active/archive/index/anchor 与独立保存的 0600 binding.sha256。已有不完整、损坏、链接或替换的配置失败关闭，不自动修复或重新登记；读取历史不创建目录。此为本地受信配置，不是外部防回滚。历史记录保持 42 个活动操作和每次最多 17 项的已有边界，不回收或删除收据。扫描根包含此私有存储（例如完整用户主目录）或与隔离根重叠时，按既有安全契约拒绝清理，须选择不重叠的子目录。历史列表、原始移动日志、双根重新选择后的实际位置复核与 V1/V2 单项恢复已接入清理页；不自动恢复或重试，不使用系统回收站回退。
- P4-B3 实际本地证据：Linux Rust 1.99.1，新增两项私有存储初始化/拒绝回归；核心相关默认 225 项（cleanup 169 项）及 UID 1001/CapEff=0 独立权限测试 4 项通过。桌面首次完整 84 项测试通过，包括三项新增真实临时目录后台隔离/历史读取/V1+V2 恢复、错误选择/拒绝/取消和任务状态冻结测试；all-targets 类型检查通过，严格 Core Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过。Sprite 桌面编译 I/O 停滞与传输异常后实际结果已回读。随后独立审查修正 Escape 取消、重新扫描根与历史选择分离及严格桌面 Clippy large_enum_variant（Box 恢复请求）；最终候选需重新执行桌面严格 Clippy、全量测试和六项原生 CI，先前 84 项不代替最终验收。真实文件操作仅限测试临时夹具，实际原生 picker/最终确认/恢复按钮的端到端窗口交互仍待验收；不把通过 worker 测试或普通原生窗口扫描测试等同于完整产品清理验收。保留当前安全限制，不推进商店专用 XPC、外部防回滚、回收或永久删除。
- P4-B3 CI 修复（2026-12-09）：[PR #49 首次原生 CI](https://github.com/bruceblink/Volsift/actions/runs/48293285100) Linux Release 桌面 85 项及布局探针 13 项通过，但严格 Clippy 发现 Box 恢复请求后 Move 请求仍使任务枚举体积差异过大（224 字节），原生验收失败，不绕过门禁。[专项 CI 48293284885](https://github.com/bruceblink/Volsift/actions/runs/48293284885) 三项已通过；首次原生 macOS 作业尚未完成。修复为 Move/Restore 请求均使用 Box；新增枚举不超过 64 字节的回归，复用实际 worker 测试驱动（直接包含当前仓库模块，不含 GPUI 渲染）8 项通过。最终候选必须重新验收，实际原生清理窗口交互仍待验证。
- P4-B3 工程交付：[PR #49](https://github.com/bruceblink/Volsift/pull/49) 已合并至 [d764d4d7b4fe3b1e47b27704b3945a06ac016844](https://github.com/bruceblink/Volsift/commit/d764d4d7b4fe3b1e47b27704b3945a06ac016844)，验收树 0d0cf55d548cbfdfff1f7c123add356ff15ff41d 一致。[最终原生 CI 48294245096](https://github.com/bruceblink/Volsift/actions/runs/48294245096) 与 [清理专项 48294245071](https://github.com/bruceblink/Volsift/actions/runs/48294245071) 六项成功；Linux Release 86 项、布局探针 13 项及严格桌面 Clippy、macOS 默认 Release 85 项；Linux cleanup 169 项、macOS 161 项专项及各自独立权限测试通过。原生 Linux/macOS/Windows 198/112/133 秒，完整缓存命中。非强制自动审查未登记为通过。按 AGENTS.md 工程增量合并，整阶段原生清理窗口尚未验收。
- P4-B3 实际原生窗口验收候选：为清理页候选、清单复核、执行、取消、重新扫描、历史查询、恢复复核及独立恢复确认按钮补齐实际原生辅助功能 ID 与共享 semantic_click 分发；目录选择、后台最终确认与退出后刷新真实窗口。新增可访问的完整确认文本、状态及实际私有收据目录，便于用户核对。macOS 原生 CI 使用默认 Release 二进制、现有 AX 信任及真实 NSOpenPanel，隔离临时 HOME，实际选择源和隔离根；检查拒绝确认无移动无移动收据、真实两项同卷隔离及原位置/目标路径、逻辑内容和 inode、持久移动收据、重新扫描、历史查询、V1/V2 单项恢复和最终重新扫描，复验原移动收据未变。新增原生验收步骤和独立证据上传，不使用合成验收构建写入、不自动回答应用内部通道、不授予 TCC 权限。桌面代码变更也触发既有三平台清理专项，保持六项门禁。当前 Linux 可执行窗口构建受 Sprite 存储 I/O 停滞影响，Python 证据校验两项及 actionlint/Rustfmt/Git Diff 检查通过；Swift 编译和真实 macOS 交互、最终精确 head 六项 CI 均待验收，不提前登记 P4-B3 完成。
- P4-B3 原生验收修复（2026-12-10）：[PR #50 原生重跑](https://github.com/bruceblink/Volsift/actions/runs/48317140652/job/148759782120) 默认 macOS Release 85 项、构建及 Swift 编译通过；原生端到端首次在目录选择辅助程序的规范路径检查失败。[失败证据 16346589420](https://github.com/bruceblink/Volsift/actions/runs/48317140652/artifacts/16346589420) 记录 AX 已信任、目标应用窗口已聚焦、隔离私有收据目录已核对，尚无清理操作且最终源内容一致。辅助程序原用 Foundation URL 路径标准化，与 Python Path.resolve 可能存在系统别名及尾部斜线差异；具体差异原日志未输出。修复为 POSIX realpath 严格比较两个规范绝对目录、拒绝根本身/非子目录/链接及普通文件，不放宽测试范围；新增真实 Swift 辅助程序路径守卫回归（规范子目录、越界、前缀碰撞、普通文件、内外链接、缺失、非规范路径及根链接），先于任何实际窗口动作运行；Python 失败日志直接输出 stderr/返回码。当前 Linux 证据校验两项通过，原生守卫测试因无 Swift/macOS 不运行；actionlint 与 Git Diff 通过。等待新的精确 head macOS 实际验收，P4-B3 尚未完成。
- P4-B3 最终验收（2026-12-10）：[PR #50](https://github.com/bruceblink/Volsift/pull/50) 已合并至 [84a56eb1f03c92434c67a52fe513e1b68b8bffa2](https://github.com/bruceblink/Volsift/commit/84a56eb1f03c92434c67a52fe513e1b68b8bffa2)。最终候选 ff5ed0a5c707cad89294edce2a67d2b3ce97527d 的[原生 CI](https://github.com/bruceblink/Volsift/actions/runs/48440723725) 与[清理契约 CI](https://github.com/bruceblink/Volsift/actions/runs/48440723727) 六项全部成功；macOS 原生作业重跑成功，默认 Release 85 项桌面测试、Swift 路径守卫与 Python 证据测试 3 项通过。真实原生窗口以私有临时夹具验证扫描目录与隔离目录选择、拒绝确认无修改、两个候选同卷移动、文件内容及 inode 一致、持久收据、独立复核与 V1/V2 恢复、原移动收据不变及最终重新扫描。[原生验收产物](https://github.com/bruceblink/Volsift/actions/runs/48440723725/artifacts/16361684653) 记录 status=passed、restored_exactly=true、final_source_contents_match=true。系统会话键盘路由仅限 GitHub 托管 macOS 测试会话；普通开发环境保留 PID 定向路由，不新增产品写权限。P4-B3 完成，下一顺位为 P4 系统回收站增量；不将本次验收等同于永久删除、回收站适配、物理掉电、发行或整体视觉验收。
- P4 系统回收站增量（2026-12-10，验收候选）：首轮仅默认 macOS 独立分发构建、同一挂载边界、单个已复核目录。再次实际选择原扫描根、实时完整元数据/规则/身份检查并独立确认；复用私有配置和容量门禁，写入独立 trash-v1 校验帧后才调用 Foundation NSFileManager.trashItemAtURL。标准用户回收站通过系统 API 查询，必须已存在、可安全观察且与源不重叠并同卷；短时文件引用 URL 重新检查身份，无路径或永久删除回退。系统可改名，只使用系统返回的实际位置；核对源缺失、同一 inode/挂载及候选清单元数据，sync 后写入结果帧；不确定停止、不自动重试、不把系统回收站收据接入隔离恢复。历史可只读回看，恢复由系统处理，必须重新扫描。Linux/Windows、mas-sandbox 与 ui-acceptance 不开启该执行路径。macOS 原生核心和桌面窗口的实际测试仅在 GitHub 托管 macOS 私有合成夹具运行，不清空或永久删除回收站，不改权限。现有隔离及恢复门禁保留。本地 Linux 相关回归 229 项通过（cleanup 172 项）；8 项现有平台/独立权限专项未在本轮默认测试运行；严格 cleanup Clippy、Rustfmt、actionlint、Entitlement、Git Diff、macOS ARM64 核心交叉类型检查通过。Python 两项可移植校验通过，Swift/macOS 专项待 CI；Sprite 桌面 all-targets 类型检查因 I/O/锁等待超时，未登记通过。首轮原生验收必须在精确候选提交的六项 CI 通过后方可登记完成。外置卷、多项批量、其他平台及应用内系统回收站恢复均不在首轮范围；文件身份最后检查与 OS 调用不是原子操作，无法抵抗敌对同 UID 并发改名。

设计、实现、工程测试、原生窗口/沙箱验收和合并分别记录。仅合并设计不能将 P4 标记为完成；验收仅使用专门新建的合成测试目录。本地签名验证与实际沙箱拒绝是平台技术验收，不是 App Store 发行门槛。

## 平台与安全边界

保持 GPUI Kit、现有只读扫描及非 Unicode 路径处理。正式 macOS 独立分发版本使用普通 OS 权限；保留历史沙箱只读兼容配置。实际清理须明确选择双根、独立执行确认并满足现行安全预检及日志契约；不扩大扫描权限、不绕过系统权限、不提权。Developer ID 签名、Hardened Runtime 和公证属于发行阶段。
