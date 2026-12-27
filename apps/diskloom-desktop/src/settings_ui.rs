//! Background settings lifecycle. Changes are drafts for the next manual
//! scan; saving is explicit. Restoring preferences never starts a scan.
use super::{
    DiskloomApp,
    settings::{Loaded, Preferences, SavedScope, Store},
    text_scale::TextScale,
    visual::apply_text_scale,
};
use gpui_kit::{AppContext as _, Context};

impl DiskloomApp {
    pub(super) fn settings_editable(&self) -> bool {
        !self.settings.busy
            && !self.scanning
            && !self.choosing_directory
            && !self.cleanup_execution.running
    }

    pub(super) fn settings_draft(&self) -> Preferences {
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        let background_enabled = self.settings.background_enabled;
        #[cfg(not(all(target_os = "macos", not(feature = "mas-sandbox"))))]
        let background_enabled = false;
        Preferences::draft(
            self.scan_depth,
            self.scan_entry_limit,
            self.include_hidden,
            self.settings.default_scope.clone(),
            self.settings.text_scale,
            background_enabled,
        )
    }

    pub(super) fn settings_dirty(&self) -> bool {
        self.settings
            .saved
            .as_ref()
            .is_some_and(|saved| saved.preferences != self.settings_draft())
    }

    pub(super) fn ensure_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings.initialized || self.settings.busy {
            return;
        }
        // Synthetic builds never read or write the user's preference file.
        if cfg!(feature = "ui-acceptance") {
            self.settings.initialized = true;
            self.settings.notice = "验收构建不读取或写入持久设置".into();
            return;
        }
        self.load_settings(cx);
    }

    pub(super) fn load_settings(&mut self, cx: &mut Context<Self>) {
        if !self.settings_editable() || cfg!(feature = "ui-acceptance") {
            return;
        }
        self.settings.initialized = true;
        self.settings.busy = true;
        self.settings.notice = "正在读取本地设置".into();
        let window = cx.active_window();
        let worker = cx.background_spawn(async {
            let store = Store::for_user()?;
            let loaded = store.load()?;
            // Only examine the explicitly stored default root, never enumerate it.
            #[cfg(not(feature = "mas-sandbox"))]
            let root = loaded
                .preferences
                .default_scope
                .as_ref()
                .map(SavedScope::existing_path)
                .transpose();
            #[cfg(feature = "mas-sandbox")]
            let root = Ok::<Option<std::path::PathBuf>, std::io::Error>(None);
            Ok::<_, std::io::Error>((store, loaded, root))
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            if this
                .update(cx, |this, cx| {
                    this.settings.busy = false;
                    match result {
                        Ok((store, loaded, root)) => {
                            this.apply_loaded_preferences(&loaded, cx);
                            this.settings.store = Some(store);
                            this.settings.saved = Some(loaded);
                            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
                            this.background_preferences_changed();
                            this.settings.notice = "已读取本地设置；不会自动扫描".into();
                            #[cfg(not(feature = "mas-sandbox"))]
                            if this.root_path.is_none() {
                                match root {
                                    Ok(Some(root)) => {
                                        this.select_root(root);
                                        this.status = "已恢复默认扫描目录；等待手动开始".into();
                                    }
                                    Ok(None) => {}
                                    Err(_) => {
                                        this.settings.notice =
                                            "默认目录不可用或已变化；请重新选择，不自动扫描".into()
                                    }
                                }
                            }
                            #[cfg(feature = "mas-sandbox")]
                            {
                                let _ = root;
                                this.restore_saved_grant();
                            }
                        }
                        Err(error) => {
                            this.settings.saved = None;
                            this.settings.store = None;
                            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
                            {
                                this.invalidate_background_scan();
                                this.background_preferences_changed();
                            }
                            this.settings.notice = format!(
                                "读取设置失败：{error}；仅使用会话参数，修复后显式重新读取"
                            );
                        }
                    }
                    cx.notify();
                })
                .is_ok()
                && let Some(window) = window
            {
                super::scan_state::publish_scan_finished_frame(window, cx);
            }
        })
        .detach();
        cx.notify();
    }

    fn apply_loaded_preferences(&mut self, loaded: &Loaded, cx: &mut Context<Self>) {
        if self.scan_depth != loaded.preferences.max_depth
            || self.scan_entry_limit != loaded.preferences.max_entries
            || self.include_hidden != loaded.preferences.include_hidden
        {
            self.invalidate_artifact_history();
        }
        self.scan_depth = loaded.preferences.max_depth;
        self.scan_entry_limit = loaded.preferences.max_entries;
        self.include_hidden = loaded.preferences.include_hidden;
        self.settings.default_scope = loaded.preferences.default_scope.clone();
        self.settings.text_scale = loaded.preferences.text_scale_percent;
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        {
            self.settings.background_enabled = loaded.preferences.background_scan_enabled;
            self.invalidate_background_scan();
        }
        apply_text_scale(self.settings.text_scale, cx);
    }

    /// Session appearance changes immediately; the existing explicit Save
    /// operation is the only path that persists this preference.
    pub(super) fn set_text_scale(&mut self, scale: TextScale, cx: &mut Context<Self>) {
        if !self.settings_editable() || self.settings.text_scale == scale {
            return;
        }
        self.settings.text_scale = scale;
        apply_text_scale(scale, cx);
        cx.notify();
    }

    pub(super) fn set_hidden_policy(&mut self, include: bool) {
        if self.settings_editable() {
            if self.include_hidden != include {
                self.invalidate_artifact_history();
            }
            self.include_hidden = include;
        }
    }

    pub(super) fn choose_default_scope(&mut self) {
        if !self.settings_editable() || self.settings.saved.is_none() {
            return;
        }
        #[cfg(not(feature = "mas-sandbox"))]
        let scope = self
            .root_path
            .as_deref()
            .and_then(|root| SavedScope::from_path(root).ok());
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        let scope = self
            .mas
            .selected_grant()
            .and_then(|grant| SavedScope::from_grant(grant).ok());
        if let Some(scope) = scope {
            self.settings.default_scope = Some(scope);
            self.settings.notice = "默认范围已加入待保存设置；仅影响以后启动".into();
        } else {
            self.settings.notice = "请先通过目录选择器或有效授权选择扫描范围".into();
        }
    }

    pub(super) fn clear_default_scope(&mut self) {
        if self.settings_editable() && self.settings.saved.is_some() {
            self.settings.default_scope = None;
            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
            {
                self.settings.background_enabled = false;
            }
            self.settings.notice = "已清除待保存默认范围；不会改变当前报告".into();
        }
    }

    pub(super) fn save_settings(&mut self, cx: &mut Context<Self>) {
        if !self.settings_editable() || !self.settings_dirty() || cfg!(feature = "ui-acceptance") {
            return;
        }
        let (Some(store), Some(expected)) =
            (self.settings.store.clone(), self.settings.saved.clone())
        else {
            return;
        };
        let values = self.settings_draft();
        self.settings.busy = true;
        self.settings.notice = "正在保存本地设置".into();
        let window = cx.active_window();
        let worker = cx.background_spawn(async move { store.save(&expected, values) });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            if this
                .update(cx, |this, cx| {
                    this.settings.busy = false;
                    match result {
                        Ok(saved) => {
                            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
                            let enable_notifications = saved.preferences.background_scan_enabled
                                && !this.settings.saved.as_ref().is_some_and(|previous| {
                                    previous.preferences.background_scan_enabled
                                });
                            this.apply_loaded_preferences(&saved, cx);
                            this.settings.saved = Some(saved);
                            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
                            this.background_preferences_changed();
                            #[cfg(all(
                                target_os = "macos",
                                not(feature = "mas-sandbox"),
                                not(feature = "ui-acceptance")
                            ))]
                            if enable_notifications {
                                super::macos_background::request_notification_permission();
                            }
                            #[cfg(all(
                                target_os = "macos",
                                not(feature = "mas-sandbox"),
                                feature = "ui-acceptance"
                            ))]
                            let _ = enable_notifications;
                            this.settings.notice =
                                "设置已保存并回读验证；下次扫描使用当前参数".into();
                        }
                        Err(error) => {
                            // The save might have reached atomic replacement.
                            // Never retry against the previous baseline.
                            this.settings.saved = None;
                            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
                            {
                                this.invalidate_background_scan();
                                this.background_preferences_changed();
                            }
                            this.settings.notice =
                                format!("保存未获确认：{error}；请重新读取，不自动重试");
                        }
                    }
                    cx.notify();
                })
                .is_ok()
                && let Some(window) = window
            {
                super::scan_state::publish_scan_finished_frame(window, cx);
            }
        })
        .detach();
        cx.notify();
    }
}
