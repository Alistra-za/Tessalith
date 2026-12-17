"""Writes the README and wiki bar charts to docs/img/*.svg. Stdlib only.

Run from the repo root:  python -I tools/readme-charts.py [--nexus <dir>]
--nexus also writes dark-only SVGs of the BC7 chart and the two halves of the formats chart to <dir>
(2-bc7.svg, 3-formats-top.svg, 4-formats-bottom.svg), each at most 0.75 times as tall as it is wide,
so the Nexus mod page shows them uncropped; render them to PNG with any browser.
Data below is copied from docs/research/encoder-benchmark.md ("Summary tables behind the README charts")
and from the local study "BC7 alpha weighting vs BC3" (2026-10-21, DECISIONS Note CP). None = not measured.
"""
import math
import os
import sys
from xml.sax.saxutils import escape

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "docs", "img")
M = "−"  # minus sign, as in the tables
DARK = False  # set by --nexus: the style below then carries the dark colours only

# Colour follows the encoder in every chart. Light / dark hex per slot.
# Order passes the dataviz validator on adjacent pairs, light and dark.
SLOTS = [("#2a78d6", "#3987e5"), ("#eb6834", "#d95926"), ("#1baf7a", "#199e70"),
         ("#6250d6", "#9085e9"), ("#e87ba4", "#d55181")]
BLUE, ORANGE, AQUA, VIOLET, MAGENTA = range(5)

FONT = 'svg{font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Helvetica,Arial,sans-serif;'
LIGHT_VARS = "--ink:#1f2328;--mute:#59636e;--grid:#d1d9e0;--bg:#ffffff;" + "".join(
    "--c%d:%s;" % (i, s[0]) for i, s in enumerate(SLOTS))
DARK_VARS = "--ink:#e6edf3;--mute:#9198a1;--grid:#30363d;--bg:#0d1117;" + "".join(
    "--c%d:%s;" % (i, s[1]) for i, s in enumerate(SLOTS))
RULES = """
.bg{fill:var(--bg)}
text{fill:var(--ink);font-size:12px;paint-order:stroke;stroke:var(--bg);stroke-width:4px;stroke-linejoin:round}
.m{fill:var(--mute)}
.b{font-weight:600}
.t{font-size:14px;font-weight:600}
.s{font-size:11px;fill:var(--mute)}
.g{stroke:var(--grid);stroke-width:1;fill:none}
.z{stroke:var(--mute);stroke-width:1;fill:none}
.lt{opacity:.5}
.mu{fill:var(--mute)}
.df{fill:none;stroke:var(--ink);stroke-width:2}
""" + "".join(".f%d{fill:var(--c%d)}" % (i, i) for i in range(len(SLOTS)))


def style():
    if DARK:
        return "\n" + FONT + "\n" + DARK_VARS + "}" + RULES
    return "\n" + FONT + "\n" + LIGHT_VARS + "}\n@media (prefers-color-scheme: dark){svg{" + DARK_VARS + "}}" + RULES


def svg(w, h, title, desc, body):
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" width="%d" height="%d" '
        'role="img" aria-labelledby="t d">\n<title id="t">%s</title>\n<desc id="d">%s</desc>\n'
        "<style>%s</style>\n<rect class=\"bg\" width=\"%d\" height=\"%d\"/>\n%s</svg>\n"
        % (w, h, w, h, escape(title), escape(desc), style(), w, h, body)
    )


CHAR_W = {"s": 5.2, "t": 7.4, "b": 6.6}  # rough px per character, measured on the rendered charts


def text(x, y, s, cls="", anchor="start"):
    # Self-check: a full-width line from the left margin must end inside the 780 px charts.
    if anchor == "start" and x <= 12:
        assert x + len(s) * CHAR_W.get(cls, 6.0) <= 770, "line too long for the chart: " + s
    return '<text x="%.1f" y="%.1f" class="%s" text-anchor="%s">%s</text>\n' % (
        x, y, cls, anchor, escape(s))


def num(v, signed=False, dec=2):
    s = "%.*f" % (dec, abs(v))
    if v < 0:
        return M + s
    return ("+" + s) if signed and v > 0 else s


