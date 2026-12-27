//! macOS 临时 Cargo 构建目录的手动查找和扫描范围。

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use diskloom_core::cleanup::CleanupDestination;
use diskloom_scanner::ScanControl;

const PAGE_SIZE: usize = 10;

/// Keep the directory browser adjacent to the main scan controls when present.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CargoTempPlacement {
    BeforeReport,
    AfterReport,
}

impl CargoTempPlacement {
    pub(super) fn for_report(has_tree: bool) -> Self {
        if has_tree {
            Self::AfterReport
        } else {
            Self::BeforeReport
        }
    }
}

#[derive(Default)]
pub(super) struct CargoTempState {
    selected: Option<(PathBuf, CleanupDestination)>,
    pub(super) open: bool,
    pub(super) control: Option<ScanControl>,
    pub(super) cancel_requested: bool,
    pub(super) loading_scopes: bool,
    pub(super) bases: Vec<PathBuf>,
    pub(super) roots: Vec<PathBuf>,
    pub(super) status: String,
    page: usize,
}

impl CargoTempState {
    pub(super) fn set_selected(&mut self, root: PathBuf, previous: CleanupDestination) {
        self.selected = Some((root, previous));
    }

    pub(super) fn matches(&self, root: &Path) -> bool {
        self.selected.as_ref().is_some_and(|(path, _)| path == root)
    }

    pub(super) fn clear_selected(&mut self) -> Option<CleanupDestination> {
        self.selected.take().map(|(_, previous)| previous)
    }

    pub(super) fn has_selection(&self) -> bool {
        self.selected.is_some()
    }

    pub(super) fn discovering(&self) -> bool {
        self.control.is_some()
    }

    pub(super) fn page_bounds(&self) -> Range<usize> {
        let start = self.page.saturating_mul(PAGE_SIZE).min(self.roots.len());
        start..start.saturating_add(PAGE_SIZE).min(self.roots.len())
    }

    pub(super) fn set_page(&mut self, page: usize) -> bool {
        if page == 0 || page.saturating_mul(PAGE_SIZE) < self.roots.len() {
            self.page = page;
            true
        } else {
            false
        }
    }

    pub(super) fn page(&self) -> usize {
        self.page
    }
}

#[cfg(test)]
#[path = "cargo_temp_tests.rs"]
mod tests;
