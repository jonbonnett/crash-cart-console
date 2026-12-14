"""Draws the Windows app icon as icon.ico, in the style of Windows 11 (Fluent) app icons:
the object itself (a monitor showing a console) with soft gradients and no tile behind it.
Small sizes (32 px and below) are drawn simpler rather than scaled down, as Fluent asks.

Needs Pillow:  python3 packaging/windows/make-icon.py packaging/windows/icon.ico
"""
import sys

from PIL import Image, ImageDraw

ORANGE_TOP = (255, 176, 77)
ORANGE_BOTTOM = (235, 100, 0)
SCREEN = (31, 33, 38)
GREEN = (61, 206, 112)
STAND_TOP = (122, 128, 138)
STAND_BOTTOM = (78, 83, 92)


def gradient(size, top, bottom):
    w, h = size
    g = Image.new("RGBA", size)
    px = g.load()
    for y in range(h):
        t = y / max(1, h - 1)
        c = tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,)
        for x in range(w):
            px[x, y] = c
    return g


def paste_shape(img, box, radius, fill_img):
    """Paste `fill_img` (sized to box) through a rounded-rectangle mask."""
    x0, y0, x1, y1 = box
    mask = Image.new("L", (x1 - x0, y1 - y0), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, x1 - x0 - 1, y1 - y0 - 1), radius=radius, fill=255)
    img.paste(fill_img, (x0, y0), mask)


def draw(n, simple):
    """The icon at n x n pixels, drawn at 8x and scaled down for smooth edges."""
    s = 8
    N = n * s
    img = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    u = N / 32  # one unit on a 32-unit design grid
    # Soft shadow under the stand.
    sh = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    ImageDraw.Draw(sh).ellipse((9 * u, 28.4 * u, 23 * u, 30.6 * u), fill=(0, 0, 0, 60))
    img.alpha_composite(sh)
    # Stand: neck and foot.
    neck = (int(13.5 * u), int(22 * u), int(18.5 * u), int(28 * u))
    paste_shape(img, neck, int(0.5 * u), gradient((neck[2] - neck[0], neck[3] - neck[1]), STAND_TOP, STAND_BOTTOM))
    foot = (int(9.5 * u), int(27 * u), int(22.5 * u), int(29.5 * u))
    paste_shape(img, foot, int(1.25 * u), gradient((foot[2] - foot[0], foot[3] - foot[1]), STAND_TOP, STAND_BOTTOM))
    # Body: the orange bezel.
    body = (int(1.5 * u), int(4 * u), int(30.5 * u), int(24 * u))
    paste_shape(img, body, int(3 * u), gradient((body[2] - body[0], body[3] - body[1]), ORANGE_TOP, ORANGE_BOTTOM))
    # Screen.
    inset = 2.6 if simple else 2.2
    scr = (int(body[0] + inset * u), int(body[1] + inset * u), int(body[2] - inset * u), int(body[3] - inset * u))
    paste_shape(img, scr, int(1.5 * u), Image.new("RGBA", (scr[2] - scr[0], scr[3] - scr[1]), SCREEN + (255,)))
    # Console lines.
    d = ImageDraw.Draw(img)
    lines = [0.62, 0.42] if simple else [0.62, 0.45, 0.53, 0.32]
    th = (2.4 if simple else 1.5) * u
    gap = (2.0 if simple else 1.35) * u
    x = scr[0] + 2.2 * u
    y = scr[1] + (2.6 if simple else 2.4) * u
    width = scr[2] - scr[0]
    for frac in lines:
        d.rounded_rectangle((x, y, x + width * frac, y + th), radius=th / 2, fill=GREEN + (255,))
        y += th + gap
    return img.resize((n, n), Image.LANCZOS)


def main(out):
    sizes = [16, 20, 24, 32, 40, 48, 64, 96, 256]
    images = [draw(n, n <= 32) for n in sizes]
    images[-1].save(out, format="ICO", sizes=[(n, n) for n in sizes], append_images=images[:-1])
    images[-1].save(out.rsplit(".", 1)[0] + ".png")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "icon.ico")
