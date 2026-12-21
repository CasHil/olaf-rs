"""Figures for rust/EXPERIMENTS.md, from the numbers measured there.

    python3 rust/bench/experiments/make_figures.py

Writes rust/bench/experiments/figures/*.svg. The numbers are copied from
the runs logged in EXPERIMENTS.md (rust/bench/embedded at a 12-hour index,
seed 42, unless a row says otherwise; speed from valgrind and hyperfine).

Rules (from the storytelling notes the benchmark report follows too): the
title is the finding, orange always means "kept", grey means "upstream" or
"not kept", labels sit on the marks, bars start at zero.
"""
import html
import pathlib

OUT = pathlib.Path(__file__).resolve().parent / "figures"
OUT.mkdir(exist_ok=True)

ACCENT = "#e8590c"  # kept
GREY = "#a6a6a6"  # upstream, or not kept
LIGHT = "#d6d6d6"
INK = "#1f1f1f"
INK2 = "#5f5f5f"
FONT = "system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif"
HALO = 'paint-order="stroke" stroke="#fff" stroke-width="4" stroke-linejoin="round"'


def esc(s):
    return html.escape(str(s), quote=True)


def wrap(s, width, size):
    per_line = max(20, int(width / (size * 0.55)))
    lines, cur = [], ""
    for word in s.split():
        if cur and len(cur) + 1 + len(word) > per_line:
            lines.append(cur)
            cur = word
        else:
            cur = f"{cur} {word}".strip()
    return lines + [cur]


class Svg:
    def __init__(self, w, title, subtitle):
        self.w, self.h, self.parts = w, 0, []
        self.title = title
        y = 24
        for line in wrap(title, w, 19):
            self.text(0, y, line, size=19, weight=650)
            y += 25
        y -= 3
        for line in wrap(subtitle, w, 13.5):
            self.text(0, y, line, size=13.5, fill=INK2)
            y += 19
        self.top = y + 10

    def text(self, x, y, s, size=13, fill=INK, anchor="start", weight=400, extra=""):
        self.parts.append(
            f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{fill}" '
            f'text-anchor="{anchor}" font-weight="{weight}" {extra}>{esc(s)}</text>')

    def rect(self, x, y, w, h, fill, tip):
        if w <= 0:
            return
        r = min(3, h / 2, w / 2)
        d = (f"M{x:.1f},{y:.1f} h{w - r:.1f} a{r},{r} 0 0 1 {r},{r} v{h - 2 * r:.1f} "
             f"a{r},{r} 0 0 1 {-r},{r} h{-(w - r):.1f} z")
        self.parts.append(f'<path d="{d}" fill="{fill}"><title>{esc(tip)}</title></path>')

    def line(self, x1, y1, x2, y2, stroke=INK, width=1, dash=""):
        da = f' stroke-dasharray="{dash}"' if dash else ""
        self.parts.append(f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" '
                          f'stroke="{stroke}" stroke-width="{width}"{da}/>')

    def circle(self, x, y, r, fill, stroke="none", tip=""):
        t = f"<title>{esc(tip)}</title>" if tip else ""
        self.parts.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{r}" fill="{fill}" '
                          f'stroke="{stroke}" stroke-width="1.6">{t}</circle>')

    def polyline(self, pts, stroke, width=2.5):
        p = " ".join(f"{x:.1f},{y:.1f}" for x, y in pts)
        self.parts.append(f'<polyline points="{p}" fill="none" stroke="{stroke}" stroke-width="{width}" '
                          f'stroke-linejoin="round"/>')

    def save(self, name, desc):
        w, h = self.w, self.h
        (OUT / f"{name}.svg").write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="-8 -4 {w + 16} {h + 12}" '
            f'width="{w + 16}" height="{h + 12}" font-family="{FONT}" role="img" aria-labelledby="t d">'
            f'<title id="t">{esc(self.title)}</title><desc id="d">{esc(desc)}</desc>'
            f'<rect x="-8" y="-4" width="{w + 16}" height="{h + 12}" fill="#fff"/>'
            + "".join(self.parts) + "</svg>\n")


