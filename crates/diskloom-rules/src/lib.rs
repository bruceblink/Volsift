//! Volsift 的纯规则层。
//!
//! 普通规则只接收路径名和同级目录标记。macOS 临时 Cargo 专用规则还核验
//! 有界标记头和进程占用。规则不执行删除。

use std::path::Path;

use diskloom_core::{Confidence, FindingCategory};

/// macOS temporary Cargo cache evidence and checks.
#[cfg(target_os = "macos")]
pub mod cargo_temp;

/// 规则匹配后的说明。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleMatch {
    /// 稳定规则 ID。
    pub rule_id: &'static str,
    /// 结果类别。
    pub category: FindingCategory,
    /// 可信度。
    pub confidence: Confidence,
    /// 用户可读原因。
    pub reason: &'static str,
}

/// 根据目录名和同级标记匹配一个候选目录。
pub fn classify_directory(path: &Path, sibling_names: &[String]) -> Option<RuleMatch> {
    let name = path.file_name()?.to_str()?;
    let has = |marker: &str| sibling_names.iter().any(|item| item == marker);

    match name {
        "node_modules" if has("package.json") => Some(RuleMatch {
            rule_id: "js.node_modules",
            category: FindingCategory::DependencyInstall,
            confidence: Confidence::High,
            reason: "目录包含 package.json 的 JavaScript 项目依赖目录",
        }),
        "target" if has("Cargo.toml") => Some(RuleMatch {
            rule_id: "rust.target",
            category: FindingCategory::GeneratedArtifact,
            confidence: Confidence::High,
            reason: "目录包含 Cargo.toml 的 Rust 项目构建产物",
        }),
        ".gradle" if has("settings.gradle") || has("settings.gradle.kts") => Some(RuleMatch {
            rule_id: "gradle.cache",
            category: FindingCategory::ToolCache,
            confidence: Confidence::Medium,
            reason: "Gradle 项目同级的工具缓存目录",
        }),
        "DerivedData" => Some(RuleMatch {
            rule_id: "xcode.derived_data",
            category: FindingCategory::GeneratedArtifact,
            confidence: Confidence::Medium,
            reason: "Xcode 构建产生的 DerivedData 目录",
        }),
        ".cache" | "Cache" | "Caches" => Some(RuleMatch {
            rule_id: "generic.tool_cache",
            category: FindingCategory::ToolCache,
            confidence: Confidence::Low,
            reason: "常见的工具缓存目录，需结合内容复核",
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_project_marker_for_node_modules() {
        let path = Path::new("/tmp/node_modules");
        assert!(classify_directory(path, &[]).is_none());
        assert_eq!(
            classify_directory(path, &["package.json".to_owned()]).map(|item| item.rule_id),
            Some("js.node_modules")
        );
    }
}