def hbars(y0, rows, nbars, x0, x1, vmin, vmax, base, ticks, label_x=10,
          bh=10, gap=12, tick_labels=True, fmt=None, axis_title=None):
    """Horizontal bars from `base`. rows: dict(name, bold, vals[], labels[], colors[],
    light[] (pale bar), right (text in the right column), right_x).
    Returns (svg, y after the last row + axis)."""
    def sx(v):
        return x0 + (v - vmin) / (vmax - vmin) * (x1 - x0)

    rh = nbars * bh + (nbars - 1) * 2 + gap
    top, bot = y0, y0 + rh * len(rows)
    b = ""
    for t in ticks:
        b += '<path class="g" d="M%.1f %.1fV%.1f"/>\n' % (sx(t), top, bot)
        if tick_labels:
            lab = (M + str(abs(t))) if t < 0 else str(t)
            b += text(sx(t), bot + 15, lab, "m", "middle")
    if vmin < base < vmax or base == 0:
        b += '<path class="z" d="M%.1f %.1fV%.1f"/>\n' % (sx(base), top, bot)
    for i, r in enumerate(rows):
        ry = top + i * rh + gap / 2
        b += text(label_x, ry + (nbars * bh) / 2 + 4, r["name"], "b" if r.get("bold") else "")
        for k in range(nbars):
            v, lab = r["vals"][k], r["labels"][k]
            y = ry + k * (bh + 2)
            if v is None:
                b += text(sx(base) + 6, y + bh - 1, lab, "m")
                continue
            cls = "f%d%s" % (r["colors"][k], " lt" if r.get("light", [0] * nbars)[k] else "")
            xa, xb = sorted((sx(base), sx(v)))
            if xb - xa > 0.5:
                b += '<rect x="%.1f" y="%.1f" width="%.1f" height="%d" class="%s"/>\n' % (
                    xa, y, xb - xa, bh, cls)
            if v < base:
                b += text(xa - 5, y + bh - 1, lab, "s" if nbars > 1 else "", "end")
            else:
                b += text(xb + 5, y + bh - 1, lab, "s" if nbars > 1 else "", "start")
        if r.get("right"):
            b += text(r["right_x"], ry + (nbars * bh) / 2 + 4, r["right"], "")
    return b, bot


# ------------------------------------------------------- chart 1: BC7 encoders
# s/Mpix of Tessalith 3.2's BC7 at `veryslow` and `max`, and upstream bc7e u6, from one paired run
# (speed-2026-11-30, 2026-12-01; encoder-benchmark.md). The other rows' speeds are round 1's. None = not timed.
BC7_SPEED = (0.11, 0.28)
U6_SPEED = 0.34


