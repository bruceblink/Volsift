//! Minimal native Apple bridge for the read-only app-scoped grant broker.
//!
//! This crate is available only on macOS. It supplies real AppKit/Foundation
//! operations but is not yet connected to the GPUI Kit desktop. Cross-target
//! type checking is not proof of signed app-sandbox behavior.

#![cfg(target_os = "macos")]

use std::{
    cell::RefCell,
    ffi::{CStr, OsString},
    marker::PhantomData,
    os::unix::ffi::OsStringExt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    ptr::NonNull,
    rc::Rc,
};

use block2::RcBlock;
use diskloom_access::{
    AccessBackend, AccessError, Broker, CatalogStore, FileStore, GrantRef, Job, JobEvent,
    JobFinished, JobTreeFinished, MAX_BOOKMARK_BYTES, NativeScope, ResolvedScope, ScanLimits,
    validate_selected_root,
};
use objc2::{
    MainThreadMarker,
    rc::{Retained, autoreleasepool},
    runtime::Bool,
};
use objc2_app_kit::{NSModalResponse, NSModalResponseCancel, NSModalResponseOK, NSOpenPanel};
use objc2_foundation::{
    NSData, NSFileManager, NSSearchPathDirectory, NSSearchPathDomainMask, NSString, NSURL,
    NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions,
};

// A new app identity requires fresh selection; do not import old app-scoped bookmarks.
const PRIVATE_STORE_DIRECTORY: &str = "io.github.bruceblink.volsift.mas.authorization-v1";

fn creation_options() -> NSURLBookmarkCreationOptions {
    NSURLBookmarkCreationOptions::WithSecurityScope
        | NSURLBookmarkCreationOptions::SecurityScopeAllowOnlyReadAccess
}

fn resolution_options() -> NSURLBookmarkResolutionOptions {
    // Explicit app-scoped bookmarks do not implicitly start access when
    // resolved. Never prompt or mount a volume from a background worker.
    NSURLBookmarkResolutionOptions::WithSecurityScope
        | NSURLBookmarkResolutionOptions::WithoutUI
        | NSURLBookmarkResolutionOptions::WithoutMounting
}

#[allow(unsafe_code)]
fn native_path(url: &NSURL) -> Result<PathBuf, AccessError> {
    if !url.isFileURL() {
        return Err(AccessError::InvalidDirectory);
    }
    // Foundation's bounded conversion reports failure, including when the
    // URL cannot be represented as a local filesystem path. Do not borrow
    // an autoreleased raw C string or convert through a lossy NSString.
    let mut buffer = vec![0_u8; 32_769];
    let pointer = NonNull::from(&mut buffer[0]).cast();
    // SAFETY: pointer refers to a writable contiguous buffer of exactly the
    // supplied length, and no pointer escapes the call.
    if !unsafe { url.getFileSystemRepresentation_maxLength(pointer, buffer.len()) } {
        return Err(AccessError::InvalidDirectory);
    }
    let bytes = CStr::from_bytes_until_nul(&buffer)
        .map_err(|_| AccessError::InvalidDirectory)?
        .to_bytes()
        .to_vec();
    Ok(PathBuf::from(OsString::from_vec(bytes)))
}

fn bookmark_bytes(url: &NSURL) -> Result<Vec<u8>, AccessError> {
    let data = url
        .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
            creation_options(),
            None,
            None,
        )
        .map_err(|_| AccessError::InvalidBookmark)?;
    if data.length() == 0 || data.length() > MAX_BOOKMARK_BYTES {
        return Err(AccessError::InvalidBookmark);
    }
    Ok(data.to_vec())
}

// The system has already started an implicit scope for each file URL from
// a successfully completed NSOpenPanel. Do not add a second explicit start.
struct PanelScope(Retained<NSURL>);

impl Drop for PanelScope {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        if self.0.isFileURL() {
            // SAFETY: constructed only from the URLs returned by a successful
            // standard open panel. Each implicit scope is relinquished once.
            unsafe { self.0.stopAccessingSecurityScopedResource() };
        }
    }
}

/// Opaque result of a successful explicit native directory selection.
/// Only native path bytes and bookmark bytes may cross to the store worker;
/// the original NSURL and its temporary access scope have already been released.
pub struct DirectorySelection {
    root: PathBuf,
    bookmark: Vec<u8>,
}

impl DirectorySelection {
    /// Last selected path for presentation, never a scan authorization.
    pub fn display_path(&self) -> &Path {
        &self.root
    }

