//! 清理操作收据及其持久化实现。

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{CleanupError, EntryIdentity, EntryState, OperationState};

/// 在收据中保存原生路径，避免通过 UTF-8 转换丢失非 Unicode 路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NativePath {
    #[cfg(unix)]
    bytes: Vec<u8>,
    #[cfg(windows)]
    wide: Vec<u16>,
}

impl NativePath {
    pub(crate) fn from_path(path: &Path) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Self {
                bytes: path.as_os_str().as_bytes().to_vec(),
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            Self {
                wide: path.as_os_str().encode_wide().collect(),
            }
        }
    }

    pub(crate) fn to_path(&self) -> PathBuf {
        #[cfg(unix)]
        {
            use std::{ffi::OsString, os::unix::ffi::OsStringExt};
            PathBuf::from(OsString::from_vec(self.bytes.clone()))
        }
        #[cfg(windows)]
        {
            use std::{ffi::OsString, os::windows::ffi::OsStringExt};
            PathBuf::from(OsString::from_wide(&self.wide))
        }
    }
}

/// 一个待处理的清理条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ReceiptEntry {
    pub(crate) source_index: usize,
    pub(crate) source: NativePath,
    pub(crate) destination: NativePath,
    pub(crate) identity: EntryIdentity,
    pub(crate) state: EntryState,
    pub(crate) error: Option<String>,
}

/// 可恢复清理操作的持久化收据。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationReceipt {
    pub(crate) operation_id: Uuid,
    pub(crate) root: NativePath,
    pub(crate) target_root: NativePath,
    pub(crate) report_revision: u64,
    pub(crate) entries: Vec<ReceiptEntry>,
    pub(crate) state: OperationState,
    pub(crate) created_at: u64,
    pub(crate) updated_at: u64,
}

impl OperationReceipt {
    /// 返回操作标识。
    pub fn operation_id(&self) -> Uuid {
        self.operation_id
    }

    /// 返回操作根目录。
    pub fn root(&self) -> PathBuf {
        self.root.to_path()
    }

    /// 返回本次操作使用的目标根目录。
    pub fn target_root(&self) -> PathBuf {
        self.target_root.to_path()
    }

    /// 返回生成收据时使用的清理计划版本。
    pub fn report_revision(&self) -> u64 {
        self.report_revision
    }

    /// 返回当前操作状态。
    pub fn state(&self) -> OperationState {
        self.state
    }

    /// 返回创建时间的 Unix 秒数。
    pub fn created_at(&self) -> u64 {
        self.created_at
    }

    /// 返回最近更新时间的 Unix 秒数。
    pub fn updated_at(&self) -> u64 {
        self.updated_at
    }

    /// 返回收据条目的只读视图。
    pub fn entries(&self) -> impl Iterator<Item = ReceiptEntryView<'_>> {
        self.entries.iter().map(ReceiptEntryView)
    }
}

/// 收据条目的只读视图。
pub struct ReceiptEntryView<'a>(&'a ReceiptEntry);

impl ReceiptEntryView<'_> {
    /// 返回原始报告索引。
    pub fn source_index(&self) -> usize {
        self.0.source_index
    }

    /// 返回源路径。
    pub fn source(&self) -> PathBuf {
        self.0.source.to_path()
    }

    /// 返回目标路径。
    pub fn destination(&self) -> PathBuf {
        self.0.destination.to_path()
    }

    /// 返回实时身份快照。
    pub fn identity(&self) -> &EntryIdentity {
        &self.0.identity
    }

    /// 返回条目状态。
    pub fn state(&self) -> EntryState {
        self.0.state
    }

    /// 返回失败或恢复失败原因。
    pub fn error(&self) -> Option<&str> {
        self.0.error.as_deref()
    }
}

/// 清理操作收据存储接口。
pub trait ReceiptStore {
    /// 读取一个操作收据。不存在时返回 `Ok(None)`。
    fn load(&self, operation_id: Uuid) -> Result<Option<OperationReceipt>, CleanupError>;

    /// 原子保存一个操作收据。
    fn save(&self, receipt: &OperationReceipt) -> Result<(), CleanupError>;
}

/// 基于目录的原子 JSON 收据存储。
#[derive(Debug, Clone)]
pub struct FileReceiptStore {
    directory: PathBuf,
}

impl FileReceiptStore {
    /// 创建收据存储句柄。目录会在首次保存时创建。
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    /// 返回收据目录。
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn receipt_path(&self, operation_id: Uuid) -> PathBuf {
        self.directory.join(format!("{operation_id}.json"))
    }
}

impl ReceiptStore for FileReceiptStore {
    fn load(&self, operation_id: Uuid) -> Result<Option<OperationReceipt>, CleanupError> {
        let path = self.receipt_path(operation_id);
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(CleanupError::ReceiptIo(error.to_string())),
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| CleanupError::InvalidReceipt(error.to_string()))
    }

    fn save(&self, receipt: &OperationReceipt) -> Result<(), CleanupError> {
        fs::create_dir_all(&self.directory)
            .map_err(|error| CleanupError::ReceiptIo(error.to_string()))?;
        let bytes = serde_json::to_vec_pretty(receipt)
            .map_err(|error| CleanupError::InvalidReceipt(error.to_string()))?;
        let temporary =
            self.directory
                .join(format!(".{}.{}.tmp", receipt.operation_id, Uuid::new_v4()));
        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(|error| CleanupError::ReceiptIo(error.to_string()))?;
            use std::io::Write;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|error| CleanupError::ReceiptIo(error.to_string()))?;
            fs::rename(&temporary, self.receipt_path(receipt.operation_id))
                .map_err(|error| CleanupError::ReceiptIo(error.to_string()))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

/// 进程内的收据存储，供桌面会话和测试使用。
#[derive(Debug, Clone, Default)]
pub struct MemoryReceiptStore {
    receipts: Arc<Mutex<BTreeMap<Uuid, OperationReceipt>>>,
}

impl ReceiptStore for MemoryReceiptStore {
    fn load(&self, operation_id: Uuid) -> Result<Option<OperationReceipt>, CleanupError> {
        self.receipts
            .lock()
            .map(|receipts| receipts.get(&operation_id).cloned())
            .map_err(|_| CleanupError::ReceiptStoreUnavailable)
    }

    fn save(&self, receipt: &OperationReceipt) -> Result<(), CleanupError> {
        self.receipts
            .lock()
            .map_err(|_| CleanupError::ReceiptStoreUnavailable)?
            .insert(receipt.operation_id, receipt.clone());
        Ok(())
    }
}
