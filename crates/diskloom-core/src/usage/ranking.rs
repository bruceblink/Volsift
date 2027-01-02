use super::{DiskUsageTree, TreeCompleteness, UsageKind, UsageNodeId};
use std::{cmp::Reverse, collections::BinaryHeap};

/// 单次排行最多保留的文件数，不改变目录树和扫描预算。
pub const MAX_RANKED_FILES: usize = 1024;

/// 仅供浏览。节点标识只能在生成此排行的同一份报告中使用。
#[derive(Debug)]
pub struct FileRanking {
    /// 按逻辑长度降序，同大小时按报告中的登记顺序排列。
    pub files: Vec<UsageNodeId>,
    /// 有已知长度、但未进入前 N 名的普通文件数，不含未知项。
    pub omitted: usize,
    /// 原始树的缺失原因，与排行截断分开报告。
    pub coverage: TreeCompleteness,
}

impl DiskUsageTree {
    /// 从已有索引选取大文件，不访问磁盘，不把目录汇总当作文件。
    /// 以路径为单位，与树的逻辑字节口径一致。显示时再按节点拼接路径。
    pub fn largest_files(&self, limit: usize) -> FileRanking {
        let capacity = limit.min(MAX_RANKED_FILES).min(self.nodes.len());
        let mut heap = BinaryHeap::with_capacity(capacity);
        let mut known = 0;
        for (index, node) in self.nodes.iter().enumerate() {
            if node.kind() != UsageKind::File {
                continue;
            }
            let Some(bytes) = node.total_bytes() else {
                continue;
            };
            known += 1;
            // 堆顶是当前最小的文件，等长时先替换后出现的节点。
            let key = (Reverse(bytes), index);
            if heap.len() < capacity {
                heap.push(key);
            } else if let Some(mut last) = heap.peek_mut()
                && key < *last
            {
                *last = key;
            }
        }
        FileRanking {
            omitted: known - heap.len(),
            files: heap
                .into_sorted_vec()
                .into_iter()
                .map(|(_, index)| UsageNodeId(index))
                .collect(),
            coverage: self.nodes[self.root_id().index()].completeness(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::{TreeLimits, TreeReason, UsageBuilder};
    use std::path::Path;

    #[test]
    fn ranking_separates_unknown_empty_and_summary_without_changing_candidates() {
        let mut b = UsageBuilder::new(Path::new("fixture"), 8, TreeLimits::default()).unwrap();
        let root = b.root_id();
        b.enumerated(root);
        let summary = b
            .push(root, "target".as_ref(), UsageKind::Directory, None)
            .unwrap();
        b.artifact_summary(summary, 999);
        b.associate(summary, 42);
        b.push(root, "missing".as_ref(), UsageKind::File, None)
            .unwrap();
        let zero = b
            .push(root, "empty".as_ref(), UsageKind::File, Some(0))
            .unwrap();
        let first = b
            .push(root, "甲".as_ref(), UsageKind::File, Some(7))
            .unwrap();
        let second = b
            .push(root, "乙".as_ref(), UsageKind::File, Some(7))
            .unwrap();
        let big = b
            .push(root, "big".as_ref(), UsageKind::File, Some(u64::MAX))
            .unwrap();
        let tree = b.finish();
        let two = tree.largest_files(2);
        assert_eq!(two.files, [big, first]);
        assert_eq!(two.omitted, 2);
        assert!(two.coverage.contains(TreeReason::MountBoundary));
        assert_eq!(
            tree.largest_files(usize::MAX).files,
            [big, first, second, zero]
        );
        assert_eq!(tree.largest_files(0).omitted, 4);
        assert_eq!(tree.node(summary).unwrap().finding_index(), Some(42));
    }

    #[test]
    fn bounded_ranking_reports_index_loss_separately_from_truncation() {
        let mut b = UsageBuilder::new(Path::new("fixture"), 10_000, TreeLimits::default()).unwrap();
        let root = b.root_id();
        b.enumerated(root);
        for i in 0..10_000 {
            b.push(root, format!("file-{i}").as_ref(), UsageKind::File, Some(i))
                .unwrap();
        }
        assert!(
            b.push(root, "overflow".as_ref(), UsageKind::File, Some(20_000))
                .is_none()
        );
        let tree = b.finish();
        let r = tree.largest_files(usize::MAX);
        assert_eq!(r.files.len(), MAX_RANKED_FILES);
        assert_eq!(r.omitted, 10_000 - MAX_RANKED_FILES);
        assert!(r.coverage.contains(TreeReason::NodeLimit));
        for (i, id) in r.files.iter().enumerate() {
            assert_eq!(
                tree.node(*id).unwrap().total_bytes(),
                Some(9999 - i as u128)
            );
        }
    }
    #[test]
    fn cancelled_report_keeps_only_the_known_prefix() {
        let mut b =
            UsageBuilder::new(Path::new("fixture"), 100_000, TreeLimits::default()).unwrap();
        let root = b.root_id();
        b.enumerated(root);
        for i in 0..100_000 {
            b.push(
                root,
                format!("part-{i}").as_ref(),
                UsageKind::File,
                Some(100_000 - i),
            )
            .unwrap();
        }
        b.mark(root, TreeReason::Cancelled);
        let tree = b.finish();
        let result = tree.largest_files(1);
        assert!(result.coverage.contains(TreeReason::Cancelled));
        assert_eq!(result.omitted, 99_999);
        assert_eq!(
            tree.path(result.files[0]).unwrap(),
            Path::new("fixture").join("part-0")
        );
    }
}

#[test]
fn arena_reservation_leaves_room_for_native_names() {
    use crate::usage::{TreeLimits, TreeReason, UsageBuilder, UsageNode};
    use std::path::Path;
    let root = Path::new("fixture");
    let budget = root.as_os_str().as_encoded_bytes().len() + 8 * size_of::<UsageNode>();
    let mut builder = UsageBuilder::new(
        root,
        usize::MAX,
        TreeLimits {
            max_nodes: usize::MAX,
            max_index_bytes: budget,
        },
    )
    .unwrap();
    let parent = builder.root_id();
    builder.enumerated(parent);
    for i in 0..4 {
        let name = format!("文件-{i}");
        builder
            .push(parent, name.as_ref(), UsageKind::File, Some(i))
            .expect("four files and their names fit");
    }
    let tree = builder.finish();
    let rank = tree.largest_files(4);
    assert_eq!(rank.files.len(), 4);
    assert_eq!(tree.path(rank.files[0]).unwrap(), root.join("文件-3"));
    assert!(!rank.coverage.contains(TreeReason::IndexLimit));
    assert!(tree.accounted_index_bytes() <= budget);
}