def chart_bc7():
    """Back-to-back bars: speed (log, grows left) | encoder | quality (linear, grows right)."""
    # name, speed (lo, hi or None), speed label, dRGB, dAlpha, colour, labels; copied from the table.
    # The Tessalith rows are its 3.2 bc7e (patch 0005) at `veryslow` and `max`; bc7e u6 and u4 are upstream.
    T = [
        ("Tessalith max‡ (opt-in)", (BC7_SPEED[1], None), speed_label(BC7_SPEED[1]), 0.36, 0.14, BLUE,
         "+0.36", "+0.14"),
        ("Tessalith Default (L5)", (BC7_SPEED[0], None), speed_label(BC7_SPEED[0]), 0.18, 0.05, BLUE,
         "+0.18", "+0.05"),
        ("bc7e u6, upstream (reference)", (U6_SPEED, None), speed_label(U6_SPEED), 0.0, 0.0, BLUE, "0", "0"),
        ("Compressonator q1.0", (33, None), "~33", -0.16, -1.50, VIOLET, M + "0.16", M + "1.50"),
        ("NVTT Production/Highest", (14, None), "~14", -0.32, -0.37, AQUA, M + "0.32", M + "0.37"),
        ("bc7e u4, upstream", (0.12, None), "0.12", -0.39, -0.36, BLUE, M + "0.39", M + "0.36"),
        ("ISPC slow", (0.30, None), "0.30", -0.59, -0.67, ORANGE, M + "0.59", M + "0.67"),
        ("ISPC basic", (0.11, None), "0.11", -0.75, -0.69, ORANGE, M + "0.75", M + "0.69"),
        ("NVTT Normal (GPU)", (0.03, 0.09), "0.03–0.09", -1.4, -0.75, AQUA, M + "1.4", M + "0.75"),
        ("texconv CPU (-bc x)", (16, 20), "~16–20", -1.6, -2.4, MAGENTA, M + "1.6", M + "2.4"),
        ("texconv GPU", (0.03, 0.09), "0.03–0.09", -1.8, -2.8, MAGENTA, M + "1.8", M + "2.8"),
    ]
    assert [r[3] for r in T] == sorted((r[3] for r in T), reverse=True)  # sorted by RGB
    SX0, PX = 290, 62.5          # speed panel: baseline x (0.01 s) and px per decade
    QX0, QX1, QMIN, QMAX = 510, 770, -3.4, 0.9
    RH, top = 34, 112

    def spx(v):                   # x of a speed value, growing left
        return SX0 - (math.log10(v) - math.log10(0.01)) * PX

    def qx(v):
        return QX0 + (v - QMIN) / (QMAX - QMIN) * (QX1 - QX0)

    bot = top + RH * len(T)
    b = text(10, 20, "BC7 encoders: speed against quality", "t")
    b += text(10, 38, "Left: s per megapixel, log scale (shorter = faster). Right: Δ dB against bc7e u6 "
              "(higher = better). Sorted by RGB. Bold = Tessalith default.", "s")
    b += '<rect x="10" y="48" width="14" height="10" class="mu"/>\n' + text(30, 57, "Speed, or RGB PSNR", "s")
    b += '<rect x="160" y="48" width="14" height="10" class="mu lt"/>\n'
    b += text(180, 57, "Range of speed, or premultiplied RGB PSNR on smooth-alpha textures", "s")
    b += text(SX0, 92, "Speed (s/Mpix, log scale)", "b", "end")
    b += text(QX0, 92, "Δ dB against bc7e u6", "b")
    for v in (0.01, 0.1, 1, 10, 100):
        b += '<path class="g" d="M%.1f %dV%d"/>\n' % (spx(v), top, bot)
        b += text(spx(v), bot + 15, str(v), "m", "middle")
    for v in (-3, -2, -1, 0):
        b += '<path class="%s" d="M%.1f %dV%d"/>\n' % ("z" if v == 0 else "g", qx(v), top, bot)
        b += text(qx(v), bot + 15, (M + str(abs(v))) if v < 0 else "0", "m", "middle")
    for i, (name, (lo, hi), slab, d, a, c, dl, al) in enumerate(T):
        y = top + i * RH
        cy = y + RH / 2
        b += text(302, cy + 4, name, "b" if "Default" in name else "")
        # speed bar: solid to the faster end, pale from there to the slower end of a range
        if lo is None:
            b += text(SX0 - 5, cy + 4, "not timed", "s", "end")
        else:
            far = hi if hi else lo
            b += '<rect x="%.1f" y="%.1f" width="%.1f" height="14" class="f%d"/>\n' % (
                spx(lo), cy - 7, SX0 - spx(lo), c)
            if hi:
                b += '<rect x="%.1f" y="%.1f" width="%.1f" height="14" class="f%d lt"/>\n' % (
                    spx(far), cy - 7, spx(lo) - spx(far), c)
            b += text(spx(far) - 5, cy + 4, slab, "s", "end")
        for k, (v, lab) in enumerate(((d, dl), (a, al))):
            by = cy - 11 + k * 12
            xa, xb = sorted((qx(0), qx(v)))
            if xb - xa > 0.5:
                b += '<rect x="%.1f" y="%.1f" width="%.1f" height="10" class="f%d%s"/>\n' % (
                    xa, by, xb - xa, c, " lt" if k else "")
            if v < 0:
                b += text(xa - 5, by + 9, lab, "s", "end")
            else:
                b += text(xb + 5, by + 9, lab, "s")
    b += text(10, bot + 40, "‡ Tessalith's opt-in effort (encoder.effort = \"max\"). Speeds of the Tessalith rows and u6: one "
              "run (2026-12-01); the rest: round 1.", "s")
    b += text(10, bot + 56, "Tessalith's rows are its patched bc7e; u6 and u4 are upstream. ~ means approximate. "
              "Speed bars start at 0.01 s.", "s")
    b += text(10, bot + 72, "A pale tail marks a range. The 0.03–0.09 s range is shared by NVTT Normal (GPU) "
              "and texconv GPU.", "s")
    desc = ("Back-to-back bar chart of BC7 encoders. Left bars show speed in seconds per megapixel "
            "on a log scale, shorter is faster. Right bars show quality in dB against bc7e u6. "
            "Tessalith's Default (bc7e level 5, in bold) scores +0.18 dB RGB and +0.05 dB premultiplied RGB on "
            "smooth-alpha textures at 0.11 s per megapixel, a third of u6's 0.34 s in the same run. Its opt-in max "
            "scores +0.36 and +0.14 at 0.28 s. NVTT Production, Compressonator and texconv CPU take 14 to 33 s and "
            "score below u6. GPU encoders take 0.03 to 0.09 s and lose 0.75 to 2.8 dB.")
    return svg(780, bot + 82, "BC7 encoders: speed against quality", desc, b)


