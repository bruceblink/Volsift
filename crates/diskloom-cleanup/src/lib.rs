//! P4 清理执行器。
//!
//! 清理执行器要求调用方先取得独立的写授权和执行确认。每个目录在执行前
//! 都会重新检查路径边界、目录类型和文件身份。实际移动使用同卷 `rename`，
//! 操作过程保存可恢复收据，失败或取消会保留逐项结果。

pub mod access;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod filesystem;
mod receipt;

use std::{
    env,
    fs::{self, Metadata},
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use diskloom_core::cleanup::{CleanupDestination, CleanupPlan};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use receipt::{
    FileReceiptStore, MemoryReceiptStore, OperationReceipt, ReceiptEntryView, ReceiptStore,
};

/// 清理条目在执行或恢复中的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryState {
    /// 尚未尝试移动。
    Pending,
    /// 已经移动到目标目录。
    Moved,
    /// 移动失败。
    Failed,
    /// 因用户取消而未执行。
    Cancelled,
    /// 已从目标目录恢复到源路径。
    Restored,
    /// 恢复操作失败。
    RecoveryFailed,
}

/// 整个清理操作的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperationState {
    /// 收据已创建，尚未执行条目。
    Prepared,
    /// 部分条目成功，至少一个条目失败。
    Partial,
    /// 所有条目都已成功移动。
    Completed,
    /// 操作由用户取消。
    Cancelled,
    /// 没有条目移动成功。
    Failed,
    /// 所有已移动条目都已恢复。
    Restored,
    /// 恢复过程中仍有条目失败。
    RecoveryPartial,
}

/// 清理操作允许使用的目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupTarget {
    /// 使用当前用户的系统回收站目录。
    SystemTrash,
    /// 使用用户明确提供的隔离目录。
    Quarantine(PathBuf),
}

/// 一次明确的写授权。
///
/// 桌面层应在独立的写入确认动作之后创建此对象。对象只允许用于与授权
/// 根目录相同的清理计划，不能把某个目录的授权转用于其他扫描范围。
#[derive(Debug)]
pub struct WriteGrant {
    root: PathBuf,
}

impl WriteGrant {
    /// 根据用户已经确认的根目录创建写授权。
    pub fn confirm(root: impl Into<PathBuf>) -> Result<Self, CleanupError> {
        let root = root.into();
        if !root.is_absolute() || !is_clean_path(&root) {
            return Err(CleanupError::InvalidRoot);
        }
        let metadata = fs::symlink_metadata(&root).map_err(map_source_error)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(CleanupError::InvalidRoot);
        }
        Ok(Self { root })
    }

    /// 返回写授权的根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// 取消一个正在运行的清理任务。
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    /// 创建未取消的令牌。
    pub fn new() -> Self {
        Self::default()
    }

    /// 请求停止后续条目。
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// 检查是否已经请求取消。
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// 在执行前捕获的独立确认。
#[derive(Debug)]
pub struct ConfirmedCleanup {
    operation_id: Uuid,
    root: PathBuf,
    root_identity: EntryIdentity,
    // Keep the original directory objects alive until confirmation is consumed.
    #[cfg(unix)]
    _root_pin: fs::File,
    target_base: PathBuf,
    report_revision: u64,
    entries: Vec<ConfirmedEntry>,
}

impl ConfirmedCleanup {
    /// 返回本次执行的唯一操作标识。
    pub fn operation_id(&self) -> Uuid {
        self.operation_id
    }
}

#[derive(Debug)]
struct ConfirmedEntry {
    source_index: usize,
    source: PathBuf,
    identity: EntryIdentity,
    #[cfg(unix)]
    _pin: fs::File,
}

/// 单次执行的结果。
#[derive(Debug)]
pub struct ExecutionReport {
    receipt: OperationReceipt,
    /// 成功移动的条目数。
    pub moved: usize,
    /// 移动失败的条目数。
    pub failed: usize,
    /// 是否因取消而停止处理后续条目。
    pub cancelled: bool,
}

impl ExecutionReport {
    /// 返回持久化收据。
    pub fn receipt(&self) -> &OperationReceipt {
        &self.receipt
    }

    /// 消费结果并取得收据。
    pub fn into_receipt(self) -> OperationReceipt {
        self.receipt
    }
}

