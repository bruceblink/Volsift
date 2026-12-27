//! macOS 系统临时位置中的 Cargo 构建缓存。专用入口只报告可单独复核的子目录。

use std::{
    collections::{HashSet, VecDeque},
    fs::{self, File},
    io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime},
};

use diskloom_core::{
    CleanupDisposition, Finding, IncompleteReason, SafetyClass, ScanCompleteness, ScanEvent,
    ScanRequest,
};
pub use diskloom_rules::cargo_temp::temp_roots;
use diskloom_rules::cargo_temp::{CACHE_NAMES, ProcessSnapshot, RULE, check_root, old_enough};
use rustix::fs::{self as rfs, AtFlags, Dir, FileType, Mode, OFlags, Stat};

use crate::{ScanControl, ScanError};

const DISCOVERY_DEPTH: usize = 5;
const DISCOVERY_ENTRIES: usize = 100_000;
const DISCOVERY_DIRS: usize = 20_000;
const MEASURE_DEPTH: usize = 64;
const MEASURE_ENTRIES: usize = 200_000;

/// 系统临时目录中发现的 Cargo 根及未检查完整的状态。
#[derive(Debug, Default)]
pub struct Discovery {
    /// 可继续扫描的 Cargo 根。每个根应单独生成报告。
    pub roots: Vec<PathBuf>,
    /// 结构或使用状态不符合条件的根数量。
    pub skipped: usize,
    /// 因深度、目录项预算或取消而未检查全部范围。
    pub limited: bool,
}

// 已清理的 Cargo 根仍保留锁和标记，但不应再次显示为空缓存。
fn has_cache_entries(root: &File) -> bool {
    let Ok(debug) = dir_at(root, std::ffi::OsStr::new("debug")) else {
        return false;
    };
    CACHE_NAMES.iter().any(|name| {
        let Ok(dir) = dir_at(&debug, std::ffi::OsStr::new(name)) else {
            return false;
        };
        let Ok(mut entries) = Dir::read_from(&dir) else {
            return false;
        };
        while let Some(entry) = entries.read() {
            let Ok(entry) = entry else { return false };
            if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
                return true;
            }
        }
        false
    })
}

fn open_dir(path: &Path) -> io::Result<File> {
    let fd = rfs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )?;
    Ok(File::from(fd))
}

// 每一级都从已打开的父目录访问，避免在查找过程中跟随被替换的链接。
fn open_beneath(base: &File, relative: &Path, device: u64) -> io::Result<File> {
    let mut dir = base.try_clone()?;
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err(invalid());
        };
        dir = dir_at(&dir, name)?;
        let metadata = dir.metadata()?;
        if metadata.dev() != device || metadata.uid() != rustix::process::geteuid().as_raw() {
            return Err(invalid());
        }
    }
    Ok(dir)
}

fn open_discovery_base(base: &Path) -> io::Result<(File, u64)> {
    let bases = temp_roots();
    let meta = fs::symlink_metadata(base)?;
    if !meta.is_dir()
        || base.canonicalize()? != base
        || !bases.iter().any(|allowed| base.starts_with(allowed))
        || (base != Path::new("/private/tmp") && meta.uid() != rustix::process::geteuid().as_raw())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "临时查找范围无效",
        ));
    }
    let device = meta.dev();
    let base_dir = open_dir(base)?;
    let opened = base_dir.metadata()?;
    if opened.dev() != device || opened.ino() != meta.ino() {
        return Err(invalid());
    }
    Ok((base_dir, device))
}