# ---------------------------------------- chart 2: other formats, speed and dB
# s/Mpix per format, in the order Tessalith default, Tessalith fast (BC1 only), Intel ISPC, NVTT 3,
# Compressonator, texconv (CPU); BC6H's ISPC is upstream veryslow. From speed-2026-11-30 (encoder-benchmark.md);
# None = not timed.
SPEED = {
    "bc1": [0.0356, 0.0197, 0.0342, 0.0218, 0.0725, 0.0198],
    "bc3": [0.0411, None, 0.0373, 0.0271, 0.0749, 0.0175],
    "bc4": [0.0224, None, 0.0165, 0.3227, 0.0316, 0.0074],
    "bc5": [0.0366, None, 0.045, 1.0642, 0.0895, 0.0163],
    "bc6h": [0.0546, None, 0.1899, 2.7231, None, 10.6926],
}
# s/Mpix of Tessalith's `max` (encoder.bc45_search_radius = "max"), speed-2026-12-01-max, whose sdc-default control rows
# read within 3% of SPEED. On BC1 `max` writes the default's bytes, so it has no row. BC6H's (`encoder.effort = "max"`, Note NG)
# is SPEED["bc6h"][0] times 19.77, the max/default time ratio of one run (bench bc6h-max-chart, default and max alternated).
MAX_SPEED = {"bc3": 0.1152, "bc4": 0.0873, "bc5": 0.2156, "bc6h": 0.0546 * 19.77}
FORMATS_DESC = (
    "Back-to-back bar charts for BC1, BC3, BC4, BC5 and BC6H. Left bars show encode speed in seconds per "
    "megapixel on a log scale, shorter is faster. Right bars show each encoder's PSNR difference from "
    "Tessalith's default on that format's own images. Against the other encoders, Tessalith's default "
    "scores highest or level on every format; its BC1 fast setting scores 0.1 dB lower in about 55% of the time, "
    "and its max setting gains 0.03 to 0.44 dB on BC3, BC4, BC5 and BC6H in 2.8 to 19.8 times the time (on BC1 max writes the default's "
    "bytes). texconv is the fastest on "
    "BC3, BC4 and BC5, NVTT the slowest on BC4 and BC5, texconv's CPU path the slowest on BC6H, and "
    "Tessalith's default BC6H the fastest timed.")
FORMATS_DESC_PART = ("Back-to-back bar charts for %s: encode speed in seconds per megapixel on a log scale on "
                     "the left, PSNR difference from Tessalith's default on the right.")
# Encoder colours, as in the BC7 chart: Tessalith blue, then the colour-slot order.
FMT_ENC = [("Tessalith", BLUE), ("Intel ISPC", ORANGE), ("NVTT 3", AQUA), ("Compressonator", VIOLET),
           ("texconv (CPU)", MAGENTA)]
