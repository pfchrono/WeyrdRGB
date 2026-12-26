"""Draws the app icon (assets/app.ico, assets/app.png) and the picture in "About" (#aboutMark in web/index.html).

The figure is the one of Weyrd Ren'Py (tools/make_icon.py there): a serpent curled as a crescent moon with a carved
plait, a W with spear tips and a triquetra. Here the serpent is plain silver, the three
rings of the triquetra are red, green and blue, and a small RGB stands under the W. The tray icon and the window header show the W alone (rust/src/icon.rs).

    python tools\\mkicon.py       needs Microsoft Edge to turn the drawings into pixels; standard library only
"""
import math
import os
import re
import struct
import subprocess
import tempfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EDGE = Path(os.environ.get("WEYRDRGB_EDGE", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"))

SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
SMALL = 32  # up to this size the plait and the triquetra are too fine to read: the simple drawing
TINY = 20  # and here only the W on its square with a hint of the moon

BACK = ("#34343f", "#17171d", "#08080b")
W, W_HI, INK, EYE, RIM = "#f4f5f8", "#ffffff", "#0b0b10", "#3d8bff", "#8d90a0"
BODY = "#aeb4c4"
RGB = ("#ff3b3b", "#2fe064", "#3d8bff")


# ---- shapes -------------------------------------------------------------------------------------

def _path(points, close=False):
    return "M" + " L".join("%.2f %.2f" % (x, y) for x, y in points) + ("Z" if close else "")


def _stroke(d, colour, width, cap="butt", join="round"):
    return ('<path d="%s" stroke="%s" stroke-width="%.2f" fill="none" stroke-linecap="%s" stroke-linejoin="%s"/>'
            % (d, colour, width, cap, join))


def _ribbon(line, widths, colour):
    """A line whose width changes along it, as one closed shape (so it has no seams)."""
    left, right = [], []
    for n, ((x, y), w) in enumerate(zip(line, widths)):
        (ax, ay), (bx, by) = line[max(n - 1, 0)], line[min(n + 1, len(line) - 1)]
        long = math.hypot(bx - ax, by - ay) or 1.0
        nx, ny = -(by - ay) / long * w / 2, (bx - ax) / long * w / 2
        left.append((x + nx, y + ny))
        right.append((x - nx, y - ny))
    return '<path d="%s" fill="%s"/>' % (_path(left + right[::-1], True), colour)


class Serpent:
    """The crescent body, from the thin tail to the neck. Angles are degrees clockwise from the top."""

    STEPS = 80

    def __init__(self, tail, neck, width, cy=131.0, radius=91.0, neck_width=11.0):
        self.mid = []  # x, y, half width, angle
        self.cx, self.cy = 128.0, cy
        peak = width * math.sin(math.pi * 0.82 / 1.25) ** 0.8
        for n in range(self.STEPS + 1):
            t = n / self.STEPS
            angle = tail + (neck - tail) * t
            if t < 0.82:
                w = max(width * math.sin(math.pi * t / 1.25) ** 0.8, 1.0)
            else:
                w = peak + (neck_width - peak) * (t - 0.82) / 0.18
            r = radius - (w - 14) * 0.35
            a = math.radians(angle)
            self.mid.append((self.cx + r * math.sin(a), cy - r * math.cos(a), w, angle))

    def at(self, q):
        n = min(int(q), self.STEPS - 1)
        return [a + (b - a) * (q - n) for a, b in zip(self.mid[n], self.mid[n + 1])]

    def _side(self, sign):
        return [(x + sign * w * math.sin(math.radians(a)), y - sign * w * math.cos(math.radians(a)))
                for x, y, w, a in self.mid]

    def outline(self):
        return _path(self._side(1) + self._side(-1)[::-1], True)

    def plait(self, colour, ink, crossings=15, first=5.0, last=74.0):
        """Two strands carved into the body, over and under in turn, following its taper."""
        def strand(k, lo, hi, thick):
            line, widths = [], []
            steps = max(int((hi - lo) * 14), 6)
            for n in range(steps + 1):
                t = lo + (hi - lo) * n / steps
                x, y, w, a = self.at(first + (last - first) * t / crossings)
                h = w * 0.5 * math.sin(math.pi * (t + k))
                line.append((x + h * math.sin(math.radians(a)), y - h * math.cos(math.radians(a))))
                widths.append(max(w * thick, 0.8))
            return line, widths

        out = "".join(_ribbon(*strand(k, 0, crossings, 0.27), ink) for k in (0, 1))
        for j in range(1, crossings):
            over = 1 - j % 2
            out += _ribbon(*strand(over, j - 0.34, j + 0.34, 0.52), colour)
            out += _ribbon(*strand(over, j - 0.42, j + 0.42, 0.27), ink)
        return out


def _head(x, y, turn, colour, ink, eye, scale):
    return (f'<g transform="translate({x:.1f} {y:.1f}) rotate({turn}) scale({scale})">'
            f'<path d="M-13 16 C-13 6 -22 -2 -21 -14 C-20 -26 -10 -42 0 -44 C10 -42 20 -26 21 -14 C22 -2 13 6 13 16Z"'
            f' fill="{colour}" stroke="{ink}" stroke-width="4"/>'
            f'<path d="M-19 -12 C-14 -20 -9 -22 -5 -24 C-6 -16 -10 -11 -19 -12Z M19 -12 C14 -20 9 -22 5 -24'
            f' C6 -16 10 -11 19 -12Z" fill="{eye}"/>'
            f'<path d="M0 -34 L0 -20 M-7 0 L0 -8 L7 0 M-7 9 L0 1 L7 9" stroke="{ink}" stroke-width="2.6" fill="none"'
            f' stroke-linecap="round" stroke-linejoin="round"/></g>')


def _spear_w(colour, shine, ink, width=14):
    d = "M68 88 L101 186 L128 116 L155 186 L188 88"

    def line(c, w, opacity=1.0):
        return (f'<path d="{d}" stroke="{c}" stroke-width="{w}" fill="none" stroke-linejoin="miter"'
                f' stroke-miterlimit="8" opacity="{opacity}"/>')

    def tip(x, turn):
        return (f'<g transform="translate({x} 82) rotate({turn})"><path d="M0 -32 L11 -8 L5 5 L-5 5 L-11 -8Z"'
                f' fill="{colour}" stroke="{ink}" stroke-width="7" paint-order="stroke" stroke-linejoin="round"/>'
                f'<path d="M0 -30 L0 6 L5 5 L11 -8Z" fill="{ink}" opacity=".28"/></g>')

    return line(ink, width + 8) + line(colour, width) + line(shine, 2.6, 0.8) + tip(66, -18.6) + tip(190, 18.6)


class Triquetra:
    """One line through three points: three half circles, each crossing the other two, over and under in turn."""

    def __init__(self, x, y, reach, steps=60):
        r = reach / (2 / math.sqrt(3))
        self.points = []
        for i in range(3):
            towards = math.radians(90 - 120 * i)  # the circle's centre, seen from the middle; the first is below
            cx, cy = x + r / math.sqrt(3) * math.cos(towards), y + r / math.sqrt(3) * math.sin(towards)
            for n in range(steps):
                a = towards + math.pi / 2 + math.pi * n / steps
                self.points.append((cx + r * math.cos(a), cy + r * math.sin(a)))
        self.steps = steps

    def pieces(self):
        """(first, last) point numbers in drawing order: the whole line, then what lies on top at each crossing."""
        s = self.steps
        return [(0, 3 * s)] + [(i * s + s // 3 - s // 8, i * s + s // 3 + s // 8) for i in range(3)]

    def line(self, first, last):
        return [self.points[n % len(self.points)] for n in range(first, last + 1)]

    def draw(self, colours, ink, width):
        """Each of the three half circles in its own colour."""
        s, out = self.steps, ""
        ends = [(i * s, i * s + s) for i in range(3)]
        for first, last in ends:
            out += _stroke(_path(self.line(first, last)), ink, width * 2, cap="round")
        for (first, last), colour in zip(ends, colours):
            out += _stroke(_path(self.line(first, last)), colour, width, cap="round")
        for first, last in self.pieces()[1:]:  # what lies on top at each crossing
            out += _stroke(_path(self.line(first, last)), ink, width * 2)
            out += _stroke(_path(self.line(first - 2, last + 2)), colours[first // s], width)
        return out


# ---- drawings -----------------------------------------------------------------------------------

def _svg(body, defs=""):
    return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><defs>%s</defs>%s</svg>' % (defs, body)


def _defs():
    a, b, d = BACK
    return (f'<radialGradient id="back" cx=".5" cy=".38" r=".8"><stop offset="0" stop-color="{a}"/>'
            f'<stop offset=".6" stop-color="{b}"/><stop offset="1" stop-color="{d}"/></radialGradient>')


SQUARE = '<rect x="5" y="5" width="246" height="246" rx="56" fill="url(#back)"/>'


def _letters(x, y):
    """RGB, each letter in its colour, centred on x."""
    shapes = ("M0 15 L0 0 L5 0 C11 0 11 8 5 8 L0 8 M5 8 L10 15", "M10 3 C6 -2 0 0 0 7.5 C0 15 6 17 10 13 L10 8.500 L6 8.500",
              "M0 0 L0 15 L5 15 C12 15 12 7.5 5 7.5 L0 7.5 M5 7.5 C11 7.5 10 0 5 0 L0 0")
    out = ""
    for ink, width in ((True, 8), (False, 3.8)):
        for n, d in enumerate(shapes):
            out += f'<g transform="translate({x - 19 + 14.5 * n:.1f} {y}) scale(.88)">' + _stroke(d, INK if ink else RGB[n], width) + "</g>"
    return out


def icon(letters=True):
    """The full drawing, for 40 pixels and up; the letters only where they can be read."""
    rim = (f'<rect x="11" y="11" width="234" height="234" rx="50" fill="none" stroke="{RIM}" stroke-width="3"'
           f' opacity=".7"/><rect x="17" y="17" width="222" height="222" rx="45" fill="none" stroke="{RIM}"'
           ' stroke-width="1.2" opacity=".4"/>')
    serpent = Serpent(-24, -300, 24)
    x, y, *_ = serpent.mid[-1]
    d = serpent.outline()
    body = (f'<path d="{d}" fill="#000" opacity=".4" transform="translate(0 5)"/>'
            f'<path d="{d}" fill="{BODY}" stroke="{INK}" stroke-width="5" paint-order="stroke"/>'
            f'<path d="{d}" fill="none" stroke="#fff" stroke-width="1.6" opacity=".35"/>' + serpent.plait(BODY, INK))
    letter = f'<g transform="translate(119 {128 if letters else 139}) scale({.65 if letters else .78}) translate(-128 -130)">{_spear_w(W, W_HI, INK)}</g>'
    return _svg(SQUARE + rim + body + _head(x, y, -61, BODY, INK, EYE, 1.02) + letter
                + Triquetra(122, 56, 28).draw(RGB, INK, 6) + (_letters(120, 175) if letters else ""), _defs())


def icon_small():
    """The simple drawing for 24 and 32 pixels: moon and W, no plait."""
    serpent = Serpent(-24, -304, 20, cy=128, radius=92, neck_width=13)
    x, y, *_ = serpent.mid[-1]
    d = "M62 78 L100 184 L128 108 L156 184 L194 78"
    letter = ('<g transform="translate(122 122) scale(1.08) translate(-128 -131)">'
              + _stroke(d, INK, 37, join="miter") + _stroke(d, W, 25, join="miter") + "</g>")
    return _svg(SQUARE + f'<path d="{serpent.outline()}" fill="{BODY}"/>'
                + _head(x - 2, y + 4, -61, BODY, INK, EYE, 1.15) + letter, _defs())


def icon_tiny():
    """16 and 20 pixels: a large W above the lower rim of the moon."""
    moon = Serpent(-95, -265, 22, cy=118, radius=104, neck_width=1)
    letter = _stroke("M50 48 L90 168 L128 82 L166 168 L206 48", W, 29, join="miter")
    return _svg(SQUARE + f'<path d="{moon.outline()}" fill="{BODY}"/>' + letter, _defs())


def drawing_for(size):
    return icon_tiny() if size <= TINY else icon_small() if size <= SMALL else icon(letters=size >= 64)


# ---- pixels -------------------------------------------------------------------------------------

def _own_ids(svg, n):
    """Several drawings share one page: every id gets the drawing's number."""
    return svg.replace('id="', 'id="d%d-' % n).replace("url(#", "url(#d%d-" % n)


def render(jobs, scratch):
    """[(svg, width, height)] -> [rows of straight-alpha RGBA], through one picture of a page that shows them all."""
    page, places, top = "", [], 0
    for n, (svg, w, h) in enumerate(jobs):
        page += '<div style="position:absolute;left:0;top:%dpx;width:%dpx;height:%dpx">%s</div>' % (
            top, w, h, _own_ids(svg, n).replace("<svg ", '<svg width="%d" height="%d" style="display:block" ' % (w, h), 1))
        places.append((top, w, h))
        top += h + 4
    html, shot = scratch / "page.html", scratch / "page.png"
    html.write_text('<!doctype html><body style="margin:0;background:transparent">' + page, encoding="utf-8")
    shot.unlink(missing_ok=True)
    subprocess.run([str(EDGE), "--headless=new", "--disable-gpu", "--user-data-dir=" + str(scratch / "edge"),
                    "--default-background-color=00000000", "--force-device-scale-factor=1", "--hide-scrollbars",
                    "--window-size=%d,%d" % (max(w for _, w, _ in places) + 200, top + 200), "--screenshot=" + str(shot),
                    html.as_uri()], check=True, capture_output=True, timeout=120)
    rows = read_png(shot.read_bytes())
    return [[bytes(row[:w * 4]) for row in rows[y:y + h]] for y, w, h in places]


def read_png(data):
    """Rows of RGBA of an 8-bit RGB or RGBA picture."""
    at, idat = 8, b""
    while at < len(data):
        size, kind = struct.unpack_from(">I4s", data, at)
        chunk = data[at + 8:at + 8 + size]
        if kind == b"IHDR":
            width, height, depth, colour = struct.unpack_from(">IIBB", chunk)
        elif kind == b"IDAT":
            idat += chunk
        at += 12 + size
    if depth != 8 or colour not in (2, 6):
        raise ValueError("unexpected picture format")
    step = 4 if colour == 6 else 3
    raw, stride, before, rows = zlib.decompress(idat), width * step, bytearray(width * step), []
    for y in range(height):
        kind = raw[y * (stride + 1)]
        row = _unfilter(kind, bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)]), before, step)
        before = row
        if step == 3:
            row = b"".join(bytes(row[i:i + 3]) + b"\xff" for i in range(0, stride, 3))
        rows.append(bytes(row))
    return rows


def _unfilter(kind, row, up, step):
    for i in range(len(row) if kind else 0):
        a, b, c = (row[i - step], up[i], up[i - step]) if i >= step else (0, up[i], 0)
        if kind == 1:
            add = a
        elif kind == 2:
            add = b
        elif kind == 3:
            add = (a + b) // 2
        else:
            p, q, r = abs(b - c), abs(a - c), abs(a + b - 2 * c)
            add = a if p <= q and p <= r else b if q <= r else c
        row[i] = (row[i] + add) & 255
    return row


def png(rows):
    """An RGBA picture; each row is stored whole or as differences, whichever looks smaller."""
    width, height = len(rows[0]) // 4, len(rows)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    raw, up = bytearray(), bytes(width * 4)
    for row in rows:
        kinds = (row, bytes([(v - (row[i - 4] if i >= 4 else 0)) & 255 for i, v in enumerate(row)]),
                 bytes([(v - u) & 255 for v, u in zip(row, up)]))
        kind = min(range(3), key=lambda k: sum(min(v, 256 - v) for v in kinds[k]))
        raw += bytes([kind]) + kinds[kind]
        up = row
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b""))


def _dib(rows):
    """The classic icon bitmap: header, bottom-up BGRA, then an (unused, all zero) 1-bit mask."""
    size = len(rows)
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = bytearray()
    for row in reversed(rows):
        for i in range(0, len(row), 4):
            pixels += bytes((row[i + 2], row[i + 1], row[i], row[i + 3]))
    return header + bytes(pixels) + bytes((size + 31) // 32 * 4 * size)


def ico(images):
    """images: [(size, bytes)] -> an .ico file."""
    offset = 6 + 16 * len(images)
    head, body = struct.pack("<HHH", 0, 1, len(images)), b""
    for size, data in images:
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset + len(body))
        body += data
    return head + body


def icon_file(rendered):
    """[(size, rows)] -> an .ico file: the largest size as PNG, the others as classic bitmaps."""
    return ico([(size, png(rows) if size == 256 else _dib(rows)) for size, rows in rendered])


def write_about():
    """The drawing inside the page: its ids must not meet the page's own."""
    page = ROOT / "web" / "index.html"
    text = page.read_bytes().decode("utf-8")
    svg = re.sub(r'(id="|url\(#)', r"\1am-", icon()).replace(
        "<svg ", '<svg id="aboutMark" width="64" height="64" aria-hidden="true" ', 1)
    text, n = re.subn(r'<svg id="aboutMark".*?</svg>', lambda _: svg, text, count=1, flags=re.S)
    if n != 1:
        raise SystemExit("no #aboutMark in web/index.html")
    page.write_bytes(text.encode("utf-8"))


def main():
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
        rendered = list(zip(SIZES, render([(drawing_for(s), s, s) for s in SIZES], Path(scratch))))
    (ROOT / "assets" / "app.ico").write_bytes(icon_file(rendered))
    (ROOT / "assets" / "app.png").write_bytes(png(rendered[-1][1]))
    write_about()
    print("wrote assets/app.ico (%d sizes), assets/app.png and #aboutMark" % len(SIZES))


if __name__ == "__main__":
    main()
