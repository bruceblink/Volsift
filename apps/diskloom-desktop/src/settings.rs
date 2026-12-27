//! Private versioned scan preferences. Not a scan grant or cleanup authority.
//! Reads do not initialize storage. Saves compare the last read bytes under a
//! cooperating-process lock and use create-new temporary files + atomic replace.
//! No content, credentials, bookmarks, scan results or cleanup receipts.
use super::text_scale::TextScale;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

const MAX_BYTES: usize = 512 * 1024;
const MAX_PATH_UNITS: usize = 32_768;
const VERSION: u32 = 1;

fn is_disabled(value: &bool) -> bool {
    !*value
}

pub(super) fn hidden_label(include_hidden: bool) -> &'static str {
    if include_hidden {
        "包含隐藏目录"
    } else {
        "排除隐藏子目录"
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "platform",
    content = "units",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub(super) enum NativePath {
    Unix(Vec<u8>),
    Windows(Vec<u16>),
}

impl NativePath {
    #[cfg(not(feature = "mas-sandbox"))]
    fn from_path(path: &Path) -> io::Result<Self> {
        validate_path(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let native = Self::Unix(path.as_os_str().as_bytes().to_vec());
            native.to_path()?;
            Ok(native)
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let native = Self::Windows(path.as_os_str().encode_wide().collect());
            native.to_path()?;
            Ok(native)
        }
    }

    fn to_path(&self) -> io::Result<PathBuf> {
        let path = match self {
            #[cfg(unix)]
            Self::Unix(units)
                if !units.is_empty() && units.len() <= MAX_PATH_UNITS && !units.contains(&0) =>
            {
                use std::os::unix::ffi::OsStringExt;
                PathBuf::from(std::ffi::OsString::from_vec(units.clone()))
            }
            #[cfg(windows)]
            Self::Windows(units)
                if !units.is_empty() && units.len() <= MAX_PATH_UNITS && !units.contains(&0) =>
            {
                use std::os::windows::ffi::OsStringExt;
                PathBuf::from(std::ffi::OsString::from_wide(units))
            }
            _ => return Err(invalid("invalid or foreign native path")),
        };
        validate_path(&path)?;
        Ok(path)
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn validate_path(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || path.components().any(|c| matches!(c, Component::ParentDir))
        || path.as_os_str().as_encoded_bytes().len() > MAX_PATH_UNITS * 4
        || path.as_os_str().as_encoded_bytes().contains(&0)
    {
        return Err(invalid("invalid absolute directory path"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum SavedScope {
    Path { native: NativePath },
    Grant { id: Uuid, generation: u64 },
}

impl SavedScope {
    #[cfg(not(feature = "mas-sandbox"))]
    pub(super) fn from_path(path: &Path) -> io::Result<Self> {
        Ok(Self::Path {
            native: NativePath::from_path(path)?,
        })
    }

    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    pub(super) fn from_grant(grant: diskloom_access::GrantRef) -> io::Result<Self> {
        let id = Uuid::parse_str(&grant.id.to_string()).map_err(|_| invalid("invalid grant ID"))?;
        let scope = Self::Grant {
            id,
            generation: grant.generation,
        };
        scope.validate()?;
        Ok(scope)
    }

    fn validate(&self) -> io::Result<()> {
        match self {
            Self::Path { native } => {
                if cfg!(feature = "mas-sandbox") {
                    return Err(invalid("ordinary path not allowed in sandbox preferences"));
                }
                native.to_path()?;
            }
            Self::Grant { id, generation } => {
                if !cfg!(feature = "mas-sandbox") || id.is_nil() || *generation == 0 {
                    return Err(invalid("invalid grant preference"));
                }
            }
        }
        Ok(())
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::Path { native } => native
                .to_path()
                .map(|p| super::path_text::PathText::new(&p).text)
                .unwrap_or_else(|_| "无效目录".into()),
            Self::Grant { id, generation } => format!("授权记录 {id} · 世代 {generation}"),
        }
    }

    #[cfg(not(feature = "mas-sandbox"))]
    pub(super) fn existing_path(&self) -> io::Result<PathBuf> {
        let Self::Path { native } = self else {
            return Err(invalid("not a path preference"));
        };
        let path = native.to_path()?;
        // A stored path is only a default for the next manual scan. A newly
        // substituted symlink or unavailable root is not followed on restore.
        let actual = path.canonicalize()?;
        if actual != path || !fs::symlink_metadata(&path)?.is_dir() {
            return Err(invalid("saved directory changed or is unavailable"));
        }
        Ok(path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preferences {
    version: u32,
    pub(super) max_depth: usize,
    pub(super) max_entries: usize,
    pub(super) include_hidden: bool,
    pub(super) default_scope: Option<SavedScope>,
    // A missing field in an existing v1 file means the original 100%.
    // Omit the default so saving unscaled preferences retains the old shape.
    #[serde(default, skip_serializing_if = "TextScale::is_default")]
    pub(super) text_scale_percent: TextScale,
    #[serde(default, skip_serializing_if = "is_disabled")]
    pub(super) background_scan_enabled: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: VERSION,
            max_depth: 32,
            max_entries: 200_000,
            include_hidden: true,
            default_scope: None,
            text_scale_percent: TextScale::default(),
            background_scan_enabled: false,
        }
    }
}
impl Preferences {
    fn validate(&self) -> io::Result<()> {
        if self.version != VERSION
            || !(1..=64).contains(&self.max_depth)
            || !(10_000..=1_000_000).contains(&self.max_entries)
        {
            return Err(invalid("unsupported settings version or limits"));
        }
        if self.background_scan_enabled && self.default_scope.is_none() {
            return Err(invalid(
                "background scanning requires a saved default scope",
            ));
        }
        if let Some(scope) = &self.default_scope {
            scope.validate()?;
        }
        Ok(())
    }

    pub(super) fn draft(
        max_depth: usize,
        max_entries: usize,
        include_hidden: bool,
        default_scope: Option<SavedScope>,
        text_scale_percent: TextScale,
        background_scan_enabled: bool,
    ) -> Self {
        Self {
            version: VERSION,
            max_depth,
            max_entries,
            include_hidden,
            default_scope,
            text_scale_percent,
            background_scan_enabled,
        }
    }

    fn normalize_for_save(&mut self) -> io::Result<()> {
        self.validate()?;
        #[cfg(not(feature = "mas-sandbox"))]
        if let Some(SavedScope::Path { native }) = &self.default_scope {
            // Save only the explicitly selected root, with its native canonical path.
            let path = native.to_path()?.canonicalize()?;
            if !fs::symlink_metadata(&path)?.is_dir() {
                return Err(invalid("default is not a directory"));
            }
            self.default_scope = Some(SavedScope::from_path(&path)?);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct Loaded {
    pub(super) preferences: Preferences,
    raw: Option<Vec<u8>>,
}

#[derive(Clone)]
pub(super) struct Store {
    directory: PathBuf,
}

impl Store {
    pub(super) fn for_user() -> io::Result<Self> {
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        let parent = diskloom_access_macos::settings_parent()
            .map_err(|_| invalid("private Application Support unavailable"))?;
        #[cfg(not(feature = "mas-sandbox"))]
        let parent = std::env::home_dir().ok_or_else(|| invalid("user home unavailable"))?;
        Self::in_parent(&parent)
    }

    fn in_parent(parent: &Path) -> io::Result<Self> {
        let parent = parent.canonicalize()?;
        if !parent.is_dir() || !parent.is_absolute() {
            return Err(invalid("invalid settings parent"));
        }
        let name = if cfg!(feature = "mas-sandbox") {
            "io.github.bruceblink.volsift.mas.preferences-v1"
        } else {
            ".volsift-settings-v1"
        };
        Ok(Self {
            directory: parent.join(name),
        })
    }

    fn check_directory(&self, create: bool) -> io::Result<bool> {
        if create {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(false);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&self.directory) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        let meta = match fs::symlink_metadata(&self.directory) {
            Ok(m) => m,
            Err(e) if !create && e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        if !meta.is_dir()
            || !private_object(&meta, true)
            || self.directory.canonicalize()? != self.directory
        {
            return Err(invalid("insecure settings directory"));
        }
        Ok(true)
    }

    fn read_existing(&self) -> io::Result<Loaded> {
        if !self.check_directory(false)? {
            return Ok(Loaded {
                preferences: Preferences::default(),
                raw: None,
            });
        }
        let path = self.directory.join("settings.json");
        let mut options = OpenOptions::new();
        options.read(true);
        no_follow(&mut options);
        let file = match options.open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // A dangling link is not a missing settings file.
                if fs::symlink_metadata(&path).is_ok() {
                    return Err(invalid("invalid settings file"));
                }
                return Ok(Loaded {
                    preferences: Preferences::default(),
                    raw: None,
                });
            }
            Err(e) => return Err(e),
        };
        let meta = file.metadata()?;
        if !meta.is_file() || !private_object(&meta, false) || meta.len() > MAX_BYTES as u64 {
            return Err(invalid("invalid or oversized settings file"));
        }
        let mut raw = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut raw)?;
        if raw.len() > MAX_BYTES || !self.check_directory(false)? {
            return Err(invalid("settings changed during read"));
        }
        let preferences: Preferences =
            serde_json::from_slice(&raw).map_err(|_| invalid("invalid settings JSON"))?;
        preferences.validate()?;
        Ok(Loaded {
            preferences,
            raw: Some(raw),
        })
    }

    pub(super) fn load(&self) -> io::Result<Loaded> {
        self.read_existing()
    }

    pub(super) fn save(
        &self,
        expected: &Loaded,
        mut preferences: Preferences,
    ) -> io::Result<Loaded> {
        preferences.normalize_for_save()?;
        self.check_directory(true)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        no_follow(&mut options);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options.open(self.directory.join("settings.lock"))?;
        if !lock.metadata()?.is_file() || !private_object(&lock.metadata()?, false) {
            return Err(invalid("insecure settings lock"));
        }
        lock.try_lock()?;
        // Compare bytes and validate the old file, including incompatible schema.
        if self.read_existing()?.raw != expected.raw {
            return Err(invalid("settings changed; reload before saving"));
        }
        let raw =
            serde_json::to_vec(&preferences).map_err(|_| invalid("settings encode failed"))?;
        if raw.len() > MAX_BYTES {
            return Err(invalid("settings size limit exceeded"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.directory)?;
        if !private_object(&temp.as_file().metadata()?, false) {
            return Err(invalid("insecure temporary settings"));
        }
        temp.write_all(&raw)?;
        temp.as_file().sync_all()?;
        if !self.check_directory(false)? || self.read_existing()?.raw != expected.raw {
            return Err(invalid("settings changed before commit"));
        }
        temp.persist(self.directory.join("settings.json"))
            .map_err(|e| e.error)?;
        // Directory sync is supported on Unix. On Windows the tempfile
        // library's replacement and flushed file are used; no power-loss claim.
        #[cfg(unix)]
        fs::File::open(&self.directory)?.sync_all()?;
        let loaded = self.read_existing()?;
        if loaded.raw.as_deref() != Some(raw.as_slice()) {
            return Err(invalid("settings readback mismatch"));
        }
        Ok(loaded)
    }
}

fn no_follow(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT
        options.custom_flags(0x0020_0000);
    }
}

fn private_object(meta: &Metadata, directory: bool) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.uid() == rustix::process::geteuid().as_raw()
            && meta.mode() & 0o7777 == if directory { 0o700 } else { 0o600 }
            && (directory || meta.nlink() == 1)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // User profile ACL is the OS boundary; reject reparse points.
        let _ = directory;
        meta.file_attributes() & 0x400 == 0
    }
}

pub(super) struct SettingsState {
    pub(super) initialized: bool,
    pub(super) busy: bool,
    pub(super) store: Option<Store>,
    pub(super) saved: Option<Loaded>,
    pub(super) default_scope: Option<SavedScope>,
    pub(super) text_scale: TextScale,
    #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
    pub(super) background_enabled: bool,
    pub(super) notice: String,
}
impl Default for SettingsState {
    fn default() -> Self {
        Self {
            initialized: false,
            busy: false,
            store: None,
            saved: None,
            default_scope: None,
            text_scale: TextScale::default(),
            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
            background_enabled: false,
            notice: "尚未读取本地设置".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_is_non_creating_and_save_reopens_exact_values() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::in_parent(temp.path()).unwrap();
        let initial = store.load().unwrap();
        assert!(!store.directory.exists());
        assert_eq!(initial.preferences, Preferences::default());
        let mut values = initial.preferences.clone();
        values.max_depth = 17;
        values.max_entries = 80_000;
        values.include_hidden = false;
        let saved = store.save(&initial, values.clone()).unwrap();
        assert_eq!(saved.preferences, values);
        assert_eq!(store.load().unwrap().preferences, values);
        assert!(store.save(&initial, Preferences::default()).is_err());
    }

    #[test]
    fn settings_legacy_text_scale_and_explicit_save_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::in_parent(temp.path()).unwrap();
        let initial = store.load().unwrap();
        let default_json = serde_json::to_value(&initial.preferences).unwrap();
        assert!(default_json.get("text_scale_percent").is_none());
        let legacy: Preferences = serde_json::from_str(
            r#"{"version":1,"max_depth":32,"max_entries":200000,"include_hidden":true,"default_scope":null}"#,
        ).unwrap();
        assert_eq!(legacy, initial.preferences);
        let mut values = legacy;
        values.text_scale_percent = TextScale::Larger200;
        assert_eq!(
            store.load().unwrap().preferences.text_scale_percent,
            TextScale::Normal
        );
        assert!(!store.directory.exists());
        let saved = store.save(&initial, values.clone()).unwrap();
        assert_eq!(saved.preferences, values);
        let reopened = store.load().unwrap();
        assert_eq!(
            reopened.preferences.text_scale_percent,
            TextScale::Larger200
        );
        assert_eq!(
            reopened.preferences.max_depth,
            initial.preferences.max_depth
        );
        assert_eq!(
            reopened.preferences.default_scope,
            initial.preferences.default_scope
        );
        assert!(store.save(&initial, values.clone()).is_err());
        values.text_scale_percent = TextScale::Normal;
        let reset = store.save(&reopened, values).unwrap();
        assert_eq!(reset.preferences.text_scale_percent, TextScale::Normal);
        assert!(
            serde_json::to_value(&reset.preferences)
                .unwrap()
                .get("text_scale_percent")
                .is_none()
        );
    }

    #[test]
    fn invalid_text_scale_is_not_silently_normalized_or_overwritten() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::in_parent(temp.path()).unwrap();
        let initial = store.load().unwrap();
        let saved = store.save(&initial, Preferences::default()).unwrap();
        let path = store.directory.join("settings.json");
        let mut json = serde_json::to_value(&saved.preferences).unwrap();
        for value in [
            serde_json::json!(99),
            serde_json::json!(201),
            serde_json::json!(101),
            serde_json::json!(null),
            serde_json::json!("200"),
        ] {
            json["text_scale_percent"] = value;
            let raw = serde_json::to_vec(&json).unwrap();
            fs::write(&path, &raw).unwrap();
            assert!(store.load().is_err());
            assert!(store.save(&saved, Preferences::default()).is_err());
            assert_eq!(fs::read(&path).unwrap(), raw);
        }
    }

    #[test]
    fn settings_reject_corrupt_unknown_oversized_or_insecure_files() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::in_parent(temp.path()).unwrap();
        let initial = store.load().unwrap();
        store.save(&initial, Preferences::default()).unwrap();
        let file = store.directory.join("settings.json");
        for bytes in [b"{".to_vec(), br#"{"version":99,"max_depth":32,"max_entries":200000,"include_hidden":true,"default_scope":null}"#.to_vec(), vec![b'x'; MAX_BYTES+1]] {
            fs::write(&file, &bytes).unwrap();
            assert!(store.load().is_err());
            assert!(store.save(&initial, Preferences::default()).is_err());
            assert_eq!(fs::read(&file).unwrap(), bytes);
        }
    }

    #[cfg(not(feature = "mas-sandbox"))]
    #[test]
    fn settings_default_path_is_saved_only_on_explicit_save_and_unavailable_on_removal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let directory = root.join("selected directory");
        fs::create_dir(&directory).unwrap();
        let store = Store::in_parent(&root).unwrap();
        let initial = store.load().unwrap();
        let values = Preferences {
            default_scope: Some(SavedScope::from_path(&directory).unwrap()),
            ..Preferences::default()
        };
        assert!(store.load().unwrap().preferences.default_scope.is_none());
        let saved = store.save(&initial, values).unwrap();
        assert_eq!(
            saved
                .preferences
                .default_scope
                .as_ref()
                .unwrap()
                .existing_path()
                .unwrap(),
            directory
        );
        fs::remove_dir(&directory).unwrap();
        let reopened = store.load().unwrap();
        assert!(
            reopened
                .preferences
                .default_scope
                .as_ref()
                .unwrap()
                .existing_path()
                .is_err()
        );
        let cleared = Preferences {
            default_scope: None,
            ..reopened.preferences.clone()
        };
        assert!(
            store
                .save(&reopened, cleared)
                .unwrap()
                .preferences
                .default_scope
                .is_none()
        );
    }

    #[cfg(all(unix, not(feature = "mas-sandbox")))]
    #[test]
    fn settings_preserve_native_path_and_reject_replaced_directory_alias() {
        use std::os::unix::ffi::OsStringExt;
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        // APFS can reject arbitrary non-UTF-8 names (EILSEQ). Verify the
        // lossless encoding independently of whether the volume accepts them.
        let raw = root.join(std::ffi::OsString::from_vec(b"dir-\xff".to_vec()));
        let native = NativePath::from_path(&raw).unwrap();
        let encoded = serde_json::to_vec(&native).unwrap();
        let decoded: NativePath = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.to_path().unwrap(), raw);
        #[cfg(target_os = "linux")]
        let path = raw;
        #[cfg(not(target_os = "linux"))]
        let path = root.join("目录 with spaces");
        fs::create_dir(&path).unwrap();
        let store = Store::in_parent(&root).unwrap();
        let initial = store.load().unwrap();
        let values = Preferences {
            default_scope: Some(SavedScope::from_path(&path).unwrap()),
            ..Preferences::default()
        };
        let saved = store.save(&initial, values).unwrap();
        let scope = saved.preferences.default_scope.unwrap();
        assert_eq!(scope.existing_path().unwrap(), path);
        fs::rename(&path, root.join("original")).unwrap();
        symlink(root.join("original"), &path).unwrap();
        assert!(scope.existing_path().is_err());
        assert!(store.load().is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn settings_refuse_links_and_non_private_namespace() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        let store = Store::in_parent(temp.path()).unwrap();
        let initial = store.load().unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, &store.directory).unwrap();
        assert!(store.load().is_err());
        assert!(store.save(&initial, Preferences::default()).is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        fs::remove_file(&store.directory).unwrap();
        store.save(&initial, Preferences::default()).unwrap();
        let file = store.directory.join("settings.json");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(store.load().is_err());
        fs::remove_file(&file).unwrap();
        let target = temp.path().join("sentinel");
        fs::write(&target, b"preserve").unwrap();
        symlink(&target, &file).unwrap();
        assert!(store.save(&initial, Preferences::default()).is_err());
        assert_eq!(fs::read(target).unwrap(), b"preserve");
    }
}