/// 在系统临时位置内广度优先查找 Cargo 根。每轮只查询一次进程列表。
pub fn discover(base: &Path, control: &ScanControl) -> io::Result<Discovery> {
    let (base_dir, device) = open_discovery_base(base)?;
    let mut result = Discovery::default();
    let mut queue = VecDeque::from([(base.to_owned(), 0)]);
    let mut candidates = Vec::new();
    let mut entries = 0;
    while let Some((dir, depth)) = queue.pop_front() {
        if control.is_cancelled() {
            result.limited = true;
            break;
        }
        let relative = dir.strip_prefix(base).map_err(|_| invalid())?;
        let opened = match open_beneath(&base_dir, relative, device) {
            Ok(opened) => opened,
            Err(_) => {
                result.skipped += 1;
                continue;
            }
        };
        let children = match Dir::read_from(&opened) {
            Ok(children) => children,
            Err(_) => {
                result.skipped += 1;
                continue;
            }
        };
        let mut children_dirs = Vec::new();
        let mut tag = false;
        let mut rustc = false;
        let mut children = children;
        while let Some(child) = children.read() {
            if control.is_cancelled() || entries >= DISCOVERY_ENTRIES {
                result.limited = true;
                break;
            }
            entries += 1;
            let Ok(child) = child else {
                result.skipped += 1;
                continue;
            };
            let name = child.file_name().to_bytes();
            if matches!(name, b"." | b"..") {
                continue;
            }
            let name = std::ffi::OsStr::from_bytes(name);
            tag |= name == "CACHEDIR.TAG";
            rustc |= name == ".rustc_info.json";
            if matches!(
                name.to_str(),
                Some(".git" | "node_modules" | ".gradle" | "target")
            ) {
                // 标准 target 仍需检查其自身的 Cargo 标记。
                if name != "target" {
                    continue;
                }
            }
            let Ok(stat) = rfs::statat(&opened, name, AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            if FileType::from_raw_mode(stat.st_mode) == FileType::Directory
                && stat.st_dev as u64 == device
                && stat.st_uid == rustix::process::geteuid().as_raw()
            {
                if children_dirs.len() + queue.len() >= DISCOVERY_DIRS {
                    result.limited = true;
                } else {
                    children_dirs.push(dir.join(name));
                }
            }
        }
        if tag && rustc && dir != base {
            if check_root(&dir).is_ok() {
                if has_cache_entries(&opened) {
                    candidates.push(dir);
                }
            } else {
                result.skipped += 1;
            }
            // Cargo 根包含大量中间文件，不再查找其内部。
        } else if depth < DISCOVERY_DEPTH {
            for child in children_dirs {
                if queue.len() >= DISCOVERY_DIRS {
                    result.limited = true;
                    break;
                }
                queue.push_back((child, depth + 1));
            }
        } else if !children_dirs.is_empty() {
            result.limited = true;
        }
        if entries >= DISCOVERY_ENTRIES {
            break;
        }
    }
    if !candidates.is_empty() && !control.is_cancelled() {
        let processes = ProcessSnapshot::capture()?;
        for candidate in candidates {
            if control.is_cancelled() {
                result.limited = true;
                break;
            }
            if processes.check(&candidate).is_ok() {
                result.roots.push(candidate);
            } else {
                result.skipped += 1;
            }
        }
    }
    result.roots.sort();
    Ok(result)
}

fn old_stat(stat: &Stat) -> bool {
    let Ok(seconds) = u64::try_from(stat.st_mtime) else {
        return false;
    };
    let Ok(nanos) = u32::try_from(stat.st_mtime_nsec) else {
        return false;
    };
    let Some(time) = SystemTime::UNIX_EPOCH.checked_add(Duration::new(seconds, nanos)) else {
        return false;
    };
    SystemTime::now()
        .duration_since(time)
        .is_ok_and(|age| age >= Duration::from_secs(86400))
}

fn dir_at(parent: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    let fd = rfs::openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )?;
    Ok(File::from(fd))
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "缓存包含近期变化、链接或不支持的文件",
    )
}

struct Measure<'a> {
    control: &'a ScanControl,
    remaining: &'a mut usize,
    device: u64,
    seen: HashSet<u64>,
    bytes: u64,
    count: u64,
    max_depth: usize,
    include_hidden: bool,
    stopped: Option<IncompleteReason>,
}

impl Measure<'_> {
    fn walk(&mut self, dir: &File, depth: usize) -> io::Result<()> {
        if depth > self.max_depth {
            self.stopped = Some(IncompleteReason::DepthLimit);
            return Err(invalid());
        }
        if self.control.is_cancelled() {
            self.stopped = Some(IncompleteReason::Cancelled);
            return Err(invalid());
        }
        let before = dir.metadata()?;
        if before.dev() != self.device
            || before.uid() != rustix::process::geteuid().as_raw()
            || !old_enough(&before)
        {
            return Err(invalid());
        }
        let mut entries = Dir::read_from(dir)?;
        while let Some(entry) = entries.read() {
            if self.control.is_cancelled() {
                self.stopped = Some(IncompleteReason::Cancelled);
                return Err(invalid());
            }
            if *self.remaining == 0 {
                self.stopped = Some(IncompleteReason::EntryLimit);
                return Err(invalid());
            }
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            *self.remaining -= 1;
            if name.eq_ignore_ascii_case(b".git") || name.is_empty() || name.contains(&b'/') {
                return Err(invalid());
            }
            let name = std::ffi::OsStr::from_bytes(name);
            let stat = rfs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if stat.st_dev as u64 != self.device
                || stat.st_uid != rustix::process::geteuid().as_raw()
                || stat.st_ino == 0
                || stat.st_nlink == 0
                || !old_stat(&stat)
            {
                return Err(invalid());
            }
            self.count = self.count.checked_add(1).ok_or_else(invalid)?;
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => {
                    if !self.include_hidden
                        && (name.as_bytes().starts_with(b".") || stat.st_flags & 0x0000_8000 != 0)
                    {
                        self.stopped = Some(IncompleteReason::HiddenDirectoryExcluded);
                        return Err(invalid());
                    }
                    let child = dir_at(dir, name)?;
                    let meta = child.metadata()?;
                    if meta.dev() != self.device || meta.ino() != stat.st_ino {
                        return Err(invalid());
                    }
                    self.walk(&child, depth + 1)?;
                }
                FileType::RegularFile => {
                    if self.seen.insert(stat.st_ino) {
                        self.bytes = self
                            .bytes
                            .checked_add(u64::try_from(stat.st_size).map_err(|_| invalid())?)
                            .ok_or_else(invalid)?;
                    }
                }
                _ => return Err(invalid()),
            }
        }
        let after = dir.metadata()?;
        if before.dev() != after.dev()
            || before.ino() != after.ino()
            || before.mtime() != after.mtime()
            || before.mtime_nsec() != after.mtime_nsec()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err(invalid());
        }
        Ok(())
    }
}

