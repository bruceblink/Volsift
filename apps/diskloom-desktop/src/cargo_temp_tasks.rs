//! 临时 Cargo 缓存查找只读任务。用户选择构建根后才启动单根扫描。

use std::path::PathBuf;

use diskloom_core::cleanup::CleanupDestination;
use diskloom_scanner::{ScanControl, cargo_temp};
use gpui_kit::{AppContext as _, Context, Window};

use super::{DiskloomApp, path_text::PathText};

struct SearchResult {
    roots: Vec<PathBuf>,
    skipped: usize,
    limited: bool,
    errors: Vec<String>,
}

impl DiskloomApp {
    pub(super) fn toggle_cargo_temp(&mut self, cx: &mut Context<Self>) {
        if self.cargo_temp.discovering() {
            return;
        }
        self.cargo_temp.open = !self.cargo_temp.open;
        if self.cargo_temp.open {
            self.cargo_temp.bases.clear();
            self.cargo_temp.status.clear();
            self.cargo_temp.roots.clear();
            self.cargo_temp.set_page(0);
            self.cargo_temp.loading_scopes = true;
            let worker = cx
                .background_spawn(async move { std::panic::catch_unwind(cargo_temp::temp_roots) });
            cx.spawn(async move |this, cx| {
                let result = worker.await;
                let _ = this.update(cx, |this, cx| {
                    if this.cargo_temp.open {
                        this.cargo_temp.loading_scopes = false;
                        match result {
                            Ok(bases) => this.cargo_temp.bases = bases,
                            Err(_) => this.cargo_temp.status = "无法读取系统临时目录范围".into(),
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn start_cargo_search(&mut self, cx: &mut Context<Self>) {
        if !self.can_choose_directory()
            || !self.cargo_temp.open
            || self.cargo_temp.bases.is_empty()
            || self.cleanup_execution.operation_id.is_some()
            || self.cleanup_execution.rescan_required
        {
            return;
        }
        self.invalidate_cleanup_review();
        self.invalidate_background_scan();
        let control = ScanControl::new();
        self.cargo_temp.control = Some(control.clone());
        self.cargo_temp.cancel_requested = false;
        self.cargo_temp.roots.clear();
        self.cargo_temp.set_page(0);
        self.cargo_temp.status = "正在查找临时 Cargo 构建根".into();
        let bases = self.cargo_temp.bases.clone();
        let worker = cx.background_spawn(async move {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut result = SearchResult {
                    roots: Vec::new(),
                    skipped: 0,
                    limited: false,
                    errors: Vec::new(),
                };
                for base in bases {
                    match cargo_temp::discover(&base, &control) {
                        Ok(found) => {
                            result.roots.extend(found.roots);
                            result.skipped = result.skipped.saturating_add(found.skipped);
                            result.limited |= found.limited;
                        }
                        Err(error) => result
                            .errors
                            .push(format!("{} · {error}", PathText::new(&base).text)),
                    }
                }
                result.roots.sort();
                result.roots.dedup();
                result
            }))
            .map_err(|_| "查找后台任务异常退出".to_owned())
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.cargo_temp.control = None;
                if this.cargo_temp.cancel_requested {
                    this.cargo_temp.status = "已取消查找，请重新开始".into();
                    this.cargo_temp.cancel_requested = false;
                } else {
                    match result {
                        Ok(result) => {
                            this.cargo_temp.status = format!(
                                "找到 {} 个构建根，跳过 {} 项{}{}",
                                result.roots.len(),
                                result.skipped,
                                if result.limited {
                                    " · 已达到查找上限"
                                } else {
                                    ""
                                },
                                if result.errors.is_empty() {
                                    String::new()
                                } else {
                                    format!(" · 读取失败 {}", result.errors.join("；"))
                                }
                            );
                            this.cargo_temp.roots = result.roots;
                        }
                        Err(error) => this.cargo_temp.status = error,
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_cargo_search(&mut self) {
        if let Some(control) = &self.cargo_temp.control {
            self.cargo_temp.cancel_requested = true;
            self.cargo_temp.status = "已请求取消，正在等待查找退出".into();
            control.cancel();
        }
    }

    pub(super) fn select_cargo_root(
        &mut self,
        root: PathBuf,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_choose_directory() || !self.cargo_temp.roots.contains(&root) {
            return;
        }
        self.select_root(root.clone());
        if self.root_path.as_ref() != Some(&root) {
            return;
        }
        self.cargo_temp
            .set_selected(root, self.cleanup_review.destination);
        self.cargo_temp.open = false;
        // Cargo outputs can contain hard links. Native Trash permits one item
        // and leaves recovery to macOS. The user may review the destination.
        self.set_cleanup_destination(CleanupDestination::SystemTrash);
        self.start_scan(window, cx);
    }
}