# --- 1. The climb ---------------------------------------------------------------
# (step, recall %, note on why it was kept). Recall of 10-second noisy clips,
# 12-hour index. The last row is what ships as Config::esp_32_library.
climb = [
    ("Upstream's ESP32 settings (pairs)", 72.5, "the starting point"),
    ("Triplets instead of pairs", 81.4, ""),
    ("60 fingerprints per frame, time span 33", 92.8, "but false alarms, 680 KiB RAM"),
    ("At least 5 matching fingerprints", 91.9, "no false alarms, still 680 KiB"),
    ("Forget candidates after 4 s, search range 3", 89.2, "traded for RAM: 159 KiB"),
    ("Index keeps 20 fingerprints per frame", 85.3, "traded for flash: 3.1 MB"),
    ("(Benchmark fixed to cut audio as olaf_pack does)", 84.7, "a measuring fix, not a change"),
    ("Votes of neighbouring offsets count together", 85.3, ""),
    ("Query peaks with a narrower time filter", 86.7, ""),
    ("Peaks only up to 3.5 kHz", 79.4, "traded: halves the index to 1.5 MB"),
    ("Index keeps 40 fingerprints per frame", 90.0, "spends that flash: 2.9 MB"),
    ("Queries keep 90 fingerprints per frame", 92.2, "but 209 KiB RAM"),
    ("Leaner candidate table", 92.2, "same recall in 152 KiB"),
]
LW, X0, BW = 330, 342, 300
s = Svg(X0 + BW + 230, "On an ESP32, 12 hours of music: recall climbed from 73% to 92%; "
        "each dip bought fewer false alarms, RAM or flash",
        "Share of 360 noisy 10-second clips found, after each kept change, on a 12-hour index. "
        "A change could lower recall if it removed false alarms or freed RAM or flash that a later change spent.")
y = s.top
for i, (label, rec, note) in enumerate(climb):
    last = i == len(climb) - 1
    s.text(LW, y + 14, label, anchor="end", weight=600 if last else 400)
    w = BW * rec / 100
    s.rect(X0, y + 3, w, 15, ACCENT if last else GREY, f"{label}: {rec}%")
    s.text(X0 + w + 6, y + 15, f"{rec:.1f}%", size=12.5, weight=600 if last else 400)
    if note:
        s.text(X0 + w + 52, y + 15, note, size=12, fill=INK2)
    y += 23
s.line(X0, s.top, X0, y + 2)
s.h = y + 6
s.save("1-the-climb", "; ".join(f"{l}: {r}% {n}" for l, r, n in climb))

# --- 2. Pairs against library across index sizes -----------------------------------
sizes = ["10 min", "1 h", "4 h", "12 h", "24 h"]
pairs_rec = [91.7, 90.6, 83.3, 72.5, 57.5]
lib_rec = [92.2, 92.2, 92.2, 92.2, 90.0]
pairs_ram = [134, 365, 452, 733, 881]
lib_ram = [59, 65, 87, 152, 237]
PW, PH, GAP = 280, 190, 60
s = Svg(2 * PW + GAP + 360, "Upstream's pairs lose recall and outgrow the ESP32's RAM as the "
        "index grows; the library settings stay flat",
        "The same clips against indexes of 10 minutes to 24 hours of music. "
        "The dashed line is the heap the firmware gives the matcher (192 KiB).")
top = s.top + 20


def panel(x0, title, a, b, top_val, fmt, budget=None, start_labels=True):
    s.text(x0, top - 12, title, size=13, weight=600, fill=INK2)
    xs = [x0 + i * PW / (len(sizes) - 1) for i in range(len(sizes))]
    yv = lambda v: top + PH - PH * v / top_val
    s.line(x0, top + PH, x0 + PW, top + PH)
    for x, lab in zip(xs, sizes):
        s.text(x, top + PH + 18, lab, size=12, fill=INK2, anchor="middle")
    if budget:
        s.line(x0, yv(budget), x0 + PW, yv(budget), stroke=INK2, dash="4 3")
        s.text(x0 + 4, yv(budget) - 5, f"heap {budget} KiB", size=11.5, fill=INK2, extra=HALO)
    for vals, col, name in ((a, GREY, "upstream pairs"), (b, ACCENT, "library")):
        pts = [(x, yv(v)) for x, v in zip(xs, vals)]
        s.polyline(pts, col)
        for (x, y), v in zip(pts, vals):
            s.circle(x, y, 3.5, col, tip=f"{name}: {fmt(v)}")
        s.text(pts[-1][0] + 8, pts[-1][1] + 4, f"{name} {fmt(vals[-1])}", size=12.5,
               fill=col if col == ACCENT else INK2, weight=600, extra=HALO)
        if start_labels:
            s.text(pts[0][0] - 6, pts[0][1] + 4, fmt(vals[0]), size=11.5, fill=INK2, anchor="end", extra=HALO)