/// 恢复操作的结果。
#[derive(Debug)]
pub struct RecoveryReport {
    receipt: OperationReceipt,
    /// 成功恢复的条目数。
    pub restored: usize,
    /// 恢复失败的条目数。
    pub failed: usize,
    /// 是否因取消而停止处理后续条目。
    pub cancelled: bool,
}

impl RecoveryReport {
    /// 返回更新后的收据。
    pub fn receipt(&self) -> &OperationReceipt {
        &self.receipt
    }
}

/// 清理执行器的纯函数入口。
pub struct CleanupExecutor;

impl CleanupExecutor {
    /// 在独立确认动作之后冻结实时文件身份。
    pub fn confirm(
        plan: &CleanupPlan,
        grant: WriteGrant,
        target: CleanupTarget,
    ) -> Result<ConfirmedCleanup, CleanupError> {
        if grant.root() != plan.root() {
            return Err(CleanupError::GrantRootMismatch);
        }
        if !plan.assessment().can_confirm() {
            return Err(CleanupError::PlanNotExecutable);
        }
        if !target_matches_plan(&target, plan.destination()) {
            return Err(CleanupError::TargetMismatch);
        }
        #[cfg(unix)]
        let (root_identity, root_pin) = pin_directory(plan.root())?;
        #[cfg(not(unix))]
        let root_identity = snapshot_directory(plan.root())?;
        let operation_id = Uuid::new_v4();
        let target_base = resolve_target_base(plan.root(), &target)?;
        validate_target_base(plan.root(), &target_base)?;
        ensure_same_device(plan.root(), &target_base)?;
        let mut entries = Vec::with_capacity(plan.entries().len());
        for entry in plan.entries() {
            let source = entry.finding().path.clone();
            validate_source_path(plan.root(), &source)?;
            #[cfg(unix)]
            let (identity, pin) = pin_directory(&source)?;
            #[cfg(not(unix))]
            let identity = snapshot_directory(&source)?;
            entries.push(ConfirmedEntry {
                source_index: entry.source_index(),
                identity,
                #[cfg(unix)]
                _pin: pin,
                source,
            });
        }
        Ok(ConfirmedCleanup {
            operation_id,
            root: plan.root().to_path_buf(),
            root_identity,
            #[cfg(unix)]
            _root_pin: root_pin,
            target_base,
            report_revision: plan.report_revision(),
            entries,
        })
    }

    /// 执行一次带收据的同卷隔离移动。
    pub fn execute<S: ReceiptStore>(
        confirmed: ConfirmedCleanup,
        store: &S,
        cancellation: &CancellationToken,
    ) -> Result<ExecutionReport, CleanupError> {
        let target_root = operation_root(&confirmed.target_base, confirmed.operation_id);
        let mut receipt = new_receipt(&confirmed, &target_root);
        store.save(&receipt)?;
        if let Err(error) = fs::create_dir_all(&target_root) {
            receipt.state = OperationState::Failed;
            set_receipt_error(&mut receipt, error.to_string());
            store.save(&receipt)?;
            return Err(CleanupError::TargetIo(error.to_string()));
        }
        if !same_object(
            &snapshot_directory(&confirmed.root)?,
            &confirmed.root_identity,
        ) {
            return Err(CleanupError::RootChanged);
        }
        let mut moved = 0;
        let mut failed = 0;
        let mut cancelled = false;
        for index in 0..confirmed.entries.len() {
            if cancellation.is_cancelled() {
                cancelled = true;
                mark_pending_cancelled(&mut receipt, index);
                break;
            }
            let entry = &confirmed.entries[index];
            let destination = receipt.entries[index].destination.to_path();
            match move_one(entry, &confirmed.root, &destination) {
                Ok(()) => {
                    receipt.entries[index].state = EntryState::Moved;
                    moved += 1;
                }
                Err(error) => {
                    receipt.entries[index].state = EntryState::Failed;
                    receipt.entries[index].error = Some(error.to_string());
                    failed += 1;
                }
            }
            receipt.updated_at = unix_seconds();
            store.save(&receipt)?;
        }
        if cancelled {
            receipt.state = OperationState::Cancelled;
        } else if failed > 0 {
            receipt.state = if moved > 0 {
                OperationState::Partial
            } else {
                OperationState::Failed
            };
        } else {
            receipt.state = OperationState::Completed;
        }
        receipt.updated_at = unix_seconds();
        store.save(&receipt)?;
        Ok(ExecutionReport {
            receipt,
            moved,
            failed,
            cancelled,
        })
    }

