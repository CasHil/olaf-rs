#!/usr/bin/env python3
"""Fail when a PR credits the tool that made it instead of describing the change.

Checks every commit in the PR (author and message) and the PR description for
Claude attribution: a Claude/Anthropic author, Co-Authored-By: Claude,
Claude-Session, the "Generated with [Claude Code](…)" footer or a claude.ai session link.
The hidden `claude-projects-attribution` HTML comment is allowed: it doesn't render.

Usage: check_attribution.py --body-only            (only the PR description)
       check_attribution.py <base-ref> [<head-ref>]
The PR description is read from $GITHUB_EVENT_PATH when that's a pull_request event.

Claude's cloud sessions can't post a PR description without their footer, so
with GH_TOKEN set (pull-requests: write) the check first removes that footer
and the "Requested by ... project thread" line from the description itself,
then checks what's left.
"""
import json
import os
import re
import subprocess
import sys
import urllib.request

# Trailers only at the start of a line, the footer only as its link, so a PR
# that merely talks about these patterns (like the one adding this check) passes.
TOOL = re.compile(
    r"^\s*Co-Authored-By:.*(Claude|anthropic\.com)"
    r"|^\s*Claude-Session:"
    r"|Generated (with|by) \[Claude Code\]\("
    r"|https?://(www\.)?claude\.ai/code/(session|project)",
    re.I,
)
HIDDEN = re.compile(r"<!--\s*claude-projects-attribution:.*?-->", re.S)
# What cloud sessions add on their own: the footer (with the rule above it) and
# the project-thread line.
ADDED = [
    re.compile(r"\n*(---\s*\n)?\s*(🤖 )?_?Generated (with|by) \[Claude Code\]\([^)]*\)_?\s*(\n\s*https://claude\.ai/code/\S*\s*)?$"),
    re.compile(r"^_Requested by .*\[project thread\]\(https://claude\.ai/[^)]*\)_\s*\n", re.M),
]


def strip_added(body):
    for pattern in ADDED:
        body = pattern.sub("", body)
    return body.rstrip() + "\n"


def update_body(pr, body):
    token = os.environ.get("GH_TOKEN")
    if not token:
        return False
    req = urllib.request.Request(
        pr["url"], method="PATCH", data=json.dumps({"body": body}).encode(),
        headers={"Authorization": f"Bearer {token}", "Accept": "application/vnd.github+json"},
    )
    try:
        urllib.request.urlopen(req, timeout=20)
        return True
    except Exception as e:  # fork PRs get a read-only token
        print(f"Could not clean the PR description: {e}")
        return False


def problems_in(text):
    text = HIDDEN.sub("", text)
    return [line.strip() for line in text.splitlines() if TOOL.search(line)]


def main():
    if "--body-only" in sys.argv:
        return check_body([])
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    base, head = sys.argv[1], (sys.argv[2] if len(sys.argv) > 2 else "HEAD")
    log = subprocess.run(
        ["git", "log", "--format=%H%x1f%an <%ae>%x1f%B%x1e", f"{base}..{head}"],
        capture_output=True, text=True, check=True,
    ).stdout
    found = []
    for entry in filter(None, (e.strip() for e in log.split("\x1e"))):
        sha, author, body = entry.split("\x1f", 2)
        if re.search(r"anthropic\.com|^Claude\b", author, re.I):
            found.append(f"commit {sha[:7]}: author {author}")
        found += [f"commit {sha[:7]}: {p}" for p in problems_in(body)]

    return check_body(found)


def check_body(found):
    event = os.environ.get("GITHUB_EVENT_PATH")
    if event and os.path.exists(event):
        pr = json.load(open(event)).get("pull_request") or {}
        body = pr.get("body") or ""
        cleaned = strip_added(body)
        if cleaned.strip() != body.strip() and update_body(pr, cleaned):
            print("Removed the tool footer from the PR description.")
            body = cleaned
        found += [f"PR description: {p}" for p in problems_in(body)]

    if found:
        print("Tool attribution found. Describe the change, not the tool:")
        print("\n".join(f"  {f}" for f in found))
        print("Fix: commit as Casper, with")
        print('  git config user.name "Casper Hildebrand"')
        print("  git config user.email 42659828+CasHil@users.noreply.github.com")
        print("then amend or reword the commits (git commit --amend --reset-author), and edit the PR description.")
        return 1
    print("No tool attribution.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