    /// Persist the native selection on a worker. Reauthorization changes
    /// an existing generation; None registers a new stable grant.
    ///
    /// A failed store write does not produce a successful grant reference.
    pub fn persist<S: CatalogStore>(
        self,
        broker: &Broker<S>,
        replacement: Option<GrantRef>,
    ) -> Result<GrantRef, AccessError> {
        match replacement {
            Some(grant) => broker.reauthorize_selection(grant, &self.root, self.bookmark),
            None => broker.register_selection(&self.root, self.bookmark),
        }
    }
}

fn selected_directory(
    panel: &NSOpenPanel,
    response: NSModalResponse,
) -> Result<Option<DirectorySelection>, AccessError> {
    if response == NSModalResponseCancel {
        return Ok(None);
    }
    if response != NSModalResponseOK {
        return Err(AccessError::PickerFailed);
    }
    // Guard every returned URL before validating the expected count.
    let scopes: Vec<_> = panel.URLs().to_vec().into_iter().map(PanelScope).collect();
    if scopes.len() != 1 {
        return Err(AccessError::PickerFailed);
    }
    let url = &scopes[0].0;
    let root = native_path(url)?;
    validate_selected_root(&root)?;
    if !std::fs::metadata(&root).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(AccessError::Unavailable);
    }
    // Create the read-only app-scoped bookmark from the original NSURL
    // while its implicit panel scope is active. No path reconstruction.
    let bookmark = bookmark_bytes(url)?;
    Ok(Some(DirectorySelection { root, bookmark }))
    // scopes drop here, including on errors; no NSURL leaves the thread.
}

/// Begin a modeless native single-directory panel on the AppKit main thread.
///
/// Call only in response to a user's selection action, after NSApplication
/// initialization. AppKit calls the completion on its UI thread. The caller
/// must prevent concurrent panels and must not re-enter a borrowed GPUI
/// entity from the completion; a one-shot channel is suitable. No catalog
/// I/O or scanner runs in this call. Cancellation produces Ok(None).
pub fn begin_pick_directory(
    complete: impl FnOnce(Result<Option<DirectorySelection>, AccessError>) + 'static,
) -> Result<(), AccessError> {
    let mtm = MainThreadMarker::new().ok_or(AccessError::PickerFailed)?;
    autoreleasepool(|_| {
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setAllowsMultipleSelection(false);
        panel.setResolvesAliases(true);
        panel.setTreatsFilePackagesAsDirectories(false);
        panel.setMessage(Some(&NSString::from_str("选择只读扫描目录")));
        panel.setPrompt(Some(&NSString::from_str("授权目录")));
        let retained_panel = panel.clone();
        let callback = RefCell::new(Some(complete));
        let handler = RcBlock::new(move |response: NSModalResponse| {
            // AppKit retains its completion block until the panel closes.
            // Take once, with no RefCell borrow held across user code.
            let Some(complete) = callback.borrow_mut().take() else {
                return;
            };
            let result = catch_unwind(AssertUnwindSafe(|| {
                autoreleasepool(|_| selected_directory(&retained_panel, response))
            }))
            .unwrap_or(Err(AccessError::WorkerPanicked));
            // Never unwind Rust through an Objective-C completion handler.
            let _ = catch_unwind(AssertUnwindSafe(|| complete(result)));
        });
        panel.beginWithCompletionHandler(&handler);
        Ok(())
    })
}

/// Resolve the user Application Support directory for private preferences.
/// This is separate from the bookmark catalog and grants no file access.
pub fn settings_parent() -> Result<PathBuf, AccessError> {
    autoreleasepool(|_| {
        let manager = NSFileManager::defaultManager();
        let url = manager
            .URLForDirectory_inDomain_appropriateForURL_create_error(
                NSSearchPathDirectory::ApplicationSupportDirectory,
                NSSearchPathDomainMask::UserDomainMask,
                None,
                true,
            )
            .map_err(|_| AccessError::PersistenceFailed)?;
        native_path(&url).map_err(|_| AccessError::PersistenceFailed)
    })
}

/// Open the private app-scoped bookmark catalog using Foundation's user
/// Application Support directory. Call on a worker in the Mac App Store
/// build configuration only. The fixed namespace separates this catalog from
/// any future Developer ID path-based store. This function does not verify
/// code signing or sandbox entitlements; those require signed-app validation.
pub fn open_bookmark_broker() -> Result<Broker<FileStore>, AccessError> {
    autoreleasepool(|_| {
        let manager = NSFileManager::defaultManager();
        let url = manager
            .URLForDirectory_inDomain_appropriateForURL_create_error(
                NSSearchPathDirectory::ApplicationSupportDirectory,
                NSSearchPathDomainMask::UserDomainMask,
                None,
                true,
            )
            .map_err(|_| AccessError::PersistenceFailed)?;
        let root = native_path(&url).map_err(|_| AccessError::PersistenceFailed)?;
        Broker::open(FileStore::open(root.join(PRIVATE_STORE_DIRECTORY))?)
    })
}