NM = "not measured"
# One group per format: title, what the solid and pale quality bars score, and rows of
# (name, colour, bold, s/Mpix or None, (solid value, pale value or None)). Quality values are absolute
# means in dB; the first row is Tessalith's default, and every bar is drawn as its difference from it.
# A value given as ("d", x) is already a paired difference (the BC1 fast row, and the max rows from
# speed-2026-12-01-max/score_max.py). Copied from the
# "Other formats" summary table in docs/research/encoder-benchmark.md; the BC1 default is unrounded
# (bench nv-table-2026-11-20/plain.csv, rust:w11), so its differences are taken before rounding.
FORMAT_GROUPS = [
    ("BC1 colour", "RGB PSNR, 93 colour maps. Solid: NVIDIA decode; pale: AMD decode. max = default", [
        ("Tessalith default", BLUE, True, SPEED["bc1"][0], (39.50846, 39.74468)),
        ("Tessalith fast", BLUE, False, SPEED["bc1"][1], (("d", -0.097), ("d", -0.099))),
        ("Intel ISPC", ORANGE, False, SPEED["bc1"][2], (37.99, 38.00)),
        ("NVTT 3 -highest", AQUA, False, SPEED["bc1"][3], (39.38, 39.62)),
        ("Compressonator q1.0", VIOLET, False, SPEED["bc1"][4], (38.83, 38.93)),
        ("texconv (CPU)", MAGENTA, False, SPEED["bc1"][5], (37.30, 37.30)),
    ]),
    ("BC3 colour + alpha", "solid: smooth alpha, premultiplied PSNR (96, also timed); pale: cutout alpha PSNR (95)", [
        ("Tessalith default", BLUE, True, SPEED["bc3"][0], (49.56, 50.30)),
        ("Tessalith max", BLUE, False, MAX_SPEED["bc3"], (("d", 0.0275), ("d", 0.3018))),
        ("Intel ISPC", ORANGE, False, SPEED["bc3"][2], (48.03, 45.73)),
        ("NVTT 3 -highest", AQUA, False, SPEED["bc3"][3], (49.29, 49.13)),
        ("Compressonator q1.0", VIOLET, False, SPEED["bc3"][4], (48.74, 49.31)),
        ("texconv (CPU)", MAGENTA, False, SPEED["bc3"][5], (48.08, 47.43)),
    ]),
    ("BC4 masks", "PSNR, 93 single-channel masks", [
        ("Tessalith default", BLUE, True, SPEED["bc4"][0], (49.10, None)),
        ("Tessalith max", BLUE, False, MAX_SPEED["bc4"], (("d", 0.0756), None)),
        ("Intel ISPC", ORANGE, False, SPEED["bc4"][2], (47.13, None)),
        ("NVTT 3 -highest", AQUA, False, SPEED["bc4"][3], (49.02, None)),
        ("Compressonator", VIOLET, False, SPEED["bc4"][4], (48.65, None)),
        ("texconv (CPU)", MAGENTA, False, SPEED["bc4"][5], (46.83, None)),
    ]),
    ("BC5 normals", "RG PSNR, 93 normal maps", [
        ("Tessalith default", BLUE, True, SPEED["bc5"][0], (47.16, None)),
        ("Tessalith max", BLUE, False, MAX_SPEED["bc5"], (("d", 0.0738), None)),
        ("Intel ISPC", ORANGE, False, SPEED["bc5"][2], (45.32, None)),
        ("NVTT 3 -highest", AQUA, False, SPEED["bc5"][3], (47.16, None)),
        ("Compressonator", VIOLET, False, SPEED["bc5"][4], (46.87, None)),
        ("texconv (CPU)", MAGENTA, False, SPEED["bc5"][5], (45.51, None)),
    ]),
    ("BC6H HDR", "multi-exposure PSNR, 18 HDR images", [
        ("Tessalith default", BLUE, True, SPEED["bc6h"][0], (50.42, None)),
        ("Tessalith max", BLUE, False, MAX_SPEED["bc6h"], (("d", 0.4416), None)),
        ("Intel ISPC veryslow", ORANGE, False, SPEED["bc6h"][2], (50.38, None)),
        ("NVTT 3 -production", AQUA, False, SPEED["bc6h"][3], (48.00, None)),
        ("Compressonator", VIOLET, False, None, (None, None)),
        ("texconv (CPU)", MAGENTA, False, SPEED["bc6h"][5], (49.62, None)),
    ]),
]


def speed_label(v):
    """Two significant digits, never in exponent form; empty when not timed."""
    if v is None:
        return ""
    dec = max(0, 1 - int(math.floor(math.log10(v))))
    return "%.*f" % (dec, v)


