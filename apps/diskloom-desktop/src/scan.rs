//! Diskloom 的 NSH 只读扫描界面。
//!
//! 本模块只负责界面状态和事件转发。文件系统遍历运行在后台线程，UI 线程通过事件通道
//! 收到扫描结果。界面没有删除、移动或提权操作。

use std::{
    env,
    path::PathBuf,
    sync::mpsc::{self, Sender},
    thread,
    time::Duration,
};

use diskloom_core::{Finding, ScanEvent, ScanRequest};
use diskloom_scanner::{ScanControl, scan};
use nsh_core::prelude::*;

const CANVAS: AdaptiveColor = AdaptiveColor::rgb(0xF8FAFC, 0x0B1220);
const SURFACE: AdaptiveColor = AdaptiveColor::rgb(0xFFFFFF, 0x151C2A);
const SURFACE_RAISED: AdaptiveColor = AdaptiveColor::rgb(0xEEF3F8, 0x1E2738);
const TEXT_PRIMARY: AdaptiveColor = AdaptiveColor::rgb(0x102033, 0xF6F8FB);
const TEXT_MUTED: AdaptiveColor = AdaptiveColor::rgb(0x53657A, 0xA8B4C7);
const BORDER: AdaptiveColor = AdaptiveColor::rgb(0xD5DFEA, 0x344056);
const CYAN: AdaptiveColor = AdaptiveColor::rgb(0x06B6D4, 0x31D7E9);
const LIME: AdaptiveColor = AdaptiveColor::rgb(0x65A30D, 0xB7F34A);
const NAV_ACTIVE: AdaptiveColor = AdaptiveColor::rgb(0xDFF7FB, 0x1D3547);

enum UiEvent {
    Scan(ScanEvent),
    Error(String),
}

#[derive(Clone, Copy)]
struct ScanSignals {
    root_path: Signal<String>,
    status: Signal<String>,
    entries: Signal<u64>,
    warnings: Signal<u64>,
    scanning: Signal<bool>,
    findings: Signal<Vec<Finding>>,
}

/// 创建完整的概览屏幕，并连接扫描事件轮询器。
pub fn screen() -> AnyElement {
    let (sender, receiver) = mpsc::channel::<UiEvent>();
    let receiver = stored(receiver);
    let control = stored(ScanControl::new());
    let active_page = signal("overview".to_owned());
    let root_path = signal(display_root());
    let status = signal("准备扫描".to_owned());
    let entries = signal(0_u64);
    let warnings = signal(0_u64);
    let scanning = signal(false);
    let findings = signal(Vec::<Finding>::new());
    let signals = ScanSignals {
        root_path,
        status,
        entries,
        warnings,
        scanning,
        findings,
    };

    let poller = {
        set_interval(Duration::from_millis(100), move || {
            let events = receiver.with(|channel| channel.try_iter().collect::<Vec<_>>());
            for event in events {
                apply_event(event, signals);
            }
        })
    };
    let _poller = stored(poller);

    let start_scan = make_start_handler(sender.clone(), control, signals);
    let cancel_scan = make_cancel_handler(control, status);

    let content = move || {
        let active_page = active_page;
        view()
            .flex_1()
            .flex_col()
            .bg(move || CANVAS)
            .child(top_bar(root_path))
            .child(
                view()
                    .flex_1()
                    .child(sidebar(active_page))
                    .child(main_content(
                        active_page,
                        root_path,
                        status,
                        entries,
                        warnings,
                        scanning,
                        findings,
                        start_scan,
                        cancel_scan,
                    )),
            )
    };
    content().into_element()
}

fn display_root() -> String {
    env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .display()
        .to_string()
}

fn app_text(content: impl IntoReactive<SharedString>) -> Text {
    text(content).text_color(move || TEXT_PRIMARY)
}

fn make_start_handler(
    sender: Sender<UiEvent>,
    control: Stored<ScanControl>,
    signals: ScanSignals,
) -> impl Fn() + 'static {
    move || {
        if signals.scanning.get_untracked() {
            return;
        }
        let root = PathBuf::from(signals.root_path.get_untracked());
        let request = ScanRequest::new(vec![root]);
        let worker_control = ScanControl::new();
        control.replace(worker_control.clone());
        signals.status.set("正在扫描".to_owned());
        signals.entries.set(0);
        signals.warnings.set(0);
        signals.findings.set(Vec::new());
        signals.scanning.set(true);

        let sender = sender.clone();
        let result = thread::Builder::new()
            .name("diskloom-scan".to_owned())
            .spawn(move || {
                let result = scan(&request, &worker_control, |event| {
                    let _ = sender.send(UiEvent::Scan(event));
                });
                if let Err(error) = result {
                    let _ = sender.send(UiEvent::Error(error.to_string()));
                }
            });
        if let Err(error) = result {
            signals.status.set(format!("无法启动扫描：{error}"));
            signals.scanning.set(false);
        }
    }
}

