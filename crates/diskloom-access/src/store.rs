use std::{
    fs::{self, DirBuilder, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use crate::{AccessError, Catalog, CatalogStore, record::MAX_CATALOG_BYTES};

const CATALOG_NAME: &str = "grants.json";
const LOCK_NAME: &str = "grants.lock";

/// Private Unix catalog store for app-scoped bookmarks.
///
/// The caller supplies an absolute, trusted app-specific Application Support
/// directory, isolated from Developer ID installations. Its parent must
/// already exist. The exclusive advisory lock is held for this store's
/// lifetime. This is not a defense against a malicious same-user process.
pub struct FileStore {
    directory: PathBuf,
    _lock: File,
}

fn private_file(metadata: &Metadata) -> bool {
    metadata.is_file() && metadata.mode() & 0o777 == 0o600 && metadata.nlink() == 1
}

impl FileStore {
    /// Open or create the private store directory and take an exclusive lock.
    ///
    /// Existing permissive directories, symlinks, nonregular files and hard
    /// links are rejected; this API does not silently repair their permissions.
    pub fn open(directory: impl AsRef<Path>) -> Result<Self, AccessError> {
        let directory = directory.as_ref();
        if !directory.is_absolute() || directory.parent().is_none() {
            return Err(AccessError::InvalidDirectory);
        }
        match DirBuilder::new().mode(0o700).create(directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(AccessError::PersistenceFailed),
        }
        let metadata =
            fs::symlink_metadata(directory).map_err(|_| AccessError::PersistenceFailed)?;
        if !metadata.is_dir() || metadata.mode() & 0o777 != 0o700 {
            return Err(AccessError::InvalidCatalog);
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(directory.join(LOCK_NAME))
            .map_err(|_| AccessError::StoreLocked)?;
        if !private_file(&lock.metadata().map_err(|_| AccessError::StoreLocked)?) {
            return Err(AccessError::InvalidCatalog);
        }
        lock.try_lock().map_err(|_| AccessError::StoreLocked)?;
        Ok(Self {
            directory: directory.to_path_buf(),
            _lock: lock,
        })
    }

    fn read_catalog(&self) -> Result<Catalog, AccessError> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.directory.join(CATALOG_NAME))
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Catalog::default());
            }
            Err(_) => return Err(AccessError::InvalidCatalog),
        };
        let metadata = file.metadata().map_err(|_| AccessError::InvalidCatalog)?;
        if !private_file(&metadata) || metadata.len() > MAX_CATALOG_BYTES as u64 {
            return Err(AccessError::InvalidCatalog);
        }
        let mut bytes = Vec::new();
        file.take(MAX_CATALOG_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| AccessError::InvalidCatalog)?;
        Catalog::decode(&bytes)
    }

    fn write_catalog(&self, catalog: &Catalog) -> Result<(), AccessError> {
        let bytes = catalog.encode()?;
        // Refuse an invalid destination; never overwrite an unrecognized or
        // externally replaced object merely to make a save appear successful.
        match fs::symlink_metadata(self.directory.join(CATALOG_NAME)) {
            Ok(metadata) if !private_file(&metadata) => return Err(AccessError::InvalidCatalog),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(AccessError::PersistenceFailed),
        }
        let mut temp = tempfile::Builder::new()
            .prefix(".grants-")
            .tempfile_in(&self.directory)
            .map_err(|_| AccessError::PersistenceFailed)?;
        if !private_file(
            &temp
                .as_file()
                .metadata()
                .map_err(|_| AccessError::PersistenceFailed)?,
        ) {
            return Err(AccessError::PersistenceFailed);
        }
        temp.write_all(&bytes)
            .map_err(|_| AccessError::PersistenceFailed)?;
        temp.as_file()
            .sync_all()
            .map_err(|_| AccessError::PersistenceFailed)?;
        temp.persist(self.directory.join(CATALOG_NAME))
            .map_err(|_| AccessError::PersistenceFailed)?;
        // A rename followed by a failed directory sync has an uncertain
        // durable outcome. The broker blocks admission until a retry succeeds.
        File::open(&self.directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|_| AccessError::PersistenceFailed)
    }
}

impl CatalogStore for FileStore {
    fn load(&mut self) -> Result<Catalog, AccessError> {
        self.read_catalog()
    }

    fn replace(&mut self, catalog: &Catalog) -> Result<(), AccessError> {
        self.write_catalog(catalog)
    }
}
