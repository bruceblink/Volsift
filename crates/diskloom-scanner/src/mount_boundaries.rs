//! Linux mount topology snapshot. No new grants or filesystem traversal.
//!
//! Device IDs alone do not identify bind mounts. Read the kernel's native
//! mountpoint names once, before tree capture, and exclude strict descendants.
//! This is a snapshot, not protection against concurrent mount substitution.
use std::{
    collections::HashSet,
    ffi::OsString,
    fs::File,
    io::{self, Read},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

const MAX_TABLE_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn read(root: &Path) -> io::Result<HashSet<PathBuf>> {
    let mut bytes = Vec::new();
    File::open("/proc/self/mountinfo")?
        .take((MAX_TABLE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_TABLE_BYTES {
        return Err(invalid());
    }
    parse(root, &bytes)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid or oversized mountinfo")
}

fn decode(field: &[u8]) -> io::Result<PathBuf> {
    let mut bytes = Vec::with_capacity(field.len());
    let mut i = 0;
    while i < field.len() {
        if field[i] != b'\\' {
            bytes.push(field[i]);
            i += 1;
            continue;
        }
        let escape = field.get(i + 1..i + 4).ok_or_else(invalid)?;
        bytes.push(match escape {
            b"040" => b' ',
            b"011" => b'\t',
            b"012" => b'\n',
            b"134" => b'\\',
            _ => return Err(invalid()),
        });
        i += 4;
    }
    if bytes.contains(&0) {
        return Err(invalid());
    }
    let path = PathBuf::from(OsString::from_vec(bytes));
    if !path.is_absolute() {
        return Err(invalid());
    }
    Ok(path)
}

fn parse(root: &Path, table: &[u8]) -> io::Result<HashSet<PathBuf>> {
    if table.is_empty() || !table.ends_with(b"\n") {
        return Err(invalid());
    }
    let mut mounts = HashSet::new();
    for line in table
        .strip_suffix(b"\n")
        .expect("checked")
        .split(|b| *b == b'\n')
    {
        // mount ID, parent ID, device, filesystem root, mountpoint, options.
        let mut fields = line.split(|b| *b == b' ');
        let field = fields.nth(4).ok_or_else(invalid)?;
        if !fields.any(|f| f == b"-") {
            return Err(invalid());
        }
        let path = decode(field)?;
        if path != root && path.starts_with(root) {
            mounts.insert(path);
        }
    }
    Ok(mounts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn retains_same_device_nested_mounts_but_not_root_or_prefix_siblings() {
        let table = b"1 0 8:1 / / rw - ext4 /dev/a rw\n2 1 8:1 /x /scan rw - ext4 /dev/a rw\n3 2 8:1 /outside /scan/bind\\040space rw shared:7 - ext4 /dev/a rw\n4 2 8:1 /outside /scan/native-\xff rw - ext4 /dev/a rw\n5 1 8:1 / /scanner/bind rw - ext4 /dev/a rw\n6 2 8:1 / /scan/line\\012tab\\011slash\\134 rw - ext4 /dev/a rw\n";
        let mounts = parse(Path::new("/scan"), table).unwrap();
        assert_eq!(mounts.len(), 3);
        assert!(mounts.contains(Path::new("/scan/bind space")));
        assert!(mounts.contains(Path::new(std::ffi::OsStr::from_bytes(b"/scan/native-\xff"))));
        assert!(mounts.contains(Path::new("/scan/line\ntab\tslash\\")));
        assert!(!mounts.contains(Path::new("/scan")));
        assert!(!mounts.contains(Path::new("/scanner/bind")));
    }

    #[test]
    fn rejects_truncation_and_unknown_escapes() {
        for table in [
            b"".as_slice(),
            b"1 0 8:1 / /scan rw - ext4 /dev/a rw",
            b"1 0 8:1 / /scan\\999 rw - ext4 /dev/a rw\n",
            b"1 0 8:1 / /scan rw\n",
        ] {
            assert!(parse(Path::new("/scan"), table).is_err());
        }
    }
}