struct CandidateScanner<'a, F> {
    root: &'a Path,
    request: &'a ScanRequest,
    control: &'a ScanControl,
    emit: F,
    completeness: ScanCompleteness,
    findings: u64,
    remaining: usize,
}

impl<F: FnMut(ScanEvent)> CandidateScanner<'_, F> {
    fn warn(&mut self, path: PathBuf, message: impl Into<String>) {
        self.completeness.mark(IncompleteReason::IoError);
        (self.emit)(ScanEvent::Warning {
            path,
            message: message.into(),
        });
    }

    // 根句柄与检查前的身份一致后，才打开 debug 和候选子目录。
    fn scan_root(&mut self) -> io::Result<()> {
        let before = fs::symlink_metadata(self.root)?;
        diskloom_rules::cargo_temp::check_idle(self.root)?;
        let root = open_dir(self.root)?;
        let opened = root.metadata()?;
        if before.dev() != opened.dev() || before.ino() != opened.ino() {
            return Err(invalid());
        }
        let debug = dir_at(&root, std::ffi::OsStr::new("debug"))?;
        let device = opened.dev();
        if debug.metadata()?.dev() != device {
            return Err(invalid());
        }
        for name in CACHE_NAMES {
            if self.control.is_cancelled() {
                break;
            }
            self.scan_candidate(&debug, device, name);
        }
        Ok(())
    }

    fn scan_candidate(&mut self, debug: &File, device: u64, name: &str) {
        let path = self.root.join("debug").join(name);
        let dir = match dir_at(debug, std::ffi::OsStr::new(name)) {
            Ok(dir) => dir,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(_) => {
                self.warn(path, "缓存目录无法安全读取");
                return;
            }
        };
        if !self.request.include_hidden && name.starts_with('.') {
            self.completeness
                .mark(IncompleteReason::HiddenDirectoryExcluded);
            return;
        }
        let mut measure = Measure {
            control: self.control,
            remaining: &mut self.remaining,
            device,
            seen: HashSet::new(),
            bytes: 0,
            count: 0,
            max_depth: self.request.max_depth.min(MEASURE_DEPTH),
            include_hidden: self.request.include_hidden,
            stopped: None,
        };
        if measure.walk(&dir, 2).is_err() {
            self.completeness
                .mark(measure.stopped.unwrap_or(IncompleteReason::IoError));
            if !self.control.is_cancelled() {
                (self.emit)(ScanEvent::Warning {
                    path,
                    message: "缓存包含近期变化、链接或超出扫描限制，已跳过".to_owned(),
                });
            }
            return;
        }
        if measure.bytes == 0 {
            return;
        }
        self.findings += 1;
        (self.emit)(ScanEvent::Finding(Finding {
            rule_id: RULE.rule_id.to_owned(),
            path,
            category: RULE.category,
            bytes: measure.bytes,
            item_count: measure.count,
            completeness: ScanCompleteness::Complete,
            confidence: RULE.confidence,
            reason: RULE.reason.to_owned(),
            safety_class: SafetyClass::ReviewRequired,
            cleanup_disposition: CleanupDisposition::ReportOnly,
        }));
    }
}

/// 扫描一个已选 Cargo 根。发现项只包含指定缓存子目录，危险或不完整的项不供清理。
pub fn scan<F>(request: &ScanRequest, control: &ScanControl, mut emit: F) -> Result<(), ScanError>
where
    F: FnMut(ScanEvent),
{
    let [root] = request.roots.as_slice() else {
        return Err(ScanError::InvalidCargoTempRoot);
    };
    check_root(root).map_err(|_| ScanError::InvalidCargoTempRoot)?;
    emit(ScanEvent::Started { root: root.clone() });
    let limit = request.max_entries.min(MEASURE_ENTRIES);
    let mut scanner = CandidateScanner {
        root,
        request,
        control,
        emit,
        completeness: ScanCompleteness::default(),
        findings: 0,
        remaining: limit,
    };
    if !control.is_cancelled()
        && let Err(error) = scanner.scan_root()
    {
        scanner.warn(root.clone(), error.to_string());
    }
    let entries = (limit - scanner.remaining) as u64;
    let findings = scanner.findings;
    if control.is_cancelled() {
        scanner.completeness.mark(IncompleteReason::Cancelled);
        (scanner.emit)(ScanEvent::Cancelled {
            entries,
            findings,
            completeness: scanner.completeness,
        });
    } else {
        (scanner.emit)(ScanEvent::Completed {
            entries,
            findings,
            completeness: scanner.completeness,
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "cargo_temp_tests.rs"]
mod tests;