fn make_cancel_handler(
    control: Stored<ScanControl>,
    status: Signal<String>,
) -> impl Fn() + 'static {
    move || {
        control.with(|current| current.cancel());
        status.set("正在取消扫描".to_owned());
    }
}

fn apply_event(event: UiEvent, signals: ScanSignals) {
    match event {
        UiEvent::Scan(ScanEvent::Started { root }) => {
            signals.root_path.set(root.display().to_string());
            signals.status.set("正在扫描".to_owned());
        }
        UiEvent::Scan(ScanEvent::Finding(finding)) => {
            signals.findings.update(|items| items.push(finding));
        }
        UiEvent::Scan(ScanEvent::Warning { .. }) => {
            signals.warnings.update(|count| *count += 1);
        }
        UiEvent::Scan(ScanEvent::Completed {
            entries: total,
            findings: total_findings,
            completeness,
        }) => {
            signals.entries.set(total);
            signals.scanning.set(false);
            signals.status.set(format!(
                "{}，发现 {total_findings} 个候选目录",
                if completeness.is_complete() {
                    "扫描完成"
                } else {
                    "扫描结束（部分结果）"
                }
            ));
        }
        UiEvent::Scan(ScanEvent::Cancelled {
            entries: total,
            findings: total_findings,
            completeness: _,
        }) => {
            signals.entries.set(total);
            signals.scanning.set(false);
            signals
                .status
                .set(format!("扫描已取消，保留 {total_findings} 个候选目录"));
        }
        UiEvent::Error(message) => {
            signals.scanning.set(false);
            signals.status.set(message);
        }
    }
}

fn top_bar(root_path: Signal<String>) -> impl IntoElement {
    view()
        .h_14()
        .px_6()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_b_color(move || BORDER)
        .child(app_text("◈").text_color(move || CYAN))
        .child(app_text("Diskloom").text_size(px(18.0)))
        .child(app_text("本地磁盘分析与安全清理").text_color(move || TEXT_MUTED))
        .child(view().flex_1())
        .child(
            view()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(move || BORDER)
                .child(app_text(move || format!("当前目录  {}", root_path.get()))),
        )
        .child(
            view()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .bg(move || SURFACE_RAISED)
                .child(app_text("✓ 只读 · 安全").text_color(move || CYAN)),
        )
}

fn sidebar(active_page: Signal<String>) -> impl IntoElement {
    let items = [
        ("overview", "概览"),
        ("scan", "扫描"),
        ("findings", "发现项"),
        ("cleanup", "清理预览"),
        ("activity", "活动"),
        ("settings", "设置"),
    ];
    view()
        .w_56()
        .p_4()
        .gap_2()
        .bg(move || SURFACE)
        .children(items.into_iter().map(move |(key, label)| {
            let active_page = active_page;
            view()
                .w_full()
                .px_3()
                .py_3()
                .rounded(px(8.0))
                .bg(move || {
                    if active_page.get() == key {
                        NAV_ACTIVE
                    } else {
                        SURFACE
                    }
                })
                .on_press(move || active_page.set(key.to_owned()))
                .child(app_text(label))
        }))
}

#[allow(clippy::too_many_arguments)]
fn main_content(
    active_page: Signal<String>,
    root_path: Signal<String>,
    status: Signal<String>,
    entries: Signal<u64>,
    warnings: Signal<u64>,
    scanning: Signal<bool>,
    findings: Signal<Vec<Finding>>,
    start_scan: impl Fn() + 'static,
    cancel_scan: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_1()
        .p_8()
        .gap_5()
        .child(
            view()
                .gap_2()
                .child(app_text(move || page_title(active_page.get())).text_size(px(30.0)))
                .child(
                    app_text("了解磁盘空间使用情况，发现可解释的开发产物和缓存。")
                        .text_color(move || TEXT_MUTED),
                ),
        )
        .child(overview_panel(
            root_path,
            status,
            entries,
            warnings,
            scanning,
            start_scan,
            cancel_scan,
        ))
        .child(
            view()
                .gap_3()
                .child(app_text("重点发现").text_size(px(19.0)))
                .child(
                    app_text(move || {
                        format!(
                            "扫描结果会显示在这里，当前共有 {} 个候选目录。",
                            findings.get().len()
                        )
                    })
                    .text_color(move || TEXT_MUTED),
                )
                .child(view().gap_2().children(findings.with(|items| {
                    if items.is_empty() {
                        vec![empty_finding_row().into_element()]
                    } else {
                        items.iter().map(finding_row).collect::<Vec<_>>()
                    }
                }))),
        )
}

