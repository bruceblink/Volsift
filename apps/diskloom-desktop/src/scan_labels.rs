//! Shared scan completeness labels.
use diskloom_core::{IncompleteReason, ScanCompleteness};

// 将扫描器的完整性结果转换为用户可理解的状态文字。
pub(super) fn completion_status(
    prefix: &str,
    findings: u64,
    completeness: &ScanCompleteness,
) -> String {
    if completeness.is_complete() {
        return format!("{prefix} {findings} 个候选目录");
    }
    let reasons = match completeness {
        ScanCompleteness::Complete => "未知原因".to_owned(),
        ScanCompleteness::Partial { reasons } => reasons
            .iter()
            .map(incomplete_reason_label)
            .collect::<Vec<_>>()
            .join("、"),
    };
    format!("{prefix} {findings} 个候选目录，部分路径跳过：{reasons}")
}

pub(super) fn incomplete_reason_label(reason: &IncompleteReason) -> &'static str {
    match reason {
        IncompleteReason::EntryLimit => "目录项达到上限",
        IncompleteReason::DepthLimit => "目录深度达到上限",
        IncompleteReason::IoError => "路径读取失败",
        IncompleteReason::IdentityUnavailable => "文件身份不可用",
        IncompleteReason::Cancelled => "用户取消",
        IncompleteReason::HiddenDirectoryExcluded => "按设置跳过隐藏目录",
        IncompleteReason::ArtifactPending => "开发产物待统计",
        IncompleteReason::MountBoundary => "已到达挂载边界",
    }
}

/// 统计完整性在所有结果视图中采用相同的文字含义。
pub(super) fn completeness_label(completeness: &ScanCompleteness) -> String {
    match completeness {
        ScanCompleteness::Complete => "范围内统计完整".to_owned(),
        ScanCompleteness::Partial { reasons } => format!(
            "部分统计：{}",
            reasons
                .iter()
                .map(incomplete_reason_label)
                .collect::<Vec<_>>()
                .join("、")
        ),
    }
}
