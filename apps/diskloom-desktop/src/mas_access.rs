//! Mac App Store candidate's grant-only desktop adapter.
//!
//! All persistent mutations and native scan work run off the GPUI thread.
//! The window owns only grant references, presentation paths, cancellation
//! handles and job-tagged scanner events. There is no raw-path scan fallback.

use std::time::Duration;

use diskloom_access::{
    AccessError, Broker, CancellationHandle, FileStore, GrantId, GrantRef, GrantView, JobEvent,
    JobId, JobTreeFinished, ScanLimits, ScanTermination,
};
use diskloom_access_macos::{begin_pick_directory, open_bookmark_broker, run_job_with_tree};
use diskloom_core::ScanEvent;
use gpui_kit::{
    AnyElement, AppContext as _, Context, IntoElement, ParentElement, Styled,
    component::{
        Disableable as _,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    div, px,
};

use super::{
    DiskloomApp, border, completion_status, finding_list::selectable_text, muted,
    path_text::PathText, surface_raised, volume_for_path, warning,
};

type GrantBroker = Broker<FileStore>;

struct UiJob {
    id: JobId,
    grant: GrantId,
    cancellation: CancellationHandle,
}

struct PendingRevocation {
    grant: GrantId,
    result: Option<Result<Vec<GrantView>, AccessError>>,
}

pub(super) struct MasAccess {
    broker: Option<GrantBroker>,
    grants: Vec<GrantView>,
    selected: Option<GrantRef>,
    initialized: bool,
    busy: bool,
    blocked: bool,
    notice: String,
    job: Option<UiJob>,
    revocation: Option<PendingRevocation>,
}

impl Default for MasAccess {
    fn default() -> Self {
        Self {
            broker: None,
            grants: Vec::new(),
            selected: None,
            initialized: false,
            busy: false,
            blocked: false,
            notice: "等待读取授权记录".to_owned(),
            job: None,
            revocation: None,
        }
    }
}

impl MasAccess {
    pub(super) fn can_choose(&self) -> bool {
        self.broker.is_some() && !self.busy && !self.blocked
    }

    pub(super) fn has_selected_grant(&self) -> bool {
        self.selected
            .is_some_and(|selected| self.grants.iter().any(|view| view.grant == selected))
    }

    pub(super) fn cancel_on_drop(&self) {
        if let Some(job) = &self.job {
            job.cancellation.request_cancel();
        }
    }

    pub(super) fn selected_grant(&self) -> Option<GrantRef> {
        self.selected.filter(|_| self.has_selected_grant())
    }

    fn can_revoke(&self, id: GrantId, scanning: bool, choosing: bool) -> bool {
        self.can_choose()
            && !choosing
            && self.grants.iter().any(|view| view.grant.id == id)
            // Only the active grant can be removed during a scan. This
            // prevents out-of-order catalog snapshots from independent edits.
            && (!scanning || self.job.as_ref().is_some_and(|job| job.grant == id))
    }

    fn revoking(&self, id: GrantId) -> bool {
        self.revocation
            .as_ref()
            .is_some_and(|pending| pending.grant == id)
    }
}

fn error_label(error: AccessError) -> &'static str {
    match error {
        AccessError::UnknownGrant => "授权已移除或不存在",
        AccessError::GenerationChanged => "授权记录已更新，请重新选择",
        AccessError::CounterExhausted => "授权计数器已耗尽",
        AccessError::Busy => "另一任务仍在释放访问授权",
        AccessError::Cancelled => "操作已取消",
        AccessError::InvalidDirectory => "目录不符合只读扫描范围",
        AccessError::InvalidBookmark => "无法创建有效的只读安全书签",
        AccessError::PickerFailed => "原生目录选择器失败",
        AccessError::ResolveFailed => "无法解析安全书签，请重新授权",
        AccessError::ScopeDenied => "系统未授予访问，请重新授权",
        AccessError::Unavailable => "目录暂不可用，请检查权限或卷状态",
        AccessError::MovedNeedsConfirmation => "目录位置已变化，请重新选择新位置",
        AccessError::StaleRefreshFailed => "安全书签刷新失败，请重新授权",
        AccessError::PersistenceFailed => "授权记录持久化失败",
        AccessError::InvalidCatalog => "授权记录损坏或格式、权限不符合要求",
        AccessError::StoreLocked => "授权存储不可用或已由另一实例打开",
        AccessError::CapacityExceeded => "授权记录数量或大小已达上限",
        AccessError::InvalidLimits => "扫描资源限制不符合要求",
        AccessError::ScanFailed => "授权扫描失败",
        AccessError::WorkerPanicked => "后台授权任务异常退出",
        AccessError::BrokerUnavailable => "授权管理器不可用",
        AccessError::Unsupported => "系统路径表示不受支持",
    }
}

