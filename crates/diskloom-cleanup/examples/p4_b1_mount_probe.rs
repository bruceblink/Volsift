//! Read-only plan preflight probe for owned mount-boundary fixtures.
//! No write scope, receipt, filesystem mutation or production executor call.

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use diskloom_cleanup::{
        CancellationToken,
        filesystem::{FilesystemError, PlanLimits, PlanPreflightError, PreparedCleanupPlan},
    };
    use diskloom_core::{
        ScanEvent, ScanRequest,
        cleanup::{CleanupDestination, CleanupPlan, CleanupReportState},
    };
    use diskloom_scanner::{ScanControl, scan};
    use serde_json::json;
    use std::{
        io::{self, BufRead, Write},
        path::PathBuf,
    };

    let mut args = std::env::args_os().skip(1);
    let root = PathBuf::from(args.next().ok_or("missing source fixture root")?);
    let quarantine = PathBuf::from(args.next().ok_or("missing quarantine fixture root")?);
    if args.next().is_some() {
        return Err("unexpected probe argument".into());
    }
    #[cfg(target_os = "linux")]
    let cap_eff = {
        let status = std::fs::read_to_string("/proc/self/status")?;
        let value = status
            .lines()
            .find_map(|line| line.strip_prefix("CapEff:"))
            .ok_or("missing effective capability evidence")?
            .trim()
            .to_owned();
        if u64::from_str_radix(&value, 16)? != 0 {
            return Err("probe must have zero effective capabilities".into());
        }
        Some(value)
    };
    #[cfg(target_os = "macos")]
    let cap_eff: Option<String> = None;

    let mut findings = Vec::new();
    let mut complete = false;
    scan(
        &ScanRequest::new(vec![root.clone()]),
        &ScanControl::new(),
        |event| match event {
            ScanEvent::Finding(finding) => findings.push(finding),
            ScanEvent::Completed { completeness, .. } => complete = completeness.is_complete(),
            _ => {}
        },
    )?;
    if !complete || findings.len() != 1 {
        return Err("expected one actual complete candidate".into());
    }
    let plan = CleanupPlan::build(
        Some(&root),
        1,
        CleanupReportState::Complete,
        &findings,
        &[0],
        CleanupDestination::Quarantine,
    )
    .map_err(|_| "fixture plan cannot be reviewed")?;
    let cancellation = CancellationToken::new();
    let prepared = PreparedCleanupPlan::inspect(
        plan.clone(),
        &quarantine,
        PlanLimits::default(),
        &cancellation,
    )?;
    let observed = prepared.observation();
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "{}",
        json!({"stage":"ready","cap_eff":cap_eff,
        "selected":observed.selected_count,"entries":observed.observed_entries,
        "logical_bytes":observed.logical_bytes,"revision":observed.report_revision})
    )?;
    out.flush()?;

    // The parent can attach one test-owned mount while the prepared
    // root/candidate handles and baseline inventory are still alive.
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    if line.trim() != "check" {
        return Err("expected one check command".into());
    }
    fn classify<T>(result: Result<T, PlanPreflightError>) -> serde_json::Value {
        match result {
            Ok(_) => json!({"status":"accepted"}),
            Err(PlanPreflightError::Filesystem(FilesystemError::MountBoundary)) => {
                json!({"status":"mount_boundary"})
            }
            Err(error) => json!({"status":"rejected_other","error":error.to_string()}),
        }
    }
    let existing = classify(prepared.revalidate(&cancellation));
    let fresh = classify(PreparedCleanupPlan::inspect(
        plan,
        &quarantine,
        PlanLimits::default(),
        &cancellation,
    ));
    writeln!(
        out,
        "{}",
        json!({"stage":"checked","revalidate":existing,"fresh":fresh})
    )?;
    out.flush()?;
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("mount fixture probe requires Linux or macOS".into())
}
