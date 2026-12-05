#!/usr/bin/env python3
"""Packing helpers for scripts/gen-icons.sh (Python 3 standard library only).

Subcommands:
  normalize PNG...            re-encode in place as 8-bit RGBA, no ancillary chunks (byte-stable)
  check PNG SIZE              exact SIZE x SIZE and fully transparent exterior corners
  rgba IN.png OUT.rgba        raw straight-alpha RGBA bytes (row-major), embedded by the X11 GUI
  ico OUT.ico PNG...          Windows .ico with PNG-compressed entries (Vista+), any order
  icns OUT.icns TYPE=PNG...   Apple .icns with PNG payloads, e.g. ic07=bilterm-128.png
"""
import struct
import sys
import zlib

SIG = b"\x89PNG\r\n\x1a\n"


def read_png(path):
    """Decodes a non-interlaced 8-bit RGB/RGBA PNG to (width, height, RGBA bytes)."""
    data = open(path, "rb").read()
    if not data.startswith(SIG):
        sys.exit(f"{path}: not a PNG")
    pos, idat, ihdr = 8, b"", None
    while pos < len(data):
        (n,) = struct.unpack(">I", data[pos : pos + 4])
        kind, body = data[pos + 4 : pos + 8], data[pos + 8 : pos + 8 + n]
        pos += 12 + n
        if kind == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
    w, h, depth, ctype, _, _, interlace = ihdr
    if depth != 8 or ctype not in (2, 6) or interlace:
        sys.exit(f"{path}: need 8-bit RGB/RGBA non-interlaced (got depth={depth} type={ctype})")
    bpp = 4 if ctype == 6 else 3
    raw, stride = zlib.decompress(idat), w * bpp
    out, prev = bytearray(), bytearray(stride)
    for y in range(h):
        f = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        for i in range(stride):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if f == 1:
                line[i] = (line[i] + a) & 255
            elif f == 2:
                line[i] = (line[i] + b) & 255
            elif f == 3:
                line[i] = (line[i] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        prev = line
        if bpp == 4:
            out += line
        else:
            for x in range(w):
                out += line[x * 3 : x * 3 + 3] + b"\xff"
    return w, h, bytes(out)


def chunk(kind, body):
    return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))


def write_png(path, w, h, rgba):
    rows = b"".join(b"\x00" + rgba[y * w * 4 : (y + 1) * w * 4] for y in range(h))
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    png = SIG + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")
    open(path, "wb").write(png)


def corners_transparent(w, h, rgba):
    pts = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)]
    return all(rgba[(y * w + x) * 4 + 3] == 0 for x, y in pts)


def main(argv):
    cmd, args = argv[1], argv[2:]
    if cmd == "normalize":
        for p in args:
            write_png(p, *read_png(p))
    elif cmd == "check":
        w, h, px = read_png(args[0])
        size = int(args[1])
        if (w, h) != (size, size):
            sys.exit(f"{args[0]}: {w}x{h}, expected {size}x{size}")
        if not corners_transparent(w, h, px):
            sys.exit(f"{args[0]}: exterior corners are not fully transparent")
    elif cmd == "rgba":
        open(args[1], "wb").write(read_png(args[0])[2])
    elif cmd == "ico":
        pngs = [(read_png(p)[0], open(p, "rb").read()) for p in args[1:]]
        head = struct.pack("<HHH", 0, 1, len(pngs))
        offset, dirs, blobs = 6 + 16 * len(pngs), b"", b""
        for w, blob in pngs:
            dim = 0 if w >= 256 else w  # 0 means 256 in an ICONDIRENTRY
            dirs += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset + len(blobs))
            blobs += blob
        open(args[0], "wb").write(head + dirs + blobs)
    elif cmd == "icns":
        body = b""
        for spec in args[1:]:
            kind, path = spec.split("=", 1)
            blob = open(path, "rb").read()
            body += kind.encode("ascii") + struct.pack(">I", len(blob) + 8) + blob
        open(args[0], "wb").write(b"icns" + struct.pack(">I", len(body) + 8) + body)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    main(sys.argv)
