#!/usr/bin/env python3
"""Draw assets/icons/restman.png: a request arrow over a response arrow.

Uses only the standard library. Shapes are signed distances in a 1024 grid,
so edges are antialiased without supersampling.
"""
import math, pathlib, struct, zlib

SIZE = 1024
OUT = pathlib.Path(__file__).resolve().parent.parent / "assets/icons/restman.png"
TILE, EDGE = (28, 39, 50), (52, 70, 86)
REQUEST, RESPONSE = (255, 181, 46), (232, 238, 243)


def rounded_box(x, y, half, radius):
    dx, dy = abs(x - 512) - half + radius, abs(y - 512) - half + radius
    return math.hypot(max(dx, 0), max(dy, 0)) + min(max(dx, dy), 0) - radius


def segment(x, y, ax, ay, bx, by, width):
    px, py, dx, dy = x - ax, y - ay, bx - ax, by - ay
    t = max(0, min(1, (px * dx + py * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - t * dx, py - t * dy) - width / 2


def arrow(x, y, tail, tip, row):
    back = tip - math.copysign(120, tip - tail)
    return min(segment(x, y, tail, row, tip, row, 76),
               segment(x, y, back, row - 120, tip, row, 76),
               segment(x, y, back, row + 120, tip, row, 76))


def blend(under, over, distance):
    cover = max(0, min(1, 0.5 - distance))
    return tuple(u + (o - u) * cover for u, o in zip(under, over))


rows = bytearray()
for j in range(SIZE):
    rows.append(0)
    y = j + 0.5
    for i in range(SIZE):
        x = i + 0.5
        tile = rounded_box(x, y, 412, 184)
        if tile > 1:
            rows += b"\0\0\0\0"
            continue
        color = blend(EDGE, TILE, tile + 10)
        if 230 < y < 800:
            color = blend(color, REQUEST, arrow(x, y, 290, 734, 392))
            color = blend(color, RESPONSE, arrow(x, y, 734, 290, 632))
        alpha = max(0, min(1, 0.5 - tile))
        rows += bytes(round(c) for c in color) + bytes([round(alpha * 255)])


def chunk(kind, data):
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))


OUT.write_bytes(b"\x89PNG\r\n\x1a\n"
                + chunk(b"IHDR", struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b""))