struct MacScope {
    url: Retained<NSURL>,
    active: bool,
    // Explicitly worker-local even if Foundation changes auto traits.
    _worker_local: PhantomData<Rc<()>>,
}

impl NativeScope for MacScope {
    #[allow(unsafe_code)]
    fn start(&mut self) -> bool {
        if self.active {
            return false;
        }
        // SAFETY: this is the actual file URL obtained by resolving an
        // explicit app-scoped bookmark, without an implicit start. A true
        // return is recorded and balanced by stop or Drop; false is not.
        self.active = unsafe { self.url.startAccessingSecurityScopedResource() };
        self.active
    }

    #[allow(unsafe_code)]
    fn stop(&mut self) {
        if self.active {
            self.active = false;
            // SAFETY: exactly one successful explicit start is outstanding.
            // Clear the flag so the bridge's own Drop cannot stop twice.
            unsafe { self.url.stopAccessingSecurityScopedResource() };
        }
    }

    fn root(&self) -> Result<PathBuf, AccessError> {
        if !self.active {
            return Err(AccessError::ScopeDenied);
        }
        native_path(&self.url)
    }

    fn refresh_read_only_bookmark(&self) -> Result<Vec<u8>, AccessError> {
        if !self.active {
            return Err(AccessError::ScopeDenied);
        }
        bookmark_bytes(&self.url).map_err(|_| AccessError::StaleRefreshFailed)
    }
}

impl Drop for MacScope {
    fn drop(&mut self) {
        self.stop();
    }
}

struct MacBackend;

impl AccessBackend for MacBackend {
    type Scope = MacScope;

    #[allow(unsafe_code)]
    fn resolve(&mut self, bookmark: &[u8]) -> Result<ResolvedScope<Self::Scope>, AccessError> {
        if bookmark.is_empty() || bookmark.len() > MAX_BOOKMARK_BYTES {
            return Err(AccessError::InvalidBookmark);
        }
        let data = NSData::with_bytes(bookmark);
        let mut stale = Bool::NO;
        // SAFETY: the data is retained for the call, and stale points to a
        // live correctly typed Objective-C BOOL on the current worker stack.
        // Explicit security scope resolution does not start access itself.
        let url = unsafe {
            NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
                &data,
                resolution_options(),
                None,
                &mut stale,
            )
        }
        .map_err(|_| AccessError::ResolveFailed)?;
        if !url.isFileURL() {
            return Err(AccessError::InvalidDirectory);
        }
        Ok(ResolvedScope {
            scope: MacScope {
                url,
                active: false,
                _worker_local: PhantomData,
            },
            stale: stale.as_bool(),
        })
    }
}

/// Run an admitted scan using the native backend, entirely on this worker.
/// The autorelease pool encloses resolution, scanning and native scope
/// release. Only tagged events and the final worker outcome leave the worker.
/// Do not call from the window thread.
pub fn run_job<S: CatalogStore>(
    job: Job<S>,
    limits: ScanLimits,
    emit: impl FnMut(JobEvent),
) -> JobFinished {
    autoreleasepool(|_| job.run(&mut MacBackend, limits, emit))
}

/// Opt-in bounded tree result using the same native read-only lease and pool.
pub fn run_job_with_tree<S: CatalogStore>(
    job: Job<S>,
    limits: ScanLimits,
    emit: impl FnMut(JobEvent),
) -> JobTreeFinished {
    autoreleasepool(|_| job.run_with_tree(&mut MacBackend, limits, emit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmark_creation_is_explicit_and_read_only() {
        assert_eq!(
            creation_options(),
            NSURLBookmarkCreationOptions::WithSecurityScope
                | NSURLBookmarkCreationOptions::SecurityScopeAllowOnlyReadAccess,
        );
    }

    #[test]
    fn resolution_disables_ui_and_volume_mounting() {
        assert_eq!(
            resolution_options(),
            NSURLBookmarkResolutionOptions::WithSecurityScope
                | NSURLBookmarkResolutionOptions::WithoutUI
                | NSURLBookmarkResolutionOptions::WithoutMounting,
        );
    }

    #[test]
    fn invalid_bookmark_is_rejected_without_native_access() {
        autoreleasepool(|_| {
            assert!(matches!(
                MacBackend.resolve(&[]),
                Err(AccessError::InvalidBookmark)
            ));
            assert!(matches!(
                MacBackend.resolve(&[1, 2, 3, 4]),
                Err(AccessError::ResolveFailed)
            ));
        });
    }
}
