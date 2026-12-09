use std::{
    collections::HashSet,
    fmt,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AccessError;

pub(crate) const MAX_RECORDS: usize = 64;
/// Maximum opaque bookmark size accepted by the broker and native adapters.
pub const MAX_BOOKMARK_BYTES: usize = 256 * 1024;
pub(crate) const MAX_CATALOG_BYTES: usize = 8 * 1024 * 1024;
const MAX_PATH_UNITS: usize = 32_768;
const SCHEMA_VERSION: u32 = 1;
const NAMESPACE: &str = "macos-app-scoped-read-only-v1";

/// Stable random identifier, not an authorization capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GrantId(Uuid);

impl GrantId {
    pub(crate) fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl fmt::Display for GrantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Reference to the exact generation of a selected grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantRef {
    /// Stable record identity.
    pub id: GrantId,
    /// Monotonically increasing record generation.
    pub generation: u64,
}

impl GrantRef {
    /// Create a descriptive identity for an ordinary local report. This
    /// creates no catalog record, bookmark or broker permission; a broker
    /// cannot use this freshly generated ID to start a scan.
    pub fn local_report(generation: u64) -> Self {
        Self {
            id: GrantId::new(),
            generation,
        }
    }
}

/// Public list entry. Its path is for display only; it cannot start a scan.
#[derive(Clone)]
pub struct GrantView {
    /// Reference to the current generation.
    pub grant: GrantRef,
    /// Last explicitly selected directory, not an authority to access it.
    pub display_path: PathBuf,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
    /// Last durable update timestamp in Unix seconds.
    pub updated_at: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "platform",
    content = "units",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub(crate) enum PathIdentity {
    Unix(Vec<u8>),
    Windows(Vec<u16>),
}

impl PathIdentity {
    pub(crate) fn from_path(path: &Path) -> Result<Self, AccessError> {
        validate_root(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let bytes = path.as_os_str().as_bytes();
            if bytes.len() > MAX_PATH_UNITS || bytes.contains(&0) {
                return Err(AccessError::InvalidDirectory);
            }
            Ok(Self::Unix(bytes.to_vec()))
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let units: Vec<u16> = path.as_os_str().encode_wide().collect();
            if units.len() > MAX_PATH_UNITS || units.contains(&0) {
                return Err(AccessError::InvalidDirectory);
            }
            Ok(Self::Windows(units))
        }
        #[cfg(not(any(unix, windows)))]
        Err(AccessError::Unsupported)
    }

    pub(crate) fn to_path(&self) -> Result<PathBuf, AccessError> {
        #[cfg(unix)]
        let path = match self {
            Self::Unix(bytes) if bytes.len() <= MAX_PATH_UNITS && !bytes.contains(&0) => {
                use std::os::unix::ffi::OsStringExt;
                PathBuf::from(std::ffi::OsString::from_vec(bytes.clone()))
            }
            _ => return Err(AccessError::InvalidDirectory),
        };
        #[cfg(windows)]
        let path = match self {
            Self::Windows(units) if units.len() <= MAX_PATH_UNITS && !units.contains(&0) => {
                use std::os::windows::ffi::OsStringExt;
                PathBuf::from(std::ffi::OsString::from_wide(units))
            }
            _ => return Err(AccessError::InvalidDirectory),
        };
        #[cfg(any(unix, windows))]
        {
            validate_root(&path)?;
            Ok(path)
        }
        #[cfg(not(any(unix, windows)))]
        Err(AccessError::Unsupported)
    }
}

fn validate_root(path: &Path) -> Result<(), AccessError> {
    if !path.is_absolute()
        || path.parent().is_none()
        || path.components().any(|c| c == Component::ParentDir)
    {
        return Err(AccessError::InvalidDirectory);
    }
    // The app-scoped adapter must also validate the resolved directory URL
    // using native semantics. These are conservative lexical product exclusions,
    // not a substitute for the OS sandbox or protection against path races.
    #[cfg(target_os = "macos")]
    if ["/System", "/usr", "/bin", "/sbin", "/dev", "/Library"]
        .iter()
        .any(|excluded| path.starts_with(excluded))
        || ["/private", "/var", "/etc", "/opt"]
            .iter()
            .any(|excluded| path == Path::new(excluded))
    {
        return Err(AccessError::InvalidDirectory);
    }
    Ok(())
}

/// Check the native lexical root policy and representation before bookmark creation.
/// This does not authorize access or verify the filesystem object's type.
pub fn validate_selected_root(path: &Path) -> Result<(), AccessError> {
    PathIdentity::from_path(path).map(|_| ())
}

pub(crate) fn validate_bookmark(bytes: &[u8]) -> Result<(), AccessError> {
    if bytes.is_empty() || bytes.len() > MAX_BOOKMARK_BYTES {
        return Err(AccessError::InvalidBookmark);
    }
    Ok(())
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub(crate) grant: GrantRef,
    pub(crate) root: PathIdentity,
    pub(crate) bookmark: Vec<u8>,
    pub(crate) created_at: u64,
    pub(crate) updated_at: u64,
}

impl Record {
    fn validate(&self) -> Result<(), AccessError> {
        if self.grant.id.0.is_nil()
            || self.grant.generation == 0
            || self.updated_at < self.created_at
        {
            return Err(AccessError::InvalidCatalog);
        }
        self.root
            .to_path()
            .map_err(|_| AccessError::InvalidCatalog)?;
        validate_bookmark(&self.bookmark).map_err(|_| AccessError::InvalidCatalog)
    }

    pub(crate) fn view(&self) -> Result<GrantView, AccessError> {
        Ok(GrantView {
            grant: self.grant,
            display_path: self.root.to_path()?,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

/// Versioned, bounded private catalog. Bookmark bytes are never exposed by
/// the list API or formatted by a Debug implementation.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    schema_version: u32,
    namespace: String,
    pub(crate) records: Vec<Record>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            namespace: NAMESPACE.to_owned(),
            records: Vec::new(),
        }
    }
}

impl Catalog {
    /// Decode a complete catalog, rejecting unknown schema, duplicate IDs,
    /// unsupported path encodings and out-of-bound records.
    pub fn decode(bytes: &[u8]) -> Result<Self, AccessError> {
        if bytes.len() > MAX_CATALOG_BYTES {
            return Err(AccessError::InvalidCatalog);
        }
        let catalog: Self =
            serde_json::from_slice(bytes).map_err(|_| AccessError::InvalidCatalog)?;
        catalog.validate()?;
        Ok(catalog)
    }

    /// Encode the private catalog for a trusted local store only.
    pub fn encode(&self) -> Result<Vec<u8>, AccessError> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| AccessError::PersistenceFailed)?;
        if bytes.len() > MAX_CATALOG_BYTES {
            return Err(AccessError::CapacityExceeded);
        }
        Ok(bytes)
    }

    pub(crate) fn validate(&self) -> Result<(), AccessError> {
        if self.schema_version != SCHEMA_VERSION
            || self.namespace != NAMESPACE
            || self.records.len() > MAX_RECORDS
        {
            return Err(AccessError::InvalidCatalog);
        }
        let mut ids = HashSet::new();
        for record in &self.records {
            record.validate()?;
            if !ids.insert(record.grant.id) {
                return Err(AccessError::InvalidCatalog);
            }
        }
        Ok(())
    }

    pub(crate) fn get(&self, id: GrantId) -> Option<&Record> {
        self.records.iter().find(|record| record.grant.id == id)
    }

    pub(crate) fn get_mut(&mut self, id: GrantId) -> Option<&mut Record> {
        self.records.iter_mut().find(|record| record.grant.id == id)
    }
}

/// A trusted, exclusively owned local catalog store.
///
/// Implementations must reject malformed data rather than replacing it with an
/// empty catalog. A successful replace means the whole catalog is durable;
/// an uncertain or failed replace must return an error. No remote stores.
pub trait CatalogStore {
    /// Read the existing catalog, or empty only when it does not exist.
    fn load(&mut self) -> Result<Catalog, AccessError>;
    /// Atomically replace and synchronize the complete catalog.
    fn replace(&mut self, catalog: &Catalog) -> Result<(), AccessError>;
}
