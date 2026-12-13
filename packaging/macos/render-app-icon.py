#!/usr/bin/env python3
"""Deterministically render the Volsift brand mark into a macOS iconset.

Only Python's standard library is required. Coordinates are in a 1024-point
design grid; rasterization uses a 2x master and alpha-aware box downsampling.
The three tile outlines and gradients match render.rs::brand_mark.
"""
import argparse
import math
import pathlib
import struct
import zlib

DESIGN_SIZE = 1024
ICON_FILES = {
    "icon_16x16.png": 16,
    "icon_16x16@2x.png": 32,
    "icon_32x32.png": 32,
    "icon_32x32@2x.png": 64,
    "icon_128x128.png": 128,
    "icon_128x128@2x.png": 256,
    "icon_256x256.png": 256,
    "icon_256x256@2x.png": 512,
    "icon_512x512.png": 512,
    "icon_512x512@2x.png": 1024,
}
# Back to front. Preserve the established brand's cyan/blue gradient.
LAYERS = (
    (21, 0x2F9AF1, 0x0570CC),
    (14, 0x31DAF4, 0x078ED5),
    (7, 0x48F2EB, 0x09BADD),
)


def rgb(value):
    return (value >> 16, (value >> 8) & 255, value & 255)


def gradient(top, bottom, position):
    t = max(0.0, min(1.0, position))
    return bytes(round(a + (b - a) * t) for a, b in zip(rgb(top), rgb(bottom))) + b"\xff"


class Raster:
    """Small vector rasterizer for opaque gradient fills and transparent edges."""

    def __init__(self, size):
        self.size = size
        self.scale = size / DESIGN_SIZE
        self.data = bytearray(size * size * 4)

    def span(self, row, left, right, color):
        # Sample at pixel centers; the supersampled master handles antialiasing.
        lo = max(0, math.ceil(left * self.scale - 0.5))
        hi = min(self.size, math.ceil(right * self.scale - 0.5))
        if hi > lo:
            offset = (row * self.size + lo) * 4
            self.data[offset:offset + (hi - lo) * 4] = color * (hi - lo)

    def rows(self, top, bottom):
        return range(max(0, math.ceil(top * self.scale - 0.5)),
                     min(self.size, math.ceil(bottom * self.scale - 0.5)))

    def rounded_rect(self, left, top, right, bottom, radius, start, end):
        for row in self.rows(top, bottom):
            y = (row + 0.5) / self.scale
            d = max(top + radius - y, y - (bottom - radius), 0)
            inset = radius - math.sqrt(max(0, radius * radius - d * d))
            self.span(row, left + inset, right - inset,
                      gradient(start, end, (y - top) / (bottom - top)))

    def polygon(self, vertices, start, end):
        top = min(y for _, y in vertices)
        bottom = max(y for _, y in vertices)
        edges = tuple(zip(vertices, vertices[1:] + vertices[:1]))
        for row in self.rows(top, bottom):
            y = (row + 0.5) / self.scale
            xs = sorted(x1 + (y - y1) * (x2 - x1) / (y2 - y1)
                        for (x1, y1), (x2, y2) in edges
                        if min(y1, y2) <= y < max(y1, y2))
            for left, right in zip(xs[::2], xs[1::2]):
                self.span(row, left, right, gradient(start, end, (y - top) / (bottom - top)))


def tile(y, drop=0):
    # Same six points as the native sidebar mark, scaled about its center.
    return tuple((240 + 17 * x, 211 + 17 * (y + dy) + drop)
                 for x, dy in ((16, -6), (31, 2), (31, 5),
                               (16, 13), (1, 5), (1, 2)))


def master(size):
    image = Raster(size)
    # Transparent exterior, subtly raised navy tile; a fine cool edge.
    image.rounded_rect(96, 100, 928, 932, 194, 0x111827, 0x0D1421)
    image.rounded_rect(96, 92, 928, 924, 194, 0x52657B, 0x182638)
    image.rounded_rect(100, 96, 924, 920, 190, 0x303D53, 0x101B2D)
    # Subtle separation under each layer, not a separate new brand symbol.
    for y, top, bottom in LAYERS:
        image.polygon(tile(y, 8), 0x172A42, 0x142238)
        image.polygon(tile(y), top, bottom)
    return image.data


def half(data, size):
    """Downsample RGBA without bleeding transparent black into edge pixels."""
    out_size = size // 2
    output = bytearray(out_size * out_size * 4)
    stride = size * 4
    dst = 0
    for y in range(0, size, 2):
        row = y * stride
        for x in range(0, stride, 8):
            i = row + x
            indices = (i, i + 4, i + stride, i + stride + 4)
            a0, a1, a2, a3 = (data[k + 3] for k in indices)
            total = a0 + a1 + a2 + a3
            if total:
                for c in range(3):
                    value = (data[i + c] * a0 + data[i + 4 + c] * a1
                             + data[i + stride + c] * a2 + data[i + stride + 4 + c] * a3)
                    output[dst + c] = (value + total // 2) // total
                output[dst + 3] = (total + 2) // 4
            dst += 4
    return output


def chunk(kind, payload):
    return (struct.pack(">I", len(payload)) + kind + payload
            + struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF))


def png(data, size):
    stride = size * 4
    # PNG sub filter substantially compresses the flat gradients.
    filtered = bytearray()
    for start in range(0, len(data), stride):
        row = data[start:start + stride]
        filtered.append(1)
        filtered.extend(row[:4])
        filtered.extend((row[i] - row[i - 4]) & 255 for i in range(4, stride))
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"sRGB", b"\x00")
            + chunk(b"IDAT", zlib.compress(filtered, level=9))
            + chunk(b"IEND", b""))


def write_iconset(directory):
    if directory.suffix != ".iconset":
        raise ValueError("output must be an .iconset directory")
    directory.mkdir(parents=True, exist_ok=False)
    size = 2048
    pixels = master(size)
    while size > 16:
        pixels = half(pixels, size)
        size //= 2
        names = [name for name, extent in ICON_FILES.items() if extent == size]
        if names:
            content = png(pixels, size)
            for name in names:
                (directory / name).write_bytes(content)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=pathlib.Path)
    args = parser.parse_args()
    write_iconset(args.output)


if __name__ == "__main__":
    main()