impl DiskloomApp {
    pub(super) fn ensure_authorization(&mut self, cx: &mut Context<Self>) {
        if !self.mas.initialized && !self.mas.busy {
            self.load_authorization(cx);
        }
    }

    fn load_authorization(&mut self, cx: &mut Context<Self>) {
        if self.mas.busy || self.scanning || self.choosing_directory {
            return;
        }
        self.mas.initialized = true;
        self.invalidate_cleanup_review();
        self.mas.busy = true;
        self.mas.notice = "正在读取本应用私有授权记录".to_owned();
        let task = cx.background_spawn(async {
            let broker = open_bookmark_broker()?;
            let views = broker.list()?;
            Ok::<_, AccessError>((broker, views))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.mas.busy = false;
                match result {
                    Ok((broker, views)) => {
                        this.mas.broker = Some(broker);
                        this.mas.blocked = false;
                        this.replace_grant_views(views);
                        this.mas.notice = format!(
                            "已读取 {} 条授权记录，使用时重新验证；不会自动扫描。",
                            this.mas.grants.len()
                        );
                        this.restore_saved_grant();
                    }
                    Err(error) => {
                        this.mas.broker = None;
                        this.block_authorization(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn block_authorization(&mut self, error: AccessError) {
        // Do not present possibly obsolete records as confirmed usable.
        // The broker keeps the desired catalog in memory for explicit retry.
        self.mas.blocked = true;
        self.mas.grants.clear();
        self.mas.selected = None;
        self.root_path = None;
        self.reset_report();
        self.status = "授权记录未确认，禁止启动扫描".to_owned();
        self.mas.notice = format!("{}。不使用旧路径回退；请重试授权存储。", error_label(error));
        self.record_activity(
            super::ActivityKind::ScopeFailed,
            self.mas.notice.clone(),
            None,
            None,
        );
    }

    fn replace_grant_views(&mut self, views: Vec<GrantView>) {
        if let Some(selected) = self.mas.selected {
            if let Some(view) = views.iter().find(|view| view.grant.id == selected.id) {
                if selected != view.grant {
                    self.usage_snapshot.discard();
                    self.invalidate_cleanup_review();
                }
                // A stale bookmark refresh may advance the generation while
                // preserving the approved root and current scan report.
                self.mas.selected = Some(view.grant);
            } else {
                self.mas.selected = None;
                self.root_path = None;
                self.reset_report();
            }
        }
        self.mas.grants = views;
    }

    pub(super) fn restore_saved_grant(&mut self) {
        if self.mas.selected.is_some() {
            return;
        }
        let Some(super::settings::SavedScope::Grant { id, generation }) = self
            .settings
            .saved
            .as_ref()
            .and_then(|loaded| loaded.preferences.default_scope.as_ref())
        else {
            return;
        };
        let matched = self
            .mas
            .grants
            .iter()
            .find(|view| {
                view.grant.generation == *generation && view.grant.id.to_string() == id.to_string()
            })
            .map(|view| view.grant);
        if let Some(grant) = matched {
            self.activate_grant(grant);
            self.mas.notice = "已恢复默认授权记录；手动扫描时重新验证系统授权。".to_owned();
        } else {
            self.mas.notice =
                "默认授权记录已移除或世代不匹配；请重新选择，不使用普通路径。".to_owned();
        }
    }

    fn activate_grant(&mut self, grant: GrantRef) {
        let Some(path) = self
            .mas
            .grants
            .iter()
            .find(|view| view.grant == grant)
            .map(|view| view.display_path.clone())
        else {
            self.mas.notice = "授权记录已变化，请重新选择".to_owned();
            return;
        };
        if self.mas.selected == Some(grant) {
            return;
        }
        self.mas.selected = Some(grant);
        self.selected_volume = volume_for_path(&self.volumes, &path);
        self.root_path = Some(path);
        self.reset_report();
        self.status = "已选择授权目录，开始扫描时重新验证书签".to_owned();
        self.mas.notice = "授权记录已选择；当前未持有访问租约。".to_owned();
        self.record_activity(
            super::ActivityKind::ScopeSelected,
            "已选择本地授权记录".to_owned(),
            None,
            None,
        );
    }

    fn select_saved_grant(&mut self, grant: GrantRef, cx: &mut Context<Self>) {
        if self.can_choose_directory() {
            self.activate_grant(grant);
            cx.notify();
        }
    }

    pub(super) fn choose_directory(&mut self, cx: &mut Context<Self>) {
        self.pick_grant(None, cx);
    }

    fn pick_grant(&mut self, replacement: Option<GrantRef>, cx: &mut Context<Self>) {
        if !self.can_choose_directory() {
            return;
        }
        let Some(broker) = self.mas.broker.clone() else {
            return;
        };
        if replacement.is_some_and(|grant| !self.mas.grants.iter().any(|view| view.grant == grant))
        {
            return;
        }
        self.invalidate_cleanup_review();
        self.choosing_directory = true;
        cx.notify();
        let (sender, receiver) = async_channel::bounded(1);
        // The native callback only sends an opaque selection through a
        // one-shot channel; it cannot reenter a borrowed GPUI entity.
        if let Err(error) = begin_pick_directory(move |selection| {
            let _ = sender.try_send(selection);
        }) {
            self.choosing_directory = false;
            self.mas.notice = error_label(error).to_owned();
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let selection = receiver
                .recv()
                .await
                .unwrap_or(Err(AccessError::PickerFailed));
            // Preserve the previous selection and report if the panel was
            // cancelled or failed before a persistent store mutation.
            let selection = match selection {
                Ok(Some(selection)) => selection,
                other => {
                    let _ = this.update(cx, |this, cx| {
                        this.choosing_directory = false;
                        if let Err(error) = other {
                            this.mas.notice = error_label(error).to_owned();
                        }
                        cx.notify();
                    });
                    return;
                }
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let grant = selection.persist(&broker, replacement)?;
                    let views = broker.list()?;
                    Ok::<_, AccessError>((grant, views))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.choosing_directory = false;
                match result {
                    Ok((grant, views)) => {
                        // A new explicit selection/reauthorization always
                        // invalidates the old report, even at the same path.
                        this.mas.selected = None;
                        this.replace_grant_views(views);
                        this.activate_grant(grant);
                    }
                    Err(error) => this.block_authorization(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn retry_authorization(&mut self, cx: &mut Context<Self>) {
        if !self.mas.blocked || self.mas.busy || self.scanning || self.choosing_directory {
            return;
        }
        let Some(broker) = self.mas.broker.clone() else {
            self.load_authorization(cx);
            cx.notify();
            return;
        };
        self.invalidate_cleanup_review();
        self.mas.busy = true;
        self.mas.notice = "正在重试持久化授权记录".to_owned();
        let task = cx.background_spawn(async move {
            broker.retry_persistence()?;
            broker.list()
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.mas.busy = false;
                match result {
                    Ok(views) => {
                        this.mas.blocked = false;
                        this.replace_grant_views(views);
                        this.mas.notice = "授权记录已恢复，请手动选择目录。".to_owned();
                        this.status = "请先选择授权目录".to_owned();
                    }
                    Err(error) => this.block_authorization(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn revoke_grant(&mut self, grant: GrantId, cx: &mut Context<Self>) {
        if !self
            .mas
            .can_revoke(grant, self.scanning, self.choosing_directory)
        {
            return;
        }
        let Some(broker) = self.mas.broker.clone() else {
            return;
        };
        self.invalidate_cleanup_review();
        if self
            .mas
            .selected
            .is_some_and(|selected| selected.id == grant)
        {
            self.usage_snapshot.invalidate();
        }
        self.mas.busy = true;
        self.mas.revocation = Some(PendingRevocation {
            grant,
            result: None,
        });
        self.mas.notice = "正在移除本应用保存的授权记录".to_owned();
        if self.mas.job.as_ref().is_some_and(|job| job.grant == grant) {
            self.cancel_requested = true;
            self.status = "正在撤销授权，等待持久化与扫描租约释放".to_owned();
        }
        let task = cx.background_spawn(async move {
            broker.revoke(grant)?;
            broker.list()
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(pending) = this
                    .mas
                    .revocation
                    .as_mut()
                    .filter(|pending| pending.grant == grant)
                {
                    pending.result = Some(result);
                    this.finish_revocation_if_ready();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_revocation_if_ready(&mut self) {
        let Some(pending) = self.mas.revocation.as_ref() else {
            return;
        };
        if pending.result.is_none() {
            return;
        }
        if self
            .mas
            .job
            .as_ref()
            .is_some_and(|job| job.grant == pending.grant)
        {
            self.mas.notice = "授权移除操作已返回，仍在等待扫描租约释放。".to_owned();
            return;
        }
        let pending = self.mas.revocation.take().expect("pending checked above");
        self.mas.busy = false;
        let was_selected = self
            .mas
            .selected
            .is_some_and(|selected| selected.id == pending.grant);
        match pending.result.expect("result checked above") {
            Ok(views) => {
                self.replace_grant_views(views);
                if was_selected {
                    self.status = "本应用授权已移除，请选择其他目录".to_owned();
                }
                self.mas.notice = "已移除本应用保存的授权；不代表撤销系统隐私权限。".to_owned();
            }
            Err(error) => {
                self.block_authorization(error);
                self.mas.notice = format!(
                    "移除授权未确认持久化：{}。已禁止扫描，请重试保存。",
                    error_label(error)
                );
            }
        }
    }

    pub(super) fn start_scan(&mut self, window: &gpui_kit::Window, cx: &mut Context<Self>) {
        if !self.can_start_scan() {
            return;
        }
        let (Some(broker), Some(grant)) = (self.mas.broker.clone(), self.mas.selected) else {
            return;
        };
        // At this point no storage mutation, picker, or active worker can
        // hold the broker's lock. Admission does not perform filesystem I/O.
        let job = match broker.admit(grant) {
            Ok(job) => job,
            Err(error) => {
                self.block_authorization(error);
                cx.notify();
                return;
            }
        };
        let limits = ScanLimits {
            max_depth: self.scan_depth,
            max_entries: self.scan_entry_limit,
            include_hidden: self.include_hidden,
        };
        let id = job.id();
        let cancellation = job.cancellation_handle();
        self.reset_report();
        let token = self.usage_snapshot.token();
        self.scanning = true;
        self.begin_scan_task(limits.max_depth, limits.max_entries, limits.include_hidden);
        self.start_scan_clock(cx);
        self.status = "正在恢复并验证目录授权".to_owned();
        self.mas.notice = "正在验证安全书签；等待访问租约。".to_owned();
        self.mas.job = Some(UiJob {
            id,
            grant: grant.id,
            cancellation: cancellation.clone(),
        });
        self.record_scan_activity(
            super::ActivityKind::ScanAdmitted,
            "授权扫描任务已受理；等待验证目录授权".to_owned(),
        );

        let window = window.window_handle();
        let consumer_cancel = cancellation.clone();
        let (sender, receiver) = async_channel::bounded(64);
        let worker = cx.background_spawn(async move {
            let finished = run_job_with_tree(job, limits, |event| {
                if sender.send_blocking(event).is_err() {
                    cancellation.request_cancel();
                }
            });
            // This snapshot is read only after the lease and slot are released.
            let views = broker.list();
            super::scan_state::close_scan_events(sender, (finished, views))
        });
        cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                let mut events = vec![event];
                while events.len() < 64 {
                    match receiver.try_recv() {
                        Ok(event) => events.push(event),
                        Err(_) => break,
                    }
                }
                if this
                    .update(cx, |this, cx| {
                        for event in events {
                            this.apply_authorized_event(event);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    consumer_cancel.request_cancel();
                    receiver.close();
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(1))
                    .await;
            }
            let (finished, views) = worker.await;
            let finalized = this
                .update(cx, |this, cx| {
                    let was_scanning = this.scanning;
                    this.finish_authorized_scan(token, finished, views);
                    cx.notify();
                    was_scanning && !this.scanning
                })
                .unwrap_or(false);
            if finalized {
                super::scan_state::publish_scan_finished_frame(window, cx);
            }
        })
        .detach();
        cx.notify();
    }

    fn apply_authorized_event(&mut self, event: JobEvent) {
        let Some(job) = self.mas.job.as_ref().filter(|job| job.id == event.job) else {
            return;
        };
        if self.mas.revoking(job.grant) {
            // Revocation clears the report. Late worker events must not
            // repopulate it or overwrite the visible revocation state.
            return;
        }
        let terminal = matches!(
            &event.event,
            ScanEvent::Completed { .. } | ScanEvent::Cancelled { .. }
        );
        self.apply_event(event.event);
        if terminal {
            self.status.push_str("；正在释放访问租约");
        }
    }

    fn finish_authorized_scan(
        &mut self,
        token: Option<u64>,
        completion: JobTreeFinished,
        views: Result<Vec<GrantView>, AccessError>,
    ) {
        let JobTreeFinished { finished, snapshot } = completion;
        let Some(job) = self.mas.job.as_ref().filter(|job| job.id == finished.job) else {
            return;
        };
        let revoking = self.mas.revoking(job.grant);
        self.mas.job = None;
        self.finish_scan_timing();
        self.scanning = false;
        self.cancel_requested = false;
        if revoking {
            // A catalog snapshot from the scan worker may predate removal.
            // Apply only the revocation worker's result after both complete.
            self.status = "扫描租约已释放，等待授权移除结果".to_owned();
            let task = self.scan_activity_id.take();
            self.record_activity(
                super::ActivityKind::ScanDiscarded,
                self.status.clone(),
                task,
                None,
            );
            self.finish_revocation_if_ready();
            return;
        }
        match views {
            Ok(views) => self.replace_grant_views(views),
            Err(error) => {
                self.fail_scan(format!(
                    "扫描任务已退出，但无法验证授权记录：{}",
                    error_label(error)
                ));
                self.block_authorization(error);
                return;
            }
        }
        match finished.result {
            Ok(termination) => {
                let expected = match termination {
                    ScanTermination::Completed => super::ScanTerminal::Completed,
                    ScanTermination::Cancelled => super::ScanTerminal::Cancelled,
                };
                if self.scan_terminal == Some(expected)
                    && let Some(completeness) = &self.scan_completeness
                {
                    let prefix = match termination {
                        ScanTermination::Completed => "扫描完成",
                        ScanTermination::Cancelled => "扫描已取消，保留",
                    };
                    self.status =
                        completion_status(prefix, self.findings.len() as u64, completeness);
                    self.mas.notice = "本次访问租约已释放。再次扫描需重新验证书签。".to_owned();
                    self.record_scan_exit();
                    if let (Some(report_version), Some(snapshot)) = (token, snapshot)
                        && self.mas.selected == Some(snapshot.grant)
                    {
                        self.usage_snapshot.commit(
                            super::UsageSnapshot {
                                report_version,
                                tree: snapshot.tree.into(),
                                job: finished.job,
                                grant: snapshot.grant,
                            },
                            self.root_path.as_deref(),
                        );
                    }
                } else {
                    self.fail_scan("扫描任务缺少匹配的终止事件；访问租约已释放".to_owned());
                }
            }
            Err(AccessError::Cancelled) if !self.scan_started => {
                self.scan_terminal = Some(super::ScanTerminal::Cancelled);
                let mut completeness = diskloom_core::ScanCompleteness::Complete;
                completeness.mark(diskloom_core::IncompleteReason::Cancelled);
                self.scan_completeness = Some(completeness);
                self.status = "已取消目录授权恢复，未启动扫描".to_owned();
                self.mas.notice = "本次任务已退出，无活动访问租约。".to_owned();
                self.record_scan_exit();
            }
            Err(error) => {
                self.fail_scan(format!("扫描未完成：{}", error_label(error)));
                self.mas.notice = format!("{}；不会回退到旧路径。", error_label(error));
            }
        }
    }

    pub(super) fn request_cancel(&mut self) -> bool {
        if !self.can_request_cancel() {
            return false;
        }
        let Some(job) = &self.mas.job else {
            return false;
        };
        if job.cancellation.request_cancel() {
            self.cancel_requested = true;
            self.status = "正在取消，等待当前任务释放访问租约".to_owned();
            self.record_scan_activity(
                super::ActivityKind::ScanCancelRequested,
                "用户请求取消授权扫描；等待释放租约".to_owned(),
            );
            true
        } else {
            false
        }
    }

    pub(super) fn authorization_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(12.0))
            .p(px(18.0))
            .rounded(px(12.0))
            .bg(surface_raised())
            .border_1()
            .border_color(border())
            .child(div().text_lg().child("已保存的目录授权"))
            .child(div().whitespace_normal().text_color(muted()).child(
                "每次手动扫描都会重新解析安全书签。移除只删除本应用的授权记录，不修改扫描目标文件。",
            ))
            .child(div().whitespace_normal().text_color(if self.mas.blocked { warning() } else { muted() }).child(self.mas.notice.clone()));
        if self.mas.blocked {
            panel = panel.child(
                Button::new("retry-grant-store")
                    .ghost()
                    .label("重试授权存储")
                    .disabled(self.mas.busy || self.scanning || self.choosing_directory)
                    .on_click(cx.listener(|this, _, _, cx| this.retry_authorization(cx))),
            );
        }
        for view in &self.mas.grants {
            let grant = view.grant;
            let selected = self.mas.selected == Some(grant);
            let path = PathText::new(&view.display_path).text;
            let row = v_flex()
                .gap(px(8.0))
                .p(px(12.0))
                .border_1()
                .border_color(border())
                .rounded(px(8.0))
                .child(selectable_text(format!("grant-path-{}", grant.id), path))
                .child(
                    div()
                        .text_color(muted())
                        .child(if self.mas.revoking(grant.id) {
                            "正在移除授权"
                        } else if selected {
                            "当前选定 · 扫描时验证"
                        } else {
                            "已保存 · 待验证"
                        }),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            Button::new(format!("grant-select-{}", grant.id))
                                .ghost()
                                .disabled(selected || !self.can_choose_directory())
                                .label("使用此目录")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_saved_grant(grant, cx)
                                })),
                        )
                        .child(
                            Button::new(format!("grant-reauthorize-{}", grant.id))
                                .ghost()
                                .disabled(!self.can_choose_directory())
                                .label("重新授权")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.pick_grant(Some(grant), cx)
                                })),
                        )
                        .child(
                            Button::new(format!("grant-revoke-{}", grant.id))
                                .ghost()
                                .disabled(!self.mas.can_revoke(
                                    grant.id,
                                    self.scanning,
                                    self.choosing_directory,
                                ))
                                .label("移除本应用授权")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.revoke_grant(grant.id, cx)
                                })),
                        ),
                );
            panel = panel.child(row);
        }
        panel.into_any_element()
    }
}
