//! Live filesystem observations for a single restore attempt.

use super::*;

fn metadata_inventory(
    source: &AbsoluteChain,
    quarantine: &AbsoluteChain,
    parents: (&RelativeChain, &RelativeChain),
    leaf: &PinnedDir,
    item: &ItemRecord,
    historical: &JournalReport,
    cancellation: &CancellationToken,
) -> Result<Inventory, RestoreError> {
    let mut budget = Budget::new(PlanLimits::default());
    let mut identities = Identities::protect_roots(source, quarantine);
    for other in &historical.manifest.items {
        if other.index != item.index {
            identities.directories.insert(other.object);
        }
    }
    // Protect the already observed ancestors of both endpoints as well as
    // both roots and other historical candidates. A same-object directory
    // alias is not admissible merely because the path is lexically distinct.
    for dir in parents.0.dirs.iter().chain(&parents.1.dirs) {
        identities.directory(object_key(&dir.identity))?;
    }
    let mut walker = Walker {
        budget: &mut budget,
        identities: &mut identities,
        root: &leaf.identity,
        owner: item.index,
        cancellation,
        #[cfg(target_os = "macos")]
        cargo_cache: item.rule_id == "rust.temp_cache",
        inventory: Inventory {
            entries: Default::default(),
            logical_bytes: 0,
        },
    };
    walker.walk(leaf, &mut PathBuf::new(), 0)?;
    let inventory = walker.inventory;
    // Conservative initial restore policy: reject hard-linked regular files,
    // since a single selected subtree cannot prove all other names are safe.
    if inventory
        .entries
        .values()
        .any(|e| e.kind == FileType::RegularFile && e.links != 1)
        || inventory.logical_bytes != item.bytes
        || inventory.entries.len() as u64 != item.item_count
    {
        return Err(RestoreError::ObservationChanged);
    }
    Ok(inventory)
}

