//! Streaming candidate measurement, shared by legacy and artifact scans.
use super::*;

impl<F: FnMut(ScanEvent)> ScanState<'_, F> {
    pub(super) fn measure_tree(
        &mut self,
        path: &Path,
        depth: usize,
        node: Option<UsageNodeId>,
        discover_nested: Option<&ArtifactScan>,
    ) -> Measurement {
        // The existing candidate stack carries an inline optional ID; tree
        // capture has no second path queue or filesystem traversal.
        let mut stack = vec![(path.to_owned(), depth, node)];
        let mut measurement = Measurement::default();
        let mut seen = HashSet::new();

        'tree: while let Some((current, depth, node)) = stack.pop() {
            if let Some(reason) = self.directory_stop(depth) {
                self.tree_mark(node, reason);
                measurement.completeness.mark(reason);
                if reason != IncompleteReason::DepthLimit {
                    break;
                }
                continue;
            }
            let mut entries = match fs::read_dir(&current) {
                Ok(entries) => entries,
                Err(error) => {
                    self.tree_mark(node, IncompleteReason::IoError);
                    measurement.completeness.mark(IncompleteReason::IoError);
                    self.warning(&current, error, IncompleteReason::IoError);
                    continue;
                }
            };
            loop {
                let entry = match self.next_entry(&mut entries) {
                    Ok(Some(Ok(entry))) => entry,
                    Ok(Some(Err(error))) => {
                        self.tree_mark(node, IncompleteReason::IoError);
                        measurement.completeness.mark(IncompleteReason::IoError);
                        self.warning(&current, error, IncompleteReason::IoError);
                        continue;
                    }
                    Ok(None) => {
                        self.tree_enumerated(node);
                        break;
                    }
                    Err(reason) => {
                        self.tree_mark(node, reason);
                        measurement.completeness.mark(reason);
                        break 'tree;
                    }
                };
                let child = entry.path();
                let metadata = match fs::symlink_metadata(&child) {
                    Ok(metadata) => metadata,
                    Err(error) => {
                        let _ = self.observe(node, &child, None);
                        self.tree_mark(node, IncompleteReason::IoError);
                        measurement.completeness.mark(IncompleteReason::IoError);
                        self.warning(&child, error, IncompleteReason::IoError);
                        continue;
                    }
                };
                if !self.request.include_hidden && hidden_directory(&child, &metadata) {
                    self.completeness
                        .mark(IncompleteReason::HiddenDirectoryExcluded);
                    measurement
                        .completeness
                        .mark(IncompleteReason::HiddenDirectoryExcluded);
                    self.tree_mark(node, IncompleteReason::HiddenDirectoryExcluded);
                    continue;
                }
                let child_node = self.observe(node, &child, Some(&metadata));
                if is_link(&metadata) {
                    continue;
                }
                if let Err(reason) = self.check_scope(&child, &metadata, child_node) {
                    measurement.completeness.mark(reason);
                    continue;
                }
                if let Some(mode) = discover_nested
                    && metadata.is_dir()
                    && let Some(rule) =
                        artifact_scan::nested_rule(&child, self.artifact_scope.as_ref())
                {
                    measurement.contains_artifact = true;
                    self.handle_artifact(&child, depth.saturating_add(1), child_node, rule, mode);
                    continue;
                }
                measurement.count += 1;
                if metadata.is_dir() {
                    stack.push((child, depth.saturating_add(1), child_node));
                } else if metadata.is_file() {
                    // The tree measures logical bytes by path; findings count
                    // each file identity only once within the candidate.
                    measurement.path_bytes += u128::from(metadata.len());
                    let unique = match file_identity(&child, &metadata) {
                        Ok(key) => seen.insert(key),
                        Err(error) => {
                            // Never merge two files on weak or missing identity.
                            measurement
                                .completeness
                                .mark(IncompleteReason::IdentityUnavailable);
                            self.warning(&child, error, IncompleteReason::IdentityUnavailable);
                            true
                        }
                    };
                    if unique {
                        measurement.bytes = measurement.bytes.saturating_add(metadata.len());
                    }
                }
            }
        }
        if self.control.is_cancelled() {
            measurement.completeness.mark(IncompleteReason::Cancelled);
            self.completeness.mark(IncompleteReason::Cancelled);
        }
        measurement
    }
}
