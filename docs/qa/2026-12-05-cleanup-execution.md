# 2026-12-05 清理执行器工程验收（P4）

本轮恢复 P4 清理执行器，并把执行入口接入清理预览页。执行器要求当前清理计划已经通过独立清单复核，执行前重新检查扫描根目录、候选目录边界、目录类型、文件身份和目标所在文件系统。

执行器使用同卷 `rename` 把目录移动到当前用户的系统回收站目录。每个操作写入原子 JSON 收据，收据保存原生路径、报告索引、实时身份、逐项状态和失败原因。操作支持取消、部分失败和从收据恢复已移动条目。成功移动后，界面要求用户重新扫描当前目录。

本机工程验证结果如下。

- `cargo fmt --all -- --check` 通过。
- `cargo clippy --workspace --all-targets -- -D warnings` 通过。
- `cargo test --workspace` 通过。扫描器有 2 项需要非特权文件系统的测试按仓库现有条件忽略。
- `cargo build --workspace` 通过。
- `cargo check -p diskloom-desktop --features ui-acceptance` 通过。
- `cargo check -p diskloom-desktop --features mas-sandbox` 通过。
- `cargo clippy -p diskloom-desktop --features mas-sandbox --all-targets -- -D warnings` 通过。
- `diskloom-cleanup` 6 项测试通过，覆盖成功移动、收据持久化、恢复、取消、身份变化和授权目标校验。
- `diskloom-desktop` 63 项测试通过。

本轮新增 `packaging/macos/build-debug-app.sh`，生成带 `Info.plist` 的 `target/debug/Diskloom.app`。通过 `open` 启动后，CUA 成功识别 `com.diskloom.app` 窗口，并完成以下真实操作。

- 选择 `/Users/bruceblink/Project/diskloom` 目录。
- 完成真实扫描，得到 1 个 `rust.target` 构建产物候选，扫描检查 44665 项，警告 0 条。
- 进入清理预览，选择 `target` 候选目录。
- 打开冻结清单并确认独立复核，执行按钮显示为可用。

验收没有点击执行按钮。当前候选是工作区 `target` 目录，实际执行会把约 14.6 GiB 数据移动到系统回收站。清理执行器的真实文件移动、收据和恢复由临时目录测试覆盖。`mas-sandbox` 构建继续保留显式 macOS 写授权适配器待实现状态。
