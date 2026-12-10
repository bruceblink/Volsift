//! Bounded focus ownership for actual detail openers in the current view.
//! A stale callback cannot focus a reused report-local finding index.
use super::DiskloomApp;
use gpui_kit::{Context, FocusHandle};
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
}

impl DetailTarget {
    pub(super) fn index(&self) -> usize {
        self.key.index
    }
}

#[derive(Default)]
pub(super) struct DetailFocus {
    entries: RefCell<HashMap<Key, (FocusHandle, bool)>>,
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

    fn target(&self, key: Key, cx: &mut Context<DiskloomApp>) -> DetailTarget {
        let mut entries = self.entries.borrow_mut();
        let (focus, visible) = entries
            .entry(key)
            .or_insert_with(|| (cx.focus_handle(), true));
        *visible = true;
        DetailTarget {
            key,
            focus: focus.clone(),
        }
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
            cx,
        )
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
                .is_some_and(|(focus, visible)| *visible && focus == &target.focus)
    }
}
