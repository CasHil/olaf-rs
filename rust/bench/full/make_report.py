"""Charts and a write-up from rust/bench/full/full_bench.sh's results.

    python3 rust/bench/full/make_report.py rust/bench/results-full

Writes <results>/report/: one SVG per figure, README.md (the figures with
their numbers) and index.html (the same, as one self-contained page).

The figures follow a few rules: the title is the finding, one accent colour
(orange) always means the Rust port and grey always means the original,
labels sit on the marks instead of in a legend, and bars start at zero.
Times are medians of the hyperfine runs.
"""
import html
import json
import pathlib
import sys

RES = pathlib.Path(sys.argv[1])
OUT = RES / "report"
OUT.mkdir(exist_ok=True)

ACCENT = "#e8590c"  # Rust
ACCENT_SOFT = "#f6b48f"  # Rust, the variant that is not the default build
GREY = "#9a9a9a"  # C or Zig, the original
INK = "#1f1f1f"
INK2 = "#5f5f5f"
RULE = "#d9d9d9"
FONT = "system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif"

env = dict(l.split("=", 1) for l in (RES / "env.txt").read_text().splitlines() if "=" in l)


def load(name):
    p = RES / f"{name}.json"
    if not p.exists():
        p = RES / "core" / f"{name}.json"
    if not p.exists():
        return None
    return {r["name"]: r["summary"] for r in json.loads(p.read_text())["results"]}


def wall(name, who):
    d = load(name)
    return d[who]["time_wall_clock"]["median"] if d else None


def rss(name, who):
    d = load(name)
    return d[who]["memory_peak_resident"]["max"] if d else None


def esc(s):
    return html.escape(str(s), quote=True)


def times(x):
    return f"{x:.2f}×"


def ms(x):
    return f"{x * 1000:.0f} ms" if x < 1 else f"{x:.2f} s"


def wrap(s, width, size):
    """Greedy word wrap, assuming an average glyph is 0.55 em wide."""
    per_line = max(20, int(width / (size * 0.55)))
    lines, cur = [], ""
    for word in s.split():
        if cur and len(cur) + 1 + len(word) > per_line:
            lines.append(cur)
            cur = word
        else:
            cur = f"{cur} {word}".strip()
    return lines + [cur]


HALO = 'paint-order="stroke" stroke="#fff" stroke-width="4" stroke-linejoin="round"'