def chart_formats(groups=None, part=""):
    """Back-to-back bars per format, as the BC7 chart: speed (log, grows left) | encoder | Δ dB (grows right).
    `groups` picks a subset of FORMAT_GROUPS by title (the Nexus halves); `part` is appended to the title."""
    sel = [g for g in FORMAT_GROUPS if groups is None or g[0] in groups]
    full = groups is None or sel[-1] is FORMAT_GROUPS[-1]   # the footnotes go under the BC6H group
    SX0, SMIN, SMAX = 290, 0.001, 30                        # speed panel: baseline x at SMIN, log scale
    PX = (SX0 - 40) / (math.log10(SMAX) - math.log10(SMIN))
    QX0, QX1, QMIN, QMAX = 510, 770, -5.8, 0.4
    RH2, RH1, GH = 30, 18, 26                             # row with two bars, row with one, group header

    def spx(v):
        return SX0 - (math.log10(v) - math.log10(SMIN)) * PX

    def qx(v):
        return QX0 + (v - QMIN) / (QMAX - QMIN) * (QX1 - QX0)

    title = "Other formats: speed and PSNR against Tessalith's default" + part
    b = text(10, 20, title, "t")
    b += text(10, 38, "Left: s per megapixel, log scale (shorter = faster). Right: Δ dB against Tessalith's "
              "default (higher = better). Bold = default.", "s")
    lx = 10
    for name, c in FMT_ENC:
        b += '<rect x="%d" y="48" width="14" height="10" class="f%d"/>\n' % (lx, c)
        b += text(lx + 20, 57, name, "s")
        lx += 20 + 5.6 * len(name) + 16
    b += text(10, 74, "Each format is scored on its own images: compare bars within a format only.", "s")
    b += text(SX0, 94, "Speed (s/Mpix, log scale)", "b", "end")
    b += text(QX0, 94, "Δ dB against Tessalith default", "b")
    top = 100
    y = top
    body = ""
    for gtitle, sub, rows in sel:
        body += text(10, y + 17, gtitle, "b") + text(10 + 7.0 * len(gtitle) + 8, y + 17, sub, "s")
        y += GH
        pair = any(r[4][1] is not None for r in rows)
        rh = RH2 if pair else RH1
        ref = rows[0][4]
        for name, c, bold, sp, vals in rows:
            cy = y + rh / 2
            body += text(302, cy + 4, name, "b" if bold else "")
            if sp is None:
                body += text(SX0 - 5, cy + 4, "not timed", "s", "end")
            else:
                body += '<rect x="%.1f" y="%.1f" width="%.1f" height="12" class="f%d"/>\n' % (
                    spx(sp), cy - 6, SX0 - spx(sp), c)
                body += text(spx(sp) - 5, cy + 4, speed_label(sp), "s", "end")
            bars = [(k, v) for k, v in enumerate(vals) if not (k == 1 and v is None and ref[1] is None)]
            for k, v in bars:
                bh = 10 if pair else 14
                by = (cy - 11 + k * 12) if pair else (cy - 7)
                if v is None:
                    body += text(qx(0) - 5, by + bh - 1, NM + "†", "s", "end")
                    continue
                d = v[1] if isinstance(v, tuple) else round(v - ref[k], 2)
                lab = "0" if name == rows[0][0] else ("0.00 (tie)" if d == 0 else num(d, signed=True))
                xa, xb = sorted((qx(0), qx(d)))
                if xb - xa > 0.5:
                    body += '<rect x="%.1f" y="%.1f" width="%.1f" height="%d" class="f%d%s"/>\n' % (
                        xa, by, xb - xa, bh, c, " lt" if k else "")
                if d < 0 or lab.endswith("(tie)") or d > 0:  # ties and gains label left of 0, where there is room
                    body += text(xa - 5, by + bh - 1, lab, "s", "end")
                else:
                    body += text(xb + 5, by + bh - 1, lab, "s")
            y += rh
    bot = y + 4
    for v in (0.001, 0.01, 0.1, 1, 10):
        b += '<path class="g" d="M%.1f %dV%d"/>\n' % (spx(v), top, bot)
        b += text(spx(v), bot + 15, str(v), "m", "middle")
    for v in (-5, -4, -3, -2, -1, 0):
        b += '<path class="%s" d="M%.1f %dV%d"/>\n' % ("z" if v == 0 else "g", qx(v), top, bot)
        b += text(qx(v), bot + 15, num(v, dec=0), "m", "middle")
    b += body
    notes = ["Speed: one process per image, start-up subtracted. Method and tables: docs/research/encoder-benchmark.md."]
    if full:
        notes.append("† Compressonator's BC6H was scored on the original 4 HDR images only, 1.2 dB below ISPC there.")
    for k, line in enumerate(notes):
        b += text(10, bot + 40 + 16 * k, line, "s")
    h = bot + 40 + 16 * len(notes) - 6
    desc = FORMATS_DESC if groups is None else FORMATS_DESC_PART % ", ".join(g[0] for g in sel)
    return svg(780, int(h), title, desc, b)