    /// 从收据中恢复已经移动的条目。
    pub fn recover<S: ReceiptStore>(
        store: &S,
        operation_id: Uuid,
        grant: WriteGrant,
        cancellation: &CancellationToken,
    ) -> Result<RecoveryReport, CleanupError> {
        let mut receipt = store
            .load(operation_id)?
            .ok_or(CleanupError::ReceiptNotFound)?;
        if grant.root() != receipt.root().as_path() {
            return Err(CleanupError::GrantRootMismatch);
        }
        let mut restored = 0;
        let mut failed = 0;
        let mut cancelled = false;
        for index in 0..receipt.entries.len() {
            if cancellation.is_cancelled() {
                cancelled = true;
                break;
            }
            if receipt.entries[index].state != EntryState::Moved {
                continue;
            }
            let source = receipt.entries[index].source.to_path();
            let destination = receipt.entries[index].destination.to_path();
            let result = restore_one(&source, &destination, &receipt.entries[index].identity);
            match result {
                Ok(()) => {
                    receipt.entries[index].state = EntryState::Restored;
                    restored += 1;
                }
                Err(error) => {
                    receipt.entries[index].state = EntryState::RecoveryFailed;
                    receipt.entries[index].error = Some(error.to_string());
                    failed += 1;
                }
            }
            receipt.updated_at = unix_seconds();
            store.save(&receipt)?;
        }
        receipt.state = if cancelled || failed > 0 {
            OperationState::RecoveryPartial
        } else {
            OperationState::Restored
        };
        receipt.updated_at = unix_seconds();
        store.save(&receipt)?;
        Ok(RecoveryReport {
            receipt,
            restored,
            failed,
            cancelled,
        })
    }
}

/// 文件身份快照，用于执行前后的实时校验。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryIdentity {
    kind: EntryKind,
    length: u64,
    modified_ns: Option<u128>,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

impl EntryIdentity {
    /// 返回对象类型。
    pub fn kind(&self) -> EntryKind {
        self.kind
    }

    /// 返回元数据长度。
    pub fn length(&self) -> u64 {
        self.length
    }
}

/// 受保护条目的文件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    /// 经过扫描规则确认的目录条目。
    Directory,
}

/// 可预期的清理失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CleanupError {
    /// 计划未通过只读一致性检查。
    #[error("cleanup plan is not executable")]
    PlanNotExecutable,
    /// 计划和写授权根目录不一致。
    #[error("write grant root does not match cleanup plan")]
    GrantRootMismatch,
    /// 计划和目标类型不一致。
    #[error("cleanup target does not match cleanup plan")]
    TargetMismatch,
    /// 根目录缺失或不满足绝对路径约束。
    #[error("cleanup root is invalid")]
    InvalidRoot,
    /// 条目路径不在当前扫描根目录下。
    #[error("cleanup source path is outside the selected root")]
    OutsideRoot,
    /// 条目不是实际目录或是符号链接。
    #[error("cleanup source is not a regular directory")]
    InvalidSource,
    /// 实时文件身份已变化。
    #[error("cleanup source identity changed")]
    SourceChanged,
    /// 根目录身份已变化。
    #[error("cleanup root identity changed")]
    RootChanged,
    /// 目标目录无效或在源目录内部。
    #[error("cleanup target directory is invalid")]
    InvalidTarget,
    /// 目标目录和源目录不在同一文件系统。
    #[error("cleanup target is on another filesystem")]
    CrossDevice,
    /// 目标路径不适用当前平台。
    #[error("cleanup target is unsupported on this platform")]
    UnsupportedTarget,
    /// 文件系统读取失败。
    #[error("cleanup source I/O failed: {0}")]
    SourceIo(String),
    /// 文件系统移动失败。
    #[error("cleanup move failed: {0}")]
    MoveIo(String),
    /// 文件系统恢复失败。
    #[error("cleanup restore failed: {0}")]
    RestoreIo(String),
    /// 目标目录创建失败。
    #[error("cleanup target I/O failed: {0}")]
    TargetIo(String),
    /// 收据读写失败。
    #[error("cleanup receipt I/O failed: {0}")]
    ReceiptIo(String),
    /// 收据内容无效。
    #[error("cleanup receipt is invalid: {0}")]
    InvalidReceipt(String),
    /// 收据存储不可用。
    #[error("cleanup receipt store is unavailable")]
    ReceiptStoreUnavailable,
    /// 指定操作收据不存在。
    #[error("cleanup receipt was not found")]
    ReceiptNotFound,
}