fn markers(
    parent: &PinnedDir,
    item: &ItemRecord,
    root: &super::super::super::super::super::Identity,
    cancellation: &CancellationToken,
) -> Result<Vec<(&'static str, EntryObservation)>, RestoreError> {
    #[cfg(target_os = "macos")]
    if item.rule_id == "rust.temp_cache" {
        return Ok(super::super::super::super::cargo_temp::evidence(
            parent,
            &item.source.to_path(),
            root,
            cancellation,
        )?);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = root;
    let mut evidence = Vec::new();
    let mut names = Vec::new();
    for marker in PROJECT_MARKERS {
        check_cancel(cancellation)?;
        if let Some(observed) = observe_entry(parent, OsStr::new(marker), &parent.identity)?
            && observed.kind == FileType::RegularFile
        {
            names.push(marker.to_owned());
            evidence.push((marker, observed));
        }
    }
    if !classify_directory(&item.source.to_path(), &names)
        .is_some_and(|r| r.rule_id == item.rule_id)
    {
        return Err(PlanPreflightError::RuleChanged.into());
    }
    Ok(evidence)
}

pub(super) fn metadata_digest(
    inventory: &Inventory,
    stamp: &CandidateStamp,
    markers: &[(&str, EntryObservation)],
) -> Result<String, RestoreError> {
    // Canonical, length-delimited compact JSON tuples with native bytes;
    // no lossy paths, no dependence on readdir order or Debug formatting.
    let mut hash = Sha256::new();
    hash.update(b"diskloom-restore-metadata-v1\0");
    fn add<T: Serialize>(hash: &mut Sha256, value: &T) -> Result<(), RestoreError> {
        let bytes = serde_json::to_vec(value).map_err(|_| JournalError::InvalidLog)?;
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
        Ok(())
    }
    add(
        &mut hash,
        &(
            stamp.bytes,
            stamp.mode,
            stamp.modified,
            stamp.changed,
            inventory.logical_bytes,
            inventory.entries.len(),
        ),
    )?;
    for (name, entry) in markers {
        add(
            &mut hash,
            &(
                name,
                entry.key,
                entry.mode,
                entry.size,
                entry.links,
                entry.modified,
                entry.changed,
            ),
        )?;
    }
    for (path, e) in &inventory.entries {
        add(
            &mut hash,
            &(
                path.as_os_str().as_bytes(),
                e.key,
                e.mode,
                e.size,
                e.links,
                e.modified,
                e.changed,
            ),
        )?;
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub(super) struct Snapshot {
    pub(super) source: AbsoluteChain,
    pub(super) quarantine: AbsoluteChain,
    pub(super) source_parent: RelativeChain,
    pub(super) quarantine_parent: RelativeChain,
    pub(super) leaf: PinnedDir,
    pub(super) stamp: CandidateStamp,
    pub(super) inventory: Inventory,
    pub(super) markers: Vec<(&'static str, EntryObservation)>,
}

impl Snapshot {
    pub(super) fn prepare(
        source: AbsoluteChain,
        quarantine: AbsoluteChain,
        item: &ItemRecord,
        historical: &JournalReport,
        cancellation: &CancellationToken,
    ) -> Result<Self, RestoreError> {
        let mut src = relative_names(&source.path, &item.source.to_path(), false)?;
        let mut dst = relative_names(&quarantine.path, &item.destination.to_path(), false)?;
        let src_name = src.pop().ok_or(FilesystemError::InvalidPath)?;
        let dst_name = dst.pop().ok_or(FilesystemError::InvalidPath)?;
        let mut budget = Budget::new(PlanLimits::default());
        budget.pin(source.dirs.len() + quarantine.dirs.len() + src.len() + dst.len() + 1)?;
        let source_parent = RelativeChain::open(source.root(), src)?;
        let quarantine_parent = RelativeChain::open(quarantine.root(), dst)?;
        require_absent(source_parent.last(source.root()), &src_name)?;
        let leaf = quarantine_parent
            .last(quarantine.root())
            .open_child(&dst_name)?;
        if !leaf.identity.same_mount(&quarantine.root().identity)
            || object_key(&leaf.identity) != item.object
        {
            return Err(RestoreError::ObservationChanged);
        }
        let stamp = CandidateStamp::read(&leaf.file)?;
        let markers = markers(
            source_parent.last(source.root()),
            item,
            &source.root().identity,
            cancellation,
        )?;
        let inventory = metadata_inventory(
            &source,
            &quarantine,
            (&source_parent, &quarantine_parent),
            &leaf,
            item,
            historical,
            cancellation,
        )?;
        let result = Self {
            source,
            quarantine,
            source_parent,
            quarantine_parent,
            leaf,
            stamp,
            inventory,
            markers,
        };
        result.verify_position(item, historical, false, cancellation)?;
        Ok(result)
    }

    pub(super) fn verify_position(
        &self,
        item: &ItemRecord,
        historical: &JournalReport,
        restored: bool,
        cancellation: &CancellationToken,
    ) -> Result<(), RestoreError> {
        check_cancel(cancellation)?;
        self.source.revalidate()?;
        self.quarantine.revalidate()?;
        verify_disjoint(&self.source, &self.quarantine)?;
        self.source_parent.revalidate(self.source.root())?;
        self.quarantine_parent.revalidate(self.quarantine.root())?;
        let src = self.source_parent.last(self.source.root());
        let dst = self.quarantine_parent.last(self.quarantine.root());
        let source = item.source.to_path();
        let destination = item.destination.to_path();
        let source_name = source.file_name().ok_or(FilesystemError::InvalidPath)?;
        let destination_name = destination
            .file_name()
            .ok_or(FilesystemError::InvalidPath)?;
        let current = if restored {
            require_absent(dst, destination_name)?;
            src.open_child(source_name)?
        } else {
            require_absent(src, source_name)?;
            dst.open_child(destination_name)?
        };
        let stamp = CandidateStamp::read(&current.file)?;
        // Rename changes the moved directory's ctime. Descendant metadata
        // and the root's mode, mtime and size must still match the review.
        if current.identity != self.leaf.identity
            || (!restored && stamp != self.stamp)
            || (restored
                && (stamp.mode, stamp.modified, stamp.bytes)
                    != (self.stamp.mode, self.stamp.modified, self.stamp.bytes))
            || markers(src, item, &self.source.root().identity, cancellation)? != self.markers
            || metadata_inventory(
                &self.source,
                &self.quarantine,
                (&self.source_parent, &self.quarantine_parent),
                &current,
                item,
                historical,
                cancellation,
            )? != self.inventory
            || CandidateStamp::read(&current.file)? != stamp
        {
            return Err(RestoreError::ObservationChanged);
        }
        self.source_parent.revalidate(self.source.root())?;
        self.quarantine_parent.revalidate(self.quarantine.root())?;
        if restored {
            require_absent(dst, destination_name)?;
            if src.open_child(source_name)?.identity != current.identity {
                return Err(RestoreError::ObservationChanged);
            }
        } else {
            require_absent(src, source_name)?;
            if dst.open_child(destination_name)?.identity != current.identity {
                return Err(RestoreError::ObservationChanged);
            }
        }
        self.source.revalidate()?;
        self.quarantine.revalidate()?;
        check_cancel(cancellation)?;
        Ok(())
    }
}
