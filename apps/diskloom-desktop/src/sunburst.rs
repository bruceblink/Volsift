//! Pure, read-only hierarchical sunburst geometry. Angles are clockwise from twelve o'clock.
use std::{cmp::Ordering, f64::consts::TAU};

use diskloom_core::usage::{DiskUsageTree, UsageKind, UsageNodeId};

/// Maximum number of sectors in a single visible layout.
pub const MAX_SECTORS: usize = 512;
const MIN_ARC: f64 = 3.0;
const RADIAL_GAP: f64 = 1.5;

/// Identity of a visible segment; an aggregate is never a filesystem path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectorTarget {
    /// A node of the current report.
    Node(UsageNodeId),
    /// A set of positive-weight direct siblings; members are not sorted until expanded.
    Other {
        /// Their common parent.
        parent: UsageNodeId,
        /// Exact member identities, including members too narrow to draw.
        members: Vec<UsageNodeId>,
    },
}

/// Exact-weight sector, with raw geometry separate from painted gaps.
#[derive(Debug)]
pub struct Sector {
    /// Parent in the immutable tree.
    pub parent: UsageNodeId,
    /// Node or synthetic aggregate identity.
    pub target: SectorTarget,
    /// Measured logical bytes, never an estimate.
    pub bytes: u128,
    /// Zero-based ring index.
    pub level: usize,
    /// Raw start angle from twelve o'clock.
    pub start: f64,
    /// Raw end angle from twelve o'clock.
    pub end: f64,
    /// Raw inner radius.
    pub inner: f64,
    /// Raw outer radius.
    pub outer: f64,
    /// Stable first-level branch color index.
    pub branch: usize,
    /// True for a regular file (neutral color).
    pub is_file: bool,
    /// True if any represented subtree is incomplete.
    pub partial: bool,
    /// Original finding index for real candidate nodes only.
    pub finding_index: Option<usize>,
}

impl Sector {
    /// Actual angular interval used for both painting and hit testing.
    pub fn painted_angles(&self) -> (f64, f64) {
        let span = (self.end - self.start).max(0.0);
        let gap = (span * 0.12)
            .min(0.018)
            .min(1.2 / ((self.inner + self.outer) / 2.0));
        (self.start + gap / 2.0, self.end - gap / 2.0)
    }

    /// Actual radial interval used for both painting and hit testing.
    pub fn painted_radii(&self) -> (f64, f64) {
        let gap = RADIAL_GAP.min((self.outer - self.inner) * 0.25) / 2.0;
        (self.inner + gap, self.outer - gap)
    }
}

/// Hit against a layout; a gap is represented by None.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// Center of the current focused directory.
    Center,
    /// Index in the layout's sector array.
    Sector(usize),
}

/// Geometry for one immutable report and focus at one logical-pixel radius.
#[derive(Debug)]
pub struct SunburstLayout {
    /// Focused directory, not a persisted path identity.
    pub focus: UsageNodeId,
    /// Outer radius in logical pixels.
    pub radius: f64,
    /// Radius of the center.
    pub center_radius: f64,
    /// Number of rings that can be displayed.
    pub layers: usize,
    /// Parent-before-child, breadth-first, stable drawing order.
    pub sectors: Vec<Sector>,
}

impl SunburstLayout {
    /// Test a point relative to the drawing center, y increasing downward.
    /// Ring gaps, angular gaps, and undrawn zero-width sectors never match.
    pub fn hit_test(&self, x: f64, y: f64) -> Option<Hit> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let r = x.hypot(y);
        if r < self.center_radius {
            return Some(Hit::Center);
        }
        if r >= self.radius {
            return None;
        }
        let angle = x.atan2(-y).rem_euclid(TAU);
        self.sectors.iter().enumerate().find_map(|(i, sector)| {
            let (inner, outer) = sector.painted_radii();
            let (start, end) = sector.painted_angles();
            (r >= inner && r < outer && angle >= start && angle < end).then_some(Hit::Sector(i))
        })
    }
}

#[derive(Clone, Copy)]
struct ParentSpan {
    id: UsageNodeId,
    start: f64,
    end: f64,
    branch: usize,
}

