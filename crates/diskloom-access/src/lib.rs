//! Authorization kernel for app-scoped, read-only directory grants.
//!
//! This crate deliberately does not provide a platform bookmark backend.
//! An OS adapter must preserve the original selected URL, create a read-only
//! app-scoped bookmark, and implement the native start/stop contract. A record,
//! display path or grant ID alone never authorizes a scan. The desktop and CLI
//! are not wired to this kernel yet; it is not a sandbox certification.

mod broker;
mod record;
#[cfg(unix)]
mod store;

pub use broker::{
    AccessBackend, ActiveJob, AuthorizedUsageTree, Broker, CancellationHandle, Job, JobEvent,
    JobFinished, JobId, JobPhase, JobTreeFinished, NativeScope, ResolvedScope, Revocation,
    ScanLimits, ScanTermination,
};
pub use record::{
    Catalog, CatalogStore, GrantId, GrantRef, GrantView, MAX_BOOKMARK_BYTES, validate_selected_root,
};
#[cfg(unix)]
pub use store::FileStore;

/// Failures are deliberately free of bookmark bytes and private paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AccessError {
    /// The grant no longer exists or was revoked.
    #[error("directory grant not found")]
    UnknownGrant,
    /// A newer generation has replaced the selected grant.
    #[error("directory grant generation changed")]
    GenerationChanged,
    /// A generation or job identifier cannot be incremented safely.
    #[error("authorization counter exhausted")]
    CounterExhausted,
    /// Another job still owns the admission slot.
    #[error("another scan is active")]
    Busy,
    /// The job was cancelled before scanning.
    #[error("scan cancelled")]
    Cancelled,
    /// A selected or resolved root violates the directory policy.
    #[error("invalid directory root")]
    InvalidDirectory,
    /// A bookmark is empty, oversized or malformed at the adapter boundary.
    #[error("invalid bookmark")]
    InvalidBookmark,
    /// The native directory picker failed rather than being cancelled.
    #[error("native directory picker failed")]
    PickerFailed,
    /// The native backend could not resolve a bookmark.
    #[error("bookmark resolution failed")]
    ResolveFailed,
    /// Native startAccessingSecurityScopedResource did not grant access.
    #[error("security-scoped access denied")]
    ScopeDenied,
    /// The directory is not accessible as a directory at the resolved root.
    #[error("directory unavailable")]
    Unavailable,
    /// The resolved root differs from the last explicitly selected root.
    #[error("directory moved; select it again to authorize the new location")]
    MovedNeedsConfirmation,
    /// The backend could not create a refreshed read-only bookmark.
    #[error("stale bookmark refresh failed")]
    StaleRefreshFailed,
    /// The durable store is unavailable or its latest write is uncertain.
    #[error("authorization persistence failed")]
    PersistenceFailed,
    /// An existing store fails schema, bounds or integrity validation.
    #[error("authorization catalog invalid")]
    InvalidCatalog,
    /// Exclusive access to the private store could not be obtained.
    #[error("authorization store unavailable or already open")]
    StoreLocked,
    /// A configured bound was exceeded.
    #[error("authorization capacity exceeded")]
    CapacityExceeded,
    /// The requested scan limits are not supported.
    #[error("invalid scan limits")]
    InvalidLimits,
    /// The scan failed after access was acquired.
    #[error("authorized scan failed")]
    ScanFailed,
    /// The worker unwound; the admission slot was released.
    #[error("authorized scan worker panicked")]
    WorkerPanicked,
    /// A poisoned state must not be used to authorize work.
    #[error("authorization broker unavailable")]
    BrokerUnavailable,
    /// Native path representation is not supported on this platform.
    #[error("unsupported native path representation")]
    Unsupported,
}

#[cfg(test)]
mod tests;
