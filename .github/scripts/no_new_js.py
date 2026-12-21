#!/usr/bin/env python3
"""Block new JavaScript files: write TypeScript instead.

Copy of tooling/global-rules/no_new_js.py in CasHil/home: change it there first.

Standalone (stdlib only), so every repo and machine can run the same file.

  no_new_js.py [--exception TEXT]   Claude Code PreToolUse hook: reads the tool call
                                    on stdin, blocks a Write or shell command that
                                    creates a .js/.mjs/.cjs/.jsx file (exit 2)
  no_new_js.py --staged             pre-commit: fail on JS files added in the index
  no_new_js.py <base> [<head>]      CI: fail on JS files added since <base>

Existing JS files stay allowed: only new ones (added, or renamed to JS) fail.
A file that really can't be TypeScript goes in `.allow-js` at the repo root:
one glob per line, with a `# reason` comment above it. A repo with its own
exception list passes `--exception "<what to do there>"` to the hook instead.
"""
import fnmatch
import json
import os
import re
import shlex
import subprocess
import sys
from pathlib import Path

JS = re.compile(r"\.(c|m)?jsx?$", re.I)
TS_FOR = {".js": ".ts", ".mjs": ".ts", ".cjs": ".cts", ".jsx": ".tsx"}
ALLOW_FILE = ".allow-js"


def ts_name(path: str) -> str:
    stem, ext = os.path.splitext(path)
    return stem + TS_FOR.get(ext.lower(), ".ts")


ALLOW_HINT = (f"add the path to\n  {ALLOW_FILE} at the repo root with a `# reason` line above it, "
              "in its own commit.")


def guidance(paths: list[str], exception: str = ALLOW_HINT) -> str:
    lines = ["New JavaScript files are blocked. Write TypeScript instead:"]
    lines += [f"  {p}  ->  {ts_name(p)}" for p in paths]
    lines += [
        "",
        "- Scripts: Node 22.18+ runs .ts directly (type stripping), so no build step:",
        "  `node script.ts`. Use `import type` for types and avoid enums and",
        "  parameter properties (erasable syntax only).",
        "- Config: most tools read a TypeScript config (vite.config.ts,",
        "  eslint.config.ts, vitest.config.ts, playwright.config.ts).",
        "- Browser code: write .ts and let the bundler or build step emit the JS.",
        f"- Only when the tool's docs say it can't load TypeScript: {exception}",
    ]
    return "\n".join(lines)


def repo_root(start: Path) -> Path | None:
    for d in [start, *start.parents]:
        if (d / ".git").exists():
            return d
    return None


def allowed_globs(root: Path | None) -> list[str]:
    if not root or not (root / ALLOW_FILE).is_file():
        return []
    lines = (root / ALLOW_FILE).read_text().splitlines()
    return [l.strip() for l in lines if l.strip() and not l.lstrip().startswith("#")]


def blocked(paths: list[str], root: Path | None) -> list[str]:
    globs = allowed_globs(root)
    out = []
    for p in paths:
        if not JS.search(p):
            continue
        rel = p
        if root and os.path.isabs(p):
            try:
                rel = str(Path(p).resolve().relative_to(root.resolve()))
            except ValueError:
                rel = p
        if not any(fnmatch.fnmatch(rel, g) for g in globs):
            out.append(p)
    return out


# Shell commands that create a file: `> f`, `>> f`, `tee f`, `touch f`, and the
# last argument of cp/mv/install. Good enough for agents; CI catches the rest.
REDIRECT = re.compile(r">>?\s*(['\"]?)([^\s'\"<>|;&()]+)\1")


def shell_targets(command: str) -> list[str]:
    targets = [m.group(2) for m in REDIRECT.finditer(command)]
    for part in re.split(r"&&|\|\||[;|\n]", command):
        try:
            words = shlex.split(part)
        except ValueError:
            words = part.split()
        while words and "=" in words[0] and not words[0].startswith("-"):
            words = words[1:]
        if words[:1] == ["git"] and words[1:2] == ["mv"]:
            words = words[1:]
        if not words:
            continue
        args = [w for w in words[1:] if not w.startswith("-")]
        if words[0] in ("tee", "touch"):
            targets += args
        elif words[0] in ("cp", "mv", "install") and len(args) >= 2:
            targets.append(args[-1])
    return targets


def hook(exception: str = ALLOW_HINT) -> int:
    try:
        call = json.load(sys.stdin)
    except json.JSONDecodeError:
        return 0
    tool = call.get("tool_name", "")
    args = call.get("tool_input") or {}
    cwd = Path(call.get("cwd") or os.getcwd())
    if tool == "Write":
        candidates = [args.get("file_path", "")]
    elif tool == "Bash":
        candidates = shell_targets(args.get("command", ""))
    else:
        return 0
    new = [p for p in candidates if p and JS.search(p) and not (cwd / p).exists()]
    hits = blocked(new, repo_root(cwd))
    if hits:
        print(guidance(hits, exception), file=sys.stderr)
        return 2
    return 0


def git_added(diff_args: list[str]) -> list[str]:
    out = subprocess.run(
        ["git", "diff", "--name-status", "-M", "--diff-filter=AR", *diff_args],
        capture_output=True, text=True, check=True,
    ).stdout
    paths = []
    for line in out.splitlines():
        cols = line.split("\t")
        # Renames list old and new path: a .js file renamed to .js isn't new JS.
        if cols[0].startswith("R") and JS.search(cols[1]):
            continue
        paths.append(cols[-1])
    return paths


def check(diff_args: list[str]) -> int:
    root = repo_root(Path.cwd())
    hits = blocked(git_added(diff_args), root)
    if hits:
        print(guidance(hits), file=sys.stderr)
        return 1
    print("No new JavaScript files.")
    return 0


def main() -> int:
    argv = sys.argv[1:]
    if not argv:
        return hook()
    if argv[0] == "--exception" and len(argv) == 2:
        return hook(argv[1])
    if argv == ["--staged"]:
        return check(["--cached"])
    base, head = argv[0], (argv[1] if len(argv) > 1 else "HEAD")
    return check([f"{base}...{head}"])


if __name__ == "__main__":
    sys.exit(main())
