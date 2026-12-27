//! Bounded, handle-relative metadata inventory for cleanup and restoration.

use super::*;
use rustix::fs::{self, AtFlags, Dir, Stat};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

pub(super) struct Budget {
    pub(super) limits: PlanLimits,
    pub(super) pinned: usize,
    pub(super) entries: usize,
    pub(super) bytes: usize,
}

impl Budget {
    pub(super) fn new(limits: PlanLimits) -> Self {
        Self {
            limits,
            pinned: 0,
            entries: 0,
            bytes: 0,
        }
    }

    fn charge(value: &mut usize, amount: usize, max: usize) -> Result<(), PlanPreflightError> {
        *value = value
            .checked_add(amount)
            .filter(|&next| next <= max)
            .ok_or(PlanPreflightError::Budget)?;
        Ok(())
    }

    pub(super) fn pin(&mut self, count: usize) -> Result<(), PlanPreflightError> {
        Self::charge(&mut self.pinned, count, self.limits.pinned_dirs)
    }

    pub(super) fn path(&mut self, path: &Path) -> Result<(), PlanPreflightError> {
        Self::charge(
            &mut self.bytes,
            path.as_os_str().as_bytes().len(),
            self.limits.path_bytes,
        )
    }

    pub(super) fn entry(&mut self, path: &Path, depth: usize) -> Result<(), PlanPreflightError> {
        if depth > self.limits.depth {
            return Err(PlanPreflightError::Budget);
        }
        Self::charge(&mut self.entries, 1, self.limits.entries)?;
        self.path(path)
    }
}

pub(super) type ObjectKey = (u64, u64);

pub(super) fn object_key(identity: &Identity) -> ObjectKey {
    (identity.device, identity.inode)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EntryObservation {
    pub(super) key: ObjectKey,
    pub(super) kind: FileType,
    pub(super) size: u64,
    pub(super) mode: u32,
    pub(super) links: u64,
    #[cfg(target_os = "macos")]
    pub(super) uid: u32,
    pub(super) modified: (i64, i64),
    pub(super) changed: (i64, i64),
}

impl EntryObservation {
    #[allow(
        clippy::unnecessary_cast,
        reason = "stat field widths differ on macOS and Linux"
    )]
    pub(super) fn from_stat(stat: &Stat) -> Result<Self, PlanPreflightError> {
        if stat.st_ino == 0 || stat.st_nlink == 0 {
            return Err(PlanPreflightError::ObservationChanged);
        }
        Ok(Self {
            key: (stat.st_dev as u64, stat.st_ino as u64),
            kind: FileType::from_raw_mode(stat.st_mode),
            size: u64::try_from(stat.st_size)
                .map_err(|_| PlanPreflightError::ObservationChanged)?,
            mode: stat.st_mode as u32,
            links: stat.st_nlink as u64,
            #[cfg(target_os = "macos")]
            uid: stat.st_uid,
            modified: (stat.st_mtime as i64, stat.st_mtime_nsec as i64),
            changed: (stat.st_ctime as i64, stat.st_ctime_nsec as i64),
        })
    }
}

pub(super) fn observe_entry(
    parent: &PinnedDir,
    name: &OsStr,
    root: &Identity,
) -> Result<Option<EntryObservation>, PlanPreflightError> {
    let stat = match fs::statat(&parent.file, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(error) => return Err(FilesystemError::Inspect(error).into()),
    };
    let observed = EntryObservation::from_stat(&stat)?;
    if observed.key.0 != root.device {
        return Err(FilesystemError::MountBoundary.into());
    }
    #[cfg(target_os = "linux")]
    {
        // A statx mount ID also detects a same-device bind-mounted regular
        // file; a device comparison alone cannot do that.
        use rustix::fs::StatxFlags;
        let required = StatxFlags::MNT_ID | StatxFlags::INO | StatxFlags::TYPE;
        let x = fs::statx(&parent.file, name, AtFlags::SYMLINK_NOFOLLOW, required)
            .map_err(|_| FilesystemError::MountIdentityUnavailable)?;
        if x.stx_mask & required.bits() != required.bits() || x.stx_mnt_id == 0 {
            return Err(FilesystemError::MountIdentityUnavailable.into());
        }
        if x.stx_mnt_id != root.mount {
            return Err(FilesystemError::MountBoundary.into());
        }
        if x.stx_ino != observed.key.1
            || fs::makedev(x.stx_dev_major, x.stx_dev_minor) != observed.key.0
            || FileType::from_raw_mode(u32::from(x.stx_mode)) != observed.kind
        {
            return Err(PlanPreflightError::ObservationChanged);
        }
    }
    Ok(Some(observed))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Inventory {
    pub(super) entries: BTreeMap<PathBuf, EntryObservation>,
    pub(super) logical_bytes: u64,
}

#[derive(Default)]
pub(super) struct Identities {
    pub(super) directories: HashSet<ObjectKey>,
    // Owner is the original selected finding index. Within a candidate,
    // hard links are counted once; between candidates, reject the alias.
    files: HashMap<ObjectKey, usize>,
}

impl Identities {
    pub(super) fn protect_roots(source: &AbsoluteChain, quarantine: &AbsoluteChain) -> Self {
        Self {
            directories: source
                .dirs
                .iter()
                .chain(&quarantine.dirs)
                .map(|dir| object_key(&dir.identity))
                .collect(),
            files: HashMap::new(),
        }
    }

    pub(super) fn directory(&mut self, key: ObjectKey) -> Result<(), PlanPreflightError> {
        if !self.directories.insert(key) {
            return Err(PlanPreflightError::OverlappingIdentity);
        }
        Ok(())
    }

    pub(super) fn file(
        &mut self,
        key: ObjectKey,
        owner: usize,
    ) -> Result<bool, PlanPreflightError> {
        match self.files.entry(key) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(owner);
                Ok(true)
            }
            std::collections::hash_map::Entry::Occupied(entry) if *entry.get() == owner => {
                Ok(false)
            }
            _ => Err(PlanPreflightError::OverlappingIdentity),
        }
    }
}