panel(70, "Recall (%)", pairs_rec, lib_rec, 100, lambda v: f"{v:g}%", start_labels=False)
s.text(70 + 6, top + PH - PH * 92.2 / 100 - 10, "both about 92% at 10 min", size=11.5, fill=INK2, extra=HALO)
panel(70 + PW + GAP + 100, "Matcher RAM (KiB)", pairs_ram, lib_ram, 900, lambda v: f"{v} KiB", budget=192)
s.h = top + PH + 30
s.save("2-pairs-vs-library",
       "Recall, pairs: " + ", ".join(f"{a} {b}%" for a, b in zip(sizes, pairs_rec)) +
       "; library: " + ", ".join(f"{a} {b}%" for a, b in zip(sizes, lib_rec)) +
       ". RAM KiB, pairs: " + ", ".join(map(str, pairs_ram)) + "; library: " + ", ".join(map(str, lib_ram)))

# --- 3. What did not work ------------------------------------------------------------
# (change, recall %, false alarms of 192, why not kept). Baseline 92.2%, 0.
tried = [
    ("Match count 4 instead of 5", 92.5, 3, ""),
    ("Frequency span 64 bins", 92.5, 1, ""),
    ("Frequency span 80 bins", 91.9, 1, ""),
    ("Time span 25 hops", 90.0, 1, ""),
    ("Triplets per query anchor 8", 92.2, 1, "and a third more CPU"),
    ("Triplets per query anchor 6", 92.5, 0, "a third more CPU for 0.3 points"),
    ("Index: 3 triplets per anchor", 92.8, 0, "held-out 89.4%, answers 1.2 s later"),
    ("Search range 2", 91.7, 0, "13% less CPU: a close call"),
    ("Frequency span 96 bins", 91.9, 0, ""),
    ("Query time filter 8 or 9", 91.7, 0, ""),
    ("Forget candidates after 3 s", 91.4, 0, ""),
    ("Index keeps 35 per frame", 91.4, 0, "11% less flash"),
    ("Min. frequency distance 3", 90.8, 0, ""),
    ("Index keeps 30 per frame", 89.7, 0, "22% less flash"),
]
LW, X0, XW = 230, 242, 360
lo, hi = 89, 93.5
xv = lambda v: X0 + XW * (v - lo) / (hi - lo)
s = Svg(X0 + XW + 300, "Most ideas that found more clips also matched music that is not in the index",
        "Recall of each change tried on top of the final settings (orange line, 92.2%, no false alarms). "
        "A ring marks false alarms: clips of 4 unknown recordings that matched something.")
y = s.top + 22
s.text(xv(92.2), y - 8, "kept: 92.2%", size=12, fill=ACCENT, anchor="middle", weight=600)
first = y
for label, rec, fa, why in tried:
    s.line(X0, y + 9, X0 + XW, y + 9, stroke="#eeeeee")
    s.text(LW, y + 13, label, anchor="end")
    if fa:
        s.circle(xv(rec), y + 9, 7, "none", stroke=INK, tip=f"{label}: {rec}%, {fa} false alarms")
        s.circle(xv(rec), y + 9, 4, GREY)
        s.text(X0 + XW + 10, y + 13, f"{rec}%, {fa} false alarm{'s' if fa > 1 else ''}" + (f", {why}" if why else ""),
               size=12, fill=INK)
    else:
        s.circle(xv(rec), y + 9, 4, GREY, tip=f"{label}: {rec}%")
        s.text(X0 + XW + 10, y + 13, f"{rec}%" + (f", {why}" if why else ""), size=12, fill=INK2)
    y += 22
