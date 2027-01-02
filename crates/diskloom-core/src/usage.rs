//! Read-only, report-local filesystem usage snapshot. No filesystem I/O.
use std::{
    ffi::OsStr,
    mem::size_of,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

/// Hard ceiling for the retained tree index (arena and native string payloads).
pub const MAX_TREE_INDEX_BYTES: usize = 128 * 1024 * 1024;

/// Separate limits for tree capture; never modify the scanner's entry budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeLimits {
    /// Maximum retained nodes including the root.
    pub max_nodes: usize,
    /// Maximum retained index bytes, capped at MAX_TREE_INDEX_BYTES.
    pub max_index_bytes: usize,
}

impl Default for TreeLimits {
    fn default() -> Self {
        Self {
            max_nodes: usize::MAX,
            max_index_bytes: MAX_TREE_INDEX_BYTES,
        }
    }
}

/// Report-local arena index. Never persist or compare IDs across reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UsageNodeId(usize);

impl UsageNodeId {
    /// Dense arena offset, valid only within the snapshot that issued this ID.
    /// Use for report-local indexes, never persistent or cross-report identity.
    pub fn index(self) -> usize {
        self.0
    }
}

/// Weight definition (not allocated or reclaimable bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageMetric {
    /// Regular-file metadata length counted once per observed directory entry.
    LogicalBytesByPath,
}

/// Retained node type; links and special files are outside this metric.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageKind {
    /// Directory; its weight is the sum of retained children.
    Directory,
    /// Ordinary file.
    File,
    /// Entry whose metadata could not be read.
    Unknown,
}

/// Reason for incomplete tree data, independent of candidate completeness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum TreeReason {
    /// Directory was discovered but not enumerated.
    Unvisited = 1,
    /// Scanner entry budget exhausted.
    EntryLimit = 2,
    /// Scanner depth budget exhausted.
    DepthLimit = 4,
    /// Metadata or enumeration failed.
    IoError = 8,
    /// Scan was cancelled.
    Cancelled = 16,
    /// Separate retained-node budget exhausted.
    NodeLimit = 32,
    /// Separate index-byte budget exhausted.
    IndexLimit = 64,
    /// Entry is outside the root's filesystem device.
    MountBoundary = 128,
    /// Hidden descendant directories were deliberately excluded.
    HiddenDirectoryExcluded = 256,
    /// A recognized artifact directory has not yet been measured.
    ArtifactPending = 512,
}

/// Compact set of completeness reasons; no per-node heap allocation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TreeCompleteness(u16);

impl TreeCompleteness {
    /// True only when no part of the retained subtree is known to be missing.
    pub fn is_complete(self) -> bool {
        self.0 == 0
    }

    /// Test a particular reason.
    pub fn contains(self, reason: TreeReason) -> bool {
        self.0 & reason as u16 != 0
    }

    /// Iterate all reasons without heap allocation.
    pub fn reasons(self) -> impl Iterator<Item = TreeReason> {
        [
            TreeReason::Unvisited,
            TreeReason::EntryLimit,
            TreeReason::DepthLimit,
            TreeReason::IoError,
            TreeReason::Cancelled,
            TreeReason::NodeLimit,
            TreeReason::IndexLimit,
            TreeReason::MountBoundary,
            TreeReason::HiddenDirectoryExcluded,
            TreeReason::ArtifactPending,
        ]
        .into_iter()
        .filter(move |reason| self.contains(*reason))
    }
}

/// Immutable node. The root uses an empty name; its path is on the snapshot.
#[derive(Debug)]
pub struct UsageNode {
    parent: Option<UsageNodeId>,
    first_child: Option<UsageNodeId>,
    next_sibling: Option<UsageNodeId>,
    name: Box<OsStr>,
    kind: UsageKind,
    measured_bytes: u128,
    completeness: TreeCompleteness,
    finding_index: Option<usize>,
    artifact_summary: bool,
}

impl UsageNode {
    /// Native basename, without lossy Unicode conversion.
    pub fn name(&self) -> &OsStr {
        &self.name
    }

    /// Parent in this snapshot.
    pub fn parent(&self) -> Option<UsageNodeId> {
        self.parent
    }

    /// Entry type.
    pub fn kind(&self) -> UsageKind {
        self.kind
    }

    /// Sum of actually retained known bytes. Zero alone does not imply known size.
    pub fn measured_bytes(&self) -> u128 {
        self.measured_bytes
    }

