#!/usr/bin/env python3
"""Compare two demo frames drawn in two ways that must look the same.

    python3 scripts/compare-demo-frames.py one.png other.png

The demo moves (particles, avatars, water), so two launches never give the
same bytes. Each frame is averaged over a grid of 64 x 40 cells, then the
share of the cells whose brightness differs by more than 20 steps of 255
decides. On GitHub's Mac, two right frames had 0.4 % of such cells, and a
frame lit with every normal pointing up 12.5 %.

Standard library only: the macOS workflow runs it on a bare Mac.
"""
import struct
import sys
import zlib

COLUMNS, ROWS = 64, 40
STEPS = 20
ALLOWED = 0.05


def read_png(path):
    """Width, height, bytes per pixel and the rows of an 8-bit RGB(A) PNG."""
    with open(path, "rb") as file:
        data = file.read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        sys.exit(f"{path}: not a PNG")
    at, packed, header = 8, b"", None
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + size]
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            packed += body
        at += size + 12
    width, height, depth, colour, _, _, interlaced = header
    if depth != 8 or colour not in (2, 6) or interlaced:
        sys.exit(f"{path}: only plain 8-bit RGB and RGBA are read")
    pixel = 3 if colour == 2 else 4
    raw, stride = zlib.decompress(packed), width * pixel
    rows, above = [], bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        row = bytearray(raw[start + 1 : start + 1 + stride])
        unfilter(raw[start], row, above, pixel)
        rows.append(row)
        above = row
    return width, height, pixel, rows


def unfilter(kind, row, above, pixel):
    """Undo one row's PNG filter in place."""
    if kind == 1:
        for i in range(pixel, len(row)):
            row[i] = (row[i] + row[i - pixel]) & 255
    elif kind == 2:
        for i, up in enumerate(above):
            row[i] = (row[i] + up) & 255
    elif kind == 3:
        for i, up in enumerate(above):
            left = row[i - pixel] if i >= pixel else 0
            row[i] = (row[i] + (left + up) // 2) & 255
    elif kind == 4:
        for i, up in enumerate(above):
            left, corner = (row[i - pixel], above[i - pixel]) if i >= pixel else (0, 0)
            guess = left + up - corner
            a, b, c = abs(guess - left), abs(guess - up), abs(guess - corner)
            row[i] = (row[i] + (left if a <= b and a <= c else up if b <= c else corner)) & 255


def cells(path):
    """The mean brightness of each cell of the grid."""
    width, height, pixel, rows = read_png(path)
    means = []
    for r in range(ROWS):
        lines = rows[r * height // ROWS : (r + 1) * height // ROWS]
        for c in range(COLUMNS):
            left, right = c * width // COLUMNS * pixel, (c + 1) * width // COLUMNS * pixel
            red, green, blue = (sum(sum(line[left + k : right : pixel]) for line in lines) for k in range(3))
            means.append((0.299 * red + 0.587 * green + 0.114 * blue) * pixel / (len(lines) * (right - left)))
    return means


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    one, other = cells(sys.argv[1]), cells(sys.argv[2])
    # (rounded: the means of two plain greys 20 steps apart differ by a hair more)
    share = sum(round(abs(a - b), 6) > STEPS for a, b in zip(one, other)) / len(one)
    print(f"{share:.1%} of the cells differ by more than {STEPS} steps ({ALLOWED:.0%} allowed)")
    sys.exit(1 if share > ALLOWED else 0)


if __name__ == "__main__":
    main()
