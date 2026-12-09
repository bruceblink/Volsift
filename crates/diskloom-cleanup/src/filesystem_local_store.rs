//! Fixed local desktop journal store for independent distribution.
//! The trusted caller supplies the account home once at startup. No request
//! path, environment receipt override, sandbox grant or external anchor.
//! Initialization only occurs for a newly created private namespace;
//! incomplete existing state is never repaired or silently re-enrolled.

use super::{
    AbsoluteChain, ConfiguredJournalStore, JournalError, inventory::StoreAdmission, open_file_sink,
    private_store, valid_file,
};
use rustix::{
    fs::{self, AtFlags, FileType, Mode, OFlags},
    io::Errno,
    process::geteuid,
};
use std::{fs::File, io::Write, os::unix::fs::MetadataExt, path::Path};

const DIRECTORY: &str = ".volsift-cleanup-v1";
const DIGEST_FILE: &str = "binding.sha256";
const CHILDREN: [&str; 4] = ["active", "archive", "index", "anchor"];

fn sync(file: &File) -> Result<(), JournalError> {
    file.sync_all()
        .map_err(|_| JournalError::PersistenceUncertain)
}

fn expected_digest(base: &AbsoluteChain) -> Result<String, JournalError> {
    let stat = fs::statat(&base.root().file, DIGEST_FILE, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|_| JournalError::Unavailable)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile || stat.st_size != 64 {
        return Err(JournalError::InvalidStore);
    }
    let file = open_file_sink(
        ConfiguredJournalStore::reopen(base)?,
        DIGEST_FILE.to_owned(),
    )?;
    file.check_live()?;
    let metadata = file
        .file
        .metadata()
        .map_err(|_| JournalError::InvalidStore)?;
    if metadata.len() != 64
        || metadata.dev() != base.root().identity.device
        || super::super::super::mount_marker(&file.file)? != base.root().identity.mount
    {
        return Err(JournalError::InvalidStore);
    }
    let bytes = file.read_bytes()?;
    if bytes.len() != 64
        || !bytes
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
    {
        return Err(JournalError::InvalidStore);
    }
    String::from_utf8(bytes).map_err(|_| JournalError::InvalidStore)
}