# ------------------------------------- chart 3: BC3 against BC7 alpha weights
def chart_alpha_weights():
    # Names use the GUI dropdown labels where the setting is offered (Notes CP1, LN).
    NAMES = ["BC3 (rgbcx L18 -r)", "Linear (w1, default)", "Alpha ×2 (w2)",
             "Alpha ×4 (w4)", "Alpha ×8 (w8)", "Alpha ×16 (w16)", "Alpha ×32 (w32)",
             "Alpha ×64 (w64)", "Perceptual"]
    # (RGB PSNR, alpha PSNR) means, copied from the study's Results tables (w32 and w64 from
    # Follow-up 3), plus note lines drawn under the class
    CLASSES = [
        ("Colour with smooth alpha", "alpha_real, 96 textures",
         [(41.00, 47.24), (48.40, 47.93), (47.74, 49.39), (47.13, 50.56),
          (46.60, 51.40), (46.17, 51.93), (45.84, 52.23), (45.58, 52.38), (46.54, 51.17)], []),
        ("Normal map with specular in alpha", "n_spec, 30 textures. RGB is the stored normal.",
         [(33.47, 46.06), (37.54, 37.24), (36.79, 39.28), (36.00, 41.39),
          (35.22, 43.36), (34.53, 44.96), (33.95, 46.02), (33.49, 46.64)],
         ["At w64 BC7 passes BC3 on mean specular, but its normals are now worse than BC3's "
          "(2.85° against 2.81° mean error)."]),
        ("Packed rmaos with specular in alpha", "rmaos_spec, 24 textures",
         # extra rows: (name, RGB, alpha, right-column text) from Follow-up 4 (exact-opaque)
         [(38.64, 58.98, "91.2%"), (45.27, 49.92, "64.8%"), (44.95, 51.79, "67.7%"),
          (44.62, 53.36, "70.4%"), (44.25, 54.74, "72.2%"), (43.82, 56.07, "73.1%"),
          (43.32, 57.31, "73.4%"), (42.77, 58.51, "74.1%"),
          ("Alpha ×8 + exact opaque", 44.25, 55.01, "91.6%"),
          ("w64 + exact opaque", 42.77, 59.10, "93.6%")],
         ["Why BC3 leads on specular here: BC3 gives alpha its own half of the block (two 8-bit "
          "ends, 8 levels per block).",
          "BC7 shares one block across RGBA: its alpha either shares the colour indices (mode 6) "
          "or gets 4 levels (mode 5).",
          "These RGB channels are three unrelated maps (roughness, metal, AO), so colour needs "
          "most of BC7's bits, while the specular",
          "is smooth and near 255. BC3 keeps 91% of specular-255 texels exact against BC7's 65 "
          "to 74%, and pays 4 to 7 dB of RGB for it.",
          "Exact opaque pins blocks that are 255 everywhere (9% of blocks here): Alpha ×8 + exact "
          "opaque matches BC3's exact-255 and keeps +5.6 dB RGB.",
          "Right column: share of specular-255 texels that decode exactly."]),
    ]
    b = text(10, 20, "BC3 against BC7 alpha weights: mean PSNR in dB", "t")
    b += text(10, 38, "Higher is better. Bars start at 30 dB, not zero. "
              "Perceptual was measured on the first class only. Bold = Tessalith default.", "s")
    b += '<rect x="10" y="48" width="14" height="10" class="f0"/>\n' + text(30, 57, "RGB", "s")
    b += '<rect x="76" y="48" width="14" height="10" class="f1"/>\n' + text(96, 57, "Alpha", "s")
    y = 76
    x0, x1, vmin, vmax = 235, 655, 30, 60
    for title, sub, data, notes in CLASSES:
        b += text(10, y + 10, title, "t") + text(10 + 8 + len(title) * 7.3, y + 10, sub, "s")
        rows = []
        for i, d in enumerate(data):
            if isinstance(d[0], str):  # an extra row with its own name
                name, d = d[0], d[1:]
            else:
                name = NAMES[i]
            r, a = d[0], d[1]
            right = d[2] if len(d) > 2 else None
            rows.append(dict(name=name, bold=(i == 1), vals=[r, a], labels=["%.2f" % r, "%.2f" % a],
                             colors=[BLUE, ORANGE], right=right, right_x=x1 + 52))
        body, bot = hbars(y + 20, rows, 2, x0, x1, vmin, vmax, vmin, [30, 40, 50, 60])
        b += body
        if any(row["right"] for row in rows):
            b += text(x1 + 52, y + 10, "exact-255", "s")
        for k, line in enumerate(notes):
            b += text(10, bot + 34 + k * 15, line, "s")
        y = bot + 40 + len(notes) * 15 + (8 if notes else 0)
    b += text(10, y - 8, "Local study, 2026-10-21 and 2026-10-22 (DECISIONS Note CP). Alpha ×8 "
              "is the BC3 replacement the study found for smooth alpha.", "s")
    b += text(10, y + 7, "No weight up to ×64 beats BC3 on alpha on every texture in any class; "
              "every doubling costs 0.25 to 0.55 dB RGB.", "s")
    y += 15
    desc = ("Grouped bars of mean RGB and alpha PSNR for BC3 and BC7 with alpha weights 1 to 64, "
            "in three texture classes. On colour with smooth alpha, Alpha x8 gives 51.40 dB alpha "
            "against 47.24 for BC3 and keeps 46.60 dB RGB against 41.00. On a normal map with "
            "specular, w64 passes BC3 on alpha (46.64 against 46.06) but its normals fall behind. "
            "On packed rmaos with specular, BC3 keeps the highest alpha, 58.98 dB against 58.51 "
            "at w64, because BC3 gives alpha its own half of the block. With exact opaque, Alpha x8 "
            "keeps 91.6% of specular-255 texels exact against BC3's 91.2%, and w64 reaches 59.10 dB.")
    return svg(780, y + 6, "BC3 against BC7 alpha weights", desc, b)