s.line(xv(92.2), first - 2, xv(92.2), y, stroke=ACCENT, width=1.5)
for v in (89, 90, 91, 92, 93):
    s.text(xv(v), y + 16, f"{v}%", size=11.5, fill=INK2, anchor="middle")
s.h = y + 22
s.save("3-what-did-not-work", "; ".join(f"{l}: {r}%, {f} false alarms {w}" for l, r, f, w in tried))

# --- 4. Index format ---------------------------------------------------------------------
fmt_rows = [
    ("Lossless (exact releases)", 2.85, 92.2, 0, False),
    ("Hops in steps of 2", 2.77, 92.2, 0, True),
    ("Hops in steps of 4", 2.69, 91.4, 0, False),
    ("Hops in steps of 8", 2.60, 89.7, 0, False),
    ("Drop 1 hash bit", 2.77, 92.2, 1, False),
    ("Drop 2 hash bits", 2.69, 92.5, 3, False),
    ("Drop 3 hash bits", 2.60, 92.2, 6, False),
    ("Drop 4 hash bits", 2.52, 92.2, 19, False),
]
LW, X0, FW, X1, AW = 200, 212, 230, 212 + 230 + 70, 190
X2 = X1 + AW + 50
s = Svg(X2 + 60, "Only one bit of the index was free: storing time in steps of two hops",
        "Flash for 12 hours of music and false alarms in 192 clips of unknown music, for each way of "
        "storing fewer bits. Orange is what the olaf-next pre-release uses.")
y = s.top + 22
s.text(X0, y - 8, "Flash (MB)", size=13, weight=600, fill=INK2)
s.text(X1, y - 8, "False alarms (of 192)", size=13, weight=600, fill=INK2)
s.text(X2, y - 8, "Recall", size=13, weight=600, fill=INK2)
first = y
for label, mb, rec, fa, kept in fmt_rows:
    col = ACCENT if kept else GREY
    s.text(LW, y + 14, label, anchor="end", weight=600 if kept else 400)
    w = FW * mb / 3.0
    s.rect(X0, y + 3, w, 15, col, f"{label}: {mb} MB, {rec}%")
    s.text(X0 + w + 6, y + 15, f"{mb:.2f}", size=12.5)
    w2 = AW * fa / 20
    s.rect(X1, y + 3, w2, 15, col, f"{label}: {fa} false alarms")
    s.text(X1 + w2 + 6, y + 15, f"{fa}", size=12.5, fill=INK if fa else INK2)
    s.text(X2, y + 15, f"{rec}%", size=12.5, fill=INK2)
    y += 23
s.line(X0, first, X0, y + 2)
s.line(X1, first, X1, y + 2)
s.h = y + 6
s.save("4-index-format", "; ".join(f"{l}: {m} MB, recall {r}%, {f} false alarms" for l, m, r, f, _ in fmt_rows))

# --- 5. Speed ------------------------------------------------------------------------------
kept = [
    ("Before (December 18)", 0.68),
    ("Remove work: no copies, early exits, cached lookups", 0.54),
    ("Same code compiled for AVX2, picked at run time", 0.50),
]
not_kept = [
    ("Build for newer CPUs only (x86-64-v3)", 0.93, "the binary no longer runs on older CPUs"),
    ("Profile-guided build (PGO)", 0.98, ""),
    ("PGO and newer CPUs only", 0.89, "not portable"),
    ("BOLT", 0.98, ""),
    ("Gabor with AVX2", 0.98, ""),
    ("Fused multiply-add", None, "changes the output bits"),
]
LW, X0, BW = 330, 342, 300
s = Svg(X0 + BW + 300, "Removing work made the engine faster than C; compiler tricks gave a few "
        "percent and cost portability",
        "Fingerprinting time on one core as a share of upstream C's (left), and what each extra trick "
        "measured against the kept build (the dashed line: no gain). Output byte for byte the same.")
y = s.top + 22
s.text(X0, y - 8, "Time as a share of C's", size=13, weight=600, fill=INK2)
first = y
for i, (label, r) in enumerate(kept):
    s.text(LW, y + 14, label, anchor="end")
    w = BW * r
    s.rect(X0, y + 3, w, 15, ACCENT if i else GREY, f"{label}: {r}x")
    s.text(X0 + w + 6, y + 15, f"{r:.2f}×", size=12.5)
    y += 23
