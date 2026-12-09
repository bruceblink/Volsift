//! Immutable, independently supplied startup binding for trusted journal roots.
//! This is an identity comparison contract, not an authenticated external
//! monotonic counter. A trusted caller must persist the enrollment digest
//! independently and never silently reenroll after loss or mismatch.

use super::{
    AbsoluteChain, ConfiguredJournalStore, FileSink, JournalError, NativePath, chain_overlaps,
    digest, frame, inventory::StoreAdmission, object_key, open_file_sink, private_store,
    same_chain, valid_file,
};
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use serde::Serialize;
use std::{fs::File, io::Write, os::unix::fs::MetadataExt, path::Path};

const NAME: &str = "store-binding-v1";
const MAX_BINDING_BYTES: usize = 2048;

#[derive(Serialize)]
struct RootFingerprint {
    path: NativePath,
    // Mount IDs on Linux are runtime observations and may change at reboot.
    // Persistent comparison is intentionally limited to device/inode and
    // native path of the complete ordered ancestor chain.
    ancestors: Vec<(u64, u64)>,
}

fn fingerprint(root: &AbsoluteChain) -> Result<String, JournalError> {
    let value = RootFingerprint {
        path: NativePath::from_path(&root.path),
        ancestors: root
            .dirs
            .iter()
            .map(|dir| object_key(&dir.identity))
            .collect(),
    };
    let bytes = serde_json::to_vec(&value).map_err(|_| JournalError::InvalidStore)?;
    Ok(digest(&bytes))
}

#[derive(Serialize)]
struct BindingRecord {
    version: u32,
    platform: &'static str,
    uid: u32,
    active_sha256: String,
    archive_sha256: String,
    index_sha256: String,
    anchor_sha256: String,
}

fn record(
    config: &ConfiguredJournalStore,
    anchor: &AbsoluteChain,
) -> Result<Vec<u8>, JournalError> {
    if [&config.active, &config.archive, &config.index]
        .into_iter()
        .any(|root| chain_overlaps(root, anchor))
    {
        return Err(JournalError::InvalidStore);
    }
    let bytes = frame(&BindingRecord {
        version: 1,
        platform: std::env::consts::OS,
        uid: rustix::process::geteuid().as_raw(),
        active_sha256: fingerprint(&config.active)?,
        archive_sha256: fingerprint(&config.archive)?,
        index_sha256: fingerprint(&config.index)?,
        anchor_sha256: fingerprint(anchor)?,
    })?
    .0;
    if bytes.len() > MAX_BINDING_BYTES {
        return Err(JournalError::Budget);
    }
    Ok(bytes)
}

fn verify_file(sink: &FileSink) -> Result<(), JournalError> {
    sink.check_live()?;
    let m = sink
        .file
        .metadata()
        .map_err(|_| JournalError::InvalidStore)?;
    if m.len() > MAX_BINDING_BYTES as u64
        || m.dev() != sink.store.root().identity.device
        || super::super::super::mount_marker(&sink.file)? != sink.store.root().identity.mount
    {
        return Err(JournalError::InvalidStore);
    }
    Ok(())
}

fn read_record(root: &AbsoluteChain) -> Result<Vec<u8>, JournalError> {
    let store = ConfiguredJournalStore::reopen(root)?;
    let stat = fs::statat(&store.root().file, NAME, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|_| JournalError::Unavailable)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(JournalError::InvalidStore);
    }
    let sink = open_file_sink(store, NAME.to_owned())?;
    verify_file(&sink)?;
    let m = sink
        .file
        .metadata()
        .map_err(|_| JournalError::InvalidStore)?;
    #[allow(clippy::unnecessary_cast, reason = "platform stat widths differ")]
    if (stat.st_dev as u64, stat.st_ino as u64) != (m.dev(), m.ino()) {
        return Err(JournalError::InvalidStore);
    }
    let bytes = sink.read_bytes()?;
    verify_file(&sink)?;
    if bytes.len() > MAX_BINDING_BYTES {
        return Err(JournalError::Budget);
    }
    Ok(bytes)
}

pub(super) struct BoundStoreAnchor {
    pub(super) root: AbsoluteChain,
    bytes: Vec<u8>,
}

impl BoundStoreAnchor {
    pub(super) fn revalidate(&self) -> Result<(), JournalError> {
        if read_record(&self.root)? != self.bytes {
            return Err(JournalError::InvalidStore);
        }
        Ok(())
    }
}

impl ConfiguredJournalStore {
    /// Explicit one-time enrollment into a fourth pre-provisioned private
    /// directory. Returns the exact record SHA-256 for independent trusted
    /// persistence; does not return an admitted configuration. Never call
    /// enrollment as a fallback for a failed open_bound.
    pub fn enroll(
        active: &Path,
        archive: &Path,
        index: &Path,
        anchor: &Path,
    ) -> Result<String, JournalError> {
        let config = Self::open(active, archive, index)?;
        let anchor = private_store(anchor)?;
        let bytes = record(&config, &anchor)?;
        let _lock = StoreAdmission::lock(&anchor)?;
        config.revalidate()?;
        let store = Self::reopen(&anchor)?;
        let file = File::from(
            fs::openat(
                &store.root().file,
                NAME,
                OFlags::RDWR
                    | OFlags::CREATE
                    | OFlags::EXCL
                    | OFlags::NOFOLLOW
                    | OFlags::CLOEXEC
                    | OFlags::NONBLOCK,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|_| JournalError::Unavailable)?,
        );
        valid_file(&file)?;
        file.try_lock().map_err(|_| JournalError::Unavailable)?;
        let mut sink = FileSink {
            store,
            name: NAME.to_owned(),
            file,
            expected_len: 0,
        };
        let mut persist = || -> Result<(), JournalError> {
            verify_file(&sink)?;
            sink.file
                .write_all(&bytes)
                .and_then(|_| sink.file.sync_all())
                .map_err(|_| JournalError::PersistenceUncertain)?;
            sink.store
                .root()
                .file
                .sync_all()
                .map_err(|_| JournalError::PersistenceUncertain)?;
            if sink.read_bytes()? != bytes {
                return Err(JournalError::InvalidStore);
            }
            verify_file(&sink)?;
            config.revalidate()?;
            if record(&config, &anchor)? != bytes {
                return Err(JournalError::InvalidStore);
            }
            Ok(())
        };
        persist().map_err(|_| JournalError::PersistenceUncertain)?;
        Ok(digest(&bytes))
    }

    /// Only public constructor of a usable configuration. The expected
    /// digest must come from independent trusted persistence, never from
    /// the current record itself. Missing, changed or substituted roots
    /// fail closed; no automatic reenrollment or repair occurs.
    pub fn open_bound(
        active: &Path,
        archive: &Path,
        index: &Path,
        anchor: &Path,
        expected_sha256: &str,
    ) -> Result<Self, JournalError> {
        let mut config = Self::open(active, archive, index)?;
        let root = private_store(anchor)?;
        let bytes = record(&config, &root)?;
        if digest(&bytes) != expected_sha256 || read_record(&root)? != bytes {
            return Err(JournalError::InvalidStore);
        }
        let current = private_store(&root.path)?;
        if !same_chain(&root.dirs, &current.dirs) {
            return Err(JournalError::InvalidStore);
        }
        config.binding = Some(BoundStoreAnchor { root, bytes });
        config.revalidate()?;
        Ok(config)
    }
}
