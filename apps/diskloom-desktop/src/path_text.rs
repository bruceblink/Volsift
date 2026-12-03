//! 发现项路径的纯文本表示；不得通过有损 Unicode 转换构造剪贴板内容。

use std::{fmt::Write as _, path::Path};

const UNIX_PREFIX: &str = "unix-bytes-hex:";
const WINDOWS_PREFIX: &str = "windows-utf16-hex:";

/// 普通路径直接复制；非 Unicode 或以保留前缀开头的路径使用原始单元编码。
pub(super) struct PathText {
    pub(super) text: String,
    pub(super) encoded: bool,
}

impl PathText {
    pub(super) fn new(path: &Path) -> Self {
        // 保留前缀也必须编码，避免普通路径与编码文本发生碰撞。
        if let Some(text) = path.to_str()
            && !text.starts_with(UNIX_PREFIX)
            && !text.starts_with(WINDOWS_PREFIX)
        {
            return Self {
                text: text.to_owned(),
                encoded: false,
            };
        }

        Self {
            text: native_hex(path),
            encoded: true,
        }
    }

    pub(super) fn copy_label(&self) -> &'static str {
        if self.encoded {
            "复制无损编码路径"
        } else {
            "复制完整路径"
        }
    }
}

#[cfg(unix)]
fn native_hex(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;

    hex_units(UNIX_PREFIX, path.as_os_str().as_bytes().iter().copied(), 2)
}

#[cfg(windows)]
fn native_hex(path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt as _;

    hex_units(WINDOWS_PREFIX, path.as_os_str().encode_wide(), 4)
}

// 每个原始单元使用固定宽度的小写十六进制；保留前导零和顺序。
fn hex_units<T: std::fmt::LowerHex>(
    prefix: &str,
    units: impl IntoIterator<Item = T>,
    digits: usize,
) -> String {
    let mut text = prefix.to_owned();
    for unit in units {
        write!(&mut text, "{unit:0digits$x}").expect("writing to String cannot fail");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_paths_remain_exact_and_keep_original_label() {
        for original in [
            "/tmp/project/target",
            "/tmp/研究目录/🦀/target",
            r"C:\Users\研究目录\target",
            "/tmp/real-�",
            r"/tmp/literal-\xff",
        ] {
            let path = PathText::new(Path::new(original));
            assert_eq!(path.text, original);
            assert!(!path.encoded);
            assert_eq!(path.copy_label(), "复制完整路径");
        }
    }

    #[test]
    fn reserved_prefixes_are_encoded_instead_of_imitating_encoded_paths() {
        for original in ["unix-bytes-hex:ff", "windows-utf16-hex:d800"] {
            let result = PathText::new(Path::new(original));
            assert!(result.encoded);
            assert_eq!(result.copy_label(), "复制无损编码路径");
            assert_ne!(result.text, original);

            #[cfg(unix)]
            {
                let hex = result.text.strip_prefix(UNIX_PREFIX).unwrap();
                let decoded = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(decoded, original.as_bytes());
            }
            #[cfg(windows)]
            {
                let hex = result.text.strip_prefix(WINDOWS_PREFIX).unwrap();
                let decoded = (0..hex.len())
                    .step_by(4)
                    .map(|i| u16::from_str_radix(&hex[i..i + 4], 16).unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(decoded, original.encode_utf16().collect::<Vec<_>>());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_bytes_round_trip_without_colliding_with_replacement_character() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt as _, path::PathBuf};

        let original = b"/tmp/\x80\xff\xc3(\\xff/\xef\xbf\xbd";
        let path = PathBuf::from(OsString::from_vec(original.to_vec()));
        let result = PathText::new(&path);
        assert!(result.encoded);
        assert_eq!(result.copy_label(), "复制无损编码路径");
        assert_eq!(
            result.text,
            "unix-bytes-hex:2f746d702f80ffc3285c7866662fefbfbd"
        );

        let hex = result.text.strip_prefix("unix-bytes-hex:").unwrap();
        let decoded = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(PathBuf::from(OsString::from_vec(decoded)), path);
        assert_ne!(
            result.text,
            PathText::new(Path::new(path.to_string_lossy().as_ref())).text
        );
    }

    #[cfg(unix)]
    #[test]
    fn distinct_invalid_bytes_have_distinct_representations() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

        let a = Path::new(OsStr::from_bytes(b"/tmp/\x80"));
        let b = Path::new(OsStr::from_bytes(b"/tmp/\xff"));
        assert_eq!(a.to_string_lossy(), b.to_string_lossy());
        assert_ne!(PathText::new(a).text, PathText::new(b).text);
    }

    #[test]
    fn utf16_encoding_preserves_code_units_and_leading_zeroes() {
        // 在任意测试主机验证 Windows 使用的同一固定宽度编码器。
        let units = [
            0x0043u16, 0x003a, 0x005c, 0xd800, 0x0061, 0xdc00, 0xd83e, 0xdd80,
        ];
        let text = hex_units("windows-utf16-hex:", units, 4);
        assert_eq!(text, "windows-utf16-hex:0043003a005cd8000061dc00d83edd80");
        let hex = text.strip_prefix("windows-utf16-hex:").unwrap();
        let decoded = (0..hex.len())
            .step_by(4)
            .map(|i| u16::from_str_radix(&hex[i..i + 4], 16).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(decoded, units);
    }

    #[cfg(windows)]
    #[test]
    fn windows_native_path_round_trips_unpaired_surrogates() {
        use std::{
            ffi::OsString,
            os::windows::ffi::{OsStrExt as _, OsStringExt as _},
            path::PathBuf,
        };

        let units = [
            0x0043u16, 0x003a, 0x005c, 0xd800, 0x0061, 0xdc00, 0xd83e, 0xdd80,
        ];
        let path = PathBuf::from(OsString::from_wide(&units));
        let result = PathText::new(&path);
        assert!(result.encoded);
        assert_eq!(result.copy_label(), "复制无损编码路径");
        assert_eq!(
            result.text,
            "windows-utf16-hex:0043003a005cd8000061dc00d83edd80"
        );
        let hex = result.text.strip_prefix("windows-utf16-hex:").unwrap();
        let decoded = (0..hex.len())
            .step_by(4)
            .map(|i| u16::from_str_radix(&hex[i..i + 4], 16).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(decoded, units);
        assert_eq!(
            OsString::from_wide(&decoded)
                .encode_wide()
                .collect::<Vec<_>>(),
            units
        );
    }
}