impl ConfiguredJournalStore {
    /// Open the fixed independent-distribution private store below the
    /// trusted account home. Initialize is permitted only on an explicit
    /// new cleanup action; a read-only history lookup passes false.
    /// A pre-existing directory must contain the original complete binding
    /// and a separately persisted expected digest. No automatic re-enrollment.
    /// The local digest is not an external authenticated anti-rollback anchor.
    pub fn open_local(home: &Path, initialize: bool) -> Result<Self, JournalError> {
        let home = AbsoluteChain::open(home)?;
        let m = home
            .root()
            .file
            .metadata()
            .map_err(|_| JournalError::InvalidStore)?;
        if home.path.parent().is_none() || m.uid() != geteuid().as_raw() || m.mode() & 0o022 != 0 {
            return Err(JournalError::InvalidStore);
        }
        home.revalidate()?;
        let created = if initialize {
            match fs::mkdirat(&home.root().file, DIRECTORY, Mode::RWXU) {
                Ok(()) => true,
                Err(Errno::EXIST) => false,
                Err(_) => return Err(JournalError::Unavailable),
            }
        } else {
            false
        };
        let base = private_store(&home.path.join(DIRECTORY))?;
        if !base.root().identity.same_mount(&home.root().identity) {
            return Err(JournalError::InvalidStore);
        }
        home.revalidate()?;
        let _lock = StoreAdmission::lock(&base)?;
        let [active, archive, index, anchor] = CHILDREN.map(|name| base.path.join(name));
        if created {
            // All children must be fresh. A partial initialization remains
            // an explicit failure on future opens, not a repair trigger.
            sync(&home.root().file)?;
            for name in CHILDREN {
                fs::mkdirat(&base.root().file, name, Mode::RWXU)
                    .map_err(|_| JournalError::Unavailable)?;
                let child = private_store(&base.path.join(name))?;
                if !child.root().identity.same_mount(&base.root().identity) {
                    return Err(JournalError::InvalidStore);
                }
                sync(&child.root().file)?;
            }
            sync(&base.root().file)?;
            let expected = Self::enroll(&active, &archive, &index, &anchor)?;
            let mut file = File::from(
                fs::openat(
                    &base.root().file,
                    DIGEST_FILE,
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
            file.write_all(expected.as_bytes())
                .map_err(|_| JournalError::PersistenceUncertain)?;
            sync(&file)?;
            sync(&base.root().file)?;
            file.unlock().map_err(|_| JournalError::Unavailable)?;
            drop(file);
            if expected_digest(&base)? != expected {
                return Err(JournalError::InvalidStore);
            }
        }
        let expected = expected_digest(&base)?;
        let config = Self::open_bound(&active, &archive, &index, &anchor, &expected)?;
        base.revalidate()?;
        home.revalidate()?;
        config.revalidate()?;
        Ok(config)
    }

    /// Configured active journal directory for independent read-only
    /// historical inspection. This path is not a file access grant.
    pub fn active_path(&self) -> &Path {
        &self.active.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs as stdfs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn local_store_initializes_once_and_reopens_exact_binding() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let base = home.join(DIRECTORY);
        assert!(ConfiguredJournalStore::open_local(&home, false).is_err());
        assert!(!base.exists());
        let store = ConfiguredJournalStore::open_local(&home, true).unwrap();
        assert_eq!(store.active_path(), base.join("active"));
        store.revalidate().unwrap();
        let digest = stdfs::read(base.join(DIGEST_FILE)).unwrap();
        assert_eq!(digest.len(), 64);
        assert_eq!(
            stdfs::metadata(base.join(DIGEST_FILE)).unwrap().mode() & 0o7777,
            0o600
        );
        for name in CHILDREN {
            assert_eq!(
                stdfs::metadata(base.join(name)).unwrap().mode() & 0o7777,
                0o700
            );
        }
        drop(store);
        assert!(ConfiguredJournalStore::open_local(&home, false).is_ok());
        assert!(ConfiguredJournalStore::open_local(&home, true).is_ok());
        assert_eq!(stdfs::read(base.join(DIGEST_FILE)).unwrap(), digest);
    }

    #[test]
    fn local_store_refuses_incomplete_or_substituted_private_state() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let base = home.join(DIRECTORY);
        stdfs::create_dir(&base).unwrap();
        stdfs::set_permissions(&base, stdfs::Permissions::from_mode(0o700)).unwrap();
        assert!(ConfiguredJournalStore::open_local(&home, true).is_err());
        assert_eq!(stdfs::read_dir(&base).unwrap().count(), 0);
        stdfs::remove_dir(&base).unwrap();
        drop(ConfiguredJournalStore::open_local(&home, true).unwrap());
        let expected = base.join(DIGEST_FILE);
        let bytes = stdfs::read(&expected).unwrap();
        stdfs::remove_file(&expected).unwrap();
        assert!(ConfiguredJournalStore::open_local(&home, true).is_err());
        assert!(!expected.exists());
        let alias = base.join("saved-digest");
        stdfs::write(&alias, &bytes).unwrap();
        stdfs::set_permissions(&alias, stdfs::Permissions::from_mode(0o600)).unwrap();
        symlink(&alias, &expected).unwrap();
        assert!(ConfiguredJournalStore::open_local(&home, false).is_err());
        stdfs::remove_file(&expected).unwrap();
        stdfs::rename(&alias, &expected).unwrap();
        assert!(ConfiguredJournalStore::open_local(&home, false).is_ok());
        stdfs::rename(base.join("archive"), base.join("archive-original")).unwrap();
        stdfs::create_dir(base.join("archive")).unwrap();
        stdfs::set_permissions(base.join("archive"), stdfs::Permissions::from_mode(0o700)).unwrap();
        assert!(ConfiguredJournalStore::open_local(&home, true).is_err());
        assert_eq!(stdfs::read(&expected).unwrap(), bytes);
    }
}