fn page_title(active_page: String) -> String {
    match active_page.as_str() {
        "scan" => "扫描".to_owned(),
        "findings" => "发现项".to_owned(),
        "cleanup" => "清理预览".to_owned(),
        "activity" => "活动".to_owned(),
        "settings" => "设置".to_owned(),
        _ => "磁盘概览".to_owned(),
    }
}

fn overview_panel(
    root_path: Signal<String>,
    status: Signal<String>,
    entries: Signal<u64>,
    warnings: Signal<u64>,
    scanning: Signal<bool>,
    start_scan: impl Fn() + 'static,
    cancel_scan: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap_4()
        .p_5()
        .rounded(px(12.0))
        .bg(move || SURFACE)
        .border_1()
        .border_color(move || BORDER)
        .child(
            view()
                .flex_col()
                .gap_3()
                .child(disk_visual())
                .child(
                    view()
                        .gap_2()
                        .child(app_text("扫描范围").text_color(move || TEXT_MUTED))
                        .child(app_text(move || root_path.get()).text_size(px(16.0))),
                )
                .child(
                    view()
                        .gap_2()
                        .child(app_text(move || status.get()).text_color(move || TEXT_PRIMARY))
                        .child(
                            app_text(move || {
                                format!("已检查 {} 项 · 警告 {} 条", entries.get(), warnings.get())
                            })
                            .text_color(move || TEXT_MUTED),
                        ),
                ),
        )
        .child(
            view()
                .gap_3()
                .child(action_button(
                    "▶  开始只读扫描",
                    start_scan,
                    CYAN,
                    CANVAS,
                    scanning,
                    false,
                ))
                .child(action_button(
                    "■  取消扫描",
                    cancel_scan,
                    SURFACE_RAISED,
                    TEXT_PRIMARY,
                    scanning,
                    true,
                )),
        )
        .child(
            view()
                .p_3()
                .rounded(px(8.0))
                .bg(move || SURFACE_RAISED)
                .child(
                    app_text("只读扫描只读取文件和目录元数据，不会修改、移动或删除任何文件。")
                        .text_color(move || TEXT_MUTED),
                ),
        )
}

fn action_button(
    label: &'static str,
    action: impl Fn() + 'static,
    background: AdaptiveColor,
    foreground: AdaptiveColor,
    scanning: Signal<bool>,
    cancel_button: bool,
) -> impl IntoElement {
    view()
        .px_5()
        .py_3()
        .rounded(px(10.0))
        .bg(background)
        .text_color(foreground)
        .on_press(move || {
            if cancel_button {
                if scanning.get_untracked() {
                    action();
                }
            } else if !scanning.get_untracked() {
                action();
            }
        })
        .child(app_text(label).text_size(px(15.0)))
}

fn disk_visual() -> impl IntoElement {
    view()
        .h_40()
        .gap_3()
        .items_center()
        .child(
            view()
                .w_40()
                .h_40()
                .rounded(px(20.0))
                .bg(move || CYAN)
                .items_center()
                .child(app_text("494 GB").text_color(move || CANVAS)),
        )
        .child(
            view()
                .flex_1()
                .gap_2()
                .child(app_text("Macintosh HD · APFS").text_size(px(17.0)))
                .child(
                    view()
                        .h_3()
                        .rounded(px(6.0))
                        .bg(move || SURFACE_RAISED)
                        .child(view().w_4().h_full().rounded(px(6.0)).bg(move || LIME)),
                )
                .child(app_text("已用 393.6 GB · 可用 100.6 GB").text_color(move || TEXT_MUTED)),
        )
}

fn empty_finding_row() -> AnyElement {
    view()
        .p_4()
        .rounded(px(8.0))
        .bg(move || SURFACE_RAISED)
        .child(app_text("扫描后将在这里显示候选目录").text_color(move || TEXT_MUTED))
        .into_element()
}

fn finding_row(finding: &Finding) -> AnyElement {
    let summary = format!(
        "{} · {} · {} 逻辑字节 · {} · {}",
        finding.rule_id,
        finding.path.display(),
        finding.bytes,
        if finding.completeness.is_complete() {
            "完整"
        } else {
            "部分统计"
        },
        finding.reason
    );
    view()
        .p_4()
        .rounded(px(8.0))
        .border_1()
        .border_color(move || BORDER)
        .child(app_text(summary))
        .into_element()
}
