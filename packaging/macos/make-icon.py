"""Draws the app icon (a monitor on a warm orange tile) as a 1024x1024 PNG.

Pure Python, no extra libraries:  python3 packaging/macos/make-icon.py out.png
"""
import math
import struct
import sys
import zlib

N = 1024


def rounded_rect_sd(x, y, cx, cy, hw, hh, r):
    """Signed distance to a rounded rectangle (negative inside)."""
    qx = abs(x - cx) - (hw - r)
    qy = abs(y - cy) - (hh - r)
    ox, oy = max(qx, 0.0), max(qy, 0.0)
    return math.hypot(ox, oy) + min(max(qx, qy), 0.0) - r


def cover(d):
    """Edge coverage from a signed distance (1 px soft edge)."""
    return min(1.0, max(0.0, 0.5 - d))


def blend(dst, src, a):
    return tuple(d + (s - d) * a for d, s in zip(dst, src))


def pixel(x, y):
    # transparent background, tile inset like the macOS icon grid
    tile = rounded_rect_sd(x, y, 512, 512, 412, 412, 92)
    a_tile = cover(tile)
    if a_tile <= 0:
        return (0, 0, 0, 0)
    t = (y - 100) / 824.0
    top, bottom = (255, 160, 40), (238, 102, 0)
    col = tuple(top[i] + (bottom[i] - top[i]) * t for i in range(3))
    # soft light at the top
    col = blend(col, (255, 255, 255), max(0.0, 0.18 * (1 - t * 2.2)))
    dark = (28, 31, 36)
    white = (255, 255, 255)
    # monitor: filled dark screen with a white bezel
    bezel = rounded_rect_sd(x, y, 512, 470, 270, 185, 36)
    screen = rounded_rect_sd(x, y, 512, 470, 236, 151, 16)
    col = blend(col, white, cover(bezel))
    col = blend(col, dark, cover(screen))
    # a few "text lines" on the screen in green, like a server console
    for i, w in enumerate((300, 220, 260, 140)):
        line = rounded_rect_sd(x, y, 316 + w / 2, 380 + i * 52, w / 2, 11, 11)
        col = blend(col, (60, 207, 110), cover(line))
    # stand
    neck = rounded_rect_sd(x, y, 512, 690, 34, 40, 6)
    foot = rounded_rect_sd(x, y, 512, 738, 120, 18, 18)
    col = blend(col, white, max(cover(neck), cover(foot)))
    return (col[0], col[1], col[2], 255 * a_tile)


def main(out):
    rows = []
    for y in range(N):
        row = bytearray([0])
        for x in range(N):
            r, g, b, a = pixel(x + 0.5, y + 0.5)
            row += bytes((int(r + 0.5), int(g + 0.5), int(b + 0.5), int(a + 0.5)))
        rows.append(bytes(row))
    raw = b"".join(rows)

    def chunk(kind, data):
        c = struct.pack(">I", len(data)) + kind + data
        return c + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
    with open(out, "wb") as f:
        f.write(png)


if __name__ == "__main__":
    main(sys.argv[1])
