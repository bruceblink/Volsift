//! Diskloom 的领域模型。
//!
//! 本 crate 不访问文件系统，也不依赖 GUI。它定义扫描请求、扫描事件和可解释结果，
//! 供 CLI、扫描器和桌面界面共享。

use std::path::PathBuf;

use serde::Serialize;

/// 扫描请求。路径必须由用户明确选择。
#[derive(Debug, Clone)]
pub struct ScanRequest {
    /// 要检查的目录。
    pub roots: Vec<PathBuf>,
    /// 单次扫描允许的最大目录层级。
    pub max_depth: usize,
    /// 单次扫描允许处理的最大目录项数。
    pub max_entries: usize,
}

impl ScanRequest {
    /// 创建带有保守资源上限的请求。
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self {
            roots,
            max_depth: 32,
            max_entries: 200_000,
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

/// 一个可解释的只读发现结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// 稳定的规则标识。
    pub rule_id: String,
    /// 绝对路径或用户提供路径的规范化表示。
    pub path: PathBuf,
    /// 结果类别。
    pub category: FindingCategory,
    /// 估算的字节数。
    pub bytes: u64,
    /// 目录项数量。
    pub item_count: u64,
    /// 规则匹配可信度。
    pub confidence: Confidence,
    /// 面向用户的原因说明。
    pub reason: String,
    /// 安全级别。
    pub safety_class: SafetyClass,
    /// 处理方式。
    pub cleanup_disposition: CleanupDisposition,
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
    /// 发现一个候选目录。
    Finding(Finding),
    /// 无法读取某个路径，但扫描仍可继续。
    Warning {
        /// 发生问题的路径。
        path: PathBuf,
        /// 不包含敏感内容的错误说明。
        message: String,
    },
    /// 扫描完成。
    Completed {
        /// 已检查的目录项数量。
        entries: u64,
        /// 已发现的候选目录数量。
        findings: u64,
    },
    /// 扫描被取消。
    Cancelled {
        /// 取消前已检查的目录项数量。
        entries: u64,
        /// 取消前已发现的候选目录数量。
        findings: u64,
    },
}