/// Display order shared by visible sectors and the on-demand member list.
pub(super) fn rank_nodes(tree: &DiskUsageTree, a: UsageNodeId, b: UsageNodeId) -> Ordering {
    let a = tree.node(a).expect("child");
    let b = tree.node(b).expect("child");
    b.measured_bytes()
        .cmp(&a.measured_bytes())
        .then_with(|| a.name().cmp(b.name()))
}

/// Build a bounded layout from a current tree. Never touches the filesystem.
/// Only positive measured weights occupy angles. Every displayed parent
/// partition conserves exact u128 bytes; depth/budget can omit a whole
/// descendant partition without changing its parent's weight.
pub fn layout(
    tree: &DiskUsageTree,
    focus: UsageNodeId,
    radius: f64,
    sector_budget: usize,
) -> Option<SunburstLayout> {
    let node = tree.node(focus)?;
    if node.kind() != UsageKind::Directory || !radius.is_finite() || radius < 24.0 {
        return None;
    }
    let center_radius = radius * 0.34;
    let layers = (((radius - center_radius) / 24.0).floor() as usize).clamp(3, 6);
    let thickness = (radius - center_radius) / layers as f64;
    let budget = sector_budget.min(MAX_SECTORS);
    let mut result = SunburstLayout {
        focus,
        radius,
        center_radius,
        layers,
        sectors: Vec::with_capacity(budget),
    };
    let mut parents = vec![ParentSpan {
        id: focus,
        start: 0.0,
        end: TAU,
        branch: 0,
    }];
    for level in 0..layers {
        let mut next = Vec::new();
        for (parent_index, parent) in parents.iter().enumerate() {
            let remaining = budget - result.sectors.len();
            if remaining == 0 {
                break;
            }
            // Reserve one slot for every remaining parent where feasible.
            let allotment = remaining
                .saturating_sub(parents.len() - parent_index - 1)
                .max(1);
            let total = tree.node(parent.id)?.measured_bytes();
            if total == 0 {
                continue;
            }
            let inner = center_radius + level as f64 * thickness;
            let outer = if level + 1 == layers {
                radius
            } else {
                inner + thickness
            };
            let span = parent.end - parent.start;
            let mid_radius = (inner + outer) / 2.0;
            // Classify before sorting. Most entries in a wide directory cannot
            // occupy an individual visible arc. Keep their exact IDs and bytes
            // without sorting a list the user may never expand.
            let mut visible = Vec::new();
            let mut members = Vec::new();
            let mut sum = 0_u128;
            for id in tree.children(parent.id) {
                let child = tree.node(id).expect("child");
                let bytes = child.measured_bytes();
                if bytes == 0 {
                    continue;
                }
                sum += bytes;
                if span * (bytes as f64 / total as f64) * mid_radius >= MIN_ARC {
                    visible.push(id);
                } else {
                    members.push(id);
                }
            }
            if sum != total {
                // Never claim a partition for malformed/inconsistent input.
                continue;
            }
            let individual = if members.is_empty() && visible.len() <= allotment {
                visible.len()
            } else {
                visible.len().min(allotment - 1)
            };
            if individual > 0 && individual < visible.len() {
                visible.select_nth_unstable_by(individual, |a, b| rank_nodes(tree, *a, *b));
            }
            members.extend(visible.drain(individual..));
            visible.sort_unstable_by(|a, b| rank_nodes(tree, *a, *b));
            let mut consumed = 0_u128;
            let mut start = parent.start;
            for (i, id) in visible.into_iter().enumerate() {
                let item = tree.node(id).expect("child");
                let bytes = item.measured_bytes();
                consumed += bytes;
                let end = if consumed == total {
                    parent.end
                } else {
                    (parent.start + span * (consumed as f64 / total as f64))
                        .clamp(start, parent.end)
                };
                let branch = if level == 0 { i } else { parent.branch };
                result.sectors.push(Sector {
                    parent: parent.id,
                    target: SectorTarget::Node(id),
                    bytes,
                    level,
                    start,
                    end,
                    inner,
                    outer,
                    branch,
                    is_file: item.kind() == UsageKind::File,
                    partial: !item.completeness().is_complete(),
                    finding_index: item.finding_index(),
                });
                if item.kind() == UsageKind::Directory && end > start {
                    next.push(ParentSpan {
                        id,
                        start,
                        end,
                        branch,
                    });
                }
                start = end;
            }
            if !members.is_empty() {
                let partial = members
                    .iter()
                    .any(|id| !tree.node(*id).expect("child").completeness().is_complete());
                result.sectors.push(Sector {
                    parent: parent.id,
                    target: SectorTarget::Other {
                        parent: parent.id,
                        members,
                    },
                    bytes: total - consumed,
                    level,
                    start,
                    end: parent.end,
                    inner,
                    outer,
                    branch: if level == 0 {
                        individual
                    } else {
                        parent.branch
                    },
                    is_file: false,
                    partial,
                    finding_index: None,
                });
            }
        }
        parents = next;
        if parents.is_empty() || result.sectors.len() == budget {
            break;
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use diskloom_core::usage::{TreeLimits, TreeReason, UsageBuilder};
    use std::{ffi::OsStr, path::Path};

    fn builder(count: usize) -> UsageBuilder {
        UsageBuilder::new(Path::new("/fixture"), count, TreeLimits::default()).unwrap()
    }
    fn file(b: &mut UsageBuilder, parent: UsageNodeId, name: &str, bytes: u64) -> UsageNodeId {
        b.push(parent, OsStr::new(name), UsageKind::File, Some(bytes))
            .unwrap()
    }
    fn directory(b: &mut UsageBuilder, parent: UsageNodeId, name: &str) -> UsageNodeId {
        let id = b
            .push(parent, OsStr::new(name), UsageKind::Directory, None)
            .unwrap();
        b.enumerated(id);
        id
    }
    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-10, "{a} != {b}");
    }
    fn check_partitions(tree: &DiskUsageTree, l: &SunburstLayout) {
        use std::collections::HashMap;
        let mut partitions: HashMap<UsageNodeId, Vec<&Sector>> = HashMap::new();
        for s in &l.sectors {
            assert!(s.bytes > 0 && s.start <= s.end);
            partitions.entry(s.parent).or_default().push(s);
            match &s.target {
                SectorTarget::Node(id) => {
                    let n = tree.node(*id).unwrap();
                    assert_eq!(n.parent(), Some(s.parent));
                    assert_eq!(s.bytes, n.measured_bytes());
                }
                SectorTarget::Other { parent, members } => {
                    assert_eq!(*parent, s.parent);
                    assert!(!members.is_empty());
                    assert_eq!(
                        s.bytes,
                        members
                            .iter()
                            .map(|id| {
                                let n = tree.node(*id).unwrap();
                                assert_eq!(n.parent(), Some(*parent));
                                n.measured_bytes()
                            })
                            .sum::<u128>()
                    );
                }
            }
        }
        for (parent, list) in partitions {
            let (start, end) = if parent == l.focus {
                (0.0, TAU)
            } else {
                let sector = l
                    .sectors
                    .iter()
                    .find(|s| s.target == SectorTarget::Node(parent))
                    .unwrap();
                (sector.start, sector.end)
            };
            assert_eq!(
                list.iter().map(|s| s.bytes).sum::<u128>(),
                tree.node(parent).unwrap().measured_bytes()
            );
            near(list[0].start, start);
            near(list.last().unwrap().end, end);
            for pair in list.windows(2) {
                near(pair[0].end, pair[1].start);
            }
            for s in list {
                near(
                    s.end - s.start,
                    (end - start)
                        * (s.bytes as f64 / tree.node(parent).unwrap().measured_bytes() as f64),
                );
            }
        }
    }
    #[test]
    fn empty_zero_and_unknown_are_not_fake_sectors() {
        let mut b = builder(4);
        let r = b.root_id();
        b.enumerated(r);
        directory(&mut b, r, "empty");
        file(&mut b, r, "zero", 0);
        b.push(r, OsStr::new("unknown"), UsageKind::Unknown, None)
            .unwrap();
        let t = b.finish();
        assert_eq!(t.node(r).unwrap().total_bytes(), None);
        assert!(layout(&t, r, 150.0, 512).unwrap().sectors.is_empty());
        assert!(layout(&t, r, f64::NAN, 512).is_none());
        assert!(layout(&t, r, 10.0, 512).is_none());
    }
    #[test]
    fn hierarchy_order_and_width_conservation() {
        let mut b = builder(10);
        let r = b.root_id();
        b.enumerated(r);
        let z = directory(&mut b, r, "z");
        let a = directory(&mut b, r, "a");
        file(&mut b, z, "z1", 50);
        file(&mut b, a, "x", 40);
        file(&mut b, a, "y", 10);
        b.associate(a, 7);
        b.mark(a, TreeReason::IoError);
        let t = b.finish();
        let l = layout(&t, r, 160.0, 512).unwrap();
        assert_eq!(l.sectors[0].target, SectorTarget::Node(a));
        assert_eq!(l.sectors[1].target, SectorTarget::Node(z));
        assert_eq!(l.sectors[0].finding_index, Some(7));
        assert!(l.sectors[0].partial);
        assert_eq!(l.sectors[2].branch, l.sectors[0].branch);
        near(l.sectors[0].end, TAU / 2.0);
        check_partitions(&t, &l);
        let focused = layout(&t, a, 160.0, 512).unwrap();
        check_partitions(&t, &focused);
        near(focused.sectors[0].end, TAU * 0.8);
    }
    #[test]
    fn budget_and_small_members_are_exact() {
        let mut b = builder(2000);
        let r = b.root_id();
        b.enumerated(r);
        let a = file(&mut b, r, "large", 1_000_000);
        for i in 0..1000 {
            file(&mut b, r, &format!("small-{i:04}"), 1);
        }
        let t = b.finish();
        let l = layout(&t, r, 180.0, 2).unwrap();
        assert_eq!(l.sectors.len(), 2);
        assert_eq!(l.sectors[0].target, SectorTarget::Node(a));
        let SectorTarget::Other { members, .. } = &l.sectors[1].target else {
            panic!("expected other")
        };
        assert_eq!(members.len(), 1000);
        assert_eq!(l.sectors[1].bytes, 1000);
        check_partitions(&t, &l);
        let all = layout(&t, r, 180.0, 1).unwrap();
        assert_eq!(all.sectors.len(), 1);
        check_partitions(&t, &all);
        assert!(layout(&t, r, 180.0, 0).unwrap().sectors.is_empty());
    }
    #[test]
    fn partition_selects_the_ranked_prefix_and_preserves_exact_members() {
        let mut b = builder(200);
        let root = b.root_id();
        b.enumerated(root);
        let mut expected = Vec::new();
        for i in (0..96).rev() {
            let id = file(&mut b, root, &format!("file-{i:03}"), 100 + (i % 7) as u64);
            expected.push(id);
        }
        let zero = file(&mut b, root, "zero", 0);
        let tree = b.finish();
        expected.sort_unstable_by(|a, b| rank_nodes(&tree, *a, *b));
        let result = layout(&tree, root, 300.0, 5).unwrap();
        assert_eq!(result.sectors.len(), 5);
        for (sector, id) in result.sectors[..4].iter().zip(&expected) {
            assert_eq!(sector.target, SectorTarget::Node(*id));
        }
        let SectorTarget::Other { members, .. } = &result.sectors[4].target else {
            panic!("expected aggregate");
        };
        let mut actual = members.clone();
        actual.sort_unstable_by(|a, b| rank_nodes(&tree, *a, *b));
        assert_eq!(actual, expected[4..]);
        assert!(!members.contains(&zero));
        check_partitions(&tree, &result);
    }

    #[test]
    fn hit_test_matches_angular_and_radial_gaps() {
        let mut b = builder(5);
        let r = b.root_id();
        b.enumerated(r);
        file(&mut b, r, "a", 1);
        file(&mut b, r, "b", 1);
        let t = b.finish();
        let l = layout(&t, r, 180.0, 512).unwrap();
        assert_eq!(l.hit_test(0.0, 0.0), Some(Hit::Center));
        assert_eq!(l.hit_test(0.0, -l.radius), None);
        let s = &l.sectors[0];
        let (inner, outer) = s.painted_radii();
        let mid = (inner + outer) / 2.0;
        let (start, end) = s.painted_angles();
        let a = (start + end) / 2.0;
        assert_eq!(
            l.hit_test(mid * a.sin(), -mid * a.cos()),
            Some(Hit::Sector(0))
        );
        assert_eq!(l.hit_test(0.0, -mid), None);
        let r = s.inner + 0.1;
        assert_eq!(l.hit_test(r * a.sin(), -r * a.cos()), None);
    }
    #[test]
    fn wide_weights_extreme_ratio_and_resize() {
        let mut b = builder(10);
        let r = b.root_id();
        b.enumerated(r);
        file(&mut b, r, "huge-a", u64::MAX);
        file(&mut b, r, "huge-b", u64::MAX);
        file(&mut b, r, "tiny", 1);
        let t = b.finish();
        for radius in [60.0, 150.0, 300.0, 700.0] {
            let l = layout(&t, r, radius, 512).unwrap();
            assert!((3..=6).contains(&l.layers));
            check_partitions(&t, &l);
            assert_eq!(
                l.sectors.iter().map(|s| s.bytes).sum::<u128>(),
                u128::from(u64::MAX) * 2 + 1
            );
            assert_eq!(l.sectors.last().unwrap().bytes, 1);
            assert!(l.sectors.last().unwrap().end - l.sectors.last().unwrap().start < 1e-12);
        }
    }
    #[cfg(unix)]
    #[test]
    fn actual_read_only_scan_feeds_exact_layout_and_candidate_marker() {
        use diskloom_core::{ScanEvent, ScanRequest};
        use diskloom_scanner::{ScanControl, scan_with_tree};
        use std::{fs, path::PathBuf};

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let path = std::env::temp_dir().join(format!("diskloom-sunburst-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        let fixture = Fixture(path);
        let root = fixture.0.canonicalize().unwrap();
        fs::create_dir(root.join(".cache")).unwrap();
        fs::write(root.join(".cache/artifact"), [0_u8; 12]).unwrap();
        fs::write(root.join("ordinary"), [0_u8; 36]).unwrap();
        fs::write(root.join("empty"), []).unwrap();
        let mut findings = Vec::new();
        let tree = scan_with_tree(
            &ScanRequest::new(vec![root.clone()]),
            &ScanControl::new(),
            TreeLimits::default(),
            |event| {
                if let ScanEvent::Finding(finding) = event {
                    findings.push(finding);
                }
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(tree.node(tree.root_id()).unwrap().total_bytes(), Some(48));
        let layout = layout(&tree, tree.root_id(), 160.0, MAX_SECTORS).unwrap();
        check_partitions(&tree, &layout);
        assert_eq!(
            layout
                .sectors
                .iter()
                .filter(|s| s.level == 0)
                .map(|s| s.bytes)
                .sum::<u128>(),
            48
        );
        assert_eq!(findings.len(), 1);
        let candidate = layout
            .sectors
            .iter()
            .find(|s| s.finding_index == Some(0))
            .unwrap();
        assert_eq!(candidate.bytes, 12);
        let SectorTarget::Node(id) = candidate.target else {
            panic!("candidate is not an aggregate")
        };
        assert_eq!(tree.path(id).unwrap(), findings[0].path);
        assert_eq!(fs::metadata(root.join("ordinary")).unwrap().len(), 36);
        assert_eq!(
            fs::metadata(root.join(".cache/artifact")).unwrap().len(),
            12
        );
    }

    #[test]
    fn deep_and_large_input_respects_total_sector_budget() {
        let mut b = builder(11000);
        let r = b.root_id();
        b.enumerated(r);
        for i in 0..100 {
            let d = directory(&mut b, r, &format!("d-{i:03}"));
            for j in 0..100 {
                file(&mut b, d, &format!("f-{j:03}"), 1);
            }
        }
        let t = b.finish();
        for budget in [1, 17, 512, 10000] {
            let l = layout(&t, r, 250.0, budget).unwrap();
            assert!(l.sectors.len() <= budget.min(MAX_SECTORS));
            check_partitions(&t, &l);
        }
    }
}
