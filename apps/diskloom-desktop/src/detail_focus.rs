//! Bounded focus ownership for actual detail openers in the current view.
//! A stale callback cannot focus a reused report-local finding index.
use super::DiskloomApp;
use gpui_kit::{Context, FocusHandle, ScrollAnchor, Window};
use std::{cell::RefCell, collections::HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum DetailOrigin {
    Findings,
    Overview,
    Usage,
}

impl DetailOrigin {
    fn page(self) -> &'static str {
        match self {
            Self::Findings => "findings",
            Self::Overview | Self::Usage => "overview",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    revision: Option<u64>,
    origin: DetailOrigin,
    index: usize,
}

#[derive(Clone)]
pub(super) struct DetailTarget {
    key: Key,
    pub(super) focus: FocusHandle,
    pub(super) anchor: Option<ScrollAnchor>,
}

impl DetailTarget {
    pub(super) fn index(&self) -> usize {
        self.key.index
    }
}

#[derive(Default)]
pub(super) struct DetailFocus {
    entries: RefCell<HashMap<Key, (DetailTarget, bool)>>,
}

impl DetailFocus {
    pub(super) fn begin_frame(&self) {
        for (_, visible) in self.entries.borrow_mut().values_mut() {
            *visible = false;
        }
    }

    pub(super) fn finish_frame(&self) {
        self.entries.borrow_mut().retain(|_, (_, visible)| *visible);
    }

    fn target(
        &self,
        key: Key,
        anchor: Option<ScrollAnchor>,
        cx: &mut Context<DiskloomApp>,
    ) -> DetailTarget {
        let mut entries = self.entries.borrow_mut();
        let (target, visible) = entries.entry(key).or_insert_with(|| {
            (
                DetailTarget {
                    key,
                    focus: cx.focus_handle(),
                    anchor: None,
                },
                true,
            )
        });
        *visible = true;
        // Use the current page's scroll handle/anchor, even when an original
        // finding survives a sort or filter change.
        target.anchor = anchor;
        target.clone()
    }
}

impl DiskloomApp {
    pub(super) fn detail_target(
        &self,
        origin: DetailOrigin,
        index: usize,
        cx: &mut Context<Self>,
    ) -> DetailTarget {
        self.detail_focus.target(
            Key {
                revision: self.usage_snapshot.token(),
                origin,
                index,
            },
            (origin == DetailOrigin::Findings)
                .then(|| ScrollAnchor::for_handle(self.findings_scroll.clone())),
            cx,
        )
    }

    pub(super) fn focused_finding_target(&self, window: &Window) -> Option<DetailTarget> {
        self.detail_focus
            .entries
            .borrow()
            .values()
            .find_map(|(target, visible)| {
                (*visible
                    && target.key.origin == DetailOrigin::Findings
                    && target.focus.is_focused(window))
                .then(|| target.clone())
            })
    }

    pub(super) fn current_finding_target(&self, index: usize) -> Option<DetailTarget> {
        let key = Key {
            revision: self.usage_snapshot.token(),
            origin: DetailOrigin::Findings,
            index,
        };
        self.detail_focus
            .entries
            .borrow()
            .get(&key)
            .filter(|(_, visible)| *visible)
            .map(|(target, _)| target.clone())
    }

    pub(super) fn detail_target_is_current(&self, target: &DetailTarget) -> bool {
        target.key.revision.is_some()
            && self.usage_snapshot.token() == target.key.revision
            && self.active_page == target.key.origin.page()
            && self.findings.get(target.key.index).is_some()
            && self
                .detail_focus
                .entries
                .borrow()
                .get(&target.key)
                .is_some_and(|(current, visible)| *visible && current.focus == target.focus)
    }
}