fn new_receipt(confirmed: &ConfirmedCleanup, target_root: &Path) -> OperationReceipt {
    let entries = confirmed
        .entries
        .iter()
        .map(|entry| receipt::ReceiptEntry {
            source_index: entry.source_index,
            source: receipt::NativePath::from_path(&entry.source),
            destination: receipt::NativePath::from_path(&destination_for(
                target_root,
                entry.source_index,
                &entry.source,
            )),
            identity: entry.identity.clone(),
            state: EntryState::Pending,
            error: None,
        })
        .collect();
    let now = unix_seconds();
    OperationReceipt {
        operation_id: confirmed.operation_id,
        root: receipt::NativePath::from_path(&confirmed.root),
        target_root: receipt::NativePath::from_path(target_root),
        report_revision: confirmed.report_revision,
        entries,
        state: OperationState::Prepared,
        created_at: now,
        updated_at: now,
    }
}

fn destination_for(target_root: &Path, source_index: usize, source: &Path) -> PathBuf {
    let name = source.file_name().unwrap_or_default();
    let mut destination = target_root.join(source_index.to_string());
    destination.push(name);
    destination
}

fn move_one(entry: &ConfirmedEntry, root: &Path, destination: &Path) -> Result<(), CleanupError> {
    validate_source_path(root, &entry.source)?;
    if snapshot_directory(&entry.source)? != entry.identity {
        return Err(CleanupError::SourceChanged);
    }
    if destination.exists() {
        return Err(CleanupError::MoveIo(
            "destination already exists".to_owned(),
        ));
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| CleanupError::TargetIo(error.to_string()))?;
    }
    fs::rename(&entry.source, destination).map_err(|error| {
        if error.raw_os_error() == Some(libc_exdev()) {
            CleanupError::CrossDevice
        } else {
            CleanupError::MoveIo(error.to_string())
        }
    })?;
    if snapshot_directory(destination)? != entry.identity {
        let rollback = fs::rename(destination, &entry.source);
        let detail = rollback.err().map_or_else(
            || "destination identity changed".to_owned(),
            |error| error.to_string(),
        );
        return Err(CleanupError::MoveIo(detail));
    }
    Ok(())
}

fn same_object(current: &EntryIdentity, expected: &EntryIdentity) -> bool {
    #[cfg(unix)]
    {
        current.kind == expected.kind
            && current.device == expected.device
            && current.inode == expected.inode
    }
    #[cfg(not(unix))]
    {
        current.kind == expected.kind
    }
}

fn restore_one(
    source: &Path,
    destination: &Path,
    identity: &EntryIdentity,
) -> Result<(), CleanupError> {
    if source.exists() {
        return Err(CleanupError::RestoreIo(
            "source path is occupied".to_owned(),
        ));
    }
    if snapshot_directory(destination)? != *identity {
        return Err(CleanupError::SourceChanged);
    }
    fs::rename(destination, source).map_err(|error| CleanupError::RestoreIo(error.to_string()))
}

// Retaining a no-follow read-only directory handle prevents reuse of the
// confirmed inode while this in-memory confirmation is alive. This does not
// solve ancestor substitution or the remaining check/rename race, nor does it
// change the persisted receipt identity or the planned P4-B authorization.
#[cfg(unix)]
fn pin_directory(path: &Path) -> Result<(EntryIdentity, fs::File), CleanupError> {
    use std::os::unix::fs::OpenOptionsExt;
    let expected = snapshot_directory(path)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(map_source_error)?;
    let metadata = file.metadata().map_err(map_source_error)?;
    if !metadata.is_dir()
        || identity_from_metadata(&metadata) != expected
        || snapshot_directory(path)? != expected
    {
        return Err(CleanupError::SourceChanged);
    }
    Ok((expected, file))
}

fn snapshot_directory(path: &Path) -> Result<EntryIdentity, CleanupError> {
    let metadata = fs::symlink_metadata(path).map_err(map_source_error)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(CleanupError::InvalidSource);
    }
    Ok(identity_from_metadata(&metadata))
}

