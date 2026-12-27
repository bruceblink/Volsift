//! Volsift 的领域模型。
//!
//! 本 crate 不访问文件系统，也不依赖 GUI。它定义扫描请求、扫描事件和可解释结果，
//! 供 CLI、扫描器和桌面界面共享。

pub mod cleanup;
pub mod usage;

use std::path::PathBuf;

use serde::Serialize;

/// 扫描请求。路径必须由用户明确选择。
#[derive(Debug, Clone)]
pub struct ScanRequest {
    /// 要检查的目录。
    pub roots: Vec<PathBuf>,
    /// 允许枚举的最大目录深度（根目录为 0，包含候选目录）。
    pub max_depth: usize,
    /// 所有根目录及候选目录共享的目录项处理预算。
    pub max_entries: usize,
    /// Include hidden descendant directories. An explicitly selected root is always scanned.
    pub include_hidden: bool,
}

impl ScanRequest {
    /// 创建带有保守资源上限的请求。
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self {
            roots,
            max_depth: 32,
            max_entries: 200_000,
            include_hidden: true,
        }
    }
}

/// 扫描结果的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingCategory {
    /// 构建生成物，例如 Cargo target。
    GeneratedArtifact,
    /// 依赖安装目录，例如 node_modules。
    DependencyInstall,
    /// 工具缓存，例如包管理器缓存。
    ToolCache,
    /// AI 工具或模型存储目录。
    ModelCache,
}

/// 结果的可信度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// 规则有项目标记支持。
    High,
    /// 规则有部分上下文支持。
    Medium,
    /// 规则只依赖通用目录名，需要人工复核。
    Low,
}

/// 清理安全级别。MVP 只允许展示，不允许执行清理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyClass {
    /// 需要用户在未来的清理界面中复核。
    ReviewRequired,
    /// 用户管理的目录，不能自动处理。
    UserManaged,
}

/// 当前版本对结果的处理方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupDisposition {
    /// 只报告，不执行文件操作。
    ReportOnly,
}

/// 统计无法完整完成的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IncompleteReason {
    /// 全局目录项预算耗尽。
    EntryLimit,
    /// 目录深度受限。
    DepthLimit,
    /// 无法读取目录或目录项。
    IoError,
    /// 无法可靠识别文件身份，按路径计数。
    IdentityUnavailable,
    /// 扫描被取消。
    Cancelled,
    /// Hidden descendant directories were deliberately excluded.
    HiddenDirectoryExcluded,
    /// A recognized artifact directory has not yet been measured.
    ArtifactPending,
    /// An entry belongs to a different filesystem or a nested mount.
    MountBoundary,
}

/// 统计完整性，不代表实际可释放空间。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ScanCompleteness {
    /// 在约定范围内统计完整。
    #[default]
    Complete,
    /// 统计不完整。
    Partial {
        /// 不完整的原因。
        reasons: Vec<IncompleteReason>,
    },
}

impl ScanCompleteness {
    /// 标记不完整的原因。
    pub fn mark(&mut self, reason: IncompleteReason) {
        match self {
            Self::Complete => {
                *self = Self::Partial {
                    reasons: vec![reason],
                }
            }
            Self::Partial { reasons } if !reasons.contains(&reason) => reasons.push(reason),
            Self::Partial { .. } => {}
        }
    }

    /// 是否完整。
    pub fn is_complete(&self) -> bool {
        matches!(self, Self::Complete)
    }
}

/// 一个可解释的只读发现结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// 稳定的规则标识。
    pub rule_id: String,
    /// 绝对路径或用户提供路径的规范化表示。
    pub path: PathBuf,
    /// 结果类别。
    pub category: FindingCategory,
    /// 普通文件逻辑字节数（候选目录内按文件身份去重），不是实际占用或可释放空间。
    pub bytes: u64,
    /// 成功检查的非链接目录项数量。
    pub item_count: u64,
    /// 本发现项统计完整性。
    pub completeness: ScanCompleteness,
    /// 规则匹配可信度。
    pub confidence: Confidence,
    /// 面向用户的原因说明。
    pub reason: String,
    /// 安全级别。
    pub safety_class: SafetyClass,
    /// 处理方式。
    pub cleanup_disposition: CleanupDisposition,
}

impl Finding {
    /// Whether this finding explicitly awaits artifact measurement.
    pub fn artifact_pending(&self) -> bool {
        matches!(&self.completeness, ScanCompleteness::Partial { reasons }
            if reasons.contains(&IncompleteReason::ArtifactPending))
    }
}

/// 扫描过程中的可审计事件。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScanEvent {
    /// 扫描开始。
    Started {
        /// 本次开始扫描的根目录。
        root: PathBuf,
    },
    /// 扫描过程中的有界进度更新。
    Progress {
        /// 当前已检查的目录项数量。
        entries: u64,
        /// 当前已发现的候选目录数量。
        findings: u64,
    },
    /// 发现一个候选目录。
    Finding(Finding),
    /// 无法读取某个路径，但扫描仍可继续。
    Warning {
        /// 发生问题的路径。
        path: PathBuf,
        /// 不包含敏感内容的错误说明。
        message: String,
    },
    /// 扫描结束（可能不完整）。
    Completed {
        /// 已检查的目录项数量。
        entries: u64,
        /// 已发现的候选目录数量。
        findings: u64,
        /// 整次扫描的统计完整性。
        completeness: ScanCompleteness,
    },
    /// 扫描被取消。
    Cancelled {
        /// 取消前已检查的目录项数量。
        entries: u64,
        /// 取消前已发现的候选目录数量。
        findings: u64,
        /// 整次扫描的统计完整性。
        completeness: ScanCompleteness,
    },
}
