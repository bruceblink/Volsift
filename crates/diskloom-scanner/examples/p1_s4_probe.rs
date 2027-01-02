//! P1-S4 probe: measures the production scanner and pure desktop layout/model.
//! No GUI dependencies, filesystem writes, or privilege changes in this process.

#[allow(
    dead_code,
    reason = "imports production geometry; the probe uses only its measured APIs"
)]
#[path = "../../../apps/diskloom-desktop/src/sunburst.rs"]
mod sunburst;
#[allow(
    dead_code,
    reason = "imports production navigation; the probe uses only its measured APIs"
)]
#[path = "../../../apps/diskloom-desktop/src/usage_browser.rs"]
mod usage_browser;

use diskloom_core::{
    ScanEvent, ScanRequest,
    usage::{DiskUsageTree, TreeLimits},
};
use diskloom_scanner::{ScanControl, scan, scan_with_tree};
use std::{env, hint::black_box, path::PathBuf, time::Instant};
use usage_browser::{HoverSource, Target, UsageBrowser};

fn micros(t: Instant) -> u128 {
    t.elapsed().as_micros()
}
fn peak_kib() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        status
            .lines()
            .find_map(|line| line.strip_prefix("VmHWM:"))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn main() {
    let args: Vec<_> = env::args_os().collect();
    assert_eq!(args.len(), 3, "usage: p1_s4_probe legacy|tree FIXTURE_ROOT");
    let mode = args[1].to_str().expect("mode");
    assert!(matches!(mode, "legacy" | "tree"));
    let root = PathBuf::from(&args[2]);
    // The caller owns the generated fixture. Never mutate it here.
    let request = ScanRequest::new(vec![root]);
    let mut entries = 0;
    let mut findings = 0_u64;
    let mut candidate_bytes = 0_u128;
    let mut complete = false;
    let mut terminal = None;
    let mut warnings = 0_u64;
    let start = Instant::now();
    let mut emit = |event| match event {
        ScanEvent::Finding(f) => {
            candidate_bytes += u128::from(f.bytes);
        }
        ScanEvent::Warning { .. } => warnings += 1,
        ScanEvent::Completed {
            entries: e,
            findings: f,
            completeness,
        } => {
            entries = e;
            findings = f;
            complete = completeness.is_complete();
            terminal = Some(micros(start));
        }
        _ => {}
    };
    let tree = if mode == "legacy" {
        scan(&request, &ScanControl::new(), &mut emit).expect("legacy scan");
        None
    } else {
        scan_with_tree(
            &request,
            &ScanControl::new(),
            TreeLimits::default(),
            &mut emit,
        )
        .expect("tree scan")
    };
    let scan_us = micros(start);
    assert!(terminal.is_some(), "missing completion event");
    let peak = peak_kib().map_or("null".into(), |v| v.to_string());
    println!(
        "scan\t{mode}\t{entries}\t{findings}\t{candidate_bytes}\t{complete}\t{warnings}\t{scan_us}\t{}\t{peak}",
        terminal.unwrap()
    );
    if mode == "tree" {
        measure_tree(tree.expect("tree unavailable"));
    }
}

fn measure_tree(tree: DiskUsageTree) {
    let root = tree.root_id();
    let node = tree.node(root).unwrap();
    println!(
        "tree\t{}\t{}\t{}\t{}",
        tree.node_count(),
        tree.accounted_index_bytes(),
        node.measured_bytes(),
        node.completeness().is_complete()
    );
    // 31 independent full geometry rebuilds on an already resident tree.
    // Separate browser timing includes row/index construction.
    let mut browser = UsageBrowser::default();
    for i in 0..31 {
        let t = Instant::now();
        let geometry =
            black_box(sunburst::layout(&tree, root, 146.0, sunburst::MAX_SECTORS).unwrap());
        let elapsed = micros(t);
        let total: u128 = geometry
            .sectors
            .iter()
            .filter(|s| s.level == 0)
            .map(|s| s.bytes)
            .sum();
        assert_eq!(total, node.measured_bytes());
        assert!(geometry.sectors.len() <= sunburst::MAX_SECTORS);
        println!("layout\t{i}\t{elapsed}\t{}", geometry.sectors.len());
    }
    for i in 0..11 {
        let t = Instant::now();
        browser.sync(i + 1, &tree, 300.0);
        black_box(browser.geometry());
        println!("browser_cold\t{i}\t{}", micros(t));
    }
    let geometry = browser.geometry().unwrap();
    let mut samples = Vec::with_capacity(1000);
    let mut changed = 0;
    for i in 0..1000 {
        // Model hit + hover + row mapping + cached sync, not GPUI presentation latency.
        let theta = (i as f64 * 0.618_033_988_75).fract() * std::f64::consts::TAU;
        let radius = 70.0 + (i % 70) as f64;
        let t = Instant::now();
        browser.sync(11, &tree, 300.0);
        let target = browser.target_at(radius * theta.cos(), radius * theta.sin());
        changed += usize::from(browser.hover(&tree, HoverSource::Chart, target));
        black_box(browser.active_row_page(&tree));
        black_box(browser.page_rows());
        samples.push(t.elapsed().as_nanos());
    }
    assert!(std::rc::Rc::ptr_eq(&geometry, &browser.geometry().unwrap()));
    for (i, ns) in samples.into_iter().enumerate() {
        println!("hot_ns\t{i}\t{ns}");
    }
    println!("hot_changed\t{changed}");
    if browser.group_members(root).is_some() {
        for i in 0..11 {
            let t = Instant::now();
            assert!(browser.activate(&tree, Target::Other(root)));
            black_box(browser.page_rows());
            println!("expand\t{i}\t{}\t{}", micros(t), browser.row_count());
            let t = Instant::now();
            assert!(browser.close_group(&tree));
            println!("collapse\t{i}\t{}", micros(t));
        }
    }
    println!(
        "end_peak_kib\t{}",
        peak_kib().map_or("null".into(), |v| v.to_string())
    );
    // 挂载测试单独启用，不改变普通性能采样或输出格式。
    if std::env::var_os("VOLSIFT_MOUNT_RANKING").is_some() {
        let rank = tree.largest_files(1);
        let largest = rank
            .files
            .first()
            .and_then(|id| tree.node(*id))
            .and_then(|node| node.total_bytes())
            .map_or_else(|| "none".to_owned(), |bytes| bytes.to_string());
        println!(
            "rank\t{largest}\t{}\t{}",
            rank.omitted,
            rank.coverage
                .contains(diskloom_core::usage::TreeReason::MountBoundary)
        );
    }
}
