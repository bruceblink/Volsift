"""Portable icon generator and bundle metadata regressions."""
import importlib.util
import pathlib
import plistlib
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

ROOT = pathlib.Path(__file__).resolve().parents[2]
PACKAGING = ROOT / "packaging" / "macos"
SPEC = importlib.util.spec_from_file_location("app_icon", PACKAGING / "render-app-icon.py")
icon = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(icon)


class AppIconTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.directory = pathlib.Path(cls.temp.name) / "Volsift.iconset"
        icon.write_iconset(cls.directory)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def test_all_native_sizes(self):
        self.assertEqual({p.name for p in self.directory.iterdir()}, set(icon.ICON_FILES))
        for name, size in icon.ICON_FILES.items():
            with self.subTest(name=name):
                raw = (self.directory / name).read_bytes()
                self.assertEqual(raw[:8], b"\x89PNG\r\n\x1a\n")
                self.assertEqual(struct.unpack(">II", raw[16:24]), (size, size))
                self.assertEqual(raw[24:26], bytes([8, 6]))

    def test_png_crc_and_transparent_corners(self):
        size = 32
        raw = (self.directory / "icon_32x32.png").read_bytes()
        offset = 8
        compressed = bytearray()
        while offset < len(raw):
            length = struct.unpack(">I", raw[offset:offset + 4])[0]
            kind = raw[offset + 4:offset + 8]
            payload = raw[offset + 8:offset + 8 + length]
            self.assertEqual(zlib.crc32(kind + payload) & 0xFFFFFFFF,
                             struct.unpack(">I", raw[offset + 8 + length:offset + 12 + length])[0])
            if kind == b"IDAT":
                compressed.extend(payload)
            offset += length + 12
        data = zlib.decompress(compressed)
        rows = []
        stride = size * 4 + 1
        for y in range(size):
            row = bytearray(data[y * stride + 1:(y + 1) * stride])
            self.assertEqual(data[y * stride], 1)
            for i in range(4, len(row)):
                row[i] = (row[i] + row[i - 4]) & 255
            rows.append(row)
        self.assertEqual(rows[0][3], 0)
        self.assertEqual(rows[-1][-1], 0)
        center = rows[size // 2][size * 2:size * 2 + 4]
        self.assertEqual(center[3], 255)
        self.assertGreater(center[2], center[0])

    def test_no_overwrite(self):
        with self.assertRaises(FileExistsError):
            icon.write_iconset(self.directory)

    def test_bundle_metadata_icon_reference(self):
        path = pathlib.Path(self.temp.name) / "Info.plist"
        subprocess.run([sys.executable, str(PACKAGING / "write-info-plist.py"),
                        str(path), "0.1.1"], check=True)
        info = plistlib.loads(path.read_bytes())
        self.assertEqual(info["CFBundleIconFile"], "Volsift.icns")
        self.assertEqual(info["CFBundleIdentifier"], "io.github.bruceblink.volsift")

    def test_alpha_weighted_downsample(self):
        # A single opaque cyan sample must retain its color at a soft edge.
        data = bytearray([24, 190, 255, 255] + [0] * 12)
        self.assertEqual(icon.half(data, 2), bytes([24, 190, 255, 64]))


if __name__ == "__main__":
    unittest.main()
