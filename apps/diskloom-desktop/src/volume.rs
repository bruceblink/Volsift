//! 平台卷信息读取和扫描路径匹配。

use std::path::{Path, PathBuf};

use sysinfo::Disks;

/// 一个可供界面展示的本地卷快照。
#[derive(Clone, Debug)]
pub struct VolumeInfo {
    /// 系统报告的卷名称。
    pub name: String,
    /// 系统报告的文件系统名称。
    pub filesystem: String,
    /// 卷的挂载路径。
    pub mount_point: PathBuf,
    /// 卷的总字节数。
    pub total_space: u64,
    /// 卷的可用字节数。
    pub available_space: u64,
}

/// 从当前操作系统读取卷级容量快照。
pub fn discover_volumes() -> Vec<VolumeInfo> {
    Disks::new_with_refreshed_list()
        .list()
        .iter()
        .filter(|disk| disk.total_space() > 0)
        .map(|disk| VolumeInfo {
            name: disk.name().to_string_lossy().into_owned(),
            filesystem: disk.file_system().to_string_lossy().into_owned(),
            mount_point: disk.mount_point().to_owned(),
            total_space: disk.total_space(),
            available_space: disk.available_space(),
        })
        .collect()
}

/// 选择与扫描路径匹配度最高的卷，最长挂载路径优先。
pub fn volume_for_path(volumes: &[VolumeInfo], path: &Path) -> Option<usize> {
    let normalized = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    volumes
        .iter()
        .enumerate()
        .filter(|(_, volume)| normalized.starts_with(&volume.mount_point))
        .max_by_key(|(_, volume)| volume.mount_point.components().count())
        .map(|(index, _)| index)
}

/// 将字节数转换为稳定的界面文本。
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_the_longest_mount_prefix() {
        let volumes = vec![
            VolumeInfo {
                name: "root".to_owned(),
                filesystem: "apfs".to_owned(),
                mount_point: PathBuf::from("/"),
                total_space: 1,
                available_space: 1,
            },
            VolumeInfo {
                name: "data".to_owned(),
                filesystem: "apfs".to_owned(),
                mount_point: PathBuf::from("/Users"),
                total_space: 1,
                available_space: 1,
            },
        ];
        assert_eq!(volume_for_path(&volumes, Path::new("/Users/demo")), Some(1));
    }

    #[test]
    fn formats_bytes_with_binary_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
    }
}
