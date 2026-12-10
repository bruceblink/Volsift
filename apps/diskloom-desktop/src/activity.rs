//! Bounded session activity metadata; never a write grant or durable receipt.
use std::time::SystemTime;
use uuid::Uuid;

pub(super) const ACTIVITY_LIMIT: usize = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ActivityFilter {
    #[default]
    All,
    Scan,
    Warning,
    Cleanup,
    Scope,
}
impl ActivityFilter {
    pub(super) const ALL: [Self; 5] = [
        Self::All,
        Self::Scan,
        Self::Warning,
        Self::Cleanup,
        Self::Scope,
    ];
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Scan => "scan",
            Self::Warning => "warning",
            Self::Cleanup => "cleanup",
            Self::Scope => "scope",
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Scan => "扫描",
            Self::Warning => "警告",
            Self::Cleanup => "清理与恢复",
            Self::Scope => "目录与授权",
        }
    }
    pub(super) fn matches(self, entry: &ActivityEntry) -> bool {
        self == Self::All || self == entry.kind.filter()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActivityKind {
    ScopeSelected,
    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    ScopeFailed,
    ScanAdmitted,
    ScanReading,
    ScanCancelRequested,
    ScanCompleted,
    ScanPartial,
    ScanCancelled,
    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    ScanDiscarded,
    ScanFailed,
    Warning,
    ReviewConfirmed,
    ReviewCancelled,
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        not(feature = "mas-sandbox")
    ))]
    CleanupStarted,
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        not(feature = "mas-sandbox")
    ))]
    CleanupConfirmation,
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        not(feature = "mas-sandbox")
    ))]
    CleanupDeclined,
    CleanupCancelRequested,
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        not(feature = "mas-sandbox")
    ))]
    CleanupResult(AuditOutcome, &'static str),
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        not(feature = "mas-sandbox")
    ))]
    CleanupRescan,
}
impl ActivityKind {
    pub(super) fn filter(self) -> ActivityFilter {
        match self {
            Self::ScopeSelected => ActivityFilter::Scope,
            #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
            Self::ScopeFailed => ActivityFilter::Scope,
            Self::Warning => ActivityFilter::Warning,
            #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
            Self::ScanDiscarded => ActivityFilter::Scan,
            Self::ScanAdmitted
            | Self::ScanReading
            | Self::ScanCancelRequested
            | Self::ScanCompleted
            | Self::ScanPartial
            | Self::ScanCancelled
            | Self::ScanFailed => ActivityFilter::Scan,
            _ => ActivityFilter::Cleanup,
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::ScopeSelected => "目录已选择",
            #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
            Self::ScopeFailed => "授权失败",
            Self::ScanAdmitted => "扫描任务已受理",
            Self::ScanReading => "开始读取目录",
            Self::ScanCancelRequested => "请求取消扫描",
            Self::ScanCompleted => "扫描完整结束",
            Self::ScanPartial => "扫描部分结束",
            Self::ScanCancelled => "扫描已取消",
            #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
            Self::ScanDiscarded => "扫描退出，授权移除待处理",
            Self::ScanFailed => "扫描失败",
            Self::Warning => "路径警告",
            Self::ReviewConfirmed => "清单复核确认",
            Self::ReviewCancelled => "清单复核取消",
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            ))]
            Self::CleanupStarted => "清理相关任务已受理",
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            ))]
            Self::CleanupConfirmation => "独立确认已提交",
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            ))]
            Self::CleanupDeclined => "独立确认已拒绝",
            Self::CleanupCancelRequested => "请求取消清理相关任务",
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            ))]
            Self::CleanupResult(outcome, _) => outcome.label(),
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            ))]
            Self::CleanupRescan => "清理后重新扫描",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ActivityEntry {
    pub(super) id: Uuid,
    pub(super) at: SystemTime,
    pub(super) kind: ActivityKind,
    pub(super) message: String,
    pub(super) task: Option<Uuid>,
    pub(super) operation: Option<Uuid>,
}

impl ActivityEntry {
    pub(super) fn title(&self) -> String {
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        if let ActivityKind::CleanupResult(outcome, action) = self.kind {
            return format!("{action} · {}", outcome.label());
        }
        self.kind.label().to_owned()
    }

    pub(super) fn new(
        kind: ActivityKind,
        message: String,
        task: Option<Uuid>,
        operation: Option<Uuid>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            at: SystemTime::now(),
            kind,
            message,
            task,
            operation,
        }
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AuditOutcome {
    Verified,
    Stopped,
    Failed,
    #[default]
    Uncertain,
}
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
impl AuditOutcome {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Verified => "已验证结果",
            Self::Stopped => "已停止",
            Self::Failed => "任务失败",
            Self::Uncertain => "结果未完全验证，须核对收据",
        }
    }
}
