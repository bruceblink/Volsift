//! Report-bound directory navigation. All operations use immutable snapshot data.
use std::{collections::HashMap, rc::Rc};

use diskloom_core::{
    Finding,
    usage::{DiskUsageTree, UsageKind, UsageNodeId},
};

use super::sunburst::{Hit, MAX_SECTORS, SectorTarget, SunburstLayout, layout, rank_nodes};

pub(super) const PAGE_SIZE: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Node(UsageNodeId),
    Other(UsageNodeId),
}

impl Target {
    pub(super) fn sector(target: &SectorTarget) -> Self {
        match target {
            SectorTarget::Node(id) => Self::Node(*id),
            SectorTarget::Other { parent, .. } => Self::Other(*parent),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HoverSource {
    Chart,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ViewToken {
    pub(super) version: u64,
    generation: u64,
    focus: UsageNodeId,
}

impl ViewToken {
    /// Scope internal GPUI element identity to the exact view generation.
    /// Position-based public accessibility identifiers remain stable.
    pub(super) fn element_scope(self) -> String {
        format!("usage-browser-{}-{}", self.version, self.generation)
    }
}

pub(super) struct UsageBrowser {
    version: Option<u64>,
    generation: Option<u64>,
    focus: Option<UsageNodeId>,
    extent: f32,
    geometry: Option<Rc<SunburstLayout>>,
    groups: HashMap<UsageNodeId, usize>,
    member_groups: Vec<Option<UsageNodeId>>,
    expanded: Option<UsageNodeId>,
    rows: Vec<Target>,
    row_indices: Vec<Option<usize>>,
    other_row: Option<(UsageNodeId, usize)>,
    page: usize,
    selected: Option<Target>,
    hover: Option<(HoverSource, Target)>,
}

impl Default for UsageBrowser {
    fn default() -> Self {
        Self {
            version: None,
            generation: Some(0),
            focus: None,
            extent: 0.0,
            geometry: None,
            groups: HashMap::new(),
            member_groups: Vec::new(),
            expanded: None,
            rows: Vec::new(),
            row_indices: Vec::new(),
            other_row: None,
            page: 0,
            selected: None,
            hover: None,
        }
    }
}

impl UsageBrowser {
    fn advance(&mut self) {
        self.generation = self.generation.and_then(|g| g.checked_add(1));
        self.hover = None;
    }

    pub(super) fn clear(&mut self) {
        if self.version.is_none() {
            return;
        }
        self.advance();
        self.version = None;
        self.focus = None;
        self.geometry = None;
        self.groups.clear();
        self.member_groups = Vec::new();
        self.expanded = None;
        self.rows = Vec::new();
        self.row_indices = Vec::new();
        self.other_row = None;
        self.page = 0;
        self.selected = None;
    }

    pub(super) fn sync(&mut self, version: u64, tree: &DiskUsageTree, extent: f32) {
        if self.version != Some(version) {
            self.clear();
            self.version = Some(version);
            self.focus = Some(tree.root_id());
            self.advance();
        }
        if self.extent != extent || self.geometry.is_none() {
            self.advance();
            self.extent = extent;
            self.expanded = None;
            self.page = 0;
            self.selected = None;
            self.rebuild(tree);
        }
    }

    fn rebuild(&mut self, tree: &DiskUsageTree) {
        self.geometry = self.focus.and_then(|focus| {
            layout(tree, focus, f64::from(self.extent) / 2.0 - 4.0, MAX_SECTORS).map(Rc::new)
        });
        self.groups.clear();
        self.member_groups.resize(tree.node_count(), None);
        self.member_groups.fill(None);
        if let Some(geometry) = &self.geometry {
            for (index, sector) in geometry.sectors.iter().enumerate() {
                if let SectorTarget::Other { parent, members } = &sector.target {
                    self.groups.insert(*parent, index);
                    for id in members {
                        self.member_groups[id.index()] = Some(*parent);
                    }
                }
            }
        }
        self.rebuild_rows(tree);
    }

    fn rebuild_rows(&mut self, tree: &DiskUsageTree) {
        self.rows = if let Some(parent) = self.expanded {
            self.group_members(parent).map_or_else(Vec::new, |members| {
                // Deferred ordering: preserve the same weight/name ordering
                // when shown, rather than paying the cost on every layout.
                let mut ids = members.to_vec();
                // Cache native comparison keys so a large aggregate does not
                // perform random arena lookups for every sort comparison.
                ids.sort_by_cached_key(|id| {
                    let node = tree.node(*id).expect("member");
                    (std::cmp::Reverse(node.measured_bytes()), node.name())
                });
                ids.into_iter().map(Target::Node).collect()
            })
        } else if let Some(focus) = self.focus {
            let mut children: Vec<_> = tree
                .children(focus)
                .filter(|id| self.member_group(*id) != Some(focus))
                .collect();
            children.sort_unstable_by(|a, b| rank_nodes(tree, *a, *b));
            let mut rows: Vec<_> = children.into_iter().map(Target::Node).collect();
            if self.groups.contains_key(&focus) {
                let position = rows
                    .iter()
                    .position(|row| match row {
                        Target::Node(id) => tree.node(*id).expect("child").measured_bytes() == 0,
                        Target::Other(_) => false,
                    })
                    .unwrap_or(rows.len());
                rows.insert(position, Target::Other(focus));
            }
            rows
        } else {
            Vec::new()
        };
        self.row_indices.resize(tree.node_count(), None);
        self.row_indices.fill(None);
        self.other_row = None;
        for (index, row) in self.rows.iter().copied().enumerate() {
            match row {
                Target::Node(id) => self.row_indices[id.index()] = Some(index),
                Target::Other(parent) => self.other_row = Some((parent, index)),
            }
        }
        self.page = self.page.min(self.page_count() - 1);
    }

    fn member_group(&self, id: UsageNodeId) -> Option<UsageNodeId> {
        self.member_groups.get(id.index()).copied().flatten()
    }

    fn row_index(&self, target: Target) -> Option<usize> {
        match target {
            Target::Node(id) => self.row_indices.get(id.index()).copied().flatten(),
            Target::Other(parent) => self
                .other_row
                .filter(|(id, _)| *id == parent)
                .map(|(_, index)| index),
        }
    }

    pub(super) fn token(&self) -> Option<ViewToken> {
        Some(ViewToken {
            version: self.version?,
            generation: self.generation?,
            focus: self.focus?,
        })
    }
    pub(super) fn matches(&self, token: ViewToken) -> bool {
        self.token() == Some(token)
    }
    pub(super) fn focus(&self) -> Option<UsageNodeId> {
        self.focus
    }
    pub(super) fn extent(&self) -> f32 {
        self.extent
    }
    pub(super) fn geometry(&self) -> Option<Rc<SunburstLayout>> {
        self.geometry.clone()
    }
    pub(super) fn expanded(&self) -> Option<UsageNodeId> {
        self.expanded
    }
    pub(super) fn page(&self) -> usize {
        self.page
    }
    pub(super) fn page_count(&self) -> usize {
        self.rows.len().div_ceil(PAGE_SIZE).max(1)
    }
    pub(super) fn row_count(&self) -> usize {
        self.rows.len()
    }
    pub(super) fn page_rows(&self) -> &[Target] {
        let start = (self.page * PAGE_SIZE).min(self.rows.len());
        &self.rows[start..(start + PAGE_SIZE).min(self.rows.len())]
    }
    pub(super) fn active(&self) -> Option<Target> {
        self.hover
            .map(|(_, target)| target)
            .or(self.selected)
            .or(self.focus.map(Target::Node))
    }
    pub(super) fn selected(&self) -> Option<Target> {
        self.selected
    }
    pub(super) fn group_members(&self, parent: UsageNodeId) -> Option<&[UsageNodeId]> {
        let sector = self
            .geometry
            .as_ref()?
            .sectors
            .get(*self.groups.get(&parent)?)?;
        if let SectorTarget::Other { members, .. } = &sector.target {
            Some(members)
        } else {
            None
        }
    }
    pub(super) fn group_stats(&self, parent: UsageNodeId) -> Option<(u128, bool, usize)> {
        let s = self
            .geometry
            .as_ref()?
            .sectors
            .get(*self.groups.get(&parent)?)?;
        Some((s.bytes, s.partial, self.group_members(parent)?.len()))
    }
    pub(super) fn target_at(&self, x: f64, y: f64) -> Option<Target> {
        let g = self.geometry.as_ref()?;
        match g.hit_test(x, y)? {
            Hit::Center => self.focus.map(Target::Node),
            Hit::Sector(i) => g.sectors.get(i).map(|s| Target::sector(&s.target)),
        }
    }
    pub(super) fn is_center(&self, x: f64, y: f64) -> bool {
        self.geometry
            .as_ref()
            .is_some_and(|g| g.hit_test(x, y) == Some(Hit::Center))
    }

    fn descendant(tree: &DiskUsageTree, mut id: UsageNodeId, ancestor: UsageNodeId) -> bool {
        loop {
            let Some(node) = tree.node(id) else {
                return false;
            };
            if id == ancestor {
                return true;
            }
            let Some(parent) = node.parent() else {
                return false;
            };
            id = parent;
        }
    }

    fn valid_target(&self, tree: &DiskUsageTree, target: Target) -> bool {
        self.focus.is_some_and(|focus| match target {
            Target::Node(id) => Self::descendant(tree, id, focus),
            Target::Other(parent) => {
                Self::descendant(tree, parent, focus) && self.groups.contains_key(&parent)
            }
        })
    }

    pub(super) fn hover(
        &mut self,
        tree: &DiskUsageTree,
        source: HoverSource,
        target: Option<Target>,
    ) -> bool {
        let next = target
            .filter(|target| self.valid_target(tree, *target))
            .map(|target| (source, target));
        if next.is_none() && self.hover.is_some_and(|(old, _)| old != source) {
            return false;
        }
        if self.hover == next {
            return false;
        }
        self.hover = next;
        true
    }

    pub(super) fn leave(&mut self, source: HoverSource, target: Option<Target>) -> bool {
        if self
            .hover
            .is_some_and(|(s, t)| s == source && target.is_none_or(|target| t == target))
        {
            self.hover = None;
            true
        } else {
            false
        }
    }

    fn set_focus(&mut self, tree: &DiskUsageTree, id: UsageNodeId) -> bool {
        if self.focus == Some(id)
            || !tree
                .node(id)
                .is_some_and(|n| n.kind() == UsageKind::Directory)
        {
            return false;
        }
        self.advance();
        self.focus = Some(id);
        self.expanded = None;
        self.page = 0;
        self.selected = None;
        self.rebuild(tree);
        true
    }

    pub(super) fn jump_ancestor(&mut self, tree: &DiskUsageTree, id: UsageNodeId) -> bool {
        self.focus
            .is_some_and(|focus| Self::descendant(tree, focus, id))
            && self.set_focus(tree, id)
    }

    pub(super) fn breadcrumbs(&self, tree: &DiskUsageTree) -> Vec<UsageNodeId> {
        let mut out = Vec::new();
        let mut cursor = self.focus;
        while let Some(id) = cursor {
            out.push(id);
            cursor = tree.node(id).and_then(|n| n.parent());
        }
        out.reverse();
        out
    }

    pub(super) fn close_group(&mut self, tree: &DiskUsageTree) -> bool {
        if self.expanded.take().is_none() {
            return false;
        }
        self.advance();
        self.page = 0;
        self.selected = None;
        self.rebuild_rows(tree);
        true
    }

    pub(super) fn back(&mut self, tree: &DiskUsageTree) -> bool {
        if self.close_group(tree) {
            return true;
        }
        self.parent(tree)
    }

    pub(super) fn parent(&mut self, tree: &DiskUsageTree) -> bool {
        self.focus
            .and_then(|id| tree.node(id)?.parent())
            .is_some_and(|id| self.set_focus(tree, id))
    }

    pub(super) fn activate(&mut self, tree: &DiskUsageTree, target: Target) -> bool {
        if !self.valid_target(tree, target) {
            return false;
        }
        match target {
            Target::Node(id)
                if tree
                    .node(id)
                    .is_some_and(|n| n.kind() == UsageKind::Directory) =>
            {
                self.set_focus(tree, id)
            }
            Target::Node(_) => {
                if let Some(index) = self
                    .row_for(tree, target)
                    .and_then(|row| self.row_index(row))
                {
                    let page = index / PAGE_SIZE;
                    if page != self.page {
                        self.advance();
                        self.page = page;
                    }
                }
                self.hover = None;
                self.selected = Some(target);
                true
            }
            Target::Other(parent) => {
                self.advance();
                self.expanded = Some(parent);
                self.page = 0;
                self.selected = Some(target);
                self.rebuild_rows(tree);
                true
            }
        }
    }

    pub(super) fn set_page(&mut self, page: usize) -> bool {
        let page = page.min(self.page_count() - 1);
        if self.page == page {
            return false;
        }
        self.advance();
        self.page = page;
        self.selected = None;
        true
    }

    // Map a deep hit to the corresponding visible direct branch or group.
    pub(super) fn row_for(&self, tree: &DiskUsageTree, target: Target) -> Option<Target> {
        if self.row_index(target).is_some() {
            return Some(target);
        }
        let mut id = match target {
            Target::Node(id) | Target::Other(id) => id,
        };
        let list_parent = self.expanded.or(self.focus)?;
        while let Some(parent) = tree.node(id)?.parent() {
            if parent == list_parent {
                let direct = Target::Node(id);
                if self.row_index(direct).is_some() {
                    return Some(direct);
                }
                if self.expanded.is_none() && self.member_group(id) == Some(list_parent) {
                    return Some(Target::Other(list_parent));
                }
                return None;
            }
            id = parent;
        }
        None
    }

    pub(super) fn chart_target(&self, target: Target) -> Target {
        match target {
            Target::Node(id) => self.member_group(id).map_or(target, Target::Other),
            other => other,
        }
    }

    pub(super) fn active_row_page(&self, tree: &DiskUsageTree) -> Option<usize> {
        let row = self.row_for(tree, self.active()?)?;
        Some(self.row_index(row)? / PAGE_SIZE)
    }

    pub(super) fn selected_page_row(&self, tree: &DiskUsageTree) -> Option<usize> {
        let row = self.row_for(tree, self.selected?)?;
        let index = self.row_index(row)?;
        (index / PAGE_SIZE == self.page).then_some(index % PAGE_SIZE)
    }

    pub(super) fn move_selection(&mut self, tree: &DiskUsageTree, down: bool) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let current = self
            .selected
            .and_then(|target| self.row_for(tree, target))
            .and_then(|row| self.row_index(row));
        let start = self.page * PAGE_SIZE;
        let index = match current {
            Some(i) if down => (i + 1).min(self.rows.len() - 1),
            Some(i) => i.saturating_sub(1),
            None if down => start,
            None => (start + PAGE_SIZE).min(self.rows.len()) - 1,
        };
        let new_page = index / PAGE_SIZE;
        if self.page != new_page {
            self.advance();
            self.page = new_page;
        }
        self.hover = None;
        self.selected = Some(self.rows[index]);
        true
    }

    /// Candidate linkage validates report-local identity and native path, not display text.
    pub(super) fn candidate_index(
        &self,
        tree: &DiskUsageTree,
        findings: &[Finding],
        target: Target,
    ) -> Option<usize> {
        let Target::Node(id) = target else {
            return None;
        };
        if !self.valid_target(tree, target) {
            return None;
        }
        let node = tree.node(id)?;
        if node.kind() != UsageKind::Directory {
            return None;
        }
        let index = node.finding_index()?;
        let path = tree.path(id)?;
        (findings.get(index)?.path.as_os_str() == path.as_os_str()).then_some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diskloom_core::usage::{TreeLimits, UsageBuilder};
    use std::{ffi::OsStr, path::Path};
    fn fixture() -> (DiskUsageTree, UsageNodeId, UsageNodeId, UsageNodeId) {
        let mut b = UsageBuilder::new(Path::new("/fixture"), 300, TreeLimits::default()).unwrap();
        let root = b.root_id();
        b.enumerated(root);
        let dir = b
            .push(root, OsStr::new("dir"), UsageKind::Directory, None)
            .unwrap();
        b.enumerated(dir);
        b.associate(dir, 0);
        let file = b
            .push(dir, OsStr::new("file"), UsageKind::File, Some(100_000))
            .unwrap();
        let zero = b
            .push(root, OsStr::new("zero"), UsageKind::File, Some(0))
            .unwrap();
        for i in 0..85 {
            b.push(
                root,
                OsStr::new(&format!("tiny-{i:03}")),
                UsageKind::File,
                Some(1),
            )
            .unwrap();
        }
        (b.finish(), dir, file, zero)
    }
    #[test]
    fn navigation_is_report_local_and_preserves_all_rows() {
        let (tree, dir, file, zero) = fixture();
        let root = tree.root_id();
        let mut browser = UsageBrowser::default();
        browser.sync(1, &tree, 300.0);
        let original = browser.token().unwrap();
        assert!(browser.page_rows().contains(&Target::Node(zero)));
        assert!(browser.activate(&tree, Target::Other(root)));
        assert_eq!(browser.row_count(), 85);
        assert_eq!(browser.page_rows().len(), 20);
        assert_eq!(browser.page_count(), 5);
        assert!(!browser.matches(original));
        assert!(browser.set_page(4));
        assert_eq!(browser.page_rows().len(), 5);
        assert!(browser.back(&tree));
        assert!(browser.activate(&tree, Target::Node(dir)));
        assert_eq!(browser.breadcrumbs(&tree), [root, dir]);
        assert!(!browser.activate(&tree, Target::Node(zero)));
        assert!(browser.activate(&tree, Target::Node(file)));
        assert_eq!(browser.focus(), Some(dir));
        assert_eq!(browser.selected(), Some(Target::Node(file)));
        assert!(browser.jump_ancestor(&tree, root));
        assert_eq!(browser.focus(), Some(root));
        let token = browser.token().unwrap();
        browser.sync(2, &tree, 300.0);
        assert!(!browser.matches(token));
        let token = browser.token().unwrap();
        browser.clear();
        browser.sync(2, &tree, 300.0);
        assert!(!browser.matches(token));
    }
    #[test]
    fn keyboard_aggregate_round_trip_stays_in_root_and_resets_selection() {
        let (tree, _, _, _) = fixture();
        let root = tree.root_id();
        let mut browser = UsageBrowser::default();
        browser.sync(1, &tree, 300.0);
        let original_rows = browser.page_rows().to_vec();
        let original_token = browser.token().unwrap();
        for _ in 0..2 {
            for _ in 0..original_rows.len() {
                if browser.selected() == Some(Target::Other(root)) {
                    break;
                }
                assert!(browser.move_selection(&tree, true));
            }
            assert_eq!(browser.selected(), Some(Target::Other(root)));
            let closed_token = browser.token().unwrap();
            assert!(browser.activate(&tree, browser.selected().unwrap()));
            assert!(!browser.matches(closed_token));
            assert_eq!(browser.expanded(), Some(root));
            assert_eq!(browser.breadcrumbs(&tree), [root]);
            assert_eq!(browser.selected(), Some(Target::Other(root)));
            assert_eq!(browser.selected_page_row(&tree), None);
            assert!(browser.move_selection(&tree, true));
            assert_eq!(browser.selected_page_row(&tree), Some(0));
            let expanded_token = browser.token().unwrap();
            assert!(browser.back(&tree));
            assert!(!browser.matches(expanded_token));
            assert_eq!(browser.expanded(), None);
            assert_eq!(browser.breadcrumbs(&tree), [root]);
            assert_eq!(browser.selected(), None);
            assert_eq!(browser.page_rows(), original_rows);
        }
        assert!(!browser.matches(original_token));
        let token = browser.token().unwrap();
        assert!(!browser.back(&tree));
        assert!(browser.matches(token));
    }

    #[test]
    fn nested_keyboard_navigation_clears_selection_and_keeps_current_view() {
        let mut builder =
            UsageBuilder::new(Path::new("/fixture"), 20, TreeLimits::default()).unwrap();
        let root = builder.root_id();
        builder.enumerated(root);
        let project = builder
            .push(root, OsStr::new("project"), UsageKind::Directory, None)
            .unwrap();
        builder.enumerated(project);
        let target = builder
            .push(project, OsStr::new("target"), UsageKind::Directory, None)
            .unwrap();
        builder.enumerated(target);
        builder
            .push(target, OsStr::new("artifact"), UsageKind::File, Some(8192))
            .unwrap();
        let secondary = builder
            .push(project, OsStr::new("secondary"), UsageKind::Directory, None)
            .unwrap();
        builder.enumerated(secondary);
        builder
            .push(
                secondary,
                OsStr::new("artifact"),
                UsageKind::File,
                Some(1024),
            )
            .unwrap();
        let tree = builder.finish();
        let mut browser = UsageBrowser::default();
        browser.sync(1, &tree, 280.0);
        assert_eq!(browser.selected(), None);
        assert!(browser.move_selection(&tree, true));
        assert_eq!(browser.selected(), Some(Target::Node(project)));
        assert!(browser.activate(&tree, browser.selected().unwrap()));
        let project_token = browser.token().unwrap();
        assert_eq!(browser.breadcrumbs(&tree), [root, project]);
        assert_eq!(browser.selected(), None);
        browser.sync(1, &tree, 280.0);
        assert!(browser.matches(project_token));
        assert!(browser.move_selection(&tree, true));
        assert_eq!(browser.selected(), Some(Target::Node(target)));
        assert_eq!(browser.selected_page_row(&tree), Some(0));
        assert!(browser.hover(&tree, HoverSource::List, Some(Target::Node(secondary))));
        assert_eq!(browser.selected(), Some(Target::Node(target)));
        assert!(browser.activate(&tree, browser.selected().unwrap()));
        assert_eq!(browser.breadcrumbs(&tree), [root, project, target]);
        assert_eq!(browser.selected(), None);
        assert!(browser.back(&tree));
        assert_eq!(browser.breadcrumbs(&tree), [root, project]);
        assert_eq!(browser.selected(), None);
        assert!(browser.back(&tree));
        assert_eq!(browser.breadcrumbs(&tree), [root]);
        assert_eq!(browser.selected(), None);
        assert!(!browser.back(&tree));
    }

    #[test]
    fn hover_and_keyboard_are_bounded_and_cross_linked() {
        let (tree, dir, file, _) = fixture();
        let root = tree.root_id();
        let mut browser = UsageBrowser::default();
        browser.sync(7, &tree, 300.0);
        let geometry = browser.geometry().unwrap();
        assert_eq!(
            browser.row_for(&tree, Target::Node(file)),
            Some(Target::Node(dir))
        );
        assert!(browser.hover(&tree, HoverSource::Chart, Some(Target::Node(file))));
        assert!(!browser.hover(&tree, HoverSource::Chart, Some(Target::Node(file))));
        assert!(browser.hover(&tree, HoverSource::List, Some(Target::Node(dir))));
        assert!(!browser.leave(HoverSource::Chart, None));
        assert_eq!(browser.active(), Some(Target::Node(dir)));
        assert!(browser.leave(HoverSource::List, Some(Target::Node(dir))));
        assert!(browser.activate(&tree, Target::Other(root)));
        for _ in 0..21 {
            assert!(browser.move_selection(&tree, true));
        }
        assert_eq!(browser.page(), 1);
        assert_eq!(
            browser.chart_target(browser.selected().unwrap()),
            Target::Other(root)
        );
        browser.sync(7, &tree, 300.0);
        assert!(Rc::ptr_eq(&geometry, &browser.geometry().unwrap()));
        let token = browser.token().unwrap();
        browser.sync(7, &tree, 280.0);
        assert!(!browser.matches(token));
        assert!(browser.expanded().is_none());
    }
    #[test]
    fn arrow_selection_crosses_full_and_partial_pages_without_stale_row_indices() {
        let (tree, _, _, _) = fixture();
        let root = tree.root_id();
        let mut browser = UsageBrowser::default();
        browser.sync(1, &tree, 300.0);
        assert!(browser.activate(&tree, Target::Other(root)));
        let count = browser.row_count();
        assert_eq!(count, 85);
        let mut selected = Vec::new();
        for i in 0..count {
            let prior = browser.token().unwrap();
            assert!(browser.move_selection(&tree, true));
            assert_eq!(browser.page(), i / PAGE_SIZE);
            assert_eq!(browser.selected_page_row(&tree), Some(i % PAGE_SIZE));
            let target = browser.selected().unwrap();
            assert_eq!(browser.page_rows()[i % PAGE_SIZE], target);
            assert_eq!(browser.matches(prior), i == 0 || i % PAGE_SIZE != 0);
            selected.push(target);
        }
        let last = browser.token().unwrap();
        assert!(browser.move_selection(&tree, true));
        assert!(browser.matches(last));
        assert_eq!(browser.selected(), selected.last().copied());
        for i in (0..count - 1).rev() {
            let prior = browser.token().unwrap();
            assert!(browser.move_selection(&tree, false));
            assert_eq!(browser.page(), i / PAGE_SIZE);
            assert_eq!(browser.selected_page_row(&tree), Some(i % PAGE_SIZE));
            assert_eq!(browser.selected(), Some(selected[i]));
            assert_eq!(browser.matches(prior), i % PAGE_SIZE != PAGE_SIZE - 1);
        }
        let first = browser.token().unwrap();
        assert!(browser.move_selection(&tree, false));
        assert!(browser.matches(first));
        assert_eq!(browser.selected(), selected.first().copied());
    }

    #[test]
    fn deferred_group_order_is_exact_and_dense_indices_reset() {
        let (tree, _, _, _) = fixture();
        let root = tree.root_id();
        let mut browser = UsageBrowser::default();
        browser.sync(1, &tree, 300.0);
        let mut expected = browser.group_members(root).unwrap().to_vec();
        expected.sort_unstable_by(|a, b| rank_nodes(&tree, *a, *b));
        assert!(browser.activate(&tree, Target::Other(root)));
        let rows: Vec<_> = expected.iter().copied().map(Target::Node).collect();
        assert_eq!(browser.rows, rows);
        for (index, target) in rows.iter().copied().enumerate() {
            assert_eq!(browser.row_index(target), Some(index));
            assert_eq!(browser.chart_target(target), Target::Other(root));
        }
        let old = browser.token().unwrap();
        let mut b = UsageBuilder::new(Path::new("/smaller"), 2, TreeLimits::default()).unwrap();
        let small_root = b.root_id();
        b.enumerated(small_root);
        let id = b
            .push(small_root, OsStr::new("only"), UsageKind::File, Some(1))
            .unwrap();
        let small = b.finish();
        browser.sync(2, &small, 300.0);
        assert!(!browser.matches(old));
        assert_eq!(browser.member_groups.len(), small.node_count());
        assert_eq!(browser.row_indices.len(), small.node_count());
        assert_eq!(browser.rows, [Target::Node(id)]);
        assert_eq!(browser.row_index(Target::Node(id)), Some(0));
        assert!(browser.group_members(small_root).is_none());
        browser.clear();
        assert_eq!(browser.member_groups.capacity(), 0);
        assert_eq!(browser.row_indices.capacity(), 0);
        assert_eq!(browser.rows.capacity(), 0);
    }

    #[test]
    fn element_scope_changes_on_navigation_but_not_hover_or_same_view_sync() {
        let (tree, dir, file, _) = fixture();
        let root = tree.root_id();
        let mut browser = UsageBrowser::default();
        browser.sync(1, &tree, 300.0);
        let root_token = browser.token().unwrap();
        let root_scope = root_token.element_scope();
        assert!(browser.hover(&tree, HoverSource::Chart, Some(Target::Node(dir))));
        browser.sync(1, &tree, 300.0);
        assert_eq!(browser.token().unwrap().element_scope(), root_scope);

        assert!(browser.activate(&tree, Target::Node(dir)));
        let child_token = browser.token().unwrap();
        assert_ne!(child_token.element_scope(), root_scope);
        assert!(!browser.matches(root_token));
        assert!(browser.activate(&tree, Target::Node(file)));
        assert_eq!(
            browser.token().unwrap().element_scope(),
            child_token.element_scope()
        );

        assert!(browser.back(&tree));
        assert_eq!(browser.focus(), Some(root));
        let returned = browser.token().unwrap();
        assert_ne!(returned.element_scope(), root_scope);
        assert_ne!(returned.element_scope(), child_token.element_scope());
        assert!(browser.activate(&tree, Target::Other(root)));
        let expanded = browser.token().unwrap();
        assert_ne!(expanded.element_scope(), returned.element_scope());
        assert!(browser.set_page(1));
        let paged = browser.token().unwrap();
        assert_ne!(paged.element_scope(), expanded.element_scope());
        browser.sync(1, &tree, 280.0);
        let resized = browser.token().unwrap();
        assert_ne!(resized.element_scope(), paged.element_scope());
        browser.clear();
        browser.sync(2, &tree, 280.0);
        assert_ne!(
            browser.token().unwrap().element_scope(),
            resized.element_scope()
        );
    }

    #[test]
    fn stale_generation_and_unknown_zero_targets_fail_closed() {
        let (tree, dir, _, _) = fixture();
        let mut browser = UsageBrowser::default();
        browser.sync(1, &tree, 300.0);
        browser.generation = Some(u64::MAX);
        assert!(browser.activate(&tree, Target::Node(dir)));
        assert!(browser.token().is_none());
        browser.clear();
        browser.sync(2, &tree, 300.0);
        assert!(browser.token().is_none());
    }
}
