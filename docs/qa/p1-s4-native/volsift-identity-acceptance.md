# Volsift 更名后的原生验收修正（2026-12-09）

## 实际失败证据

[PR #35](https://github.com/bruceblink/Volsift/pull/35) 首轮 [原生 CI 48086311015](https://github.com/bruceblink/Volsift/actions/runs/48086311015) 的 macOS Job 147547636957 在真实 AX 扫描完成状态断言失败。已下载并检查[原始失败附件 16180423679](https://github.com/bruceblink/Volsift/actions/runs/48086311015/artifacts/16180423679)：窗口实际处于前台、AXPress 成功、扫描找到候选；最后树中 overview-cancel-scan 禁用且显示等待任务退出，usage-chart-unavailable 表示等待后台任务退出。合成夹具未修改。实际日志不足以证明 worker 未返回、消费者未收到结束，还是最终状态未发布到 AX 树，故不宣称唯一根因。

同次 macOS 沙箱构建及 38 项桌面测试通过；原生挂载、签名拒绝通过；Windows Job 通过。Linux Job 147547636976 在原有 Ubuntu 镜像依赖下载阶段多次 Ign 后被取消，未进行编译或性能测量。专项 CI 48086311012 三个平台通过，不代表完整更名验收通过。

## 候选修正

- 扫描工作结束时显式关闭事件通道，缓冲事件仍有序读取；消费者仍必须等待 worker 实际退出。保留报告代次、终止事件、失败及授权租约规则。
- 实际任务完成并提交报告后，通过发起任务的窗口句柄刷新真实窗口；macOS AX 已启用时，在当前 effect 周期结束后完成一次真实 frame 构建，复用原生动作修正的 draw/clear 原则，不制造 AX 数据，不重复操作。
- 仅显式验收构建记录 worker_returned、events_drained、state_finalized、frame_refreshed 阶段，供区分任务完成与原生树发布阻塞。保留全部原始 AX 断言与性能门槛，未增加重试、放宽等待或修改系统权限。

## 本地证据和剩余门槛

Rust 1.99.1 格式、Git diff 和最小 Entitlement 检查通过。直接提取此次实际新增 close_scan_events 及其单元测试，使用已锁定构建缓存的 async-channel 库编译运行，1 项测试通过：保留复制 sender 时关闭，缓冲事件仍有序到达且明确 EOF。该证据只覆盖事件通道契约，不等同完整桌面构建或 macOS AX 通过。

完整桌面回归启动后在 rustc 存储 I/O 等待阶段未取得最终结果。本次保留真实限制，必须由最新提交的原生 CI 完成复验后才允许合并。Linux 重新执行完整依赖安装与原生性能测试；不沿用旧版本通过结果。本次不改变真实写权限、清理/恢复接口、历史收据和发布计划。
