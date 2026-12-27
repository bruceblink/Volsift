//! Revalidate temporary Cargo caches using pinned filesystem objects.
//! The cache tag is checked by the shared rule code. A tag alone never
//! authorizes a move. The existing inventory and confirmation still apply.

use super::{
    AbsoluteChain, CancellationToken, CleanupDisposition, EntryObservation, FileType,
    FilesystemError, Finding, Identity, Inventory, PinnedDir, PlanPreflightError, SafetyClass,
    cancelled, observe_entry,
};
use diskloom_rules::cargo_temp::{CACHE_NAMES, RULE, check_idle, old_enough};
use rustix::process::geteuid;
use std::{
    ffi::OsStr,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, SystemTime},
};

pub(super) fn check_finding(finding: &Finding) -> Result<(), PlanPreflightError> {
    if finding.rule_id != RULE.rule_id
        || finding.category != RULE.category
        || finding.confidence != RULE.confidence
        || finding.reason != RULE.reason
        || finding.safety_class != SafetyClass::ReviewRequired
        || finding.cleanup_disposition != CleanupDisposition::ReportOnly
    {
        return Err(PlanPreflightError::RuleChanged);
    }
    Ok(())
}

/// Bind the selected Cargo root and the debug parent to the pinned source.
/// Marker observations stay stable when sibling cache directories move.
pub(super) fn evidence(
    parent: &PinnedDir,
    candidate: &Path,
    root: &Identity,
    cancellation: &CancellationToken,
) -> Result<Vec<(&'static str, EntryObservation)>, PlanPreflightError> {
    cancelled(cancellation)?;
    let name = candidate.file_name().and_then(OsStr::to_str);
    let debug_path = candidate.parent().ok_or(PlanPreflightError::RuleChanged)?;
    let root_path = debug_path.parent().ok_or(PlanPreflightError::RuleChanged)?;
    if debug_path.file_name() != Some(OsStr::new("debug"))
        || !name.is_some_and(|name| CACHE_NAMES.contains(&name))
    {
        return Err(PlanPreflightError::RuleChanged);
    }
    check_idle(root_path).map_err(|_| PlanPreflightError::CargoCacheUnavailable)?;
    let chain = AbsoluteChain::open(root_path)?;
    let cargo = chain.root();
    let debug = cargo.open_child(OsStr::new("debug"))?;
    if cargo.identity != *root || debug.identity != parent.identity {
        return Err(PlanPreflightError::ObservationChanged);
    }
    let mut markers = Vec::new();
    for (dir, names) in [
        (cargo, &["CACHEDIR.TAG", ".rustc_info.json"][..]),
        (
            &debug,
            &[".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"][..],
        ),
    ] {
        for &name in names {
            cancelled(cancellation)?;
            if let Some(observed) = observe_entry(dir, OsStr::new(name), root)? {
                if observed.kind != FileType::RegularFile || observed.uid != geteuid().as_raw() {
                    return Err(PlanPreflightError::RuleChanged);
                }
                markers.push((name, observed));
            }
        }
    }
    Ok(markers)
}

pub(super) fn check_directory(dir: &PinnedDir) -> Result<(), PlanPreflightError> {
    let metadata = dir.file.metadata().map_err(FilesystemError::Metadata)?;
    if metadata.uid() != geteuid().as_raw() || !old_enough(&metadata) {
        return Err(PlanPreflightError::ObservationChanged);
    }
    Ok(())
}

pub(super) fn check_entry(
    name: &OsStr,
    observed: &EntryObservation,
) -> Result<(), PlanPreflightError> {
    // Compare the stat timestamp without opening files, including special
    // objects. Reject unknown or future timestamps.
    let modified = u64::try_from(observed.modified.0)
        .ok()
        .zip(u32::try_from(observed.modified.1).ok())
        .filter(|(_, nanos)| *nanos < 1_000_000_000)
        .and_then(|(secs, nanos)| SystemTime::UNIX_EPOCH.checked_add(Duration::new(secs, nanos)));
    if name
        .to_str()
        .is_some_and(|name| name.eq_ignore_ascii_case(".git"))
        || observed.uid != geteuid().as_raw()
        || !modified
            .and_then(|time| SystemTime::now().duration_since(time).ok())
            .is_some_and(|age| age >= Duration::from_secs(24 * 3600))
    {
        return Err(PlanPreflightError::ObservationChanged);
    }
    Ok(())
}

pub(super) fn check_quarantine(inventory: &Inventory) -> Result<(), PlanPreflightError> {
    if inventory
        .entries
        .values()
        .any(|entry| entry.kind == FileType::RegularFile && entry.links != 1)
    {
        return Err(PlanPreflightError::LinkedCargoCache);
    }
    Ok(())
}