    /// Exact total only when the subtree is complete in the metric's scope.
    pub fn total_bytes(&self) -> Option<u128> {
        self.completeness
            .is_complete()
            .then_some(self.measured_bytes)
    }

    /// Completeness including descendants.
    pub fn completeness(&self) -> TreeCompleteness {
        self.completeness
    }

    /// Original finding event index; not an authorization or cleanup target.
    pub fn finding_index(&self) -> Option<usize> {
        self.finding_index
    }

    /// True for a directory represented only by its artifact summary.
    pub fn is_artifact_summary(&self) -> bool {
        self.artifact_summary
    }
}

/// Final immutable snapshot. Ownership is transferred, not cloned per event.
#[derive(Debug)]
pub struct DiskUsageTree {
    root: Box<Path>,
    nodes: Vec<UsageNode>,
    accounted_index_bytes: usize,
    captured_at: SystemTime,
}

impl DiskUsageTree {
    /// The actual scanned root, preserving native path units.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Root index of this snapshot.
    pub fn root_id(&self) -> UsageNodeId {
        UsageNodeId(0)
    }

    /// Weight definition used by all nodes.
    pub fn metric(&self) -> UsageMetric {
        UsageMetric::LogicalBytesByPath
    }

    /// Time at which observation and aggregation finished, not lease release.
    pub fn captured_at(&self) -> SystemTime {
        self.captured_at
    }

    /// Number of retained nodes including root.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Accounted retained allocation payload; not allocator overhead or process RSS.
    pub fn accounted_index_bytes(&self) -> usize {
        self.accounted_index_bytes
    }

    /// Resolve an ID within this report. Caller must bind it to the report version.
    pub fn node(&self, id: UsageNodeId) -> Option<&UsageNode> {
        self.nodes.get(id.0)
    }

    /// Iterate direct children without a separate adjacency allocation.
    pub fn children(&self, id: UsageNodeId) -> impl Iterator<Item = UsageNodeId> + '_ {
        std::iter::successors(self.node(id).and_then(|n| n.first_child), |child| {
            self.node(*child).and_then(|n| n.next_sibling)
        })
    }

    /// Reconstruct a native path on demand; never opens files or grants access.
    pub fn path(&self, id: UsageNodeId) -> Option<PathBuf> {
        let mut components = Vec::new();
        let mut cursor = id;
        loop {
            let node = self.node(cursor)?;
            match node.parent {
                Some(parent) => {
                    components.push(node.name());
                    cursor = parent;
                }
                None => break,
            }
        }
        let mut path = self.root.to_path_buf();
        for component in components.into_iter().rev() {
            path.push(component);
        }
        Some(path)
    }
}

/// Append-only builder for the scanner. Parents always precede children;
/// aggregation is a single reverse pass with no extra traversal stack.
#[doc(hidden)]
pub struct UsageBuilder {
    root: Box<Path>,
    nodes: Vec<UsageNode>,
    accounted: usize,
    byte_limit: usize,
    node_limit: usize,
}

impl UsageBuilder {
    /// Allocate bounded arena, charging its actual capacity and root payload.
    pub fn new(root: &Path, max_entries: usize, limits: TreeLimits) -> Option<Self> {
        let byte_limit = limits.max_index_bytes.min(MAX_TREE_INDEX_BYTES);
        let root_bytes = root.as_os_str().as_encoded_bytes().len();
        let node_limit = limits.max_nodes.min(max_entries.saturating_add(1));
        if node_limit == 0 || byte_limit.checked_sub(root_bytes)? < size_of::<UsageNode>() {
            return None;
        }
        let mut nodes = Vec::new();
        nodes.try_reserve_exact(1).ok()?;
        let accounted = nodes
            .capacity()
            .checked_mul(size_of::<UsageNode>())?
            .checked_add(root_bytes)?;
        if accounted > byte_limit {
            return None;
        }
        nodes.push(UsageNode {
            parent: None,
            first_child: None,
            next_sibling: None,
            name: OsStr::new("").into(),
            kind: UsageKind::Directory,
            measured_bytes: 0,
            completeness: TreeCompleteness(TreeReason::Unvisited as u16),
            finding_index: None,
            artifact_summary: false,
        });
        Some(Self {
            root: root.into(),
            nodes,
            accounted,
            byte_limit,
            node_limit,
        })
    }

    /// Root ID for this builder.
    pub fn root_id(&self) -> UsageNodeId {
        UsageNodeId(0)
    }

