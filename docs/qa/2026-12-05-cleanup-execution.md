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

本机 macOS 工作区不能通过 CUA 识别直接启动的未打包 GPUI 二进制，因此没有取得真实窗口点击和截图证据。`mas-sandbox` 构建继续保留显式 macOS 写授权适配器待实现状态。当前代码不把工程测试或特性编译结果标记为 macOS 原生清理执行验收。