class Svg:
    def __init__(self, w, h, title, subtitle):
        self.w, self.h = w, h
        self.parts = []
        self.title, self.subtitle = title, subtitle
        y = 24
        for line in wrap(title, w, 19):
            self.text(0, y, line, size=19, weight=650)
            y += 25
        y -= 3
        for line in wrap(subtitle, w, 13.5):
            self.text(0, y, line, size=13.5, fill=INK2)
            y += 19
        self.top = y + 6

    def text(self, x, y, s, size=13, fill=INK, anchor="start", weight=400, extra=""):
        self.parts.append(
            f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{fill}" text-anchor="{anchor}" '
            f'font-weight="{weight}" {extra}>{esc(s)}</text>'
        )

    def rect(self, x, y, w, h, fill, tip):
        r = min(4, h / 2, max(w, 0) / 2)
        # Square at the baseline (left), rounded at the data end (right).
        if w <= 0:
            return
        d = (f"M{x:.1f},{y:.1f} h{w - r:.1f} a{r},{r} 0 0 1 {r},{r} v{h - 2 * r:.1f} "
             f"a{r},{r} 0 0 1 {-r},{r} h{-(w - r):.1f} z")
        self.parts.append(f'<path d="{d}" fill="{fill}"><title>{esc(tip)}</title></path>')

    def line(self, x1, y1, x2, y2, stroke=RULE, width=1, dash=""):
        da = f' stroke-dasharray="{dash}"' if dash else ""
        self.parts.append(f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" stroke="{stroke}" stroke-width="{width}"{da}/>')

    def raw(self, s):
        self.parts.append(s)

    def render(self, desc):
        return (
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="-8 -4 {self.w + 16} {self.h + 12}" '
            f'width="{self.w + 16}" height="{self.h + 12}" font-family="{FONT}" role="img" '
            f'aria-labelledby="t d"><title id="t">{esc(self.title)}</title><desc id="d">{esc(desc)}</desc>'
            f'<rect x="-8" y="-4" width="{self.w + 16}" height="{self.h + 12}" fill="#fff"/>'
            + "".join(self.parts) + "</svg>\n"
        )


figures = []  # (file, title, caption, svg, table rows)


def save(name, svg, caption, rows):
    desc = caption + " " + "; ".join(" ".join(map(str, r)) for r in rows)
    (OUT / f"{name}.svg").write_text(svg.render(desc))
    figures.append((name, svg.title, caption, rows))


# --- 1. like for like, one core ---------------------------------------------------
groups = [
    ("Fingerprinting engine: olaf_c vs olaf_rs, one core", [
        ("print", "Fingerprint 12 min of audio", "C", "Rust"),
        ("store", "Index 12 min of audio", "C", "Rust"),
        ("query-batch", "Query 16 excerpts", "C", "Rust"),
        ("query-single", "Query 1 excerpt", "C", "Rust"),
        ("stats", "Index statistics", "C", "Rust"),
    ]),
    ("Desktop CLI on Ogg files: upstream (Zig) vs Rust, one thread", [
        ("cli-olaf-store-t1", "Decode and index 16 tracks", "Zig", "Rust"),
        ("cli-olaf-query-t1", "Decode and query 16 excerpts", "Zig", "Rust"),
        ("cli-olaf-query-single", "Query 1 excerpt", "Zig", "Rust"),
        ("cli-olaf-stats", "Index statistics", "Zig", "Rust"),
    ]),
    ("Gabor presets (library drivers), one core", [
        ("gabor-gabor-pair-store", "gabor-pair: index", "C", "Rust"),
        ("gabor-gabor-triplet-store", "gabor-triplet: index", "C", "Rust"),
        ("gabor-robust-store", "robust: index", "C", "Rust"),
        ("gabor-robust-query", "robust: query 16 excerpts", "C", "Rust"),
    ]),
]
wasm = json.loads((RES / "wasm.json").read_text()) if (RES / "wasm.json").exists() else None


def median(xs):
    xs = sorted(xs)
    n = len(xs)
    return xs[n // 2] if n % 2 else (xs[n // 2 - 1] + xs[n // 2]) / 2


rows_by_group = []
for gname, items in groups:
    rows = []
    for key, label, base, port in items:
        b, p = wall(key, base), wall(key, port)
        if b and p:
            rows.append((label, p / b, b, p))
    if rows:
        rows_by_group.append((gname, rows))
if wasm:
    c, r = median(wasm["times"]["C"]), median(wasm["times"]["Rust"])
    rows_by_group.append(("Browser module olaf.wasm in node, fed like an AudioWorklet", [
        ("Match 12 min of audio live", r / c, c, r)]))

all_rows = [r for _, rows in rows_by_group for r in rows]
faster = sum(1 for r in all_rows if r[1] < 0.98)
slower = sum(1 for r in all_rows if r[1] > 1.02)
eng = dict((r[0], r) for r in rows_by_group[0][1])
fp = eng["Fingerprint 12 min of audio"][1]
cli1 = dict((r[0], r) for r in rows_by_group[1][1])["Decode and index 16 tracks"][1]
rest = [r[1] for _, rows in rows_by_group[2:] for r in rows]
title1 = (f"On one core, the Rust engine takes {fp:.2f}× C's time and the CLI {cli1:.2f}× upstream's; "
          + (f"Gabor and the browser module take up to {max(rest):.2f}×" if max(rest) > 1 else
             f"Gabor and the browser module take {min(rest):.2f}–{max(rest):.2f}×"))
sub1 = (f"Rust's time as a multiple of the original's, same machine, same inputs, same output. "
        f"Shorter is faster. Rust is faster in {faster} of {len(all_rows)} workloads, slower in {slower}.")
LW, X0, BW = 250, 262, 430
scale_max = max(1.3, max(r[1] for r in all_rows) * 1.08)
row_h, gap_h = 26, 34
s = Svg(X0 + BW + 150, 0, title1, sub1)
y = s.top - 6
first = y + gap_h
for gname, rows in rows_by_group:
    y += gap_h
    s.text(0, y - 10, gname, size=13, weight=600, fill=INK2, extra=HALO)
    for label, ratio, b, p in rows:
        s.text(LW, y + 17, label, anchor="end")
        w = BW * ratio / scale_max
        s.rect(X0, y + 4, w, row_h - 9, ACCENT, f"{label}: original {ms(b)}, Rust {ms(p)}")
        verdict = f"{1 - ratio:.0%} less time" if ratio < 0.98 else (f"{ratio - 1:.0%} more time" if ratio > 1.02 else "same")
        s.text(X0 + w + 6, y + 17, f"{times(ratio)}  ({verdict})", size=12.5, fill=INK, extra=HALO)
        y += row_h
one = X0 + BW / scale_max
s.parts.insert(0, f'<line x1="{one:.1f}" y1="{first:.1f}" x2="{one:.1f}" y2="{y + 4:.1f}" stroke="{INK2}" stroke-width="1.2" stroke-dasharray="3 3"/>')
s.text(one, y + 20, "1× = the original's time", size=12, fill=INK2, anchor="middle")
s.line(X0, first, X0, y + 4, stroke=INK, width=1)
s.h = y + 26
save("1-like-for-like", s,
     "Each bar is Rust's median wall time divided by the original's (olaf_c, the Zig CLI, or the C olaf.wasm). "
     "Both programs printed the same results before timing.",
     [(r[0], f"original {ms(r[2])}", f"Rust {ms(r[3])}", times(r[1])) for r in all_rows])

# --- 2. all cores ----------------------------------------------------------------
pairs = [
    ("Index 12 min of audio (engine)", [("C, 1 core", wall("store", "C"), GREY),
                                        ("Rust, 1 thread", wall("store", "Rust"), ACCENT_SOFT),
                                        ("Rust, 4 threads", wall("store-parallel", "Rust"), ACCENT)]),
    ("Query 16 excerpts (engine)", [("C, 1 core", wall("query-batch", "C"), GREY),
                                    ("Rust, 1 thread", wall("query-batch", "Rust"), ACCENT_SOFT),
                                    ("Rust, 4 threads", wall("query-batch-parallel", "Rust"), ACCENT)]),
    ("Decode and index 16 Ogg tracks (CLI)", [("Zig, 4 threads", wall("cli-olaf-store-t4", "Zig"), GREY),
                                              ("Rust, 4 threads", wall("cli-olaf-store-t4", "Rust"), ACCENT)]),
    ("Decode and query 16 excerpts (CLI)", [("Zig, 4 threads", wall("cli-olaf-query-t4", "Zig"), GREY),
                                            ("Rust, 4 threads", wall("cli-olaf-query-t4", "Rust"), ACCENT)]),
]
pairs = [(n, [b for b in bars if b[1]]) for n, bars in pairs if all(b[1] for b in bars)]
if pairs:
    st = pairs[0][1]
    title2 = f"With all {env.get('cores', 4)} cores, Rust indexes the corpus {st[0][1] / st[2][1]:.1f}× faster than C"
    sub2 = "olaf_c has no threads; the Rust engine spreads files over cores by default. Upstream's Zig CLI has threads too."
    s = Svg(X0 + BW + 110, 0, title2, sub2)
    y = s.top - 6
    first = y + 30
    tmax = max(b[1] for _, bars in pairs for b in bars)
    for name, bars in pairs:
        y += 30
        s.text(0, y - 8, name, size=13, weight=600, fill=INK2)
        for label, t, col in bars:
            s.text(LW, y + 15, label, anchor="end")
            w = BW * t / tmax
            s.rect(X0, y + 3, w, 17, col, f"{name}, {label}: {ms(t)}")
            s.text(X0 + w + 6, y + 15, ms(t), size=12.5)
            y += 23
    s.line(X0, first, X0, y + 4, stroke=INK, width=1)
    s.h = y + 10
    save("2-all-cores", s, "Median wall time, shorter is faster. Same results with any thread count.",
         [(n, *(f"{l} {ms(t)}" for l, t, _ in bars)) for n, bars in pairs])

# --- 3. scaling ---------------------------------------------------------------------
scal = RES / "scaling.tsv"
if scal.exists():
    pts = [tuple(map(int, l.split("\t"))) for l in scal.read_text().split("\n") if l.strip()]
    hours = [sec / 3600 for _, sec in pts]
    series = {
        "C": ([wall(f"scaling-store-x{c}", "C") for c, _ in pts], GREY),
        "Rust, 1 thread": ([wall(f"scaling-store-x{c}", "Rust 1 thread") for c, _ in pts], ACCENT_SOFT),
        "Rust, 4 threads": ([wall(f"scaling-store-x{c}", "Rust") for c, _ in pts], ACCENT),
    }
    qseries = {
        "C": ([wall(f"scaling-query-x{c}", "C") for c, _ in pts], GREY),
        "Rust, 1 thread": ([wall(f"scaling-query-x{c}", "Rust 1 thread") for c, _ in pts], ACCENT_SOFT),
        "Rust, 4 threads": ([wall(f"scaling-query-x{c}", "Rust") for c, _ in pts], ACCENT),
    }
    lastc, last1, last4 = (series[k][0][-1] for k in series)
    title3 = (f"From 12 minutes to {hours[-1]:.0f} hours of audio the lead holds: at {hours[-1]:.0f} hours Rust indexes in "
              f"{ms(last1)} on one core and {ms(last4)} on four, C in {ms(lastc)}")
    sub3 = ("Time to build a fresh index (left) and to query 16 excerpts against it (right) as the collection grows. "
            "Query time doesn't grow with the index.")
    PW, PH = 240, 220
    P2 = 52 + PW + 165
    s = Svg(P2 + PW + 145, 0, title3, sub3)

    def panel(ox, data, label):
        top = s.top + 26
        ymax = max(v for vals, _ in data.values() for v in vals) * 1.1
        xmax = hours[-1] * 1.02
        X = lambda hh: ox + PW * hh / xmax
        Y = lambda v: top + PH - PH * v / ymax
        s.text(ox, top - 14, label, size=13, weight=600, fill=INK2)
        for frac in (0, 0.5, 1):
            v = ymax / 1.1 * frac
            s.line(ox, Y(v), ox + PW, Y(v), stroke=RULE)
            s.text(ox - 6, Y(v) + 4, ms(v) if v else "0", size=11.5, fill=INK2, anchor="end")
        for hh in hours:
            s.text(X(hh), top + PH + 16, f"{hh:.1f} h" if hh >= 1 else f"{hh * 60:.0f} min", size=11.5, fill=INK2, anchor="middle")
        ends = []
        for name, (vals, col) in data.items():
            d = " ".join(f"{'M' if i == 0 else 'L'}{X(hh):.1f},{Y(v):.1f}" for i, (hh, v) in enumerate(zip(hours, vals)))
            s.raw(f'<path d="{d}" fill="none" stroke="{col}" stroke-width="2.2"/>')
            for hh, v in zip(hours, vals):
                s.raw(f'<circle cx="{X(hh):.1f}" cy="{Y(v):.1f}" r="4" fill="{col}" stroke="#fff" stroke-width="2">'
                      f'<title>{esc(name)}, {hh:.1f} h: {ms(v)}</title></circle>')
            ends.append([Y(vals[-1]) + 4, name, vals[-1]])
        ends.sort()
        for i in range(1, len(ends)):  # keep end labels apart
            ends[i][0] = max(ends[i][0], ends[i - 1][0] + 15)
        for yy, name, v in ends:
            s.text(ox + PW + 8, yy, f"{name}: {ms(v)}", size=12)

    panel(52, series, "Build the index")
    panel(P2, qseries, "Query 16 excerpts against it")
    s.h = s.top + 26 + PH + 26
    save("3-scaling", s,
         f"The collection is the corpus plus resampled copies (tempo and pitch shifted a few percent, so each copy "
         f"fingerprints as a new recording), up to {hours[-1]:.1f} hours. Both programs built identical indexes.",
         [(f"{hh:.2f} h", *(f"{n} store {ms(series[n][0][i])}" for n in series),
           *(f"{n} query {ms(qseries[n][0][i])}" for n in qseries)) for i, hh in enumerate(hours)])

# --- 4. where Rust is slower, and why ------------------------------------------------
explain = []
z, g, c = wall("cli-gcc-store-t1", "Zig"), wall("cli-gcc-store-t1", "Rust (gcc)"), wall("cli-gcc-store-t1", "Rust")
if z and g and c:
    explain.append(("Desktop CLI: decode and index 16 Ogg tracks, 1 thread", [
        ("Zig (FFmpeg built by Zig's clang)", z, GREY),
        ("Rust, FFmpeg built by gcc", g, ACCENT_SOFT),
        ("Rust, FFmpeg built by Zig's clang", c, ACCENT)]))
before = json.loads((RES / "wasm-before.json").read_text()) if (RES / "wasm-before.json").exists() else None
if wasm and before:
    explain.append(("Browser module: match 12 min of audio in node", [
        ("C olaf.wasm", median(wasm["times"]["C"]), GREY),
        ("Rust, before the fix", median(before["times"]["Rust"]), ACCENT_SOFT),
        ("Rust, after the fix", median(wasm["times"]["Rust"]), ACCENT)]))
if explain:
    title4 = "The two big gaps were not Rust: a C compiler and a missing SIMD unit"
    sub4 = ("The CLI decodes audio with the same FFmpeg C code, which gcc compiles slower than Zig's clang; the build "
            "now uses Zig like upstream. The browser module ran a max filter made for SIMD without SIMD; it now uses "
            "C's single pass, and is built for speed (opt-level 3), which with LTO also made it smaller.")
    s = Svg(X0 + BW + 110, 0, title4, sub4)
    y = s.top - 6
    for name, bars in explain:
        y += 30
        s.text(0, y - 8, name, size=13, weight=600, fill=INK2)
        tmax = max(t for _, t, _ in bars)
        for label, t, col in bars:
            s.text(LW, y + 15, label, anchor="end")
            w = BW * t / tmax
            s.rect(X0, y + 3, w, 17, col, f"{label}: {ms(t)}")
            s.text(X0 + w + 6, y + 15, f"{ms(t)}  ({times(t / bars[0][1])})", size=12.5)
            y += 23
        s.line(X0, y - 23 * len(bars) - 2, X0, y + 2, stroke=INK, width=1)
    s.h = y + 10
    save("4-slow-spots", s, "Median wall time; the multiple is against the original (first bar). Outputs identical in every build.",
         [(n, *(f"{l} {ms(t)}" for l, t, _ in bars)) for n, bars in explain])

# --- 5. the price -----------------------------------------------------------------------
kib = lambda k: int(env[k]) / 1024
sizes = [
    ("Engine CLI (olaf_c / olaf_rs)", kib("olaf_c_stripped_bytes"), kib("olaf_rs_stripped_bytes")),
    ("Desktop CLI with FFmpeg (olaf)", kib("cli_zig_stripped_bytes"), kib("cli_rust_stripped_bytes")),
]
if "wasm_c_bytes" in env:
    sizes.append(("Browser module (olaf.wasm)", kib("wasm_c_bytes"), kib("wasm_rust_bytes")))
mem = [
    ("Index 12 min (engine)", rss("store", "C"), rss("store", "Rust")),
    ("Index 16 Ogg tracks (CLI)", rss("cli-olaf-store-t1", "Zig"), rss("cli-olaf-store-t1", "Rust")),
]
mem = [(n, a / 2**20, b / 2**20) for n, a, b in mem if a and b]
eng_ratio = sizes[0][2] / sizes[0][1]
wasm_ratio = sizes[2][2] / sizes[2][1] if len(sizes) > 2 else eng_ratio
title5 = (f"The price is size in the small builds ({eng_ratio:.1f}× the engine binary, {wasm_ratio:.1f}× the browser "
          f"module); memory is the same")
sub5 = "Stripped binary size and peak memory. Grey is the original, orange the Rust port."
s = Svg(LW + 150 + 330, 0, title5, sub5)


def pairs_panel(ox, items, unit, head):
    yy = s.top + 20
    s.text(ox, yy - 14, head, size=13, weight=600, fill=INK2)
    vmax = max(max(a, b) for _, a, b in items)
    for name, a, b in items:
        s.text(ox, yy + 4, name, size=12.5)
        for lab, v, col in (("original", a, GREY), ("Rust", b, ACCENT)):
            yy += 18
            w = 200 * v / vmax
            s.rect(ox, yy - 7, w, 14, col, f"{name}, {lab}: {v:,.0f} {unit}" if v >= 10 else f"{name}, {lab}: {v:.1f} {unit}")
            s.text(ox + w + 6, yy + 4, (f"{v:,.0f} {unit}" if v >= 10 else f"{v:.1f} {unit}") + ("" if lab == "original" else f"  ({b / a:.2f}×)"), size=12)
        yy += 26
    return yy


y1 = pairs_panel(0, sizes, "KiB", "Binary size")
y2 = pairs_panel(LW + 150, mem, "MiB", "Peak memory")
s.h = max(y1, y2)
save("5-price", s, "Sizes after strip; the CLI sizes include the same statically linked FFmpeg. Memory is hyperfine's peak resident set.",
     [(n, f"original {a:,.0f} KiB", f"Rust {b:,.0f} KiB") for n, a, b in sizes] +
     [(n, f"original {a:.1f} MiB", f"Rust {b:.1f} MiB") for n, a, b in mem])

# --- write-up --------------------------------------------------------------------------------
eng4 = wall("store", "C") / wall("store-parallel", "Rust")
cli_t1 = wall("cli-olaf-store-t1", "Rust") / wall("cli-olaf-store-t1", "Zig")
cli_t4 = wall("cli-olaf-store-t4", "Zig") / wall("cli-olaf-store-t4", "Rust")
gabor_x = [r[1] for g, rows in rows_by_group if g.startswith("Gabor") for r in rows]
gabor_lo, gabor_hi = min(gabor_x), max(gabor_x)
wasm_x = median(wasm["times"]["Rust"]) / median(wasm["times"]["C"]) if wasm else None
intro = [
    "Olaf in Rust against the original",
    f"The Rust port of Olaf gives the same answers as upstream's C and Zig, byte for byte. Its fingerprinting engine "
    f"needs {1 - fp:.0%} less time than C on one core and indexes {eng4:.1f}× faster on four. The desktop CLI, "
    f"which spends most of its time in FFmpeg, takes {cli_t1:.2f}× upstream's time on one thread and indexes "
    f"{cli_t4:.1f}× faster on four. "
    + (f"The Gabor presets take {gabor_lo:.2f}–{gabor_hi:.2f}× C's time and the browser module {wasm_x:.2f}×."
       if wasm_x else f"The Gabor presets take {gabor_lo:.2f}–{gabor_hi:.2f}× C's time."),
    "Before every timing, both programs ran on the same input and their output was compared: query results, index "
    "statistics, fingerprints and every browser match. No run differed, so every number below compares two programs "
    "that do exactly the same work. C is built the way upstream builds it (gcc -O2). Built with clang -O3 and "
    "link-time optimization it is faster: rust/bench/results-tuned-c/ compares Rust with that build.",
]
outro = [
    "What to do next",
    "The bigger small binaries are the open cost of the port. The fixes in figure 4 and the later speed work "
    "(rust/CHANGELOG.md) came from this benchmark, so run it again after changes that touch speed.",
]
secs = int(env["corpus_seconds"])
setup = (f"{env['cpu']}, {env['cores']} cores. {env['cc']}; {env['rustc']}; zig {env['zig']}; node {env['node']}. "
         f"Corpus: {env['corpus_tracks']} tracks, {secs // 60} min {secs % 60} s (librosa/data examples). "
         f"Commit {env['commit']}, {env['date']}.")
md = [f"# {intro[0]}", "", intro[1], "", intro[2], "",
      "Made by `rust/bench/full/full_bench.sh`; regenerate the figures with `make_report.py`.", "",
      setup, ""]
for name, title, caption, rows in figures:
    md += [f"## {title}", "", f"![{title}]({name}.svg)", "", caption, "",
           "<details><summary>Numbers</summary>", "", *[f"- {' · '.join(map(str, r))}" for r in rows], "", "</details>", ""]
md += [f"## {outro[0]}", "", outro[1], ""]
(OUT / "README.md").write_text("\n".join(md))

page = ["<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">",
        "<title>Olaf in Rust: the full benchmark</title>",
        "<meta name=\"claude:search\" content=\"A benchmark report comparing the Rust port of the Olaf audio fingerprinter "
        "with the original C and Zig programs. Five annotated bar and line charts show run times, scaling to hours of "
        "audio, two slow spots and their causes, binary size and memory. A static data story.\">",
        "<style>",
        f"body{{font-family:{FONT};color:{INK};max-width:880px;margin:2rem auto;padding:0 1rem;line-height:1.5;background:#fff}}",
        "figure{margin:2.2rem 0}figure svg{max-width:100%;height:auto}figcaption{color:#5f5f5f;font-size:.92rem}",
        "details{font-size:.9rem;color:#3f3f3f}.setup{color:#5f5f5f;font-size:.9rem}</style></head><body>",
        "<!--INTRO-->"]
for name, title, caption, rows in figures:
    page += ["<figure>", (OUT / f"{name}.svg").read_text(), f"<figcaption>{esc(caption)}</figcaption>",
             "<details><summary>Numbers</summary><ul>", *[f"<li>{esc(' · '.join(map(str, r)))}</li>" for r in rows],
             "</ul></details></figure>"]
page += [f"<p class=\"setup\">{esc(setup)}</p>", "<!--OUTRO--></body></html>"]
page = "\n".join(page).replace("<!--INTRO-->", f"<h1>{esc(intro[0])}</h1><p>{esc(intro[1])}</p><p>{esc(intro[2])}</p>")
page = page.replace("<!--OUTRO-->", f"<h2>{esc(outro[0])}</h2><p>{esc(outro[1])}</p>")
(OUT / "index.html").write_text(page)
print(f"wrote {len(figures)} figures to {OUT}")
