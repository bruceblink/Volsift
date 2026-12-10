# macOS 文件访问授权架构与实现（ADR）

日期：2026-12-03。基线：main f9d801a087adde836d74283a5d5ecebf2697380e。
本文件继承 2026-12-01 分支 design/macos-file-access 的设计，作为当前实现的唯一授权契约。已接入 GPUI Kit 0.11.0；原生签名、实际 App Sandbox 和 App Store 审核尚未验收。

## 现行发行与授权范围调整（2026-12-09，优先于历史条款）

项目所有者明确确认 Volsift 不上架 Mac App Store，采用独立官网及 Developer ID 独立分发，后续以 Apple 公证、Hardened Runtime、DMG 为发行目标。正式版本不强制 App Sandbox；不再推进独立沙箱清理进程、专用 XPC、写安全书签或商店专用发布工作流。旧 mas-sandbox、只读 Entitlement、扫描授权 Broker 及所有历史 QA 证据保留为非主线兼容配置，不启用写入或回退普通路径权限。日常 CI 改为默认桌面 Release 测试/构建，保留跨平台原生窗口、挂载边界、非特权和清理安全回归；原商店专用签名探针不再作为日常门槛。

P4-B1 截至 PR #46 六项 CI 已通过；项目所有者同意将实际 OS 重启、物理掉电、可信外部防回滚、历史自动回收及额度释放延后，不登记未验收项为通过。P4-B2 现在是独立分发安全执行器：普通当前用户 OS 权限、明确选择源与同卷隔离目录、独立最终确认、复用现有文件身份/范围/规则预检与持久日志、原子禁止覆盖、结果不确定停止、恢复重新确认。P4-B3 接入 GPUI Kit 并以合成临时目录验收执行、取消、恢复、收据与重新扫描。保留 TCC、SIP、ACL、文件所有权限制，拒绝提权、任意路径写入、永久删除及授权失败回退。系统回收站仍单独实现。不得使用现有尚未完整安全验收的旧执行路径替代新契约。

以下旧沙箱设计及实施记录保留作历史追溯与可选兼容配置参考；其中强制沙箱、独立进程/XPC、书签写租约及延期耐久证明的要求，不再适用于默认独立分发主线。未接入实际安全清理前不宣告 P4-B2/P4-B3 完成。发行证书、公证及商业服务尚未配置。

### 独立分发 P4-B2 执行器实现与验证（2026-12-09）

