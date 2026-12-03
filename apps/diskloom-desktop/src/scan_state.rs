//! Desktop task phases derived from actual admission, scanner events and
//! worker completion. No inferred filesystem phase or estimated percentage.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanTerminal {
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FrozenLimits {
    pub(super) max_depth: usize,
    pub(super) max_entries: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanPhase {
    AwaitingDirectory,
    ChoosingDirectory,
    Ready,
    Starting,
    Reading,
    Cancelling,
    Draining,
    Completed,
    Partial,
    Cancelled,
    Failed,
}

impl ScanPhase {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::AwaitingDirectory => "等待可用扫描目录",
            Self::ChoosingDirectory => "等待目录选择",
            Self::Ready => "等待手动开始",
            Self::Starting => "正在准备扫描",
            Self::Reading => "正在读取与统计目录",
            Self::Cancelling => "正在取消",
            Self::Draining => "正在等待任务退出",
            Self::Completed => "扫描完成",
            Self::Partial => "部分完成",
            Self::Cancelled => "扫描已取消",
            Self::Failed => "扫描失败",
        }
    }

    pub(super) fn explanation(self) -> &'static str {
        match self {
            Self::AwaitingDirectory => "请先选择可用目录；沙箱模式需要有效授权。",
            Self::ChoosingDirectory => "取消目录选择会保留先前的扫描报告。",
            Self::Ready => "仅在手动启动后读取所选目录，不自动扫描。",
            Self::Starting => "等待后台任务验证目录与访问权限，尚未收到扫描开始事件。",
            Self::Reading => "正在枚举目录、匹配规则和统计候选。总工作量未知。",
            Self::Cancelling => "已请求停止。阻塞的系统 I/O 可能仍需返回，已收到的结果继续保留。",
            Self::Draining => "已收到扫描器结束事件。等待后台任务退出及访问租约释放。",
            Self::Completed => "任务已退出，报告在约定范围内完整。不代表可安全删除。",
            Self::Partial => "任务已退出，但存在统计限制或读取问题。请检查完整性和警告。",
            Self::Cancelled => "任务已退出，保留本次已收到的结果；只有手动操作才会重新扫描。",
            Self::Failed => {
                "本次任务未正常完成。检查目录、授权和错误说明后，可手动重试或选择其他目录。"
            }
        }
    }

    pub(super) fn is_problem(self) -> bool {
        matches!(
            self,
            Self::Cancelling | Self::Partial | Self::Cancelled | Self::Failed
        )
    }
}
