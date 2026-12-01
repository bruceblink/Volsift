//! Diskloom 的最小只读命令行入口。

use std::{env, path::PathBuf, process::ExitCode};

use diskloom_core::{ScanEvent, ScanRequest};
use diskloom_scanner::{ScanControl, scan};

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(command) = args.next() else {
        print_usage();
        return ExitCode::from(2);
    };
    if command != "scan" {
        eprintln!("不支持的命令：{command}");
        print_usage();
        return ExitCode::from(2);
    }

    let mut json = false;
    let mut roots = Vec::new();
    for arg in args {
        if arg == "--json" {
            json = true;
        } else {
            roots.push(PathBuf::from(arg));
        }
    }
    if roots.is_empty() {
        roots.push(env::current_dir().expect("读取当前目录失败"));
    }

    let request = ScanRequest::new(roots);
    let result = scan(&request, &ScanControl::new(), |event| {
        if json {
            println!(
                "{}",
                serde_json::to_string(&event).expect("序列化扫描事件失败")
            );
        } else {
            print_text_event(event);
        }
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("扫描失败：{error}");
            ExitCode::from(1)
        }
    }
}

fn print_usage() {
    eprintln!("用法：diskloom-cli scan [--json] [目录 ...]");
}

fn print_text_event(event: ScanEvent) {
    match event {
        ScanEvent::Started { root } => println!("开始扫描：{}", root.display()),
        ScanEvent::Progress { entries, findings } => {
            println!(
                "扫描进度：检查 {} 项，发现 {} 个候选目录",
                entries, findings
            )
        }
        ScanEvent::Finding(finding) => println!(
            "发现 {}：{}，约 {} 逻辑字节，完整性：{:?}，原因：{}",
            finding.rule_id,
            finding.path.display(),
            finding.bytes,
            finding.completeness,
            finding.reason
        ),
        ScanEvent::Warning { path, message } => {
            eprintln!("跳过 {}：{}", path.display(), message)
        }
        ScanEvent::Completed {
            entries,
            findings,
            completeness,
        } => {
            println!(
                "扫描结束：检查 {} 项，发现 {} 个候选目录，完整性：{:?}",
                entries, findings, completeness
            )
        }
        ScanEvent::Cancelled {
            entries,
            findings,
            completeness,
        } => {
            println!(
                "扫描已取消：检查 {} 项，发现 {} 个候选目录，完整性：{:?}",
                entries, findings, completeness
            )
        }
    }
}