    /// Mark an incomplete directory or unknown entry.
    pub fn mark(&mut self, id: UsageNodeId, reason: TreeReason) {
        self.nodes[id.0].completeness.0 |= reason as u16;
    }

    /// Mark a directory as successfully enumerated (other reasons remain).
    pub fn enumerated(&mut self, id: UsageNodeId) {
        self.nodes[id.0].completeness.0 &= !(TreeReason::Unvisited as u16);
    }

    // Grow only when full. Charging the entire permitted arena up front
    // can consume the name budget before even the first file is retained.
    fn reserve_child(&mut self, name_bytes: usize) -> bool {
        let Some(free) = (self.byte_limit - self.accounted).checked_sub(name_bytes) else {
            return false;
        };
        let used = self.nodes.len();
        if used < self.nodes.capacity() {
            return true;
        }
        let slots = free / size_of::<UsageNode>();
        if slots == 0 {
            return false;
        }
        // Geometric growth, leaving half the remaining space for names near the limit.
        let extra = used.min(self.node_limit - used).min((slots / 2).max(1));
        if self.nodes.try_reserve_exact(extra).is_err() {
            return false;
        }
        self.accounted += (self.nodes.capacity() - used) * size_of::<UsageNode>();
        true
    }

    /// Retain one observed child, or mark its parent partial on budget exhaustion.
    pub fn push(
        &mut self,
        parent: UsageNodeId,
        name: &OsStr,
        kind: UsageKind,
        bytes: Option<u64>,
    ) -> Option<UsageNodeId> {
        let mut components = Path::new(name).components();
        if !matches!(components.next(), Some(Component::Normal(part)) if part == name)
            || components.next().is_some()
        {
            self.mark(parent, TreeReason::IoError);
            return None;
        }
        if self.nodes.len() >= self.node_limit {
            self.mark(parent, TreeReason::NodeLimit);
            return None;
        }
        let cost = name.as_encoded_bytes().len();
        if !self.reserve_child(cost) {
            self.mark(parent, TreeReason::IndexLimit);
            return None;
        }
        let id = UsageNodeId(self.nodes.len());
        let reason = match kind {
            UsageKind::Directory => TreeReason::Unvisited as u16,
            UsageKind::Unknown => TreeReason::IoError as u16,
            UsageKind::File if bytes.is_none() => TreeReason::MountBoundary as u16,
            UsageKind::File => 0,
        };
        let next_sibling = self.nodes[parent.0].first_child;
        self.nodes.push(UsageNode {
            parent: Some(parent),
            first_child: None,
            next_sibling,
            name: name.into(),
            kind,
            measured_bytes: if kind == UsageKind::File {
                u128::from(bytes.unwrap_or(0))
            } else {
                0
            },
            completeness: TreeCompleteness(reason),
            finding_index: None,
            artifact_summary: false,
        });
        self.nodes[parent.0].first_child = Some(id);
        self.accounted += cost;
        Some(id)
    }

    /// Associate a real finding index with its retained directory node.
    pub fn associate(&mut self, id: UsageNodeId, finding_index: usize) {
        self.nodes[id.0].finding_index = Some(finding_index);
    }

    /// Replace an unvisited directory with its streamed artifact summary.
    /// The scanner must not retain descendants of this node.
    pub fn artifact_summary(&mut self, id: UsageNodeId, bytes: u128) {
        let node = &mut self.nodes[id.0];
        node.artifact_summary = true;
        node.measured_bytes = bytes;
        node.completeness.0 &= !(TreeReason::Unvisited as u16);
    }

    /// Freeze child sums and propagate all completeness flags to ancestors.
    pub fn finish(mut self) -> DiskUsageTree {
        for index in (1..self.nodes.len()).rev() {
            let child = &self.nodes[index];
            let parent = child.parent.expect("non-root node").0;
            let bytes = child.measured_bytes;
            let reasons = child.completeness.0;
            // At most usize::MAX observed u64 file lengths fit into u128 on
            // all supported 32/64-bit platforms.
            self.nodes[parent].measured_bytes += bytes;
            self.nodes[parent].completeness.0 |= reasons;
        }
        DiskUsageTree {
            root: self.root,
            nodes: self.nodes,
            accounted_index_bytes: self.accounted,
            captured_at: SystemTime::now(),
        }
    }
}

mod ranking;
pub use ranking::{FileRanking, MAX_RANKED_FILES};
