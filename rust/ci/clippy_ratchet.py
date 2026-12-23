#!/usr/bin/env python3
"""Ratchet for clippy::pedantic and deep nesting in rust/olaf.

Counts findings per file and lint and compares them with
rust/ci/clippy-baseline.json. A count may never go up. When one goes down the
check also fails until the baseline is lowered, so the ratchet only tightens.

    python3 rust/ci/clippy_ratchet.py            # check
    python3 rust/ci/clippy_ratchet.py --update   # after fixing findings: lower the baseline

Never raise the baseline to get green: fix the finding the message names.
"""
import json
import os
import subprocess
import sys
from collections import Counter
from pathlib import Path

RUST = Path(__file__).resolve().parent.parent
CRATE = RUST / "olaf"
BASELINE = RUST / "ci" / "clippy-baseline.json"


def findings() -> tuple[Counter, list[tuple[str, str]]]:
    out = subprocess.run(
        ["cargo", "clippy", "--all-targets", "--message-format=json", "--quiet",
         "--", "-W", "clippy::pedantic", "-W", "clippy::excessive_nesting"],
        cwd=CRATE, env={**os.environ, "CLIPPY_CONF_DIR": str(RUST / "ci")}, capture_output=True, text=True, check=False,
    )
    counts: Counter = Counter()
    seen: set[tuple] = set()
    rendered: list[tuple[str, str]] = []
    for line in out.stdout.splitlines():
        msg = json.loads(line)
        if msg.get("reason") != "compiler-message":
            continue
        m = msg["message"]
        code = (m.get("code") or {}).get("code") or ""
        if not code.startswith("clippy::") or not m.get("spans"):
            continue
        span = next((s for s in m["spans"] if s["is_primary"]), m["spans"][0])
        where = (span["file_name"], span["line_start"], span["column_start"], code)
        if where in seen:  # the lib, bin and test targets report shared code once each
            continue
        seen.add(where)
        key = f"{span['file_name']} {code}"
        counts[key] += 1
        rendered.append((key, m.get("rendered") or ""))
    if out.returncode != 0 and not counts:
        sys.exit(out.stderr)
    return counts, rendered


def main() -> int:
    counts, rendered = findings()
    if "--update" in sys.argv:
        old = json.loads(BASELINE.read_text()) if BASELINE.exists() else {}
        raised = [k for k, v in counts.items() if v > old.get(k, 0)]
        if old and raised:
            print("Refusing to raise the baseline for:", *raised, sep="\n  ")
            return 1
        BASELINE.write_text(json.dumps(dict(sorted(counts.items())), indent=1) + "\n")
        print(f"Baseline: {sum(counts.values())} findings")
        return 0
    base = json.loads(BASELINE.read_text())
    keys = sorted(set(base) | set(counts))
    up = [(k, base.get(k, 0), counts[k]) for k in keys if counts[k] > base.get(k, 0)]
    down = [(k, base.get(k, 0), counts[k]) for k in keys if counts[k] < base.get(k, 0)]
    for k, was, now in up:
        print(f"NEW  {k}: {was} -> {now}")
    if up:
        new = {k for k, _, _ in up}
        for key, text in rendered:
            if key in new:
                print(text)
        print("Fix these findings. Raising rust/ci/clippy-baseline.json is not allowed.")
        return 1
    if down:
        for k, was, now in down:
            print(f"DOWN {k}: {was} -> {now}")
        print("Findings went down. Run `python3 rust/ci/clippy_ratchet.py --update` and commit the baseline.")
        return 1
    print(f"clippy ratchet: {sum(counts.values())} findings, none new")
    return 0


if __name__ == "__main__":
    sys.exit(main())
