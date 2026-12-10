//! B1-b1: handle-relative, read-only filesystem preflight for one directory.
//!
//! The preparation API is read-only and grants no write permission.
//! Explicit direct-distribution execution is separately coordinated under
//! the plan, local confirmation, no-replace rename and durable journal contracts.
//! No portable POSIX rename primitive atomically matches the source inode;
//! concurrent hostile ancestor/source renames remain outside this proof.

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

use rustix::{
    fs::{self, AtFlags, Mode, OFlags},
    io::Errno,
};

const MAX_COMPONENTS: usize = 128;

#[cfg(target_os = "linux")]
type MountMarker = u64;
#[cfg(target_os = "macos")]
type MountMarker = Vec<u8>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
    mount: MountMarker,
}

impl Identity {
    fn same_object(&self, other: &Self) -> bool {
        self.device == other.device && self.inode == other.inode
    }

    fn same_mount(&self, other: &Self) -> bool {
        self.device == other.device && self.mount == other.mount
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CandidateStamp {
    bytes: u64,
    mode: u32,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl CandidateStamp {
    fn read(file: &File) -> Result<Self, FilesystemError> {
        let m = file.metadata().map_err(FilesystemError::Metadata)?;
        Ok(Self {
            bytes: m.len(),
            mode: m.mode(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }
}

/// Errors from the read-only filesystem preflight.
#[derive(Debug, thiserror::Error)]
pub enum FilesystemError {
    /// An absolute path or a required strict descendant was invalid.
    #[error("invalid or out-of-scope directory path")]
    InvalidPath,
    /// A path exceeded the bounded component count.
    #[error("directory path exceeds component budget")]
    DepthLimit,
    /// Roots overlap by path or observed ancestor identity.
    #[error("source and quarantine roots overlap")]
    OverlappingRoots,
    /// A directory crosses the explicitly selected mount boundary.
    #[error("directory crosses mount boundary")]
    MountBoundary,
    /// The host did not provide the required mount identity evidence.
    #[error("mount identity unavailable")]
    MountIdentityUnavailable,
    /// Opening a real directory with no-follow failed.
    #[error("directory open failed: {0}")]
    Open(Errno),
    /// Inspecting an open directory failed.
    #[error("directory metadata failed: {0}")]
    Metadata(std::io::Error),
    /// Inspecting a directory-relative entry failed.
    #[error("entry inspection failed: {0}")]
    Inspect(Errno),
    /// An observed object/path changed since preparation.
    #[error("directory identity or candidate metadata changed")]
    IdentityChanged,
    /// The destination name is already occupied, including a dangling link.
    #[error("destination already exists")]
    DestinationOccupied,
}

fn flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

#[cfg(target_os = "linux")]
fn mount_marker(file: &File) -> Result<MountMarker, FilesystemError> {
    use rustix::fs::{StatxFlags, statx};
    let stat = statx(file, "", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID)
        .map_err(|_| FilesystemError::MountIdentityUnavailable)?;
    if stat.stx_mask & StatxFlags::MNT_ID.bits() == 0 || stat.stx_mnt_id == 0 {
        return Err(FilesystemError::MountIdentityUnavailable);
    }
    Ok(stat.stx_mnt_id)
}

#[cfg(target_os = "macos")]
fn mount_marker(file: &File) -> Result<MountMarker, FilesystemError> {
    // fstatfs is bound to the open object, not the user-supplied pathname.
    // A device + reported mountpoint is evidence, not proof of absence of
    // every APFS/firmlink/alias or concurrent mount replacement scenario.
    let stat = fs::fstatfs(file).map_err(|_| FilesystemError::MountIdentityUnavailable)?;
    let end = stat
        .f_mntonname
        .iter()
        .position(|&b| b == 0)
        .filter(|&end| end > 0)
        .ok_or(FilesystemError::MountIdentityUnavailable)?;
    Ok(stat.f_mntonname[..end].iter().map(|&b| b as u8).collect())
}

struct PinnedDir {
    file: File,
    identity: Identity,
}

impl PinnedDir {
    fn from_fd(fd: rustix::fd::OwnedFd) -> Result<Self, FilesystemError> {
        let file = File::from(fd);
        let m = file.metadata().map_err(FilesystemError::Metadata)?;
        if !m.is_dir() || m.ino() == 0 {
            return Err(FilesystemError::InvalidPath);
        }
        let identity = Identity {
            device: m.dev(),
            inode: m.ino(),
            mount: mount_marker(&file)?,
        };
        Ok(Self { file, identity })
    }

    fn system_root() -> Result<Self, FilesystemError> {
        Self::from_fd(fs::open("/", flags(), Mode::empty()).map_err(FilesystemError::Open)?)
    }

    fn open_child(&self, name: &OsStr) -> Result<Self, FilesystemError> {
        // Names originate from checked, single native path components.
        Self::from_fd(
            fs::openat(&self.file, name, flags(), Mode::empty()).map_err(FilesystemError::Open)?,
        )
    }
}

fn components(path: &Path, absolute: bool) -> Result<Vec<OsString>, FilesystemError> {
    if path.is_absolute() != absolute {
        return Err(FilesystemError::InvalidPath);
    }
    let mut names = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir if absolute => {}
            Component::Normal(name) => names.push(name.to_os_string()),
            _ => return Err(FilesystemError::InvalidPath),
        }
        if names.len() > MAX_COMPONENTS {
            return Err(FilesystemError::DepthLimit);
        }
    }
    Ok(names)
}

fn relative_names(
    root: &Path,
    path: &Path,
    allow_root: bool,
) -> Result<Vec<OsString>, FilesystemError> {
    // Validate the original full path before strip_prefix can hide a
    // forbidden component. Components preserve non-Unicode native names.
    components(path, true)?;
    let relative = path
        .strip_prefix(root)
        .map_err(|_| FilesystemError::InvalidPath)?;
    let names = components(relative, false)?;
    if !allow_root && names.is_empty() {
        return Err(FilesystemError::InvalidPath);
    }
    Ok(names)
}

// All ancestors are retained until this preparation is dropped, preventing
// inode recycling of the exact observed objects. MAX_COMPONENTS bounds FDs.
struct AbsoluteChain {
    path: PathBuf,
    dirs: Vec<PinnedDir>,
}

impl AbsoluteChain {
    fn open(path: &Path) -> Result<Self, FilesystemError> {
        let names = components(path, true)?;
        let mut dirs = vec![PinnedDir::system_root()?];
        for name in names {
            let dir = dirs.last().expect("root").open_child(&name)?;
            dirs.push(dir);
        }
        Ok(Self {
            path: path.to_path_buf(),
            dirs,
        })
    }

    fn root(&self) -> &PinnedDir {
        self.dirs.last().expect("root")
    }

    fn revalidate(&self) -> Result<(), FilesystemError> {
        let observed = Self::open(&self.path)?;
        if !same_chain(&self.dirs, &observed.dirs) {
            return Err(FilesystemError::IdentityChanged);
        }
        Ok(())
    }
}

fn same_chain(left: &[PinnedDir], right: &[PinnedDir]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| a.identity == b.identity)
}

fn verify_disjoint(
    source: &AbsoluteChain,
    quarantine: &AbsoluteChain,
) -> Result<(), FilesystemError> {
    if source.path.starts_with(&quarantine.path)
        || quarantine.path.starts_with(&source.path)
        || source
            .dirs
            .iter()
            .any(|d| d.identity.same_object(&quarantine.root().identity))
        || quarantine
            .dirs
            .iter()
            .any(|d| d.identity.same_object(&source.root().identity))
    {
        return Err(FilesystemError::OverlappingRoots);
    }
    if !source
        .root()
        .identity
        .same_mount(&quarantine.root().identity)
    {
        return Err(FilesystemError::MountBoundary);
    }
    Ok(())
}

struct RelativeChain {
    names: Vec<OsString>,
    dirs: Vec<PinnedDir>,
}

impl RelativeChain {
    fn open(root: &PinnedDir, names: Vec<OsString>) -> Result<Self, FilesystemError> {
        let mut dirs: Vec<PinnedDir> = Vec::with_capacity(names.len());
        for name in &names {
            let dir = dirs.last().unwrap_or(root).open_child(name)?;
            // The Linux mount ID catches same-device bind mounts, not just
            // device changes. macOS uses device + reported mountpoint.
            if !dir.identity.same_mount(&root.identity) {
                return Err(FilesystemError::MountBoundary);
            }
            dirs.push(dir);
        }
        Ok(Self { names, dirs })
    }

    fn last<'a>(&'a self, root: &'a PinnedDir) -> &'a PinnedDir {
        self.dirs.last().unwrap_or(root)
    }

    fn revalidate(&self, root: &PinnedDir) -> Result<(), FilesystemError> {
        let observed = Self::open(root, self.names.clone())?;
        if !same_chain(&self.dirs, &observed.dirs) {
            return Err(FilesystemError::IdentityChanged);
        }
        Ok(())
    }
}

fn require_absent(parent: &PinnedDir, name: &OsStr) -> Result<(), FilesystemError> {
    match fs::statat(&parent.file, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Err(FilesystemError::DestinationOccupied),
        Err(Errno::NOENT) => Ok(()),
        Err(error) => Err(FilesystemError::Inspect(error)),
    }
}

/// A read-only, report-independent directory-move preparation.
///
/// It holds directory descriptors, not write scopes or execution confirmation.
/// The caller must use independently authorized, existing roots. This API
/// does not prove consent, rule validity, plan-wide disjointness or absence of
/// races between the final check and a filesystem mutation. Only Linux and
/// macOS are supported; no fallback is provided for other targets.
pub struct PreparedDirectoryMove {
    source_root: AbsoluteChain,
    quarantine_root: AbsoluteChain,
    source_parent: RelativeChain,
    destination_parent: RelativeChain,
    name: OsString,
    candidate: PinnedDir,
    stamp: CandidateStamp,
}

impl PreparedDirectoryMove {
    /// Open every component without following links, verify the mount and
    /// disjoint-root boundary, pin the source and both existing parents, and
    /// require an absent destination with the original native basename.
    /// No directory is created and no file is moved.
    pub fn inspect(
        source_root: &Path,
        source: &Path,
        quarantine_root: &Path,
        destination_parent: &Path,
    ) -> Result<Self, FilesystemError> {
        let mut source_names = relative_names(source_root, source, false)?;
        let name = source_names.pop().ok_or(FilesystemError::InvalidPath)?;
        let destination_names = relative_names(quarantine_root, destination_parent, true)?;
        let source_root = AbsoluteChain::open(source_root)?;
        let quarantine_root = AbsoluteChain::open(quarantine_root)?;
        verify_disjoint(&source_root, &quarantine_root)?;
        let source_parent = RelativeChain::open(source_root.root(), source_names)?;
        let destination_parent = RelativeChain::open(quarantine_root.root(), destination_names)?;
        let candidate = source_parent.last(source_root.root()).open_child(&name)?;
        if !candidate.identity.same_mount(&source_root.root().identity) {
            return Err(FilesystemError::MountBoundary);
        }
        let stamp = CandidateStamp::read(&candidate.file)?;
        let prepared = Self {
            source_root,
            quarantine_root,
            source_parent,
            destination_parent,
            name,
            candidate,
            stamp,
        };
        prepared.revalidate()?;
        Ok(prepared)
    }

    fn parents(&self) -> (&PinnedDir, &PinnedDir) {
        (
            self.source_parent.last(self.source_root.root()),
            self.destination_parent.last(self.quarantine_root.root()),
        )
    }

    fn revalidate_parents(&self) -> Result<(), FilesystemError> {
        self.source_root.revalidate()?;
        self.quarantine_root.revalidate()?;
        verify_disjoint(&self.source_root, &self.quarantine_root)?;
        self.source_parent.revalidate(self.source_root.root())?;
        self.destination_parent
            .revalidate(self.quarantine_root.root())?;
        Ok(())
    }

    /// Re-observe both roots, every parent component, candidate identity and
    /// metadata, and destination absence. A later change can still race this
    /// observation. This is not an authorization or an atomic move guarantee.
    pub fn revalidate(&self) -> Result<(), FilesystemError> {
        self.revalidate_parents()?;
        let (source, destination) = self.parents();
        let observed = source.open_child(&self.name)?;
        if observed.identity != self.candidate.identity
            || CandidateStamp::read(&observed.file)? != self.stamp
        {
            return Err(FilesystemError::IdentityChanged);
        }
        require_absent(destination, &self.name)
    }
}

#[path = "filesystem_plan.rs"]
mod plan;
pub use plan::{
    ConfiguredJournalStore, DirectExecutionError, DurableArchiveIndex, DurableCleanupJournal,
    DurableJournalArchive, DurableReconciliationReceipt, DurableRestoreReport,
    DurableRetentionSeal, JournalError, JournalItemState, JournalReport, JournalStatus,
    JournalStoreEntry, JournalStoreInventory, JournalStoreReceiptKind, LocalDirectorySelection,
    MAX_DIRECT_CLEANUP_ITEMS, MoveOutcome, PlanLimits, PlanObservation, PlanPreflightError,
    PreparedCleanupPlan, ReconciliationAccessBackend, ReconciliationRequest, RecoveryAccessBackend,
    RecoveryContext, RecoveryCoordination, RecoveryDisposition, RecoveryEntryReview, RecoveryError,
    RecoveryLocation, RecoveryRequest, RecoveryReview, RestoreAccessBackend, RestoreAttempt,
    RestoreError, RestoreHistory, RestoreInFlight, RestoreOutcome, RestorePreview, RestoreRequest,
    RestoreState, RetentionAccessBackend, RetentionRequest, SystemTrashReport, SystemTrashState,
    UncertainRestoreObservation,
};

#[cfg(any(target_os = "macos", test))]
pub use plan::{SystemTrashBackend, SystemTrashContext, SystemTrashError, SystemTrashRequest};

#[cfg(test)]
#[path = "filesystem_tests.rs"]
mod tests;