pub(super) struct Walker<'a> {
    pub(super) budget: &'a mut Budget,
    pub(super) identities: &'a mut Identities,
    pub(super) root: &'a Identity,
    pub(super) owner: usize,
    pub(super) cancellation: &'a CancellationToken,
    #[cfg(target_os = "macos")]
    pub(super) cargo_cache: bool,
    pub(super) inventory: Inventory,
}

impl Walker<'_> {
    pub(super) fn walk(
        &mut self,
        dir: &PinnedDir,
        path: &mut PathBuf,
        depth: usize,
    ) -> Result<(), PlanPreflightError> {
        cancelled(self.cancellation)?;
        #[cfg(target_os = "macos")]
        if self.cargo_cache {
            cargo_temp::check_directory(dir)?;
        }
        if !dir.identity.same_mount(self.root) {
            return Err(FilesystemError::MountBoundary.into());
        }
        self.identities.directory(object_key(&dir.identity))?;
        let before = CandidateStamp::read(&dir.file)?;
        let mut stream = Dir::read_from(&dir.file).map_err(FilesystemError::Inspect)?;
        while let Some(entry) = stream.read() {
            cancelled(self.cancellation)?;
            let entry = entry.map_err(FilesystemError::Inspect)?;
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            // A directory stream supplies one native basename; never
            // interpret it as an absolute path or a path containing separators.
            if name.is_empty() || name.contains(&b'/') {
                return Err(FilesystemError::InvalidPath.into());
            }
            let name = OsStr::from_bytes(name);
            path.push(name);
            let child_depth = depth + 1;
            self.budget.entry(path, child_depth)?;
            let observed = observe_entry(dir, name, self.root)?
                .ok_or(PlanPreflightError::ObservationChanged)?;
            #[cfg(target_os = "macos")]
            if self.cargo_cache {
                cargo_temp::check_entry(name, &observed)?;
            }
            match observed.kind {
                FileType::Directory => {
                    let child = dir.open_child(name)?;
                    if object_key(&child.identity) != observed.key
                        || EntryObservation::from_stat(
                            &fs::fstat(&child.file).map_err(FilesystemError::Inspect)?,
                        )? != observed
                    {
                        return Err(PlanPreflightError::ObservationChanged);
                    }
                    self.walk(&child, path, child_depth)?;
                }
                FileType::RegularFile => {
                    if self.identities.file(observed.key, self.owner)? {
                        self.inventory.logical_bytes = self
                            .inventory
                            .logical_bytes
                            .checked_add(observed.size)
                            .ok_or(PlanPreflightError::Budget)?;
                    }
                }
                // The first plan-wide increment deliberately rejects all
                // links/special entries rather than inferring safe move semantics.
                _ => return Err(PlanPreflightError::UnsupportedObject),
            }
            if self
                .inventory
                .entries
                .insert(path.clone(), observed)
                .is_some()
            {
                return Err(PlanPreflightError::ObservationChanged);
            }
            path.pop();
        }
        if CandidateStamp::read(&dir.file)? != before {
            return Err(PlanPreflightError::ObservationChanged);
        }
        cancelled(self.cancellation)
    }
}

pub(super) fn inventory(
    candidate: &PinnedDir,
    finding: &Finding,
    source_index: usize,
    root: &Identity,
    budget: &mut Budget,
    identities: &mut Identities,
    cancellation: &CancellationToken,
) -> Result<Inventory, PlanPreflightError> {
    let mut walker = Walker {
        budget,
        identities,
        root,
        owner: source_index,
        cancellation,
        #[cfg(target_os = "macos")]
        cargo_cache: finding.rule_id == "rust.temp_cache",
        inventory: Inventory {
            entries: BTreeMap::new(),
            logical_bytes: 0,
        },
    };
    walker.walk(candidate, &mut PathBuf::new(), 0)?;
    if walker.inventory.logical_bytes != finding.bytes
        || walker.inventory.entries.len() as u64 != finding.item_count
    {
        return Err(PlanPreflightError::StatisticsChanged);
    }
    Ok(walker.inventory)
}