[PR #47](https://github.com/bruceblink/Volsift/pull/47) 已合并至 8d176b4cc9407d1ccf7dcda09badafc0fd08bc14，原生 CI 48268656451 三项通过。以下新执行路径适用于普通 Linux/macOS 当前用户权限，仍未接入生产桌面，不是沙箱授权路径。

新增 CleanupSession::execute_quarantine(config, operation_id, request, backend, cancellation) 与 execute_restore(config, request, backend, cancellation)。复用现有可信本地交互适配器契约、冻结计划、绑定存储配置、请求一次性消费、选择根与当前上下文比较。适配器必须拥有真实本地选择和独立执行确认，不以 IPC 布尔值、只读复核、扫描 GrantRef 或普通路径作为写权限。普通 OS 权限下的选择守卫不提供额外系统能力；两份守卫覆盖准备、最终确认、实际操作与收据，返回前释放。移动操作先完整检查同卷双根及候选规则、元数据和句柄，再显示最终确认并复验；每次最多 17 项（现行 V1 加 16 次 V2 恢复容量），超限拒绝，不自动分批。默认桌面将来须提供明确的普通本地扫描上下文，不伪造安全书签权限。

在任何用户树修改之前持久化操作 manifest。隔离目录采用既有 UUID/原报告索引/原始 basename 格式；句柄相对 mkdirat 创建独占 0700 的 UUID 和索引目录，检查同挂载、模式、UID、身份并同步，拒绝复用或覆盖。逐项持久化 MoveIntent 并验证完整 live 日志字节哈希后，重新检查配置、独立索引、实时身份、全部候选元数据与规则、父链和目标缺失，调用平台原子禁止覆盖 renameat_with(NOREPLACE)；无普通 rename、跨卷复制删除、提权或永久删除回退。保留候选及父链句柄；last-check 与 syscall 并非原子的源 inode 条件比较，仍依赖非敌对的并发环境，不声称消除全部 TOCTOU。

实际重命名返回后用新的有界观察 token 核对结果，不使用取消信号忽略已经尝试的操作。只有位置、身份、目录元数据（允许 rename 引起的根 ctime 变化）、有界子树元数据及父链一致且同步成功才记录 VerifiedMoved；系统拒绝并验证未移动且目标缺失才记录 VerifiedNotMoved；冲突、身份变化或同步失败记录 Unknown，立即停止。受污染日志不得追加或继续移动，可能保留未解决意图。停止前的空隔离父目录不自动清除。取消仅停止后续候选，不强制中断内核调用，不自动回滚或重试。

真实恢复仅从原有单项 RestoreRequest 和独立复核/双根重选/最终确认路径进入，使用固定配置与真实选定历史根，拒绝已索引或封印的操作，持久化 V1 或连续 V2 意图并验证当前日志字节。真实禁止覆盖重命名从历史隔离路径返回原路径；原始父目录必须已存在，目标必须缺失。重命名结果与实际位置相反、断连、未能核对或记录失败均保持不确定。恢复成功后重新独立复核才可生成下一 V2 请求；不根据旧收据自动执行。保留原历史、观察收据、归档/索引格式、配额及封印语义不变。

Linux Rust 1.99.1：新增 10 项回归（9 默认、1 独立非特权权限测试），121 项日志专项，167 项默认 cleanup 加 1 项权限测试，223 项相关默认 Rust 加 4 项 UID 1001/CapEff=0 权限测试（227）通过；四个内部忽略入口由父测试调用，不另计。真实三项移动和逐项恢复、迟到冲突、日志篡改、取消、确认拒绝、实际权限拒绝均在独占临时夹具执行。五轮 16 线程专项共 605 次通过；严格 Clippy、Rustfmt、Entitlement、actionlint、Git Diff 通过。首次冲突测试通用断言与刻意预置的目标冲突不匹配，修正断言后通过；首次权限验证发现 Sprite 非零 UID 仍具 Capabilities，在无特权子进程复验成功，新增 Linux/macOS CI 专项。原生 CI 待验收。Windows 继续既有可移植契约；新实际执行接口仅 Linux/macOS。P4-B3 尚需可信桌面本地适配器、受信存储配置初始化、实际窗口与清理/恢复/取消及重新扫描接入和验收。无真实用户数据操作、发行、签名或回收策略修改。

### 独立分发 P4-B3 桌面接入（2026-12-09，验收候选）

PR #48 已合并至 8a6f39e3adb242efcd1ab6b4b587d34d89977c3b，专项 48273013360 和原生 48273013273 六项通过；实际 Linux/macOS 移动、恢复与独立非特权权限拒绝通过。新默认桌面移除旧普通路径系统回收站执行入口，改为 P4-B2 受控隔离与恢复。Windows、mas-sandbox 及 ui-acceptance 真实操作仍关闭。普通用户文件权限与现有应用层安全门禁不变，不接入商店专用授权或 IPC。

本地可信启动上下文使用 CleanupRequest::new_local 产生描述性报告身份，既不生成安全书签，也不写入 Broker 授权记录。LocalDirectorySelection 只接受可信适配器的实际本地选择结果，固定完整无链接目录链并按身份复验。GPUI 主线程发出实际目录选择和独立最终确认，单后台 worker 通过有界、一次性回答通道取得结果；其本地上下文由 UI 的冻结状态和共享取消 token 约束，断连/窗口销毁/取消停止后续操作。不是额外 OS 写能力，仍依赖可信本地代码与非敌对并发前提。实际确认逐项显示完整原位置、隔离位置、规则和统计；历史恢复复核独立于实际单项恢复确认，重复恢复须重新复核。后台返回后重新读取原移动收据、独立恢复观察与状态，保留历史日志，不自动回滚或删除。

ConfiguredJournalStore::open_local 从可信启动主目录使用固定 .volsift-cleanup-v1 目录。首次显式新清理操作可以 create-new 初始化；独立读取历史禁止初始化。主目录需当前 UID 所有且不可被组/其他用户写入，固定 namespace 及四个子目录按既有无链接、0700、同挂载、身份及锁检查；一次性绑定摘要写入独立 0600 binding.sha256 文件并同步。已有不完整/损坏/替换的 namespace 不修复、不覆盖、不自动重登记。期望摘要与绑定记录分别存储，但都位于本地可信私有目录，不构成已延期的外部防回滚服务。整体存储同时丢失、同 UID 恶意写入及全部身份回滚仍不在当前保证内。扫描范围与所有存储根或隔离区重叠时拒绝，因此完整用户主目录清理需改选合适的子目录。现行 42 个活动操作、单次 17 项容量、历史回收延期。

P4-B3 本地工程证据：核心相关 225 项默认、4 项无特权权限测试通过；新增两项初始化/失败关闭回归。桌面修改前的完整 84 项（含真实 worker 隔离、历史、V1/V2 恢复、错误选择/拒绝/取消、任务生命周期）通过；all-targets 类型检查通过。独立审查随后补充 Escape 取消和操作根绑定、修正严格桌面 Clippy 报告的 large_enum_variant。最终候选仍需精确代码树六项 CI、桌面严格 Clippy 和实际原生清理窗口交互验收；不得把这些待验证项登记为通过。未触及实际用户文件，未发布 Release、签名、公证或开启系统回收站。

### P4-B3 默认 macOS 原生窗口最终验收候选（2026-12-09）

PR #49 工程代码已合并至 d764d4d7b4fe3b1e47b27704b3945a06ac016844；最终原生 CI 48294245096、专项 CI 48294245071 六项成功，Linux 86 项桌面、13 项布局及严格 Clippy，macOS 默认 Release 85 项桌面，Linux 169 项/macOS 161 项清理专项及独立权限拒绝均通过。仍不得将真实后台 worker 测试等同于真实窗口操作。

新验收只补充实际 GPUI 辅助功能动作和真实窗口刷新，不改变清理安全契约。Mac 原生 CI 在默认应用上通过已有 AX 信任、真实 NSOpenPanel 路径导航及按钮操作选择专用临时目录；先核对实际应用公开的私有收据存储路径为隔离 HOME，才执行清理流程。逐项核验实际独立确认中的源和目标路径、拒绝时无移动或操作日志、实际移动的 inode/内容、V1/V2 收据、恢复和重新扫描；保存真实二进制 SHA-256、操作证据及失败原因。没有假 picker、测试写权限、自动内部确认、权限修改或真实用户文件操作。Windows、历史沙箱和合成验收仍只读。此次新增验收尚未在 macOS Runner 执行；本地仅验证 Python 证据逻辑及静态配置，Sprite 默认桌面构建尚受 I/O 停滞影响。保留未完成项。

## 适用范围调整（2026-12-03）

本 ADR 的权威范围是 macOS App Sandbox 平台授权机制，而非 App Store 发行。原实现采用的 mas-sandbox 特性名称、持久化命名空间及候选 Entitlement/打包模板保持兼容，不要求将产品上架商店。后文“商店候选”表示使用最小只读 Entitlement 的沙箱构建配置；其发行相关内容仅作为历史或可选参考。Developer ID 签名、公证、商店注册与审核不属于当前主线开发前置条件。真实 macOS 沙箱权限和书签生命周期必须独立验收；尚未取得运行证据时不得声称该平台验收通过。平台无关的正常开发不等待商店发行或原生签名环境。

## 目标与边界

Mac App Store 候选版本的扫描域通过用户明确选择的目录访问开发工作区和缓存，只读取文件元数据。不要求 Full Disk Access，不删除、移动、写入扫描目标，不提权、不上传、不启动外部扫描进程。允许写入应用私有 Application Support 内的授权记录。扫描器、规则和 CLI 不获得桌面保存的授权；原有普通跨平台版本保留显式目录选择，不视为商店沙箱版本。

商店候选版本必须使用编译特性 mas-sandbox。该特性仅允许 macOS，并与 ui-acceptance 合成夹具互斥。不能以环境变量或运行时设置切换到普通路径扫描。构建特性不等于 OS 已启用沙箱；实际签名和 Entitlement 必须独立验收。

## 组件

- crates/diskloom-access：安全 Rust 授权核心。Broker、Catalog、FileStore、Job、CancellationHandle、NativeScope 和 JobFinished。依赖现有扫描器执行实际只读扫描，不修改扫描规则。
- crates/diskloom-access-macos：最小 Apple 原生桥。使用 objc2 0.6.5、objc2-app-kit/objc2-foundation 0.3.2 和 block2 0.6.2（均复用原锁定版本）。Unsafe 默认为 deny；仅原生有界缓冲区转换、书签解析和 scope 成对调用处逐函数允许，注明安全前提。其他 workspace 成员保持 unsafe_code=forbid。
- apps/diskloom-desktop/src/mas_access.rs：GPUI Kit 商店候选适配。授权列表、选择、添加、重授权、移除、失败关闭、后台持久化、取消和任务事件。默认版本的普通路径扫描逻辑在该配置中不编译。
- packaging/macos：最小 Entitlement 候选模板和商店候选构建入口。模板不是已签名应用。

## 目录选择

仅响应用户操作在 AppKit 主线程调用 NSOpenPanel，目录单选、禁止文件。使用非模态完成回调，并经单次通道返回 GPUI；不得在回调直接重新借用正在更新的 GPUI 实体。Native URL 不跨线程。

系统对成功面板返回的 file URL 已提供隐式访问。PanelScope 对返回的每个 file URL 在所有返回路径上平衡一次 stop，不额外 start。原始 NSURL 保留到验证和创建书签结束。使用 Foundation 有界文件系统表示缓冲区转换原始路径字节，不用 lossy NSString 重建 URL。校验绝对路径、非根目录、无父级遍历、目录类型及 macOS 保守的系统目录排除策略。创建书签使用 WithSecurityScope | SecurityScopeAllowOnlyReadAccess，relativeTo 为 nil。面板取消不修改记录、选中状态或扫描结果。创建失败禁止路径回退。

面板 scope 释放后，将不透明 DirectorySelection 交给后台持久化。只有保存成功才更新选定授权。目录类型及可用性在每次扫描时重新验证。用户可保留多条授权；重启只加载列表，不自动选择目录或扫描。

## 持久记录

- Native NSFileManager 获取用户 Application Support URL；固定子目录 io.github.bruceblink.volsift.mas.authorization-v1（旧开发身份的书签不迁移），与未来 Developer ID 路径型存储隔离，不拼接 HOME。
- 私有 Unix FileStore：目录 0700、文件 0600，拒绝符号链接、非普通文件、多硬链接及过宽权限。grants.lock 的独占文件锁持续到最后一个 Broker 引用释放，避免多个实例覆盖。假定上级目录来自可信平台 API；不承诺抵抗恶意同 UID 进程或外部回滚。
- grants.json：schema_version=1，namespace=macos-app-scoped-read-only-v1；随机 UUID GrantId、generation、原生路径单元、created_at、updated_at、opaque bookmark。路径仅用于显示和与实际解析结果对照，永远不能作为授权或扫描入口。列表不返回 bookmark。授权记录不导出、不上传。
- 最大 64 条记录、单书签 256 KiB、目录记录整体编码 8 MiB、单路径 32768 原生单元。拒绝错误 schema/namespace、重复/空 ID、零世代、无效路径、空或超限书签、未知字段及损坏记录。状态不持久化为“已验证”；每次扫描重新验证。
- 写入同目录私有临时文件、文件 sync_all、原子替换、父目录 sync_all。持久化失败或结果不确定时拒绝新任务，保留内存中的目标目录记录集合，取消活动任务并允许显式重试。失败的撤销在当前进程中保持禁止，不被 stale refresh 复活。
- 持久化失败可能发生在 rename 之前或之后；在成功重试前，不承诺重启后的磁盘状态。应用不会把这种撤销标记为成功。损坏记录不会自动覆盖为空；目前仅提供重试读取/保存，显式重置损坏存储的交互待后续实现。

## 恢复、过期和移动

用户手动选中某条 GrantRef 后启动 Job。Broker 按 GrantId 和 generation 检查、独占 admit；路径或 UUID 不是能力。worker 在 autorelease pool 内使用 Foundation WithSecurityScope | WithoutUI | WithoutMounting 解析书签，保留真实 NSURL，不主动挂载离线卷或弹窗。解析失败或 startAccessingSecurityScopedResource=false，不扫描，不调用无对应 start 的 stop。

成功 start 后，由 RAII Lease 持有 scope。以原生路径单元比较已明确批准的根与本次解析根；不相同则拒绝扫描、释放租约。当前选择较保守：用户重新打开面板选中实际位置，获得新书签并递增世代；没有“只修改显示路径”的确认捷径。保持失效、离线、移动和权限拒绝可见，不根据 errno 武断推断 TCC 原因。

若书签 stale 且实际根仍匹配，在有效租约内创建新的只读书签，Broker 序列化校验当前 job/grant，原子保存刷新记录并增加 generation。刷新失败不进入 scanner。revocation 与刷新竞争时，删除后的 ID 不得被迟到刷新复活。

## 扫描与撤销生命周期

一个 Broker 最多一个任务。状态 Admitted -> Acquiring -> Scanning -> Cancelling/Draining -> Idle；移除活动授权时为 Revoking。任务唯一 JobId 在本次 Broker 生命周期内递增。GPUI 冻结扫描限制，通过有界通道分批消费带 ID 的 ScanEvent，忽略过时或正在撤销的任务事件。取消使用不等待持久化锁的 CancellationHandle，传递给现有 ScanControl。已取消的 acquire 不得开始 scanner。

ScanRequest 只使用当前 worker 持有的原始 NSURL 解析得到的路径。扫描前验证目录存在；扫描器仍进行现有根规范化和只读遍历，不修改扫描核心。Completed/Cancelled 是扫描器内部终止事件，不代表已释放租约。成功 start 的 scope 在完成、错误、取消和 Rust unwind 时恰好 stop 一次，随后释放 NSURL 和 admission guard；只有此后 JobFinished 才返回。未启动的 Job 被 drop 时释放 admission slot。正常 Rust unwind 由 Job 捕获并返回 WorkerPanicked；native 方法不得 panic。进程 abort/退出的 OS 资源回收以及窗口关闭等待行为仍需签名真机验证；当前窗口 Drop 发送取消，不在 UI 线程 join。

移除授权：以稳定 GrantId 序列化删除记录（原子目录记录删除等价于撤销标记），新 admit 被拒绝；完成持久化尝试后请求活动任务取消。GUI 只有持久化确认且活动 JobFinished 后才宣告移除，并清空对应当前报告。若持久化失败，显示未确认、禁止扫描，保留内存目标删除并允许重试。扫描期间只允许移除当前活动授权，其余授权操作等待结束，以避免不同后台目录快照乱序。移除只删除本应用的授权记录，不撤销系统级隐私权限、不删除扫描文件。当前会话活动历史仍由独立清除入口管理。

边界：取消不能强制中断内核阻塞 I/O；不宣称完全抵御并发重命名、符号链接替换、挂载变化。实际沙箱限制由已签名应用的 OS entitlement 强制执行，应用层策略不是沙箱替代品。容量数字仍是逻辑长度。

## 双分发和打包

商店版候选的扫描主进程模板只包含 app-sandbox、files.user-selected.read-only、files.bookmarks.app-scope。该扫描域禁止读写选择授权、document scope、网络、全文件、temporary exception、get-task-allow 等非必要能力；P4 独立清理域的待实现契约见后文。签名身份、App ID、配置文件和安装来源改变后不保证书签可复用。当前包标识是开发候选标识，不承诺已在 Apple Developer 注册。

Developer ID 空自定义 Entitlement 模板用于后续独立分发设计；该版本的安全授权记录、签名、Hardened Runtime、公证和 Staple 尚未实现或验收。两版本不得共享授权记录，也不得给默认普通路径扫描构建使用 MAS 模板。

## 验收门槛

- A1（实现）：显式原生选择、取消不变更、禁止普通路径回退；macOS 签名窗口交互待验证。
- A2（可移植核心）：确定性假后端、实际临时目录扫描和私有文件存储。覆盖 start/stop、stale 持久化、失败关闭、移动、损坏数据、世代、未启动 guard、panic、取消及撤销竞争。具体实际测试结果见阶段 QA 报告。
- A3（待签名真机）：真实 NSOpenPanel、授权目录可读、未授权外部目录不可读、只读授权不能写入；取消不授予权限、扫描结束后 scope 释放；重复获取/释放至少 100 次。避免静态、重叠授权误判。
- A4（待签名真机）：重启手动恢复、移动/重授权、stale、卷离线、权限拒绝、书签损坏及签名身份变化。无普通路径回退。
- A5（待签名真机）：扫描中移除、等待释放、重启不恢复已持久删除记录、持久化错误及恢复、窗口关闭。无迟到事件污染。
- A6（待签名真机）：plutil -lint、codesign --verify --strict、实际 entitlements 与 provisioning profile、Activity Monitor Sandbox=Yes、真实 sandbox denial。独立版另验 Developer ID、Hardened Runtime、notarytool、stapler 与 Gatekeeper。分别在支持的 macOS/架构上测试。
- A7：workspace fmt/check/clippy/test、扫描器回归、Apple 目标编译检查、候选打包检查。交叉编译不是原生执行，Entitlement 静态校验不是 App Store 验收。

## P4：独立清理写授权（2026-12-06，待实现与验收）

本节扩展同一 ADR，只定义 macOS 沙箱清理域的目标契约；此前章节继续作为扫描域现行实现的权威契约。P4 不修改扫描器、规则、CLI、扫描书签格式、授权目录命名空间和现有只读 Entitlement。设计合并不表示清理授权已接入或已验收。现有沙箱清理入口保持拒绝执行，直到本节对应安全门槛满足。

### 进程边界与 Entitlement

Apple 的用户选择访问能力属于应用进程的沙箱策略。NSOpenPanel 选择目录时，系统按该进程的 Entitlement 扩展访问范围；只读书签选项不把具有读写选择能力的进程变成只读进程。禁止把主进程的 files.user-selected.read-only 替换为 read-write，禁止通过线程、Rust 类型或同进程两个 Broker 声称 OS 级隔离。

- GPUI Kit 主进程继续使用现有 mas.plist（app-sandbox、files.user-selected.read-only、files.bookmarks.app-scope）。只执行扫描、只读清单复核、发送有限清理请求和展示结果。
- 独立清理进程是唯一外部用户目录写入域；拟新增 cleanup.plist，仅允许 app-sandbox、files.user-selected.read-write；仅当采用进程内临时显式安全书签时才增加 files.bookmarks.app-scope。禁止 sandbox inherit 代替独立权限验证，禁止 Full Disk Access、网络、全文件、document scope、temporary exception、get-task-allow、提权和外部 Shell 执行。不得给扫描主进程应用清理模板。
- 优先验证独立沙箱的内嵌 XPC Service 能否承载主线程原生目录选择及独立最终确认。若不可行，采用独立签名、独立沙箱的 GUI 辅助应用；不扩大主进程权限，不假定 XPC/子进程继承可以实现独立沙箱。不满足原生交互或可信 IPC 条件时保留禁用。
- 本地签名、实际 Entitlement、进程身份和真机 sandbox denial 是平台验收要求。商店注册、发行签名、公证、审核及发布均不是功能开发前置条件。

进程间只传递有界的冻结计划、请求标识、取消/撤销事件、状态及收据，不传递书签、原生 URL、可写文件描述符或凭据。IPC 端点只接受预期签名身份的对端（具体校验方式随原生方案验证）；不提供任意路径移动、通用文件写入或命令执行能力。请求须绑定连接、会话和唯一 request_id，拒绝重复、重放、跨会话及迟到消息。断开连接、对端退出或撤销时停止接纳后续条目，进入 Draining；不在重连后自动继续执行。接收端从有界传输结构重新构建并检查计划，保留原生路径单元，不信任主进程提供的确认布尔值、路径或标识作为能力。

### 权限对象与用户交互

扫描 GrantRef（GrantId + generation）继续只读持久化。CleanupPlan 和 CleanupReview 只描述完整报告中的冻结候选和复核状态，不授予写权限。清理进程自己完成以下交互：

1. 用户在已复核清单上显式申请本次清理授权。冻结计划、会话、请求 ID、报告版本、扫描 GrantRef；确保扫描 worker 已退出且无活动租约。
2. 使用 NSOpenPanel 重新选择源目录。必须匹配冻结计划中的根目录及本次确认的真实根身份；不得用扫描书签、路径重建 NSURL 或选择更大的祖先目录。
3. 使用独立 NSOpenPanel 选择真实、已存在的隔离目标目录。目标不能位于源根内，也不能是源根的祖先；两者必须同卷且真实身份不同。仅选择目录不执行任何移动。
4. 在清理进程自己的确认界面完整显示源、目标、候选范围、逻辑长度和操作类型，用户独立点击执行；最终确认与清单复核、面板选择分离。
5. 执行 worker 消费一次性确认和双写租约，完成实时检查、移动、收据及租约释放。仅在 worker 实际退出并确认全部 scope 已释放后结束任务。清理后由用户显式发起原有只读扫描。

首次 macOS 增量只支持同卷隔离移动（CleanupDestination::Quarantine）。SystemTrash 保留规划选项但在沙箱执行入口明确禁用；当前 HOME/.Trash 路径不是系统回收站授权。真实系统回收站适配独立增量验收，不静默将回收站计划转换为隔离计划。禁止永久删除、跨卷复制后删除、覆盖、无条件删除回退及授权失败后的普通路径回退。

### Rust 接口草案

以下是拟实现接口，不是现有已编译 API。复用现有 CleanupPlan、GrantRef、CancellationToken、ReceiptStore、ExecutionReport；跨进程 DTO 另设 schema 和大小/数量限制，不能直接反序列化为授权能力。

```rust
pub struct CleanupContext {
    pub session_id: Uuid,
    pub request_id: Uuid,
    pub report_revision: u64,
    pub scan_grant: GrantRef,
    pub plan: CleanupPlan,
}

pub enum CleanupIntent {
    MoveToQuarantine,
    RestoreFromQuarantine { operation_id: Uuid },
}

enum WriteScopeRole {
    Source,
    Destination,
}

struct NativeWriteSelection {
    root: PathBuf,
    role: WriteScopeRole,
    request_id: Uuid,
    bookmark: Vec<u8>,
}

struct ActiveWriteScope {
    url: Retained<NSURL>,
    root: PathBuf,
    active: bool,
}

struct CleanupWriteLease {
    source: ActiveWriteScope,
    destination: ActiveWriteScope,
    request_id: Uuid,
    _worker_local: PhantomData<Rc<()>>,
}

struct ExecutionConfirmation {
    request_id: Uuid,
    report_revision: u64,
    intent: CleanupIntent,
    approved_source: PathBuf,
    approved_destination: PathBuf,
    // 实现时同时绑定会话、冻结计划及扫描授权世代。
}

struct CleanupWriteSelection {
    source: NativeWriteSelection,
    destination: NativeWriteSelection,
}

fn execute_authorized<S: ReceiptStore>(
    context: CleanupContext,
    confirmation: ExecutionConfirmation,
    selection: CleanupWriteSelection,
    store: &S,
    cancellation: &CancellationToken,
) -> Result<ExecutionReport, CleanupAccessError>;
```

NativeWriteSelection、CleanupWriteSelection、CleanupWriteLease、ExecutionConfirmation 字段私有，不提供通用公开构造器，不实现 Clone/Serialize，不记录书签。NativeWriteSelection 只能来自清理进程用户主动触发且成功完成的 NSOpenPanel。ExecutionConfirmation 只能来自最终确认界面，绑定完整冻结上下文及实际双授权目录；确认一次性消费，不能从 GrantRef、CleanupPlan、CleanupReview、收据或普通路径生成。

优先复用现有 objc2、objc2-app-kit、objc2-foundation、block2 版本及 native_path、PanelScope 的安全模式（不得将现有只读书签创建改为通用 read_write 布尔开关）。原生面板隐式 scope 须在所有分支平衡 stop，保留原始 NSURL 至书签创建结束。若 worker 需要临时显式书签，使用 WithSecurityScope、relativeTo=nil，不能包含 SecurityScopeAllowOnlyReadAccess；书签仅在同一清理进程本次请求的内存中存在，有界且不落盘、不跨进程。若经真机验证可在合法线程内直接管理面板 scope，则可省略临时书签和 app-scope entitlement。书签参数和 start 成功均不能证明写操作必定被 OS 允许。

worker 在 autorelease pool 内解析实际 URL（WithSecurityScope | WithoutUI | WithoutMounting），拒绝 stale、移动、失效、范围变化或取消，不刷新、不自动挂载、不弹窗、不重建路径。每个成功 start 对应恰好一次 stop；第二个 scope 获取失败时释放第一个。原生 URL/租约限定在所属线程，正常返回、错误、取消和 Rust unwind 均释放；不得承诺强制退出或阻塞 I/O 可由 RAII 即时中断。

现有 WriteGrant::confirm(PathBuf) 仅检查应用层路径，不能证明 OS 权限；现有 ConfirmedCleanup 不持有租约。允许普通非沙箱模式继续使用原接口，但沙箱路径只能由独立清理域的受控入口调用执行器。租约必须覆盖 CleanupExecutor::confirm、execute、逐项收据提交及关闭文件句柄；不得仅在 confirm 时短暂取得。恢复入口同样持有双租约并重新确认，不复用历史授权。

错误模型独立于只读 AccessError。建议 CleanupAccessError 包括 Cancelled、Busy、StaleRequest、ScanContextChanged、SourceScopeDenied、DestinationScopeDenied、ScopeMismatch、StaleBookmark、IdentityChanged、DestinationOutsideScope、CrossDevice、WorkerTerminated、OutcomeUncertain、Execution(CleanupError)。保留必要错误原因，不从 EPERM/EACCES 武断判断沙箱或 TCC。

### 状态、撤销与并发

Reviewed -> SelectingSource -> SelectingDestination -> AwaitingConfirmation -> Acquiring -> Executing -> Draining -> Finished。取消、失败或失效进入 Aborted 或 Draining；未开始移动的失败与可能已经移动的失败分开记录。

主进程冻结扫描根、授权世代、计划版本、候选集合和目标类型。选择、报告、根、规划类型或扫描授权变化立即使待执行请求失效；开始清理后禁止启动并行扫描、变更选择或新清理任务，撤销扫描授权须同步发出取消并等待清理域退出。清理域接收失效/撤销信号后拒绝新条目，不把既有写 scope 当作继续执行的理由。按请求 ID 过滤回调；不得以 UI 的完成/取消事件代替 worker 退出及 scope 释放。取消不能强制中断已进入内核的操作；已移动条目保留收据，禁止自动回滚或续跑。重启不恢复任何写授权。

### 启用前的文件系统与收据安全门槛

现有执行器已有同卷 rename、身份快照与收据，但不能视作完整竞争防护：validate_source_path 主要检查词法范围，exists 后 rename 有 TOCTOU 窗口，确认时的身份快照不能证明对象自扫描结束起未替换。沙箱不是执行器应用层范围检查的替代品。

- 在确认和每次移动/恢复前检查源根、隔离根、候选及目标父目录的真实目录身份（Unix device/inode 等），拒绝符号链接、挂载跨越、真实路径越界、重复身份及重叠候选。确认清单应显示实时检查的对象；无法确认对象仍符合清理规则时拒绝或要求重新只读扫描。
- 使用平台支持的目录句柄相对操作及禁止覆盖的原子重命名。不能只依靠 starts_with、canonicalize、exists 或最后一段 symlink_metadata。目标根和操作子目录须在首次创建及每次写入前验证；跨卷、目标冲突及无安全原语时失败关闭。残余并发竞态与威胁模型需在实现验收中明确记录。
- 恢复仅针对可信收据中实际移动的条目，重新选择隔离范围和原始目标范围，并独立确认；验证两个根身份、目标父目录、收据路径与对象身份，拒绝越界、冲突或覆盖。收据不是授权。首个写授权增量若恢复安全门槛未满足，不得宣告 P4 完整验收。
- 收据存入清理进程 Application Support 拟定私有命名空间 io.github.bruceblink.volsift.cleanup-receipts-v1（尚未实现），不通过 HOME 或用户可控环境变量回退。按可信平台目录、0700/0600、拒绝链接、原子持久化及互斥访问策略实现。主进程通过有限 IPC 获取状态/收据，不共享扫描授权库或扩大 App Group 权限。
- 持久记录仅包含操作 ID、版本、原生路径、文件身份、逐项状态和必要错误原因，不含书签、凭据或文件内容，不上传。首次外部修改前持久化准备收据；逐项记录结果；保存失败立即停止后续操作。现有执行器可能在 rename 成功后保存失败；必须区分未执行、已执行、部分执行、结果待核对（OutcomeUncertain）。退出/通信失败或记录不确定时根据真实源/目标及收据人工核对，禁止自动重试、覆盖或删除，不把不确定结果显示为未执行。清理后原扫描报告失效，重新扫描使用原只读授权，逻辑长度不等于物理释放空间。

### 最小增量与文件边界

实施调度以 [唯一线性执行计划](prototype-feature-roadmap.md) 为准。2026-12-08 依据 PR #27 的单次复验豁免及项目所有者继续后续开发的指示，开始 P4-B1 可移植增量；未完成的 P1-S4 原生验收不登记为通过。本 ADR 的授权契约、安全门槛和原生可行性要求不变。

- P4-B1：完善 diskloom-cleanup 的应用层确认/双授权契约、范围和身份检查、原子禁止覆盖、恢复及不确定收据语义。涉及 crates/diskloom-cleanup/src/lib.rs、receipt.rs、tests.rs，拟新增 access.rs。使用确定性假后端，不修改扫描器、规则和 CLI。
- P4-B2：验证并实现独立清理进程与 macOS 原生选择、临时租约、可信 IPC 和私有收据目录。拟新增 crates/diskloom-cleanup-access-macos/、独立清理进程入口及 packaging/macos/entitlements/cleanup.plist；调整 workspace 和 check-entitlements.py，保留 mas.plist 原样。进程包装与 IPC 具体技术选择须以真机可行性证据确定。禁止在可行性未验证时接通真实沙箱清理。
- P4-B3：接入 apps/diskloom-desktop/src/cleanup_execution.rs、cleanup_page.rs、cleanup_review.rs、mas_access.rs；保留现有扫描 Broker、计划和分页，添加独立清理请求、授权进度、最终确认、取消、收据、恢复和重新扫描。先验收同卷隔离区，系统回收站单独增量。同步本 ADR 与 prototype-feature-roadmap.md，不建立平行授权规范。

### B1-a：可移植授权预检（2026-12-08）

新增 `diskloom-cleanup::access`。此模块仅实现独立授权域的流程约束和假后端测试，不实现原生选择器、写权限获取、可信 IPC 或文件移动。现有 WriteGrant::confirm 及 CleanupExecutor 不接入本模块；预检通过后的 AuthorizationProbe 不持有任何租约，也不能兑换执行授权。

- CleanupRequest 绑定完整冻结 CleanupPlan（含报告版本、候选身份）、只读 GrantRef 世代及 RequestKey。请求对象只描述意图；当前仅接受 Quarantine，不接受 SystemTrash 或恢复。
- CleanupSession 由未来可信 IPC 层使用本地产生的会话 ID 初始化；同一连接一次同步处理一个请求，尝试前永久消费请求 ID，取消、失败、panic 后不可重放。每连接最多 4096 个请求 ID，达到上限拒绝新请求、不淘汰旧 ID；每计划最多 4096 项。这两个数值是首版工程预算，非 OS 权限限制；B2 仍需有界 IPC DTO 及路径/字节限制。
- WriteScopeBackend 是未来独立清理域内受信任适配器的契约。分别取得源、目标的原生选择对象后核对请求/角色、绝对路径、同卷及不同对象身份，拒绝词法重叠范围；再通过适配器执行独立最终确认。ScopeEvidence 仅是身份观测，不能作为写能力。公开 Rust trait 不等于受信任的 OS 后端。
- 在每个阶段重读当前完整计划、扫描授权世代、扫描已退出且释放 scope、已复核状态和连接状态；检查取消。消费选择对象取得 RAII 租约，两份租约同时持有时再次观察实际身份，逆序释放后才返回预检回执。第二次获取失败、拒绝、取消或 panic 依赖租约 Drop 清理；真实适配器必须保证成功获取与释放一一对应，并负责自身部分获取失败的清理。
- 观察到连接断开或已接纳请求的会话身份失配时永久封闭会话。即使后端随后报告连接恢复，也拒绝原会话的新请求；重新连接需新会话，不能自动续跑。独立进程真实通信和取消期间阻塞 I/O 尚未验证。
- 现阶段只有便携身份及词法预检，无法证明真实祖先目录身份、大小写/挂载别名或竞争期间路径安全。B1-b 必须实现句柄相对的无链接路径遍历、实时根/父目录/候选身份核对、原子禁止覆盖；B1-c 必须实现重新授权恢复和结果不确定收据。B2 必须完成独立签名进程、实际选择、租约与可信 IPC。全部安全门槛未满足前，禁止任何原生沙箱清理执行路径。

实际本地工程证据（Linux / Rust 1.99.1）：`cargo test --locked --offline -p diskloom-cleanup --lib` 共 20 项通过（13 项新契约、7 项既有临时目录执行器测试），严格 `cargo clippy --locked --offline -p diskloom-cleanup --all-targets --no-deps -- -D warnings` 通过；相关 core、scanner、CLI、access、cleanup 回归共 75 项通过，另以 UID 1001、CapEff 全零进程补跑 3 项权限测试全部通过（合计 78 项）。aarch64-apple-darwin 和 x86_64-pc-windows-gnu 测试目标交叉类型检查通过，Windows 既有执行器 3 项未使用警告未改动。没有真实用户文件操作、系统授权、签名或真机写权限测试。B1-a CI 候选单独运行本阶段所需测试，保留原 P1-S4 工作流不变；实际 CI 结果仍需核对。

### B1-b1：句柄相对文件系统预检及原子禁止覆盖夹具验证（2026-12-08）

B1-a 已通过 [专项 CI 47959178932](https://github.com/bruceblink/Volsift/actions/runs/47959178932)（Linux、macOS、Windows 各 13 项），并按 [PR #28](https://github.com/bruceblink/Volsift/pull/28) 合并至主线。现有扫描器、执行器和 Entitlement 不变。

新增 `diskloom-cleanup::filesystem::PreparedDirectoryMove`，仅 Linux/macOS 编译，无 Windows 普通路径回退。此 API 不是执行授权，也不调用原有执行器。复用锁文件中 rustix 1.1.6 的安全接口；workspace 仍禁止 unsafe。实施边界：

- 从系统根逐级只读打开真实目录，使用 O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC。拒绝父级遍历、非绝对路径、非严格后代候选、非法或缺失目标父目录、超过 128 个路径组件的请求。保留打开的祖先、根、父目录和候选句柄，约束单目录准备的句柄数，避免观察到的 inode 被回收复用；资源不足则拒绝。原生名称通过 OsStr/OsString 保留，不用显示文本重建路径。
- 两个根要求同设备、同挂载标记、不相同且互不包含；词法重叠和观察到的祖先对象身份重叠均拒绝。允许用户明确选择真实挂载目录为根；根内后代禁止跨越挂载。Linux 通过 statx 的 MNT_ID（缺失则失败关闭），macOS 通过 open fd 的 fstatfs 报告挂载点与设备号组合核对。macOS 挂载点证据不能证明所有 APFS/firmlink、同设备别名或并发挂载变化均安全；生产原生沙箱内从系统根逐级打开祖先的可行性仍待 B2 验证，不能扩大权限解决失败。
- 准备和重新核对时重新打开并比较各层身份、候选目录元数据（长度、模式、mtime/ctime）及目标名缺失。使用 no-follow stat 检查目标，悬空链接也算占用。目录时间戳可能相同，且递归内容修改可能不改变顶层目录元数据，因此本检查不能替代重新核对清理规则、扫描报告和内容一致性。
- 真实原子 no-replace 重命名目前只在独占临时目录测试内调用 rustix renameat_with(NOREPLACE)，Linux 对应 renameat2，macOS 对应 renameatx_np(RENAME_EXCL)。不提供生产移动方法、不创建目标目录、不使用普通 rename 作为失败回退。测试在最后检查和 syscall 之间插入目标文件、目录或链接，验证不能覆盖，并保留源及哨兵；若已发生移动后无法匹配原对象，测试返回 OutcomeUncertain 而不回滚。
- 同样在临时目录精确复现源名字在最后检查之后被另一对象替换，原子禁止覆盖并不能绑定源 inode；即使 syscall 成功，错误对象可能已移动，后置检查只能报告不确定。父目录被并发移出已确认范围也无法由单次句柄身份检查完全阻止。未解决这些竞态的可接受威胁模型、计划级实际身份去重、候选规则重新验证、同设备别名及结果持久化安全前，不接入生产执行器；不得声称本增量消除 TOCTOU。B1-b2 和 B1-c 保持必需。

本地实际工程验证：Linux/Rust 1.99.1 的 32 项 cleanup 测试通过（12 项新文件系统夹具、13 项授权契约、7 项既有执行器）；相关依赖回归共 87 项，另在 UID 非 0 且 CapEff 全零的进程补跑 3 项 scanner 权限测试，合计 90 项通过。严格 cleanup Clippy、fmt、macOS ARM64 与 Windows GNU 测试目标交叉类型检查、Entitlement、CI YAML 与 Shell 语法通过；Windows 既有 3 项未使用警告仍在。此处未证明 macOS 原生 syscall 实际执行。候选内部嵌套挂载与全计划资源预算亦尚未验证。本增量的 Linux/macOS 夹具测试纳入现有 P4-B1 专项 CI，Windows 继续验证可移植授权契约且不启用 Unix 文件系统模块。所有测试文件均在专门创建的临时目录中；Linux 挂载边界测试只读取 /proc 的实际挂载标记，不对该挂载写入。真实 native OS 写授权、可信 IPC 与系统回收站均不在本增量实现范围。

### B1-b2：计划级只读身份、规则与清单预检（2026-12-08）

B1-b1 已随 [PR #29](https://github.com/bruceblink/Volsift/pull/29) 合并到 4489cbab224cf4782bd5d2d584f62bb52950a627；[原生 CI 47972448564](https://github.com/bruceblink/Volsift/actions/runs/47972448564) 与 [专项 CI 47972448621](https://github.com/bruceblink/Volsift/actions/runs/47972448621) 全部通过，前述 macOS AX 自动化阻塞已取得实际成功证据。保留真实签名生产应用授权、原生性能与视觉待办。

新增 `diskloom-cleanup::filesystem::PreparedCleanupPlan`，仅在 Linux/macOS 编译；复用已锁定的规则层和 rustix。输入为完整冻结的 Quarantine CleanupPlan 与已存在的隔离根目录、资源限制及取消令牌。路径、报告和返回对象均不是 OS 写权限；不创建隔离子目录，不生成执行确认，不开放生产移动方法，也不改变现有执行器、扫描器、规则、CLI 或 Entitlement。

- 复用一对从系统根打开的真实根目录句柄链。预先为根、各候选父链和候选根分配有界保留句柄预算；后代通过目录句柄逐级枚举，原生字节路径不做有损转换。重复目录身份（含受保护根及祖先）、跨候选重复文件身份、源与隔离根重叠均拒绝；候选内普通文件硬链接按扫描器去重规则计算逻辑字节，条目数仍逐项计算。拒绝符号链接及特殊文件是首版保守策略，可能拒绝正常的 node_modules 等含链接目录，需单独验证安全移动语义后才可调整。
- 实时复用 classify_directory，四个现有项目标记必须以 no-follow 观察确认为普通文件才可参与规则匹配；核对规则 ID、类别、可信度、原因及复核/报告安全属性。候选内递归 no-follow 元数据检查，Linux 对每个对象同时检查设备号和 statx MNT_ID，macOS 对目录使用已打开句柄的 fstatfs 挂载点及设备号、对非目录条目核对设备号。缺失或冲突的身份、检测到的嵌套挂载、权限/读取失败均拒绝。Linux 本地实际 /proc 异挂载和注入不同挂载 ID 检查通过；本轮未创建候选内真实同设备绑定挂载，不宣称 macOS 所有 APFS/同设备别名已验证。
- 保存每个候选的有界原生路径元数据清单（设备/inode、类型、模式、长度、链接数、mtime/ctime）及项目标记观察。逐候选核对原扫描 item_count、bytes；再次枚举并比较清单、根/父链和候选身份。拒绝观察到的改名、换根、标记失效或统计变化，即使字节数与条目数保持不变。此为元数据观察，不读取文件内容，不证明扫描前后身份完全相同，也不是文件内容快照；递归观察之间的更改、最后检查后并发替换、祖先被移出范围仍可能发生。
- 初始工程硬上限：512 个持有目录句柄、200000 个后代目录项、16 MiB 计量原生路径字节、相对候选深度 64（绝对路径组件仍限 128）。调用方只能降低，不能提高。重复核对时单次遍历重新计量；当前路径计量不等于分配器总内存，临时根链和递归目录流另外有固定深度约束，实际 OS 句柄不足时失败。预算耗尽或取消不接受部分计划。真实授权域须继续执行有界 IPC 解码和实际会话/租约校验。
- B1-b2 本地工程证据：Linux Rust 1.99.1 的 cleanup 46 项全部通过（14 项新增计划测试，含真实 scanner 生成计划、规则变化、统计一致、硬链接、特殊对象、预算及取消）；相关回归合计 105 项（含 UID 非 0 / CapEff=0 的 3 项 scanner 权限回归）。严格 cleanup Clippy、macOS ARM64 与 Windows GNU 测试目标交叉类型检查通过；Windows 既有三项 unused 警告仍在。macOS 不提供 mkfifoat，测试专用 FIFO 由固定系统工具创建在合成夹具，生产代码无 Shell 或外部命令。待 CI 实际原生执行，不视为已完成 P4-B1。
- 尚需解决：计划级真实同设备挂载夹具及 macOS 别名证据、最后检查后的源/祖先替换威胁模型和执行策略；B1-c 实现重新授权恢复及结果待核对的耐久收据；B2 实际独立进程及双授权。现有已证明的目标禁止覆盖仅为临时目录测试；不得因本预检通过而启用生产移动。

### B1-b2 实际挂载及别名补充（2026-12-08）

[PR #30](https://github.com/bruceblink/Volsift/pull/30) 已通过 [专项 CI 47985220228](https://github.com/bruceblink/Volsift/actions/runs/47985220228)（Linux 14 项、macOS 13 项计划测试）和 [原生 CI 47985220161](https://github.com/bruceblink/Volsift/actions/runs/47985220161)，合并树 aa3b5a33ba398527745cc5386e1f59519d7a0f98 一致。原有 105 项本地回归证据保持有效。

新增只读 QA 探针 p4_b1_mount_probe 与 [挂载验收脚本](qa/p4-b1/check-plan-mounts.py)。探针先由真实 scanner 生成完整冻结报告并准备计划，保留原准备对象及目录句柄，然后等待夹具控制器插入挂载，分别调用原计划重新校验与相同冻结计划重新准备。两种调用均须明确返回 MountBoundary；清洁对照须两种均成功。不能通过其他错误伪装挂载识别，也不执行文件移动。实际夹具中的同字节数替代对象用于排除仅依靠统计差异而拒绝的解释。

- Linux 实际证据：[原始回执](qa/p4-b1/linux-plan-bind-evidence-20261208.json)。调用者 UID 1001，通过独立用户/私有挂载命名空间映射单一非 root UID，不使用 sudo；探针实际 CapEff 全零。真实目录和文件 bind mount 各一次，两场景设备号均为 65040，原挂载 ID 160，目录/文件的新挂载 ID 分别 170/171，别名 inode 实际匹配挂载源。两场景正常对照均接受；挂载后旧计划 revalidate 与新 inspect 共四次均返回 MountBoundary；卸载验证原挂载和 inode 恢复、原始文件及外部夹具内容不变、隔离区为空。所有文件为独占临时夹具。
- macOS：新增真实非 root HFS+ 只读映像嵌套挂载场景，实际挂载设备必须不同，验证探针前后拒绝、成功卸载及夹具完整性。另增真实大小写路径别名测试；若实际文件系统支持该别名，确认设备/inode 相同且不同词法计划路径被拒绝；若文件系统大小写敏感，记录该场景不适用，不声称取得别名拒绝实证。当前仅 macOS ARM64 交叉类型检查通过，原生结果待 CI。该测试不能替代全部 APFS/firmlink 或同设备挂载别名验证。
- 专项 CI 保留既有所有门槛，新增 macOS 真实挂载必测步骤；Linux 仅在 runner 允许私有用户/挂载命名空间时重复实际挂载。拒绝命名空间时记录 not_run_environment 及原因，不能解释为实际挂载通过；已有 Linux 实证仍可独立复跑。真实探针运行后任一断言失败均使任务失败。没有改变生产权限、授权、扫描器或执行器；不修改现有 P1-S4 工作流。
- 本次本地工程验证：105 项相关 Rust 回归（含 3 项非特权 scanner 权限回归）、3 项 Python 回执判定测试、Linux 真实目录/文件绑定挂载及清洁对照、严格 cleanup Clippy、macOS ARM64 测试和 example 交叉类型检查、格式、Entitlement、YAML/Shell 语法均通过。没有 macOS 原生映像或大小写别名通过证据，待新 CI。复跑命令见 [QA 说明](qa/p4-b1/README.md)。
- 威胁模型边界：插入挂载之后、再次检查之前的变化已验证拒绝；最后一次身份检查与 rename syscall 之间的恶意/并发替换仍不能被原子源身份条件约束。不能把扫描完成、无其他 Volsift worker 或用户声明目录静止当成 OS 排他锁。将目标禁止覆盖、结果待核对及停止后续条目作为必要条件而非充分安全证明。在明确可接受威胁模型、独立写授权与耐久收据完成前，不启用生产移动或把 B1-b 标记为全部通过。

### B1-c1：耐久移动意图日志与中断后的只读核对（2026-12-08）

[PR #31](https://github.com/bruceblink/Volsift/pull/31) 已合并至 07291a7de9e46168b31d955ebb7295bdfe94ba42；[专项 CI 47988784881](https://github.com/bruceblink/Volsift/actions/runs/47988784881) 及 [原生 CI 47988784903](https://github.com/bruceblink/Volsift/actions/runs/47988784903) 全部通过。macOS 真实只读 HFS+ 异设备映像、同设备/inode 大小写路径别名均已实际验证拒绝，映像卸载及夹具完整性通过。Linux CI 的私有用户/挂载命名空间受限，保留 not_run_environment 回执，独立 Linux 真实目录/文件绑定挂载证据仍有效。最后检查之后的源/祖先竞态没有解决。

现有 FileReceiptStore 在移动后更新收据，移动与保存之间的进程中断无法由 Pending 区分是否已发生移动。为保留现有兼容边界并避免旧执行器被误接入沙箱，新建 `diskloom-cleanup::filesystem::DurableCleanupJournal`（Linux/macOS），版本 V1 与原有 JSON 收据分离，不迁移、覆盖或重新解释旧收据，不提供生产移动/恢复方法。

- 日志 manifest 由已准备的 PreparedCleanupPlan 和匹配的 CleanupRequest 生成并再次只读核对，绑定 operation ID、session/request ID、只读 GrantRef、报告版本、源/隔离根的实际设备和 inode、按报告索引排序的候选原生路径、对象身份、规则 ID、逻辑字节和条目数量。目标路径确定为隔离根/operation UUID/原始索引/原生文件名，不创建目标目录。身份快照非 OS 写权限，也不是跨重启永不复用的身份保证。
- 存储必须为调用方在可信本地应用私有域预先创建且属于有效 UID 的 0700 目录，与源和隔离树均不重叠（词法和已观测祖先身份）；逐级 no-follow 固定目录链，使用相对打开、O_EXCL 新建 0600 单链接普通日志文件、独占建议锁，拒绝重名/符号链接/硬链接、宽权限及实时路径替换。每次追加前后重新检查目录、文件身份和长度；write_all 后同步文件及父目录，任何追加或同步失败立即封闭当前写入器、返回 PersistenceUncertain，禁止继续或重试。不删除不完整日志来掩盖错误。
- V1 文件名 operation UUID.journal-v1，逐行 SHA-256 十六进制摘要、空格、紧凑 JSON、换行。JSON 包含版本、连续序号、前一条摘要及结构化事件；第一条 Create，之后仅 MoveIntent、MoveResult 或 Stop。严格编码和状态机验证，拒绝损坏、未闭合记录、未知版本、错序、重复、越界路径及不合法转换。校验链用于意外损坏检测，不是鉴权、防恶意同 UID 篡改或检测已完整删除的合法日志尾部的外部锚定。初始上限 512 条候选、8 MiB 日志、单路径 32768 原生字节，记录头入场时为所有可能的意图/结果/停止事件预留空间（每后续帧 512 字节上限）。
- 一次最多一个在途意图，按冻结索引顺序，只有当前项记录 VerifiedMoved 后才能记录下一项。VerifiedNotMoved 和 Unknown 终止后续，Stop 只能在无在途动作时记录。未来受信任的执行器须在真实移动前获得耐久意图成功回执，在验证实际对象和同步移动元数据后才可报告 VerifiedMoved；本模块不执行或验证该移动，记录结果本身不等于事实证明或授权。
- 进程重启后只允许 inspect_existing 返回历史报告，不返回写入器；尚无 MoveResult 的在途意图映射为 Uncertain，整体为 NeedsReconciliation；明确停止与未完成计划区分，旧计划不可自动续跑。损坏日志拒绝，不截断、不覆盖、不执行自动回滚。独立恢复必须取得新的双目录写授权和最终确认，重新验证收据对象与当前占用情况，再记录恢复意图（B1-c2）。
- 实际本地证据：Linux Rust 1.99.1 新增 15 项日志测试，cleanup 61 项通过；内部忽略的子进程入口由父测试实际执行两次，未计独立测试。测试覆盖真实文件追加/同步/锁、损坏/截断/替换、故障注入（零字节、部分字节和全部字节已写但返回错误）、重复/错序及重启只读核对。实际子进程分别在移动前和独占临时目录的 no-replace rename 后但未写结果时无析构退出（exit 73）；父进程重新打开均为 NeedsReconciliation，验证原位/隔离区的真实内容与未尝试的第二项，读取无自动重放或恢复。所有移动仅在测试自建夹具；没有实际用户文件操作。相关 Rust 回归 120 项（含三项非特权权限测试），严格 cleanup Clippy、macOS ARM64/Windows GNU 测试及 example 交叉类型检查、格式、Entitlement 通过。Windows 保留既有三项 unused 警告。macOS 实际日志同步、锁及进程退出待专项 CI。
- 限制：这是进程中断和故障注入验收，不是实际掉电/硬件缓存耐久验收；macOS 更强同步语义与真实独立沙箱存储位置仍需验证。可信私有存储、单写入器和 OS 权限是前提，不防同 UID 恶意写入者；真实最后检查后路径竞态、恢复授权与冲突、日志清理/配额、完整生产安全和 B2/B3 保持开放。

### B1-c2-a：独立恢复授权预检与只读状态核对（2026-12-08）

[PR #32](https://github.com/bruceblink/Volsift/pull/32) 已合并至 c7cee36255ec9e78d7b3e5b10da17b19d1d0a3e3，专项及跨平台原生 CI 47998327814、47998327769 全部通过。Linux/macOS 各 15 项日志测试，包括真实子进程移动前和移动后未记录结果的中断，均取得 NeedsReconciliation；该证据不是掉电耐久性证明。macOS 原生只读挂载、大小写别名、签名拒绝及 AX，Windows UIA，Linux 性能门槛均通过。Linux CI 私有挂载命名空间不可用，保留实际未运行回执。

本增量仅增加 Linux/macOS 独立恢复核对路径。V1 历史日志仍只读，原有 FileReceiptStore 和生产执行器保持不变。恢复核对不是恢复执行授权。

- RecoveryRequest 只能从已重新打开并验证的历史 JournalReport 构建，绑定 operation ID、新 RequestKey、完整历史文件字节 SHA-256 与两个历史根身份。不得复用原请求 ID；CleanupSession 共享原 4096 项防重放预算，失败和 panic 也消费已接纳请求 ID，断线封闭会话。历史扫描书签及原始授权世代均不能授予恢复写权限。
- RecoveryAccessBackend 为未来受信任的独立原生适配器契约。要求实际当前连接、请求、历史日志摘要、无扫描 worker 状态一致。重新独立选择两个根，核对请求/角色、路径、设备和 inode，消费选择对象取得两个 RAII 租约。第二次获取失败或任意错误、取消、panic 均释放已取得租约。当前实际后端为测试假后端，不证明 OS 原生授权。
- 在两份租约同时有效时，从系统根逐级 no-follow 打开并核验真实根，与历史设备/inode 核对；拒绝根重叠、挂载边界和日志私有存储与两根重叠。每个原始/隔离路径由相对目录句柄逐级观察，记录现有目录和元数据证据，禁止跟随符号链接，区分末级缺失、父链缺失、匹配历史目录身份、占用、不可遍历父链。所有计划条目均包含在新复核中，包括未尝试条目；单次观察最多 16384 个路径组件，旧日志的条目和字节上限仍有效。
- 保守状态分类：原位匹配且隔离端不存在，只有历史 Pending/NotMoved/Uncertain 时为 ObservedAtSource；隔离端匹配、源父链存在且源末级缺失，只有历史 Moved/Uncertain 时为 ObservedInQuarantine。两端均缺失为 Missing；源路径占用、不可遍历父链、源父链缺失但隔离对象存在、日志与位置矛盾均为 Conflict。复核期间观察到的父链变化使整个核对失败；V1 日志不保存历史父链身份，不能证明复核之前未发生父链替换。不可将这些描述解释为可以自动恢复。读失败、挂载越界、根身份变化等拒绝整个核对。
- 核对期间保留原历史日志的独占建议锁，以只读方式重新读取并验证完整字节摘要。受信任适配器执行独立明确的当前观察复核后，再次核对活跃租约、上下文、真实路径证据和历史摘要，拒绝复核期间的变化，包括已截去但仍是合法前缀的历史日志。释放目录句柄及两份租约后才返回不可转换为执行许可的 RecoveryReview。此摘要绑定本次已选择的文件内容，不是 V1 日志外部防篡改锚。
- 当前实际 Linux 本地证据：13 项新增恢复核对测试、74 项 cleanup、133 项相关 Rust 回归（含 3 项非特权权限回归）通过；严格 cleanup Clippy、格式、Entitlement、YAML/Shell 语法检查通过。macOS ARM64 与 Windows GNU 测试及 example 交叉类型检查均在依赖编译/缓存等待阶段超时，未取得通过证据。真实测试夹具验证未完成意图的两种实际位置、源路径占用、链接、缺失与替换父链/根、历史已移动与当前原位矛盾、历史字节变化及复核期间端点变化；假后端验证重新选择、双租约、取消、拒绝、断线、防重放、panic 和锁持有。所有文件变更均为测试独占临时目录准备或注入，不执行生产恢复。实际 macOS 原生运行及真实权限仍待验收。
- 边界：本轮不复核候选完整内容清单，不证明 inode 在重启后未被复用，也不保证并发期间的原子历史身份或整个目录树静止。路径占用的描述不是保证恢复可行；未执行恢复意图、任何真实恢复或恢复后收据同步。B1-c2-b 必须在新的独立执行确认和有效租约下完成恢复意图/结果耐久化及完整执行安全策略；B2/B3 真实原生授权及 IPC、剩余 TOCTOU 和物理耐久门槛不豁免。

### B1-c2-a 日志锁生命周期修正（2026-12-08）

[PR #33 首轮专项 CI 48037560342](https://github.com/bruceblink/Volsift/actions/runs/48037560342/job/147378133551)：Linux 日志/恢复测试 27 项通过、1 项失败、1 项内部入口忽略。失败用例在 drop(writer) 之后立即读取历史日志，实际返回 Unavailable。macOS 与 Windows 专项任务及 [跨平台原生 CI 48037560362](https://github.com/bruceblink/Volsift/actions/runs/48037560362) 均通过。日志不能单独证明当时究竟由哪个进程持有复制的描述符。

确定性复现：新增 journal_owner_drop_releases_lock_even_with_duplicated_descriptor，通过 File::try_clone 保留同一打开文件描述的复制句柄，模拟 Unix fork 到 exec 之间的继承窗口。原实现仅依赖关闭描述符，在原日志持有者 drop 后仍无法重新取得锁；本地新增用例实际失败，返回 Unavailable（exit 101）。该证据证明原锁生命周期存在缺陷，并与 CI 并行启动子进程的失败现象一致。

修正：FileSink 仅在取得独占锁之后构建，在 Drop 开始时显式释放自身持有的文件锁，再由 File 正常关闭描述符。读写持有者存活期间仍拒绝竞争访问；异常返回及 Rust unwind 同样释放。若解锁失败，正常关闭且后续加锁仍失败关闭。进程无析构退出仍由 OS 管理描述符和锁生命周期。保留 CLOEXEC、独占锁、实时身份检查及原始断言，不串行化测试、不增加失败重试、不改变 V1 格式、原生写权限、恢复状态机或执行器。

修复后的本地实际证据：新增锁回归通过，日志及恢复专项 29 项通过；直接复用实际测试二进制、16 线程执行 30 轮并行专项测试，870 次测试通过，含 60 次子进程中断场景，零失败。完整相关 Rust 回归 131 项通过，补跑 3 项 UID 非 0 / CapEff=0 权限回归通过（合计 134 项），cleanup 75 项通过；严格 cleanup Clippy、Rust 格式、Entitlement 和 Git diff 检查通过。内部子进程入口仍由父测试实际调用，不另计。新的原生 CI 结果待核对；不把本地修复登记为远端验收通过。

### B1-c2-b1：独立单项耐久恢复意图与结果（2026-12-08）

[PR #33](https://github.com/bruceblink/Volsift/pull/33) 已合并至 e71390dba91877e4093fb9d30f769337111edec0，[专项 CI 48041977728](https://github.com/bruceblink/Volsift/actions/runs/48041977728) 与 [原生 CI 48041977577](https://github.com/bruceblink/Volsift/actions/runs/48041977577) 六个任务全部通过。Linux/macOS 各 29 项日志及恢复核对测试，复制描述符锁回归和原进程中断场景均通过；Linux CI 未重复运行实际同设备绑定挂载，独立实证保持有效。

本增量新增 Linux/macOS 单项恢复尝试契约，沿用 V1 的私有目录、独占文件锁、只读历史文件、有界帧、校验链与文件/目录同步机制，不接入实际生产恢复或原有执行器。

- RestoreRequest 绑定此前非授权 RecoveryReview、新 RequestKey、精确历史 V1 日志摘要与一个 ObservedInQuarantine 条目；原复核存在 Missing/Conflict、原位已有对象或无效索引均拒绝。独立 RestoreAccessBackend::confirm_restore 必须在重新选择并获取的两份有效租约内执行新的明确恢复确认，而非复用原核对同意。当前仅有假后端；生产 OS 权限实现仍待 B2。
- 首版每个历史 operation ID 只允许一份单项恢复 sidecar，名称 operation UUID.restore-v1。固定名称、O_EXCL 创建、独立 0600 普通文件；历史 journal-v1 及 sidecar 独占锁按历史文件优先顺序持有。任何既存 sidecar（含空、损坏及链接）均阻止重建或自动续跑；持有者 Drop 显式解锁；没有覆盖、删除或修复入口。此为保守的增量限制，不是最终多项恢复方案。
- 在双租约内从系统根验证实际两个根和两侧现有父链；原位末级必须缺失，隔离对象必须匹配历史设备/inode 且位于同一观察挂载。保护实际根、祖先、其他历史候选目录身份。重新观察原项目标记与规则 ID，并复用有界 Walker 递归读取当前候选元数据，拒绝符号链接、特殊对象、重复目录身份及所有普通文件硬链接（即使仅候选内部）；精确核对原扫描字节和条目数量。沿用 512 个持有目录句柄、20 万项、16 MiB 计量路径字节、相对深度 64 与全计划 16384 路径组件上限。拒绝不可验证状态，不创建源/目标父目录。
- RestorePreview 保存选中路径、当前规则和统计、以原生路径字节、排序条目和长度定界字段序列计算的 SHA-256 元数据摘要；用户最终确认后重新比较全计划端点观察和选中候选清单，保持历史日志字节摘要一致。RestoreAttempt 持有两份新租约、根/父链、选中对象句柄与日志；begin 消费对象，重检实时上下文、旧日志与当前端点/清单后耐久追加 Intent，返回 RestoreInFlight；无文件移动方法。单条在途，finish 消费意图，不接受调用方传入的成功布尔值，仅独立观察当前实际原位/隔离端和相同对象/递归元数据。原位匹配且隔离端缺失时同步选中目录与两个父目录，并再次观察，方可记录 ObservedRestored；对象仍在隔离区且当前元数据匹配时记录 ObservedNotRestored（不证明曾经没有瞬时移动）；无法确认时尽可能追加 Unknown 并返回错误。任何追加/同步失败封闭写入器。
- sidecar 帧：SHA-256 摘要 + 空格 + 严格紧凑 JSON + 换行；版本 1、顺序 0 Create / 1 Intent / 2 Result、前一条摘要。绑定历史完整字节、历史准确 ItemRecord、原复核及新请求 ID、当前元数据摘要。日志上限 8 MiB，为两个后续帧预留 1024 字节。只读重启时 Create 无 Intent 为 InterruptedBeforeIntent，Intent 无 Result 为 Uncertain；仅完整合法终态可显示所记录结果。损坏/截断/版本/顺序/历史绑定错误拒绝，不返回可写句柄，不自动重放或恢复。
- 实际 Linux 工程验收：新增 12 项测试通过（两个内部进程入口由各自父测试实际调用，不额外计数）；实际临时目录 no-replace 恢复后核对结果、未移动、源冲突、规则/清单变化、硬链接、取消、拒绝、sidecar 重复/损坏和历史字节变化通过。恢复前与夹具移动后未保存结果的两个无析构进程退出均重新读为 Uncertain。恢复日志故障注入零字节/部分/完整字节已写但确认失败，写入器封闭；校验链、错序及绑定负向测试通过。日志/恢复专项共 41 项、cleanup 87 项、相关 Rust 146 项（含 3 项 UID 非 0 / CapEff=0 权限回归）；16 线程十轮专项累计 410 次通过，含 40 次原移动/恢复中断场景。严格 Clippy、格式、Entitlement、YAML/Shell 检查通过。macOS ARM64、Windows GNU 交叉类型检查均在依赖编译阶段超时，未登记通过；实际原生 CI 待验收。真实移动仅限测试自建夹具。
- 未完成边界：此为单项日志与观察契约，不是生产恢复执行器。新的 sidecar 不自动整合进旧 V1 恢复核对界面，不支持后续多项或不确定日志重试；后续必须设计聚合协调和重新授权的不确定结果核对。历史 V1 不保存历史父链及内容清单，当前 inode/元数据不能证明跨重启对象未被复用或历史内容未改变；没有文件内容哈希。当前租约和只读核对不能原子约束最后检查与 rename syscall 之间的源/祖先变化；不得自动恢复或回滚。日志摘要不是鉴权或外部防截断锚，可信私有存储仍是前提。物理掉电、真实 OS 沙箱写租约、独立进程、可信 IPC 以及实际生产执行策略仍是必需门槛。

### B1-c2-b2a：联合恢复日志与多候选只读协调（2026-12-09）

[PR #34](https://github.com/bruceblink/Volsift/pull/34) 已合并至 507bfe136e915cc07afbf500ff527dc639c8a99a，专项 CI 48049470754 与原生 CI 48049470680 六项通过。Linux/macOS 日志专项各 41 项，恢复中断场景均为不确定。[PR #35](https://github.com/bruceblink/Volsift/pull/35) 已合并至 ee4b7fa0ebc297cc5ec8bbcad70a40427dcf760c，专项 CI 48207093182 与原生 CI 48207093160 六项通过，更名后的代码树与验收树一致。以上证据不等同生产恢复授权或掉电耐久性验收。

本增量复用原 V1 恢复核对流程，不增加恢复写入能力。原移动日志锁优先取得；随后通过可信私有目录句柄查找固定 .restore-v1 文件，若存在则独占只读打开并解析，绑定完整字节 SHA-256、历史移动日志及原条目索引。若不存在，整个复核期间重复观察该名称不存在。拒绝损坏、符号链接、硬链接、异常存储、同字节文件身份替换、历史绑定错误、核对期间 sidecar 出现或字节改变（包括合法前缀截断），不静默退回无 sidecar 的旧状态。两把锁保持至双租约释放及最终复验结束；成功、拒绝及错误均释放锁。保持原私有存储信任模型，不能以此证明抵御恶意同 UID 操作者。

RecoveryReview 保留每个原候选的移动日志状态和实际端点，并附加该项的恢复记录。已记录恢复且仅原位匹配为 ObservedRestored；明确停止且仍在隔离为 RestoreStoppedInQuarantine；未完成恢复意图即使当前位置看似符合仍为 RestoreUncertain；占用、缺失或历史与观察矛盾须调查。RecoveryCoordination 汇总所有候选，优先显示冲突/缺失、未确定的恢复意图、已存在恢复尝试，再显示待选择或无隔离项。冻结索引顺序的隔离项显示队列不是执行许可。单项 V1 固定 sidecar 仍禁止创建第二次尝试，不能据此自动继续其他候选。真正多项执行协调及耐久不确定结果处理仍待后续设计。

实际 Linux 验收（Rust 1.99.1）：在 Volsift 新主线迁移此前已实现的只读协调代码，并补充两项测试。六项新增测试覆盖双候选顺序和已恢复/未恢复并存、意图中断前后仍不确定、停止与矛盾状态、损坏/出现/变更 sidecar、同时持有两日志锁直至复核完成或拒绝、拒绝符号/硬链接与相同字节替换。日志专项 47 项、cleanup 93 项、相关 Rust 149 项及独立 UID 非零 / CapEff=0 权限回归 3 项（合计 152）全部通过。十轮 16 线程专项共 470 项通过，含 40 次原移动/恢复中断场景。严格 cleanup Clippy、格式、Entitlement、未改变 Cargo.lock 和桌面代码检查通过。原生 CI 待验收；没有生产 OS 写授权、真实用户文件移动、历史父链和内容证明、TOCTOU 解决或掉电耐久证明。

### B1-c2-b2b：独立复核不确定恢复结果与耐久观察收据（2026-12-09）

[PR #36](https://github.com/bruceblink/Volsift/pull/36) 已合并至 0916525b642b4e5288f2927cb80708857fd0a629，专项 CI 48210892604 和原生 CI 48210892479 六项均通过，合并树与实际验证树一致。

ReconciliationRequest 只能由既有无缺失、无冲突且仍为 RestoreUncertain 的只读复核构造；使用不同请求 ID，拒绝原移动、恢复和相关原复核请求 ID 的重用。新请求独立选择双根、取得两份作用域租约，通过 ReconciliationAccessBackend::confirm_reconciliation 展示完整当前复核和预期观察，不能以普通复核批准、IPC 布尔值或历史恢复批准替代。复用既有原移动日志/恢复 sidecar 的锁、实时上下文、端点和授权复验；前次显示的所有候选观察或历史摘要变化时拒绝，确认后重复有界端点元数据观察；租约释放后再次校验历史日志。

仅在可信且与两根不重叠的私有日志目录创建固定 operation UUID.reconcile-v1 文件。复用 0700 存储、0600 文件、create-new、no-follow、独占锁、文件同步及目录同步契约。一个严格紧凑 JSON 帧（SHA-256 + 空格 + JSON + 换行），版本 1、最大 2048 字节，绑定原移动与恢复日志的完整 SHA-256、操作 ID、条目索引、前次复核请求 ID 和新会话/请求 ID。观察枚举区分原位匹配且隔离叶缺失、原位匹配且隔离父链缺失、隔离位匹配且原位叶缺失。已有任意同名对象（含空/损坏收据）阻止再次写入，追加/同步不确定则封闭；不覆盖、不截断、不清除。DurableReconciliationReceipt::inspect_existing 按移动日志、恢复日志、观察收据顺序只读加锁，验证文件身份、帧完整性、严格规范化字节和历史绑定。收据只表示创建时经独立确认的选中条目位置观察；既不是当前状态、原历史结果证明、授权，也不改变 RestoreState::Uncertain 或 RecoveryCoordination::NeedsReconciliation。普通恢复复核不自动应用收据，仍禁止任何后续 V1 恢复尝试。

Linux 实际验收（Rust 1.99.1）：新增六项临时夹具回归；53 项日志专项、99 项 cleanup、155 项相关 Rust 测试、3 项 UID 非零/CapEff=0 权限测试（合计 158）通过。十轮 16 线程日志专项累计 530 项通过。严格 cleanup Clippy、cargo fmt、Entitlement 检查通过。无源目录/隔离区生产修改，未变更桌面接入或 Cargo.lock。三平台原生 CI 待验收。保留完整多候选执行协调、统一收据发现和总配额/保留期、可信私有存储前提、外部防截断锚、实际物理耐久、原生写权限、IPC 与最后检查后的 TOCTOU 风险。本增量无真实文件恢复、自动重试或生产执行入口。

### B1-c2-b2c：有界多候选恢复尝试协调（2026-12-09）

[PR #37](https://github.com/bruceblink/Volsift/pull/37) 已合并至 a27481767d0a12e84380532ab1e866d1d4cf3d76，专项 CI 48218434215 与原生 CI 48218434219 六项通过，主线验收树一致。

本增量保留原移动日志及首次 .restore-v1 的版本、名称、严格紧凑 JSON 帧和历史字节。RestoreRequest::new 仍仅允许首次尝试。新增 RestoreRequest::continuation 及 RecoveryReview::continuation_history / continuation_indices；只有完整成功前缀（每项记录 Restored 且当前端点观察与该结果一致）并且无缺失或冲突，才可由用户明确选择未尝试、仍处于隔离位的候选。每次必须独立重新选择两根、取得双租约、检查规则与有界元数据清单、明确最终确认；不能把显示队列、前次批准或位置观察作为写权限。新会话可只读核对历史，不得恢复旧写入器；每次意图前重新校验，结果失败或不确定阻断所有后续候选。

每个后续尝试使用固定 operation UUID.restore-next-v2-01 至 -16 名称，版本 2、不可重复的连续序号，原 Create / Intent / Result 三帧协议及同步规则不变。Create 绑定完整历史移动摘要、精确 ItemRecord、当前元数据摘要、前次复核和新请求身份，并新增 continuation 序号及前一完整恢复日志 SHA-256。拒绝重复索引、重复历史请求身份、错误绑定、间断、错序、非成功前缀、符号/硬链接或已有目标；固定 V1 不被修改。原移动日志锁先取得，随后 V1 和 V2 顺序加锁；锁持有至双租约释放；已观察的完整日志摘要及所有有效槽位的缺失状态在确认前后及在途复验。写入器在每次追加前后校验当前日志完整字节摘要，避免向已变化的同长度日志追加结果或 Unknown。DurableRestoreReport::inspect_continuation 只读核验整个前缀，旧 inspect_existing 继续表示首次 V1 尝试，而非整个操作。原 V1 不确定观察收据不能作为继续执行证据，不兼容 V2 成功前缀；V2 不确定结果当前只支持只读观察和阻断，待独立复核收据增量。

初始资源边界：每操作最多 1 份 V1 加 16 份 V2，单日志仍为 8 MiB，恢复日志累计 16 MiB，原移动日志、恢复日志及其各自保留的私有目录祖先链句柄预算 512，单次新日志预留后续两帧共 1024 字节。预算不足时拒绝创建，不删除任何历史，不因预算耗尽恢复操作。固定槽位检查不是整个私有存储目录的发现、跨操作总配额、垃圾回收或保留策略，也不是所有运行时 FD / RSS 的总预算。

Linux Rust 1.99.1 实际验收：新增 9 项临时夹具测试（另一个忽略的内部进程入口由父测试实际调用）；三个候选按非索引顺序独立恢复记录、18 个候选中的 17 次尝试上限、拒绝/重复/端点变化、断档及损坏或别名、确认期间前序篡改、在途同长度日志篡改、实际子进程在夹具移动前后退出并保留 Uncertain。日志专项 62 项、cleanup 108 项、相关 Rust 164 项加 UID 1001 / CapEff=0 独立权限回归 3 项（合计 167）通过。10 轮、16 线程日志专项共 620 项通过，其中每轮原移动、V1 恢复和 V2 恢复的实际进程中断场景共 6 次。严格 cleanup Clippy、格式、Entitlement 检查通过；未变更 Cargo.lock、桌面或打包配置。原生 CI 待验收。所有移动均发生于测试创建的私有夹具中。

仍有明确边界：历史父链、历史内容哈希和 inode 复用不能由现有 V1 证明；摘要和 advisory lock 不是恶意同 UID 写入的防篡改机制，未提供跨重启防日志尾部丢失外部锚或掉电物理耐久证明，最后检查到真实 rename 的竞态仍须完成威胁模型。真实原生写权限、可信 IPC、跨操作配额和回收策略均待验收。不新增生产移动、删除、自动恢复、回滚或发行能力。

### B1-c2-b2c 验收修正：孤立或不兼容的 V1 观察收据（2026-12-09）

在 PR #38 验收阶段实际复现了历史命名空间缺陷：合成夹具在完成不确定 V1 恢复的独立观察收据后，模拟原 .restore-v1 文件丢失，旧 probe 将操作识别为首次尝试。修复后仅在存在 Uncertain 的 V1 历史且无 V2 历史、无在途恢复写入器时容许 .reconcile-v1 名称存在；不把收据的存在、缺失或内容转换成恢复成功或执行权限。成功前缀旁的异常收据、孤立收据和首次恢复确认期间出现的收据均被拒绝。观察收据正常创建及 V1 历史字节格式保持兼容；不修补、删除或覆盖历史收据。保留同 UID 恶意写入、双日志共同丢失与外部防截断锚的既有边界。

新增三项临时夹具回归。修复前孤立收据用例实际失败；修复后最终版本日志专项 65 项、cleanup 111 项、相关 Rust 167 项加 3 项 UID 1001 / CapEff=0 权限回归（合计 170）通过；十轮 16 线程共 650 项日志专项通过。严格 cleanup Clippy、Rustfmt、Git Diff 及 Entitlement 检查通过；新提交需重新完成完整三平台专项与原生 CI，不继承旧提交的验收结论。

### B1-c2-b2d：V2 不确定恢复结果独立复核与观察收据（2026-12-09）

保留原 .restore-v1、.restore-next-v2-XX 和 .reconcile-v1 的历史字节及旧接口语义。ReconciliationRequest::new 仍仅处理 V1；ReconciliationRequest::continuation 必须显式指定 1 至 16 范围内、连续历史的最后一项 V2 序号，该项必须是 Uncertain 且整操作当前无缺失或冲突。新请求不能复用任何历史移动、恢复、恢复前复核或当前复核请求 ID。沿用双根重新选择、双租约、独立 confirm_reconciliation、确认前后重复观察所有候选及历史日志复验，不能将原恢复确认、普通复核或位置观察解释为写权限。

新增 operation UUID.reconcile-next-v2-XX 独立私有收据，版本 2，在原严格规范化单帧结构基础上增加 continuation_sequence；V1 序列化省略该字段，兼容原格式。绑定操作 ID、原移动日志完整摘要、终端 V2 恢复日志完整摘要、条目索引、前次复核和新请求身份；终端日志已经通过前序日志摘要形成完整连续历史的校验链。收据只保存原位、原位且隔离父链缺失或隔离位的经授权观察。最大 2048 字节、0600、create-new、文件与目录同步、回读检查；新收据的私有目录祖先及文件句柄计入现有 512 历史句柄预算。该观察只在两份租约释放及历史复验后写入，不改变任何历史日志。DurableReconciliationReceipt::inspect_continuation 按原移动日志、全部恢复日志、指定观察收据的顺序锁定，校验严格帧、版本、序号、历史摘要、条目和请求绑定；inspect_existing 仍只读取 V1 观察收据。

恢复历史复验检查有效的 16 个 V2 观察收据槽位。仅允许末尾 Uncertain 的 V2 对应观察名称存在；其他孤立、错位、与成功历史不兼容或恢复在途期间出现的名称失败关闭。V1 与 V2 观察互斥，每操作至多一份观察收据。允许普通只读核对观察兼容名称存在的历史，不自动信任收据内容；独立收据读取才校验实际内容。拒绝已有收据（即使空、损坏或链接），不覆盖、不修复、不删除。观察结果始终不改变 RestoreState::Uncertain 或 RecoveryCoordination::NeedsReconciliation，不能批准自动或人工重试、后续 V2 尝试或任何生产操作。

Linux 新增七项回归：三种位置观察、完整历史及原字节保留、错误序号和重复历史身份、拒绝及上下文/端点变化、前缀篡改、有效校验和但错误绑定/版本/序号、截断/超限/别名、孤立收据及确认期间意外出现收据。Linux Rust 1.99.1 日志专项实际 72 项、cleanup 118 项、相关 Rust 174 项加 3 项 UID 1001 / CapEff=0 独立权限回归（合计 177）通过；3 个内部忽略子进程入口由父测试实际调用。十轮 16 线程日志专项累计 720 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 及 Git Diff 检查通过；Cargo.lock、桌面、打包及 CI 配置不变。原生 CI 待验收。所有实际文件移动或删除仅发生于测试自建夹具。本增量未实现跨操作目录发现、总配额、回收、历史外部防截断锚、恶意同 UID 防篡改、物理掉电证明、可信 IPC 或生产写授权。

### B1-c2-b3a：跨操作私有收据发现与全局预留额度（2026-12-09）

[PR #40](https://github.com/bruceblink/Volsift/pull/40) 已合并，专项 CI 48235067891 与原生 CI 48235067869 六项成功。下一增量仅处理现有专用私有 journal 目录；不混用旧执行器 FileReceiptStore、源/隔离树、其他持久化目录或用户任意目录。

JournalStoreInventory::inspect_existing 提供只读、有界的元数据清单，返回排序后的 JournalStoreEntry（operation_id、JournalStoreReceiptKind、logical_bytes）、不同操作数量、观测逻辑长度、预留额度、命名空间一致性与配额状态。目录必须是当前 UID 所有的 0700 专用目录；通过原有无链接祖先句柄固定目录，使用句柄相对非递归枚举、statat no-follow 与只读非阻塞打开验证单个普通文件，要求 0600、当前 UID、nlink=1、相同设备及挂载证据和 inode 身份一致。只接受规范小写带连字符且非 nil UUID，以及 .journal-v1、.restore-v1、.restore-next-v2-01 至 -16、.reconcile-v1、.reconcile-next-v2-01 至 -16。最多检查 1024 个直接条目，逐项检查取消；未知、非规范、符号或硬链接、特殊文件、不安全模式/所有权、过大单文件及目录变更失败关闭。目录不递归，至多保留一个临时文件描述符；不读取日志 payload，不解释历史状态，不取得源/隔离权限。观测长度非原子内容快照；合法名称及元数据不能证明日志内容、历史对象或恢复成功。空日志仍占用额度；孤立、间断、错位观察槽位或累计恢复长度超 16 MiB 的已识别命名空间以不一致报告，拒绝新创建；既有逐操作只读验证仍可独立运行。

全局配额为每专用私有目录 1 GiB 的逻辑预留上限。每个不同操作 UUID 固定预留 25,167,872 字节（8 MiB 原移动日志 + 16 MiB 全部恢复日志 + 2048 字节单个独立观察收据），当前可接纳至多 42 个操作，共 1,057,050,624 字节预留。保守固定预算不随实际已写长度、成功、停止、Uncertain 或零长度变化；不把观察收据作为清理或重试授权。新操作必须在统一准入中预留完整生命周期的容量，已接纳操作在额度满时仍能创建其合法后续恢复/观察收据，不挤占其他操作预算。保留现有每文件和恢复历史累计长度限制、V1/V2 锁顺序、create-new、同步和不确定结果阻断。对于发现到的已超全局额度的历史存储，不允许新创建任何文件，但保留有界发现及既有单操作检查。此限制是逻辑字节包络，不代表提前实际分配磁盘块、预留可用空间或防止磁盘耗尽；不同独立目录不共享该额度。

所有新日志和观察收据经共同 create_file_sink 入口，在独立固定目录描述符上获取非阻塞排他 flock；持有锁完成有界枚举、结构和配额校验、取消复验及 O_EXCL 创建与新文件锁定。目录锁不跨外部授权回调、历史文件锁等待或后续日志追加；已有操作锁可先于短暂目录锁获取，目录扫描不尝试锁定已有日志，以免锁序反转。目录竞争返回 Unavailable，不自动重试；历史不完整的创建仍保留占额。锁协议仅约束遵守本契约的进程，不能抵御恶意同 UID 写入者、全部历史共同丢失或最后检查后的竞态。配额耗尽不覆盖、截断、删除或自动回收收据。

Linux Rust 1.99.1 新增八项临时夹具回归：空目录、稳定排序和在途写入器元数据发现；孤立/间断/累计长度；不安全名称与对象；满额、遗留超额及在途追加；两个并发创建竞争最后一个槽位；取消与独立目录锁；1024 个发现条目边界；满额时已接纳操作真实 V1/V2 与观察收据创建。日志专项 80 项、cleanup 126 项、相关 Rust 182 项加 UID 1001 / CapEff=0 非特权回归 3 项（合计 185）通过；十轮 16 线程专项共 800 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过；Cargo.lock、桌面、打包及 CI 未变更。三平台原生 CI 待验收。本增量不执行生产移动/恢复、保留期回收、删除或扩展真实写授权；下一步设计保留/回收及历史防丢失契约，避免仅因日志被删除而重新接纳旧尝试。

### B1-c2-b3b-a：独立保留封印与历史防丢失准入（2026-12-09）

[PR #41](https://github.com/bruceblink/Volsift/pull/41) 已合并至 6a62cfc9aaa6c1334061f58ea89f5e02f1f21790，专项 CI 48241337332 与原生 CI 48241337301 六项通过；macOS 118 项专项（含目录锁和最后配额槽位竞争），Linux cleanup 126 项通过。保留封印作为独立的归档与回收前置契约，不代替归档副本、回收准入或实际删除。

RetentionRequest::new 要求新的会话/请求身份和无冲突的先前双根复核；CleanupSession::seal_retention 在原移动日志及完整恢复历史锁内拒绝未完成、Interrupted、NeedsReconciliation 或非明确终态日志。原日志必须为 Completed 或 Stopped；每个历史 Moved 条目必须有对应、唯一且记录 Restored 的恢复历史，当前复核必须 ObservedRestored。Pending/NotMoved 必须无恢复尝试且当前 ObservedAtSource。拒绝尚在隔离位、未确定、停止恢复、缺失和冲突，既有观察收据不能令未确定状态变成可封印。拒绝重用原移动、恢复、恢复前复核或当前复核请求身份。新请求重新选择双根并持有两租约，通过 RetentionAccessBackend::confirm_retention 单独确认；不复用普通复核、恢复或不确定结果观察批准。复验所有候选、历史日志及上下文，释放双租约后再次复验，仅写私有日志目录。

封印使用 operation UUID.retain-v1 固定规范名称，版本 1 严格 compact JSON 单帧（SHA-256、空格、JSON、换行），最大 4096 字节，记录操作 ID、原移动日志完整 SHA-256、依次对应 V1/V2 恢复日志的条目索引和完整 SHA-256、原条目数、前次复核及独立新会话/请求身份。复用 0700 目录、0600 文件、create-new、目录与文件锁、文件和目录同步及回读，新增句柄计入历史预算。封印创建后普通日志/恢复入口失败关闭，不允许重复确认创建、任何恢复尝试或日志追加。即使空、损坏或链接的同名封印也阻断普通路径；并发合法写入者由原移动日志锁排斥，意外插入封印在已有检查及追加前后被拒绝。DurableRetentionSeal::inspect_existing 为专门只读验证入口，按原移动、全部恢复及封印顺序锁定，验证全量历史字节绑定、格式、终态、序号关系、身份和收据；不重新选择源/隔离目录，结果是历史证据而非当前路径状态。封印不能证明历史 inode 未复用或内容未变化，不能作为任何删除许可。

JournalStoreInventory 识别 RetentionSeal，封印与 V1/V2 不确定观察互斥。此前每操作逻辑预留 25,167,872 字节，增加 4096 字节后为 25,171,968 字节；全局 1 GiB 与最多 42 操作保持不变。封印不释放任何预留，满额时仍允许已接纳操作生成其封印。若历史尾部丢失或被修改，专用检查拒绝；若原移动/恢复文件全部丢失而封印仍在，则该 UUID 仍占预留、命名空间报告不一致，统一创建入口拒绝重用。不声称能发现封印与历史共同丢失、恶意同 UID 篡改或外部防回滚。目录级 quota 锁不等待已有历史锁；所有实际移动和删除仅在测试自建夹具发生。

Linux Rust 1.99.1 新增 8 项回归：停止未移动和完整多候选恢复封印、不释放额度、拒绝未完成/未恢复/不确定状态、拒绝/取消/上下文与端点变化、重复历史身份与前缀篡改、有效历史尾部丢失/变更及孤立封印、损坏/错误绑定/超限/链接封印、确认与在途日志意外封印及满额封印。日志专项 88 项、cleanup 134 项、相关 Rust 190 项加 UID 1001/CapEff=0 独立权限回归 3 项（合计 193）通过；三个内部忽略入口由父测试调用，十轮 16 线程专项累计 880 次通过。修复新增模块未使用导入后严格 cleanup Clippy、Rustfmt、Entitlement 及 Git Diff 检查通过；Cargo.lock、桌面、打包和 CI 配置未改变。原生 CI 待验收。

本增量不实现真正归档复制、保留期限、归档存储总额、释放活动配额、回收历史或生产文件写入。后续必须设计独立耐久归档与防重放身份保留、跨崩溃回收事务、可信外部锚及安全故障恢复，再评估明确受授权的回收。不得仅因时间到期、终态或封印存在删除日志。

### B1-c2-b3b-b：独立耐久归档包与完整历史回读（2026-12-09）

[PR #42](https://github.com/bruceblink/Volsift/pull/42) 已合并至 0d2a930e5ba2a2e635c11427e68fdb547cbbc396，专项 CI 48244509948 与原生 CI 48244509924 六项通过；macOS 126 项专项、Linux cleanup 134 项通过。

DurableJournalArchive::create 是显式的可信内部存储复制契约，不暴露到 IPC、用户目录选择或生产文件执行器。调用方必须独立预置并信任活动日志目录和归档目录，提供已验证的 DurableRetentionSeal；按移动日志、连续 V1/V2 恢复日志、保留封印顺序锁定完整历史，校验原封印、请求身份、全部日志摘要与终态，拒绝任何不确定观察收据。目标必须为独立现存 0700 私有目录，拒绝链接、与活动日志目录的路径/祖先身份重叠、与历史源/隔离根的路径重叠或记录根身份出现在归档祖先链。此为可信私有目录前提，不重新打开用户源/隔离目录或证明历史父链未替换，也不自动获得原生写授权。

固定 UUID.archive-v1 单文件使用以下 V1 二进制格式：ASCII VOLSIFT-ARCHIVE-V1 加 LF（19 字节），16 字节 UUID，4 字节大端无符号部件数，按移动日志、V1/V2 恢复日志、封印的顺序重复 4 字节大端长度与未修改的原始字节，最后 64 字节小写十六进制 SHA-256 覆盖此前所有字节。部件数 2 至 19，移动日志最大 8 MiB，恢复日志各自最大 8 MiB、累计最大 16 MiB，封印最大 4096 字节；整包最大 25,170,099 字节。严格解析所有长度、顺序、版本、UUID、恢复链和封印语义，拒绝多余数据。外层校验和通过不替代内部原有格式和终态验证。归档不解包到文件系统、不根据内部路径打开对象。

独立归档目录全局按 1 GiB 逻辑预算为每个包预留整包上限，最多 42 个规范 UUID.archive-v1 名称；空、未完成及损坏但元数据合法的包也占容量。目录级非阻塞独占锁内有界非递归枚举、检查规范名称/所有权/0600/单链接/同挂载及文件身份、目录稳定性、容量、取消，并 O_EXCL 创建新文件；不等待既有文件锁、不覆盖任何同名包。新文件锁持有至复制和读回完成。写入前后核验对象身份，sync 文件和目录，逐字节回读比较、重新完整解析、复验原历史和封印。持久化失败或不确定不返回成功，不自动修补、重试、删除部分包。独立归档容量不是物理磁盘预分配，不是全系统容量限制。

DurableJournalArchive::inspect_existing 接收独立保存的完整归档包 SHA-256（包含尾部校验和），在无活动日志目录的情况下仍能按原始格式独立验证全部历史与封印，不输出删除许可或恢复能力。归档摘要必须由可信外部持久化机制独立保留，本增量仅返回摘要而不实现该机制；调用方从不可信归档自行计算预期摘要并不能防篡改。活动日志、封印、活动配额与旧操作阻断全部保留，不自动搬迁或删除原文件。封印、活动历史、归档及摘要共同丢失仍不能由本增量防御；可信外部锚、物理掉电证据和跨崩溃回收事务仍是后续门槛。

Linux Rust 1.99.1 新增六项临时夹具回归：完整 V1/V2 与封印原始字节、活动目录离线后独立回读；陈旧封印/缺失历史拒绝；目标分离、权限及链接；外层校验和重算仍拒绝损坏内部日志、错误边界和多余字节；取消、锁竞争、部分文件、重复及别名拒绝；满额和独立归档配额不释放活动容量。日志专项 94 项、cleanup 140 项、相关 Rust 196 项加 UID 1001/CapEff=0 独立权限测试 3 项（合计 199）通过；十轮 16 线程专项累计 940 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 配置不变。原生 CI 待验收。本轮归档复制、移动及异常删除仅针对测试自建夹具，不触及实际用户文件或生产存储。

### B1-c2-b3b-c：独立耐久归档索引与索引感知 UUID 防重放准入（2026-12-09）

[PR #43](https://github.com/bruceblink/Volsift/pull/43) 已合并至 2fbb7eeb4300a7e27230364149134537c2b4d1a1，专项 CI 48251115582 与原生 CI 48251115543 六项成功；macOS 132 项专项、Linux cleanup 140 项通过。

DurableArchiveIndex::register 是可信内部存储登记操作，要求已验证的 DurableJournalArchive 和三个独立预置的 0700 私有目录（活动日志、归档、索引）。拒绝目录间路径/祖先身份重叠、与历史用户根的路径或记录根身份重叠、链接与非安全模式。先重新独立检查活动保留封印与期望一致，释放活动历史锁后取得归档文件锁；完整读取并匹配整包摘要/长度、回放所有原始日志、复核封印和历史根分离，归档锁保留至索引 create-new、同步及读回复验完成。活动历史的检查不是跨目录事务；本增量没有历史删除者，也不以登记成功作为回收许可。

索引使用规范 UUID.archive-index-v1 文件名，版本 1 严格 compact JSON 单帧（SHA-256、空格、JSON、LF），字段为 version、operation_id、archive_sha256（包含归档尾部摘要的完整包摘要）、archive_bytes、move_sha256、seal_sha256（精确规范保留封印帧摘要）、seal_session_id、seal_request_id。严格校验 UUID、长度、版本、小写十六进制摘要和规范化字节。仅保存身份与摘要，不复制用户路径、原始日志或授权能力。单条最大 2048 字节，最多 4096 条，独立逻辑预留上限 8 MiB；空或部分记录仍占额，不覆盖、自动修复、删除或释放。复用归档有界目录枚举、规范名称/同挂载/UID/0600/单链接/身份检查、短目录锁、create-new 和文件锁，检查文件与目录同步、回读及归档内容复验。拒绝未知、过大、不安全对象和超过上限的登记。容量不代表物理预分配。

DurableArchiveIndex::inspect_existing 仅验证独立索引记录，不证明归档仍在或有效。verify_archive 锁定索引和归档文件（均非阻塞），使用索引提供的预期完整摘要与长度校验归档、回放所有原始日志、核对完整封印摘要及身份，复验索引和归档原始字节；不打开活动目录或用户根。只有在独立索引存储可信且保持完整时，才能作为归档比对证据；索引自身的 SHA-256 不是认证或外部防回滚锚。

DurableCleanupJournal::create_indexed 是新增的显式索引感知准入路径。调用方必须始终提供配置中同一可信索引目录；固定索引和活动目录、检查与实际预检的源/隔离根分离，在独立索引目录排他锁内检查目标规范 UUID 索引名称不存在，再复用原 create-new 与全局配额契约，返回前再次检查。存在任意同名对象（包括空/损坏记录、悬空符号链接）均拒绝复用 UUID，即使活动历史和归档已经丢失；不把索引的缺失解释为身份从未使用的证明。索引注册与该新建入口在同一目录锁协议下互斥，旧 create API 为兼容保留、不查询索引。生产接入必须固定可信配置并统一使用索引感知准入，禁止绕过，不声称当前全部入口已经强制使用索引。全部索引及历史同时丢失、目录配置替换、恶意同 UID 写入与可信外部防回滚仍待解决。

Linux Rust 1.99.1 新增六项临时夹具回归：完整 V1/V2 归档身份绑定与活动目录离线回读；归档丢失/索引损坏后 UUID 阻断；重算校验和但错误身份/摘要/长度以及归档篡改拒绝；活动封印缺失/陈旧归档/不安全目标拒绝；独立锁竞争/取消/部分记录不覆盖；未知/超限对象与硬链接拒绝。日志专项 100 项、cleanup 146 项、相关 Rust 202 项加 UID 1001/CapEff=0 独立权限测试 3 项（合计 205）通过；十轮 16 线程专项累计 1000 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 配置未变。原生 CI 待验收。索引条数上限为静态保守策略，本轮没有填满 4096 条实际压测。所有历史离线/篡改操作仅发生于测试自建夹具。

本增量不实现可信外部锚、固定生产配置、归档回收事务、保留期限、删除或活动配额释放。完整归档和索引均是后续回收准入的必要证据，不是充分条件。

### B1-c2-b3b-d：固定三目录配置与唯一公开索引感知创建入口（2026-12-09）

[PR #44](https://github.com/bruceblink/Volsift/pull/44) 已合并至 b9ba607de235e0fedb24f27de7e348db36c3325b，专项 CI 48255437003 与原生 CI 48255437106 六项通过，macOS 138 项专项及 Linux cleanup 146 项通过。

本增量替换未接入生产执行器的 Core 创建接口，不迁移历史文件。ConfiguredJournalStore::open(active, archive, index) 仅供可信启动配置调用，要求三个已经存在的当前 UID 所有 0700 私有目录。配置对象持有三个 AbsoluteChain 及全部祖先目录句柄，拒绝目录路径或祖先身份重叠、符号链接、无效模式和缺失目录，不自动创建目录。revalidate 重新打开并比较全部祖先身份/挂载证据与私有目录模式；内部 reopen 返回经过比较的新独立句柄，不把同路径替换对象当作原配置。配置只在其生命周期内固定，不自动持久化跨进程根身份；可信调用方必须在重启后提供同一受信配置。此契约不声称防御能够任意调用可信构造器并切换根的代码、恶意同 UID 写入者或外部防回滚。

DurableCleanupJournal::create(config, operation_id, request, prepared, cancellation) 是唯一公开移动日志创建入口，移除旧路径参数 create 与 create_indexed；不保留可绕过索引的兼容入口。原始 create_in_store 仅为私有实现。检查三个配置目录与预检源/隔离树分离；取得独立索引目录非阻塞排他锁，拒绝已存在的规范 UUID 索引名称（含部分、损坏及链接），复验配置后在固定活动目录创建原 V1 日志，返回前复验配置及索引名称。此处 UUID 阻断仍基于独立索引存活；不存在索引名不证明该 UUID 历史上从未使用。目录锁竞争、权限或身份变化失败关闭；若写入后复验失败，不返回成功、不自动清除可能已经存在的历史。原活动目录配额及已接纳写入器的附加历史契约不变。

DurableJournalArchive::create(config, seal, cancellation) 与 DurableArchiveIndex::register(config, archive, cancellation) 同样不接受逐次指定的活动、归档或索引路径。复验全部三根，重新打开固定目录，保留完整归档/索引锁、历史校验、目录分离、create-new、同步及回读，写入前后再次复验配置。归档及索引根与历史用户源/隔离树不重叠。既有逐操作历史、保留封印及归档/索引只读验证仍可独立读取，既有格式、逻辑容量上限及配额不变。登记仍不是跨目录原子回收事务。配置根身份验证不等于所有历史端点的可信身份或物理掉电耐久性。

Linux Rust 1.99.1 新增六项回归：三根必须存在/互不重叠/私有且非链接；同路径目录替换拒绝；三根权限变化拒绝；归档/索引目录不得进入任一选定用户树；同一配置完成日志创建、归档、索引登记及活动历史丢失后 UUID 阻断（重新打开同一受信配置也拒绝）；固定配置下归档或索引目录替换拒绝。原有全部测试迁移至统一创建入口。日志专项 106 项、cleanup 152 项、相关 Rust 208 项加 UID 1001/CapEff=0 独立权限测试 3 项（合计 211）通过；三个内部忽略入口由父测试实际调用，十轮 16 线程专项累计 1060 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过；Cargo.lock、桌面、打包及 CI 配置不变。原生 CI 待验收。所有测试仅使用自建私有夹具。

下一增量须实现独立持久的可信配置身份/外部防丢失及防回滚契约，再设计跨崩溃回收与配额释放。当前不创建生产可信 IPC、不扩大原生权限、不删除原历史，不触发回收或 Release。

### B1-c2-b3b-e：跨进程持久存储身份绑定与独立期望摘要（2026-12-09）

[PR #45](https://github.com/bruceblink/Volsift/pull/45) 已合并至 6f49083ab1d2d33cde76088cf77d0978436be867，专项 CI 48258465556 与原生 CI 48258465544 六项通过，macOS 144 项专项及 Linux cleanup 152 项通过。

新增 ConfiguredJournalStore::enroll(active, archive, index, anchor) 与 ConfiguredJournalStore::open_bound(active, archive, index, anchor, expected_sha256)。绑定根为第四个独立、已经预置的当前 UID 所有 0700 私有目录，与前三根的路径及祖先对象身份互不重叠。登记只允许可信部署初始化显式执行，不能作为读取失败后的回退。固定名称 store-binding-v1，版本 1，严格 compact JSON 单帧（SHA-256、空格、JSON、LF），最大 2048 字节。字段为 version、platform、uid、active_sha256、archive_sha256、index_sha256、anchor_sha256；每个目录摘要绑定原生路径的 NativePath 与完整有序祖先 device/inode 列表的规范 JSON 字节。平台和角色顺序固定，不在记录中明文存储路径。持久比较不使用 Linux 运行时 mount ID（可能随重启变化），进程内 AbsoluteChain 继续比较完整目录及挂载身份。device/inode 跨系统重启可能变化或重用，本机制是有条件的保守身份比对，不是永久文件系统对象证明。

登记取得绑定目录非阻塞排他锁，以 O_EXCL、NOFOLLOW 和 0600 创建固定记录，校验所有权、单链接、同挂载、对象身份，文件及目录同步并逐字节回读，复验配置。已有记录即拒绝登记，包括损坏、空或链接对象；失败可能保留部分记录，不自动覆盖、修复或删除。enroll 只返回整个规范记录 SHA-256，不返回可用配置。可信调用方须将该摘要独立持久化；本增量没有实现外部认证存储或单调计数器。open_bound 是唯一公开可用配置构造器，旧 open 改为私有，只供内部构造及旧单元测试夹具。调用方必须提供独立的期望摘要，而不能以现有文件自算摘要作为信任根。重新观测四根、生成规范记录、比较独立摘要并只读检查实际记录完全一致，保留绑定目录链和精确记录字节。缺失、损坏、过大、链接、权限变更、身份替换、角色交换或不一致均失败关闭，无自动重新登记。

ConfiguredJournalStore::revalidate 在原三根检查之后复验绑定根及实际记录字节；移动日志创建、归档复制和索引登记复用既有前后配置复验，配置第四根不得与预检选定用户树或历史源/隔离根重叠。既有已接纳日志追加、独立历史只读检查、恢复与封印入口不因此成为原生授权或统一跨进程事务。配额和原有日志/归档/索引格式不变。该设计仅在可信调用方保持原四根及独立摘要、身份可比较、绑定文件和索引存活时提供防止静默重新绑定的证据；不能防御所有历史及外部信任数据共同丢失、同 UID 恶意篡改、调用方选择不同可信配置或索引内容整体回滚。实际 OS 重启、物理掉电、可信外部持久化及单调防回滚检查点仍待验收；禁止根据当前本地记录自动建立新的信任根。

Linux Rust 1.99.1 新增六项回归：登记不可覆盖及独立摘要要求；四根同路径替换与角色交换；记录丢失/损坏/超限/别名；独立私有根、锁竞争和用户树分离；实际独立子进程打开；同一受绑定配置的创建、归档和登记及历史丢失后重放阻断。日志专项 112 项、cleanup 158 项、相关 Rust 214 项加 UID 1001/CapEff=0 独立权限测试 3 项（合计 217）通过；四个内部忽略入口由父测试实际调用，包括新进程重新打开；十轮 16 线程专项累计 1120 次通过。严格 cleanup Clippy、Rustfmt、Entitlement 与 Git Diff 检查通过，Cargo.lock、桌面、打包及 CI 配置未变。原生 CI 待验收。所有写入、移动与异常删除均限于临时测试夹具。

下一步必须接入独立可信摘要保存以及归档索引单调检查点，再建立跨崩溃回收准入与受授权回收事务。本增量不释放活动或归档配额，不回收历史，不扩大真实写授权，不接入生产 IPC。

### 验收方案（整体安全验收仍待执行）

可移植测试使用确定性假授权后端和独占临时目录，覆盖双 scope 获取/释放、拒绝、取消、第二次获取失败、stale、移动、重复请求、世代变化、panic、迟到回调、IPC 断开和收据错误。原生测试只允许合成夹具，禁止使用真实工程、缓存、回收站或用户数据。为避免公共临时目录的固有访问权限干扰负向测试，在用户主目录下创建随机、独占且不位于应用容器的夹具；不要授予其祖先目录。示例仅创建数据，不执行清理：

```bash
FIXTURE="$(mktemp -d "$HOME/diskloom-p4-fixture.XXXXXXXX")"
mkdir -p "$FIXTURE/workspace/project/target" \
  "$FIXTURE/workspace/project/src" \
  "$FIXTURE/quarantine" "$FIXTURE/outside-scope"
printf '[package]\nname = "fixture"\nversion = "0.1.0"\n' \
  > "$FIXTURE/workspace/project/Cargo.toml"
printf 'synthetic artifact\n' \
  > "$FIXTURE/workspace/project/target/artifact.bin"
printf 'protected source\n' \
  > "$FIXTURE/workspace/project/src/main.rs"
printf 'outside scope\n' > "$FIXTURE/outside-scope/sentinel.txt"
printf '%s\n' "$FIXTURE"
```

验收用例及预期（不代表已运行）：

- B1 授权隔离：仅扫描书签拒绝清理；缺少任一写授权拒绝；选择不匹配的源或重叠目标拒绝；取消任一面板释放 scope；无最终确认时无修改；清理进程持有写授权时扫描进程实际写入仍被 OS 拒绝；未授权 outside-scope 对照目录不得被清理进程写入。
- B2 文件安全：双授权后仅移动合成 target；src 和 outside-scope 哨兵内容/身份不变；符号链接（含中间路径）、替换、重叠身份、跨卷和竞争目标拒绝；禁止覆盖及删除回退；恢复重新授权，冲突不覆盖。跨卷用例仅在存在独立可控测试卷时执行，否则明确未验收。
- B3 生命周期：取消、正常错误、Rust unwind、窗口关闭、进程断开后释放租约或确认进程已退出；重复获取/释放至少 100 次；重复和迟到请求不能执行；重启不保留写书签；注入收据写入失败，核对不确定状态，禁止自动重试；重新只读扫描验证真实状态。OS 容器固有权限、重叠授权及其他既有权限不得污染负向样本。
- B4 工程：cargo fmt --all -- --check；cargo check --workspace --locked；cargo clippy --workspace --all-targets --locked -- -D warnings；cargo test --workspace --locked；cargo test -p diskloom-cleanup --locked；macOS cargo check -p diskloom-desktop --features mas-sandbox --locked；新增原生目标编译及 python3 packaging/macos/check-entitlements.py。
- B5 真机：实际签名身份、codesign --verify --strict、codesign -d --entitlements :-、Activity Monitor Sandbox=Yes、真实 OS 拒绝证据；分别核对扫描和清理进程的 Entitlements、原生窗口流程和同一版本收据。仅在合成夹具范围执行移动/恢复及负向探针。交叉编译、静态 Entitlement 校验和 PR 合并不等于真机验收。

## 官方依据

- https://developer.apple.com/documentation/security/accessing-files-from-the-macos-app-sandbox
- https://developer.apple.com/documentation/appkit/nsopenpanel
- https://developer.apple.com/documentation/foundation/nsurl
- https://developer.apple.com/documentation/foundation/nsurl/getfilesystemrepresentation(_:maxlength:)
- https://developer.apple.com/documentation/foundation/nsurl/bookmarkcreationoptions/securityscopeallowonlyreadaccess
- https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.files.user-selected.read-only
- https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.files.user-selected.read-write
- https://developer.apple.com/documentation/xcode/configuring-the-macos-app-sandbox
- https://developer.apple.com/app-store/review/guidelines/


### P4 原生系统回收站增量（2026-12-10，已验收）

首轮默认 macOS 独立分发，单项同卷操作。不同于同卷隔离，回收站最终名称由 Foundation 系统 API 决定；不自行拼接 HOME/.Trash。只允许已存在的标准用户回收站、与源根不重叠且同一挂载边界，无法安全观察时失败关闭。源根再次由真实 picker 选择；冻结报告、候选、规则、元数据和文件身份，独立确认后创建持久 intent，再以短时文件引用 URL 调用原生 trashItemAtURL:resultingItemURL:error:。拒绝普通路径移动、跨卷复制删除、永久删除、自动重试、权限提升、清空回收站和恢复回退。短时文件引用与最终检查减少竞争窗口，但不提供原子身份和路径检查；同 UID 敌对并发改名仍是边界。

独立 `<operation>.trash-v1` 进入已有配置绑定的私有 active 目录，沿用配额、独占文件及逐帧 SHA-256；记录意图和结果，未完成意图或系统调用/观察不确定时不得继续操作。成功必须核对系统返回位置、同卷和同一 inode、原位置缺失及完整候选元数据并 sync；收据仅为历史记录，不是当前权限或恢复凭证。系统回收站收据不得与 quarantine V1/V2 恢复或归档协议混用，应用仅提供只读历史和重新扫描；使用系统回收站恢复。Linux/Windows、mas-sandbox 和 ui-acceptance 不启用原生回收站写入。Apple API 说明：[trashItemAtURL:resultingItemURL:error:](https://developer.apple.com/documentation/foundation/filemanager/trashitem%28at%3Aresultingitemurl%3A%29)。

实际原生验收限定 GitHub 托管 macOS 私有合成夹具；只移动本次测试创建的目录，保留真实返回位置及收据，不访问或删除其他回收站条目。核心和桌面原生验收均已通过。PR #52 已合并，最终 head 411c6bc7dbd16579169e4f102b4e3c7ed41bdec2 的[清理契约 CI](https://github.com/bruceblink/Volsift/actions/runs/48483684611) 与[原生 CI](https://github.com/bruceblink/Volsift/actions/runs/48483684656) 六项成功；[实际系统回收站窗口证据](https://github.com/bruceblink/Volsift/actions/runs/48483684656/artifacts/16371866566) 与原隔离恢复回归均通过。P4 以现行单项同卷范围关闭，不代表支持外置卷、批量系统回收站、应用内回收站恢复或额外耐久研究。