s.line(X0, first, X0, y + 2)
y += 30
s.text(X0, y - 8, "Measured and not kept: time against the kept build", size=13, weight=600, fill=INK2)
first = y
for label, r, why in not_kept:
    s.text(LW, y + 14, label, anchor="end")
    if r is None:
        s.text(X0 + 6, y + 15, why, size=12.5, fill=INK2)
    else:
        w = BW * r
        s.rect(X0, y + 3, w, 15, GREY, f"{label}: {r}x")
        s.text(X0 + BW + 8, y + 15, f"{r:.2f}×" + (f", {why}" if why else ""), size=12.5, fill=INK2)
    y += 23
s.line(X0, first, X0, y + 2)
s.line(X0 + BW, first - 2, X0 + BW, y + 2, stroke=INK2, dash="3 3")
s.text(X0 + BW, y + 16, "1× = no gain", size=11.5, fill=INK2, anchor="middle")
s.h = y + 22
s.save("5-speed", "; ".join(f"{l}: {r}x" for l, r in kept) + "; not kept: " +
       "; ".join(f"{l}: {r}x {w}" for l, r, w in not_kept))
# --- 6. olaf-next: 24 hours on a 4 MB board ----------------------------------------
# (variant, flash MB, RAM KiB, recall seed 42, recall seed 7, kept)
day = [
    ("Lossless library index", 5.65, 237, 90.0, 88.1, False),
    ("Fewer fingerprints (20 per frame)", 2.98, 155, 82.5, 81.4, False),
    ("Drop hashes stored over 3 times", 2.99, 100, 83.1, 81.9, False),
    ("Also keep only noise-proof ones", 2.50, 95, 85.3, 79.7, False),
    ("Each hash once, match on 3 (compact)", 2.42, 70, 85.8, 83.9, True),
]
LW, X0, FW, X1, RW = 250, 262, 200, 262 + 200 + 70, 150
X2 = X1 + RW + 70
s = Svg(X2 + 170, "24 hours of music fit a 4 MB ESP32 best when the index keeps each hash once and matches on less evidence",
        "Index of 24 hours of music (olaf-next). Flash against what a 4 MB board leaves for the index "
        "(about 3.8 MB), matcher RAM against the 192 KiB heap, and recall on two sets of clips.")
y = s.top + 22
s.text(X0, y - 8, "Flash (MB)", size=13, weight=600, fill=INK2)
s.text(X1, y - 8, "RAM (KiB)", size=13, weight=600, fill=INK2)
s.text(X2, y - 8, "Recall (two clip sets)", size=13, weight=600, fill=INK2)
first = y
for label, mb, kib, r1, r2, kept in day:
    col = ACCENT if kept else GREY
    s.text(LW, y + 14, label, anchor="end", weight=600 if kept else 400)
    w = FW * mb / 6.0
    s.rect(X0, y + 3, w, 15, col, f"{label}: {mb} MB")
    s.text(X0 + w + 6, y + 15, f"{mb:.2f}", size=12.5)
    w = RW * kib / 250
    s.rect(X1, y + 3, w, 15, col, f"{label}: {kib} KiB")
    s.text(X1 + w + 6, y + 15, f"{kib}", size=12.5)
    s.text(X2, y + 15, f"{r1}% and {r2}%", size=12.5, fill=INK if kept else INK2)
    y += 26
for x, v, top_v, scale, lab in ((X0, 3.8, 6.0, FW, "4 MB board"), (X1, 192, 250, RW, "heap")):
    xx = x + scale * v / top_v
    s.line(xx, first - 2, xx, y, stroke=INK2, dash="4 3")
    s.text(xx, y + 14, lab, size=11.5, fill=INK2, anchor="middle")
s.line(X0, first, X0, y)
s.line(X1, first, X1, y)
s.h = y + 20
s.save("6-a-day-on-a-board", "; ".join(f"{l}: {m} MB, {k} KiB, recall {a}% and {b}%" for l, m, k, a, b, _ in day))

print("wrote", sorted(p.name for p in OUT.glob("*.svg")))
