//! macOS 临时 Cargo 目录的识别依据和使用状态检查。
//!
//! 只有专用临时目录流程调用这些检查。路径和标记不能授予写权限，
//! 执行器仍须独立核验所选目录及其内容。

use std::{
    ffi::OsString,
    fs::{self, File, Metadata},
    io::{self, Read},
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    sync::OnceLock,
    time::{Duration, SystemTime},
};

use diskloom_core::{Confidence, FindingCategory};
use rustix::{
    fs::{self as rfs, FlockOperation, Mode, OFlags},
    process::geteuid,
};

use super::RuleMatch;

mod process;
pub use process::ProcessSnapshot;

/// 允许单独复核的 Cargo 缓存子目录。
pub const CACHE_NAMES: [&str; 4] = ["incremental", "build", "deps", ".fingerprint"];
/// 临时 Cargo 编译缓存的规则说明。
pub const RULE: RuleMatch = RuleMatch {
    rule_id: "rust.temp_cache",
    category: FindingCategory::GeneratedArtifact,
    confidence: Confidence::High,
    reason: "临时目录中的 Cargo 编译缓存，清理后相关项目需要重新编译",
};

const TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.";
const LOCKS: [&str; 3] = [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"];
const MIN_AGE: Duration = Duration::from_secs(24 * 60 * 60);

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// 返回系统指定的临时目录。忽略调用者传入的 TMPDIR。
pub fn temp_roots() -> Vec<PathBuf> {
    static ROOTS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let mut roots = vec![PathBuf::from("/private/tmp")];
            if let Ok(output) = std::process::Command::new("/usr/bin/getconf")
                .arg("DARWIN_USER_TEMP_DIR")
                .output()
                && output.status.success()
            {
                let bytes = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
                let path = PathBuf::from(OsString::from_vec(bytes.to_vec()));
                if (path.starts_with("/var/folders") || path.starts_with("/private/var/folders"))
                    && let Ok(path) = path.canonicalize()
                    && path.starts_with("/private/var/folders")
                    && path.file_name().is_some_and(|name| name == "T")
                    && fs::symlink_metadata(&path)
                        .is_ok_and(|m| m.is_dir() && m.uid() == geteuid().as_raw())
                {
                    roots.push(path);
                }
            }
            roots
        })
        .clone()
}

/// 判断元数据的修改时间是否至少在 24 小时前。未来时间或不可读取时间均不符合。
pub fn old_enough(metadata: &Metadata) -> bool {
    metadata
        .modified()
        .ok()
        .and_then(|time| SystemTime::now().duration_since(time).ok())
        .is_some_and(|age| age >= MIN_AGE)
}

fn owned_dir(path: &Path, device: u64) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.uid() != geteuid().as_raw() || metadata.dev() != device {
        return Err(invalid("临时目录身份或卷不匹配"));
    }
    Ok(())
}

fn regular(path: &Path, device: u64) -> io::Result<Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file()
        || metadata.uid() != geteuid().as_raw()
        || metadata.dev() != device
        || metadata.nlink() != 1
    {
        return Err(invalid("临时 Cargo 标记不是当前用户的独立普通文件"));
    }
    Ok(metadata)
}

// O_NOFOLLOW 保证打开的文件本身不是链接，并核对打开前后的身份。
fn open_regular(path: &Path, device: u64, flags: OFlags) -> io::Result<File> {
    let before = regular(path, device)?;
    let fd = rfs::open(
        path,
        flags | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )?;
    let file = File::from(fd);
    let after = file.metadata()?;
    if before.dev() != after.dev() || before.ino() != after.ino() || after.nlink() != 1 {
        return Err(invalid("临时 Cargo 标记已变化"));
    }
    Ok(file)
}

