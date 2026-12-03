# macOS 文件访问授权架构与实现（ADR）

日期：2026-12-03。基线：main f9d801a087adde836d74283a5d5ecebf2697380e。
本文件继承 2026-12-01 分支 design/macos-file-access 的设计，作为当前实现的唯一授权契约。已接入 GPUI Kit 0.11.0；原生签名、实际 App Sandbox 和 App Store 审核尚未验收。

## 适用范围调整（2026-12-03）

本 ADR 的权威范围是 macOS App Sandbox 平台授权机制，而非 App Store 发行。原实现采用的 mas-sandbox 特性名称、持久化命名空间及候选 Entitlement/打包模板保持兼容，不要求将产品上架商店。后文“商店候选”表示使用最小只读 Entitlement 的沙箱构建配置；其发行相关内容仅作为历史或可选参考。Developer ID 签名、公证、商店注册与审核不属于当前主线开发前置条件。真实 macOS 沙箱权限和书签生命周期必须独立验收；尚未取得运行证据时不得声称该平台验收通过。平台无关的正常开发不等待商店发行或原生签名环境。

## 目标与边界

Mac App Store 候选版本通过用户明确选择的目录访问开发工作区和缓存，只读取文件元数据。不要求 Full Disk Access，不删除、移动、写入扫描目标，不提权、不上传、不启动外部扫描进程。允许写入应用私有 Application Support 内的授权记录。扫描器、规则和 CLI 不获得桌面保存的授权；原有普通跨平台版本保留显式目录选择，不视为商店沙箱版本。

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

- Native NSFileManager 获取用户 Application Support URL；固定子目录 com.diskloom.app.mas.authorization-v1，与未来 Developer ID 路径型存储隔离，不拼接 HOME。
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

商店版候选模板只包含 app-sandbox、files.user-selected.read-only、files.bookmarks.app-scope。禁止读写选择授权、document scope、网络、全文件、temporary exception、get-task-allow 等非必要能力。签名身份、App ID、配置文件和安装来源改变后不保证书签可复用。当前包标识是开发候选标识，不承诺已在 Apple Developer 注册。

Developer ID 空自定义 Entitlement 模板用于后续独立分发设计；该版本的安全授权记录、签名、Hardened Runtime、公证和 Staple 尚未实现或验收。两版本不得共享授权记录，也不得给默认普通路径扫描构建使用 MAS 模板。

## 验收门槛

- A1（实现）：显式原生选择、取消不变更、禁止普通路径回退；macOS 签名窗口交互待验证。
- A2（可移植核心）：确定性假后端、实际临时目录扫描和私有文件存储。覆盖 start/stop、stale 持久化、失败关闭、移动、损坏数据、世代、未启动 guard、panic、取消及撤销竞争。具体实际测试结果见阶段 QA 报告。
- A3（待签名真机）：真实 NSOpenPanel、授权目录可读、未授权外部目录不可读、只读授权不能写入；取消不授予权限、扫描结束后 scope 释放；重复获取/释放至少 100 次。避免静态、重叠授权误判。
- A4（待签名真机）：重启手动恢复、移动/重授权、stale、卷离线、权限拒绝、书签损坏及签名身份变化。无普通路径回退。
- A5（待签名真机）：扫描中移除、等待释放、重启不恢复已持久删除记录、持久化错误及恢复、窗口关闭。无迟到事件污染。
- A6（待签名真机）：plutil -lint、codesign --verify --strict、实际 entitlements 与 provisioning profile、Activity Monitor Sandbox=Yes、真实 sandbox denial。独立版另验 Developer ID、Hardened Runtime、notarytool、stapler 与 Gatekeeper。分别在支持的 macOS/架构上测试。
- A7：workspace fmt/check/clippy/test、扫描器回归、Apple 目标编译检查、候选打包检查。交叉编译不是原生执行，Entitlement 静态校验不是 App Store 验收。

## 官方依据

- https://developer.apple.com/documentation/security/accessing-files-from-the-macos-app-sandbox
- https://developer.apple.com/documentation/appkit/nsopenpanel
- https://developer.apple.com/documentation/foundation/nsurl
- https://developer.apple.com/documentation/foundation/nsurl/getfilesystemrepresentation(_:maxlength:)
- https://developer.apple.com/documentation/foundation/nsurl/bookmarkcreationoptions/securityscopeallowonlyreadaccess
- https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.files.user-selected.read-only
- https://developer.apple.com/app-store/review/guidelines/