# ------------------------------------- chart 4: SSIMULACRA2, BC7 opaque colour
def chart_ssimulacra2():
    # name, colour, ΔSSIMULACRA2 against upstream bc7e u6, label: copied from the BC7 opaque colour table and
    # "Tessalith 3.2's BC7 against the bench" in encoder-benchmark.md (rgb_real, rounds 1 and 3, n = 100)
    T = [
        ("bc7e u6 perceptual", BLUE, 0.845, "+0.85"),
        ("Tessalith max (opt-in)", BLUE, 0.170, "+0.17"),
        ("Compressonator q1.0 (n = 7)", VIOLET, 0.017, "+0.02"),
        ("Tessalith veryslow (default)", BLUE, 0.005, "+0.005"),
        ("NVTT Production", AQUA, -0.035, M + "0.035"),
        ("bc7e u5, upstream", BLUE, -0.046, M + "0.046"),
        ("bc7e u4, upstream", BLUE, -0.332, M + "0.33"),
        ("ISPC slow", ORANGE, -0.345, M + "0.35"),
        ("ISPC basic", ORANGE, -0.411, M + "0.41"),
        ("NVTT Normal (GPU)", AQUA, -0.990, M + "0.99"),
        ("texconv -bc x", MAGENTA, -1.067, M + "1.07"),
        ("texconv GPU", MAGENTA, -2.277, M + "2.28"),
    ]
    assert [r[2] for r in T] == sorted((r[2] for r in T), reverse=True)  # sorted by score
    b = text(10, 20, "BC7 opaque colour: SSIMULACRA2 against bc7e u6", "t")
    b += text(10, 38, "Mean paired difference over 100 colour textures. Higher is better; 0 is upstream bc7e u6. "
              "Bold = Tessalith default.", "s")
    b += text(230, 66, "ΔSSIMULACRA2", "b")
    rows = [dict(name=n, bold="default" in n, vals=[v], labels=[lab], colors=[c]) for n, c, v, lab in T]
    p, bot = hbars(76, rows, 1, 230, 740, -2.6, 1.1, 0, [-2, -1, 0, 1], bh=14, gap=8)
    b += p
    b += text(10, bot + 40, "Tessalith's rows are its 3.2 bc7e. Compressonator was scored on the 7 round-1 images only. "
              "Tables: docs/research/encoder-benchmark.md.", "s")
    desc = ("Bar chart of the mean SSIMULACRA2 difference against upstream bc7e u6 on 100 real colour "
            "textures. bc7e u6 perceptual leads at plus 0.85. Tessalith's max gains 0.17 and its veryslow "
            "default ties u6 at plus 0.005. NVTT Production and upstream u5 are within 0.05 below; ISPC and "
            "bc7e u4 lose 0.33 to 0.41, NVTT Normal and texconv -bc x about 1, and texconv GPU 2.28.")
    return svg(780, bot + 50, "SSIMULACRA2 of BC7 encoders against bc7e u6", desc, b)

def write(folder, name, content):
    path = os.path.join(folder, name + ".svg")
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(content)
    print("wrote", os.path.normpath(path))


def size(content):
    w, h = content.split('viewBox="0 0 ', 1)[1].split('"', 1)[0].split()
    return int(w), int(h)


if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    for name, fn in [("encoder-bc7", chart_bc7), ("encoder-formats", chart_formats),
                     ("bc7-alpha-weights", chart_alpha_weights),
                     ("encoder-ssimulacra2", chart_ssimulacra2)]:
        write(OUT, name, fn())
    if "--nexus" in sys.argv:
        nexus = sys.argv[sys.argv.index("--nexus") + 1]
        os.makedirs(nexus, exist_ok=True)
        DARK = True
        for name, content in [
            ("2-bc7", chart_bc7()),
            ("3-formats-top", chart_formats(("BC1 colour", "BC3 colour + alpha"), " (1 of 2)")),
            ("4-formats-bottom", chart_formats(("BC4 masks", "BC5 normals", "BC6H HDR"), " (2 of 2)")),
        ]:
            w, h = size(content)
            # Nexus crops an image taller than about 0.75 of its width.
            assert h <= 0.75 * w, "%s is %d x %d, taller than 0.75 of its width" % (name, w, h)
            write(nexus, name, content)
