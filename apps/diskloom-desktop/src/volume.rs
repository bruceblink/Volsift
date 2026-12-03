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

/// 选择最长的挂载路径前缀；此函数不在窗口线程上执行文件系统 I/O。
///
/// 扫描器在后台规范化所选目录，并通过 Started 事件返回规范路径。
pub fn volume_for_path(volumes: &[VolumeInfo], path: &Path) -> Option<usize> {
    volumes
        .iter()
        .enumerate()
        .filter(|(_, volume)| path.starts_with(&volume.mount_point))
        .max_by_key(|(_, volume)| volume.mount_point.components().count())
        .map(|(index, _)| index)
}

/// 返回已用容量占比；未知总容量不生成虚构百分比。
pub fn used_fraction(volume: &VolumeInfo) -> Option<f32> {
    if volume.total_space == 0 {
        return None;
    }
    let used = volume.total_space.saturating_sub(volume.available_space);
    Some((used as f64 / volume.total_space as f64).clamp(0.0, 1.0) as f32)
}

/// 返回已用容量的整数百分比，使用加宽整数避免容量乘法溢出。
pub fn used_percent(volume: &VolumeInfo) -> Option<u64> {
    if volume.total_space == 0 {
        return None;
    }
    let used = volume.total_space.saturating_sub(volume.available_space);
    Some(((u128::from(used) * 100) / u128::from(volume.total_space)) as u64)
}

/// 将字节数转换为二进制容量单位。
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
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

    fn volume(mount: &str, total: u64, available: u64) -> VolumeInfo {
        VolumeInfo {
            name: "test".to_owned(),
            filesystem: "test".to_owned(),
            mount_point: PathBuf::from(mount),
            total_space: total,
            available_space: available,
        }
    }

    #[test]
    fn chooses_the_longest_mount_prefix_without_accessing_the_path() {
        let volumes = vec![volume("/", 1, 1), volume("/Users", 1, 1)];
        assert_eq!(
            volume_for_path(&volumes, Path::new("/Users/missing/project")),
            Some(1)
        );
        assert_eq!(
            volume_for_path(&volumes, Path::new("/Users-other/project")),
            Some(0)
        );
        assert_eq!(
            volume_for_path(&volumes, Path::new("relative/project")),
            None
        );
    }

    #[test]
    fn formats_binary_units_through_large_volumes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1_099_511_627_776), "1.0 TiB");
        assert_eq!(format_bytes(u64::MAX), "16.0 EiB");
    }

    #[test]
    fn capacity_ratio_handles_empty_full_unknown_and_extreme_volumes() {
        assert_eq!(used_fraction(&volume("/", 100, 100)), Some(0.0));
        assert_eq!(used_fraction(&volume("/", 100, 50)), Some(0.5));
        assert_eq!(used_fraction(&volume("/", 100, 0)), Some(1.0));
        assert_eq!(used_fraction(&volume("/", 0, 0)), None);
        assert_eq!(used_fraction(&volume("/", 100, 200)), Some(0.0));
        assert_eq!(used_percent(&volume("/", u64::MAX, 0)), Some(100));
        assert_eq!(used_percent(&volume("/", u64::MAX, u64::MAX / 2)), Some(50));
        assert_eq!(used_percent(&volume("/", 0, 0)), None);
    }
}