/// 核对 Cargo 根的路径、所有者、卷和生成标记，不检查目录年龄。
/// 清理后仍可用于验证收据及恢复。
pub fn check_root(root: &Path) -> io::Result<()> {
    if !root.is_absolute()
        || root
            .components()
            .any(|c| !matches!(c, Component::RootDir | Component::Normal(_)))
    {
        return Err(invalid("临时 Cargo 根路径无效"));
    }
    // lsof 使用文本路径，拒绝无法可靠比较的根名称。
    if !root
        .to_str()
        .is_some_and(|s| s.chars().all(|c| !c.is_control() && c != '\\'))
    {
        return Err(invalid("临时 Cargo 根路径无法核验"));
    }
    let base = temp_roots()
        .into_iter()
        .find(|base| root != base && root.starts_with(base))
        .ok_or_else(|| invalid("路径不在系统临时目录内"))?;
    let device = fs::symlink_metadata(&base)?.dev();
    let relative = root
        .strip_prefix(&base)
        .map_err(|_| invalid("临时目录路径无效"))?;
    if relative.components().count() > 5 {
        return Err(invalid("临时 Cargo 根超出查找范围"));
    }
    let mut current = base;
    for component in relative.components() {
        current.push(component.as_os_str());
        owned_dir(&current, device)?;
    }
    owned_dir(&root.join("debug"), device)?;
    for path in [root.join(".git"), root.join("debug/.git")] {
        match fs::symlink_metadata(path) {
            Ok(_) => return Err(invalid("临时 Cargo 根包含版本控制数据")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    regular(&root.join(".rustc_info.json"), device)?;
    let mut tag = open_regular(&root.join("CACHEDIR.TAG"), device, OFlags::RDONLY)?;
    let mut prefix = vec![0; TAG.len()];
    tag.read_exact(&mut prefix)?;
    if prefix != TAG {
        return Err(invalid("缺少 Cargo 生成的缓存标记"));
    }
    let mut found = false;
    for name in LOCKS {
        let path = root.join("debug").join(name);
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                regular(&path, device)?;
                found |= name == ".cargo-lock";
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if !found {
        return Err(invalid("缺少 Cargo 构建锁文件"));
    }
    Ok(())
}

/// 按允许的子目录名和 Cargo 根证据识别候选。
pub fn classify(path: &Path) -> Option<RuleMatch> {
    let name = path.file_name()?.to_str()?;
    if !CACHE_NAMES.contains(&name) || path.parent()?.file_name()? != "debug" {
        return None;
    }
    let root = path.parent()?.parent()?;
    check_root(root).ok()?;
    Some(RULE)
}

/// 核验 Cargo 锁和其他进程占用，供发现及执行前检查调用。
pub fn check_idle(root: &Path) -> io::Result<()> {
    ProcessSnapshot::capture()?.check(root)
}

impl ProcessSnapshot {
    /// 核验一个 Cargo 根。调用者可在同次只读发现中复用进程快照。
    pub fn check(&self, root: &Path) -> io::Result<()> {
        check_root(root)?;
        let device = fs::symlink_metadata(root)?.dev();
        for name in ["", "CACHEDIR.TAG", ".rustc_info.json"] {
            if !old_enough(&fs::symlink_metadata(root.join(name))?) {
                return Err(invalid("临时 Cargo 根在 24 小时内有变化"));
            }
        }
        for name in LOCKS {
            let path = root.join("debug").join(name);
            match fs::symlink_metadata(&path) {
                Ok(metadata) if old_enough(&metadata) => {}
                Ok(_) => return Err(invalid("Cargo 锁在 24 小时内有变化")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            }
            let file = open_regular(&path, device, OFlags::RDWR)?;
            // Cargo 的平台实现可能使用 flock 或 fcntl。两个锁都必须能立即取得。
            rfs::flock(&file, FlockOperation::NonBlockingLockExclusive)?;
            rfs::flock(&file, FlockOperation::NonBlockingUnlock)?;
            rfs::fcntl_lock(&file, FlockOperation::NonBlockingLockExclusive)?;
            rfs::fcntl_lock(&file, FlockOperation::NonBlockingUnlock)?;
        }
        self.check_paths(root)
    }
}

#[cfg(test)]
mod tests {
    include!("cargo_temp_tests.rs");
}
