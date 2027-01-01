//! Session-only artifact measurements. Historical values never authorize writes.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use diskloom_core::Finding;
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use diskloom_core::{IncompleteReason, ScanCompleteness};
use diskloom_scanner::ArtifactScan;

use super::{DiskloomApp, FrozenLimits, ScanTerminal, format_bytes, wall_label};

pub(super) struct ArtifactSession {
    purpose: ArtifactScan,
    scope: Option<(PathBuf, FrozenLimits)>,
    values: HashMap<PathBuf, (u64, SystemTime)>,
    completed_at: Option<SystemTime>,
}

impl Default for ArtifactSession {
    fn default() -> Self {
        Self {
            purpose: ArtifactScan::All,
            scope: None,
            values: HashMap::new(),
            completed_at: None,
        }
    }
}

impl ArtifactSession {
    pub(super) fn reset_report(&mut self) {
        self.purpose = ArtifactScan::All;
        self.completed_at = None;
    }

    pub(super) fn invalidate(&mut self) {
        self.scope = None;
        self.values.clear();
        self.completed_at = None;
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn begin(&mut self, purpose: ArtifactScan, root: &Path, limits: FrozenLimits) {
        if !self.matches(root, limits) {
            self.invalidate();
        }
        self.scope = Some((root.to_owned(), limits));
        self.purpose = purpose;
    }

    /// The scanner reports the canonical root after resolving the selected path.
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn resolve_root(&mut self, root: &Path, limits: FrozenLimits) {
        self.begin(self.purpose.clone(), root, limits);
    }

    fn matches(&self, root: &Path, limits: FrozenLimits) -> bool {
        self.scope.as_ref().is_some_and(|(saved, saved_limits)| {
            saved.as_os_str() == root.as_os_str() && *saved_limits == limits
        })
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn record(&mut self, findings: &[Finding], at: SystemTime) {
        // Keep prior measurements only for artifacts still present in this report.
        self.values = findings
            .iter()
            .filter(|finding| is_artifact(finding))
            .filter_map(|finding| {
                let value = if finding.completeness.is_complete() {
                    Some((finding.bytes, at))
                } else if finding.artifact_pending() {
                    self.values.get(&finding.path).copied()
                } else {
                    None
                }?;
                Some((finding.path.clone(), value))
            })
            .collect();
        self.completed_at = Some(at);
    }
}

fn is_artifact(finding: &Finding) -> bool {
    matches!(
        finding.rule_id.as_str(),
        "js.node_modules" | "rust.target" | "gradle.cache"
    )
}

impl DiskloomApp {
    pub(super) fn summary_report(&self) -> bool {
        !matches!(self.artifacts.purpose, ArtifactScan::All)
    }

    pub(super) fn is_artifact_finding(&self, index: usize) -> bool {
        self.findings.get(index).is_some_and(is_artifact)
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn artifact_report_token(&self) -> Option<u64> {
        // 修改扫描设置会使旧范围失效，即使之后把设置改回原值。
        if !self.artifact_scope_matches() {
            return None;
        }
        self.usage_snapshot.token()
    }

    pub(super) fn artifact_scan_time_label(&self) -> Option<String> {
        self.artifacts.completed_at.map(wall_label)
    }

    pub(super) fn invalidate_artifact_history(&mut self) {
        self.artifacts.invalidate();
    }

    fn artifact_limits(&self) -> FrozenLimits {
        FrozenLimits {
            max_depth: self.scan_depth,
            max_entries: self.scan_entry_limit,
            include_hidden: self.include_hidden,
        }
    }

    fn artifact_scope_matches(&self) -> bool {
        self.root_path
            .as_deref()
            .is_some_and(|root| self.artifacts.matches(root, self.artifact_limits()))
    }

    pub(super) fn artifact_measurement_allowed(&self) -> bool {
        self.summary_report()
            && !self.scanning
            && !self.scan_failed
            && self.scan_terminal == Some(ScanTerminal::Completed)
            && !self.cleanup_execution.running
            && !self.cleanup_execution.rescan_required
            && self.can_start_scan()
            && self.artifact_scope_matches()
    }

    pub(super) fn previous_artifact_size(&self, index: usize) -> Option<String> {
        if !self.artifact_measurement_allowed() || self.cleanup_execution.operation_id.is_some() {
            return None;
        }
        let finding = self.findings.get(index)?;
        if !is_artifact(finding) || !finding.artifact_pending() {
            return None;
        }
        let (bytes, at) = self.artifacts.values.get(&finding.path)?;
        Some(format!(
            "{} · 本会话目录统计 · {} · 待核验",
            format_bytes(*bytes),
            wall_label(*at)
        ))
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn complete_artifact_report(&mut self) {
        self.complete_artifact_report_at(SystemTime::now());
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn complete_artifact_report_at(&mut self, at: SystemTime) {
        let acceptable = self
            .scan_completeness
            .as_ref()
            .is_some_and(|state| match state {
                ScanCompleteness::Complete => true,
                ScanCompleteness::Partial { reasons } if self.summary_report() => reasons
                    .iter()
                    .all(|reason| *reason == IncompleteReason::ArtifactPending),
                _ => false,
            });
        if self.scan_terminal != Some(ScanTerminal::Completed) || !self.artifact_scope_matches() {
            self.invalidate_artifact_history();
            return;
        }
        if !acceptable {
            // The current scope can still be scanned again for one artifact.
            // A skipped directory or failed read makes historical totals
            // unsuitable for reuse, even if individual entries look complete.
            self.artifacts.values.clear();
            self.artifacts.completed_at = Some(at);
            return;
        }
        self.artifacts.record(&self.findings, at);
    }
}
