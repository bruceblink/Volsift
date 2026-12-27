//! 有界读取 lsof 的进程文件路径。进程快照只表示采集时的状态。

use std::{
    io::{self, Read},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::{invalid, temp_roots};

const OUTPUT_LIMIT: u64 = 32 * 1024 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(15);

/// 用于同一轮只读发现的进程文件路径快照。
pub struct ProcessSnapshot {
    paths: Vec<PathBuf>,
}

fn read_limited(reader: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("进程文件列表超过检查上限"));
    }
    Ok(bytes)
}

impl ProcessSnapshot {
    /// 查询其他进程打开的文件。排除当前进程的预检目录句柄。
    /// 查询失败、超时或输出不完整时拒绝继续。
    pub fn capture() -> io::Result<Self> {
        let mut child = Command::new("/usr/sbin/lsof")
            .args(["-nP", "-F0n", "-p", &format!("^{}", std::process::id())])
            .env("LC_ALL", "en_US.UTF-8")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| invalid("无法读取进程列表"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| invalid("无法读取进程错误"))?;
        let output = thread::spawn(move || read_limited(stdout, OUTPUT_LIMIT));
        let errors = thread::spawn(move || read_limited(stderr, 64 * 1024));
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if started.elapsed() < TIME_LIMIT => {
                    thread::sleep(Duration::from_millis(20))
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(invalid("进程文件检查超时"));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(error);
                }
            }
        };
        let output = output.join().map_err(|_| invalid("进程列表读取失败"))??;
        let errors = errors.join().map_err(|_| invalid("进程错误读取失败"))??;
        if !status?.success() || !errors.is_empty() || output.is_empty() {
            return Err(invalid("无法完整核验其他进程的文件占用"));
        }
        let bases = temp_roots();
        let mut paths = Vec::new();
        for field in output.split(|&byte| byte == 0) {
            let line = field.strip_prefix(b"\n").unwrap_or(field);
            let Some(name) = line.strip_prefix(b"n/") else {
                continue;
            };
            let mut bytes = Vec::with_capacity(name.len() + 9);
            bytes.push(b'/');
            // macOS 的 /tmp 和 /var 是 /private 下的别名。
            if name.starts_with(b"tmp/") || name.starts_with(b"var/") {
                bytes.extend_from_slice(b"private/");
            }
            bytes.extend_from_slice(name.strip_suffix(b" (deleted)").unwrap_or(name));
            let path = PathBuf::from(std::ffi::OsString::from_vec(bytes));
            if bases.iter().any(|base| path.starts_with(base)) {
                paths.push(path);
            }
        }
        Ok(Self { paths })
    }

    pub(super) fn check_paths(&self, root: &Path) -> io::Result<()> {
        if self.paths.iter().any(|path| path.starts_with(root)) {
            return Err(invalid("其他进程正在使用临时 Cargo 根"));
        }
        Ok(())
    }
}