fn identity_from_metadata(metadata: &Metadata) -> EntryIdentity {
    #[cfg(unix)]
    let (device, inode) = {
        use std::os::unix::fs::MetadataExt;
        (metadata.dev(), metadata.ino())
    };
    EntryIdentity {
        kind: EntryKind::Directory,
        length: metadata.len(),
        modified_ns: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos()),
        #[cfg(unix)]
        device,
        #[cfg(unix)]
        inode,
    }
}

fn validate_source_path(root: &Path, source: &Path) -> Result<(), CleanupError> {
    if !source.is_absolute() || !is_clean_path(source) || source == root {
        return Err(CleanupError::InvalidSource);
    }
    if !source.starts_with(root) {
        return Err(CleanupError::OutsideRoot);
    }
    Ok(())
}

fn validate_target_base(root: &Path, target: &Path) -> Result<(), CleanupError> {
    if !target.is_absolute() || !is_clean_path(target) || target == root || target.starts_with(root)
    {
        return Err(CleanupError::InvalidTarget);
    }
    if let Ok(metadata) = fs::symlink_metadata(target) {
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(CleanupError::InvalidTarget);
        }
    } else if let Some(parent) = target.parent() {
        let parent_metadata = fs::symlink_metadata(parent).map_err(map_source_error)?;
        if !parent_metadata.is_dir() || parent_metadata.file_type().is_symlink() {
            return Err(CleanupError::InvalidTarget);
        }
    }
    Ok(())
}

fn resolve_target_base(root: &Path, target: &CleanupTarget) -> Result<PathBuf, CleanupError> {
    match target {
        CleanupTarget::SystemTrash => system_trash_directory(root),
        CleanupTarget::Quarantine(path) => Ok(path.clone()),
    }
}

fn system_trash_directory(_root: &Path) -> Result<PathBuf, CleanupError> {
    #[cfg(target_os = "linux")]
    {
        let data = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
            .ok_or(CleanupError::UnsupportedTarget)?;
        Ok(data.join("Trash/files"))
    }
    #[cfg(target_os = "macos")]
    {
        env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".Trash"))
            .ok_or(CleanupError::UnsupportedTarget)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Err(CleanupError::UnsupportedTarget)
    }
}

fn operation_root(target_base: &Path, operation_id: Uuid) -> PathBuf {
    target_base.join(".diskloom").join(operation_id.to_string())
}

fn ensure_same_device(root: &Path, target: &Path) -> Result<(), CleanupError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let root_device = fs::symlink_metadata(root).map_err(map_source_error)?.dev();
        let mut current = target;
        while !current.exists() {
            current = current.parent().ok_or(CleanupError::InvalidTarget)?;
        }
        let target_device = fs::symlink_metadata(current)
            .map_err(map_source_error)?
            .dev();
        if root_device != target_device {
            return Err(CleanupError::CrossDevice);
        }
    }
    Ok(())
}

fn target_matches_plan(target: &CleanupTarget, destination: CleanupDestination) -> bool {
    matches!(
        (target, destination),
        (CleanupTarget::SystemTrash, CleanupDestination::SystemTrash)
            | (CleanupTarget::Quarantine(_), CleanupDestination::Quarantine)
    )
}

fn is_clean_path(path: &Path) -> bool {
    !path
        .components()
        .any(|component| component == Component::ParentDir)
}

fn map_source_error(error: std::io::Error) -> CleanupError {
    match error.kind() {
        ErrorKind::NotFound => CleanupError::SourceIo("source path is missing".to_owned()),
        _ => CleanupError::SourceIo(error.to_string()),
    }
}

fn mark_pending_cancelled(receipt: &mut OperationReceipt, from: usize) {
    for entry in receipt.entries.iter_mut().skip(from) {
        if entry.state == EntryState::Pending {
            entry.state = EntryState::Cancelled;
        }
    }
    receipt.updated_at = unix_seconds();
}

fn set_receipt_error(receipt: &mut OperationReceipt, error: String) {
    if let Some(entry) = receipt
        .entries
        .iter_mut()
        .find(|entry| entry.error.is_none())
    {
        entry.state = EntryState::Failed;
        entry.error = Some(error);
    }
    receipt.updated_at = unix_seconds();
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn libc_exdev() -> i32 {
    #[cfg(unix)]
    {
        libc::EXDEV
    }
    #[cfg(not(unix))]
    {
        -1
    }
}

#[cfg(test)]
mod tests;
