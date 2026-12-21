"""Draws app.ico: three level bars on a dark rounded square."""
import struct, zlib
BG, FG = (27, 29, 36), (125, 211, 176)

def inside(x, y, x0, y0, x1, y1, r):
    if not (x0 <= x <= x1 and y0 <= y <= y1): return False
    cx, cy = min(max(x, x0 + r), x1 - r), min(max(y, y0 + r), y1 - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r

def png(n, ss=4):
    rows = b""
    for py in range(n):
        rows += b"\0"
        for px in range(n):
            bg = fg = 0
            for s in range(ss * ss):
                x, y = (px + (s % ss + .5) / ss) / n, (py + (s // ss + .5) / ss) / n
                if any(inside(x, y, a, t, a + .14, .77, .05) for a, t in ((.22, .50), (.43, .24), (.64, .38))): fg += 1
                elif inside(x, y, .03, .03, .97, .97, .22): bg += 1
            t = bg + fg
            c = [(BG[i] * bg + FG[i] * fg) // t if t else 0 for i in range(3)]
            rows += bytes(c + [t * 255 // (ss * ss)])
    chunk = lambda k, d: struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))

sizes = [16, 24, 32, 48, 256]
imgs = [png(n) for n in sizes]
off, head = 6 + 16 * len(sizes), struct.pack("<HHH", 0, 1, len(sizes))
for n, d in zip(sizes, imgs):
    head += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(d), off); off += len(d)
open("assets/app.ico", "wb").write(head + b"".join(imgs))
