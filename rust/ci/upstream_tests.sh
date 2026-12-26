#!/bin/bash
# Runs upstream's own Zig test suite (`zig build test`) with its functional
# tests pointed at the Rust CLI instead of the Zig one. Those tests drive
# the `olaf` binary end to end (store, query, has, stats, cache, dedup,
# rest serve and serve-lb, the web UI, paths, threads, errors) over the
# Panako test dataset, which they download into dataset/ on first use.
#
#   rust/ci/upstream_tests.sh <rust olaf binary> [dataset folder]
#
# Works on a scratch copy of the committed tree, so upstream's files stay
# untouched. Needs zig 0.17.1, the FFmpeg submodule, and node and ffmpeg on
# PATH (the browser and live UI tests).
set -euo pipefail
root=$(git rev-parse --show-toplevel)
bin=$(realpath "$1")
if [ -n "${OLAF_UPSTREAM_WORK:-}" ]; then
	work=$OLAF_UPSTREAM_WORK
	rm -rf "$work"
	mkdir -p "$work"
else
	work=$(mktemp -d)
fi
trap 'if [ -n "${dataset:-}" ] && [ -d "$work/dataset" ]; then cp -a "$work/dataset/." "$dataset/"; fi; rm -rf "$work"' EXIT
git -C "$root" archive HEAD | tar -x -C "$work"
cp -r "$root/targets/cli/vendored/ffmpeg/upstream/." "$work/targets/cli/vendored/ffmpeg/upstream/"
# The tests compare printed paths with dataset/ inside the tree, so the
# dataset is copied in (not linked) and copied back for the next run.
dataset=${2:-}
if [ -n "$dataset" ]; then
	mkdir -p "$dataset" "$work/dataset"
	cp -a "$dataset/." "$work/dataset/"
fi
compiled=${OLAF_UPSTREAM_COMPILED:-}
if [ -n "$compiled" ] && [ -x "$compiled/functional-tests" ]; then
	echo "Upstream's files are unchanged: only the functional tests run, against $bin"
	mkdir "$work/zig-out"
	cp "$compiled/olaf.wasm" "$work/zig-out/"
	cd "$work"
	"$compiled/functional-tests"
	exit
fi
python3 - "$work" "$bin" <<'PY'
import sys
work, cli = sys.argv[1:]
path = f"{work}/build.zig"
s = open(path).read()
def replace(old, new):
    global s
    assert s.count(old) == 1, "build.zig changed: update rust/ci/upstream_tests.sh"
    s = s.replace(old, new)
replace('test_options.addOptionPathUntracked("cli", .{ .relative = .{ .base = .install_bin, .sub_path = "olaf" } });',
        'test_options.addOptionPathUntracked("cli", .{ .cwd_relative = "%s" });' % cli)
replace('test_options.addOptionPath("wasm", web.getEmittedBin());',
        'test_options.addOptionPathUntracked("wasm", .{ .cwd_relative = "%s/zig-out/olaf.wasm" });\n'
        '        const installed_wasm = b.addInstallFile(web.getEmittedBin(), "olaf.wasm");' % work)
replace("const portable = b.addRunArtifact(tests);",
        "run_tests.step.dependOn(&installed_wasm.step);\n"
        '                test_step.dependOn(&b.addInstallArtifact(tests, .{ .dest_sub_path = "functional-tests" }).step);\n'
        "                const portable = b.addRunArtifact(tests);")
open(path, "w").write(s)
PY
# Zig's own fetch fails TLS set-up on some hosts (TlsInitializationFailed);
# check the pinned dependencies out with git and point build.zig.zon at them.
python3 - "$work" "${OLAF_UPSTREAM_DEPS:-$work/checkouts}" <<'PY'
import os, re, shutil, subprocess, sys, time
work, checkouts = sys.argv[1:]
WAITS_BEFORE_RETRY = [15, 30, 60, 120, 240]
zon_path = f"{work}/build.zig.zon"
zon = open(zon_path).read()
def clone(url, dest):
    for wait in WAITS_BEFORE_RETRY:
        if subprocess.run(["git", "clone", "-q", url, dest]).returncode == 0:
            return
        print(f"cloning {url} failed, next try in {wait} s", flush=True)
        time.sleep(wait)
    subprocess.run(["git", "clone", "-q", url, dest], check=True)
def local(m):
    name, url, commit = m.group(1), m.group(2), m.group(3)
    checkout = f"{checkouts}/{name}-{commit}"
    if not os.path.isdir(checkout):
        unfinished = f"{checkout}.unfinished"
        shutil.rmtree(unfinished, ignore_errors=True)
        clone(url, unfinished)
        subprocess.run(["git", "-C", unfinished, "checkout", "-q", commit], check=True)
        os.rename(unfinished, checkout)
    shutil.copytree(checkout, f"{work}/deps/{name}", symlinks=True)
    return f'.{name} = .{{ .path = "deps/{name}" }}'
zon = re.sub(r'\.(\w+) = \.\{\s*\.url = "git\+([^"?#]+)[^"#]*#([0-9a-f]+)",\s*\.hash = "[^"]*",\s*\}', local, zon)
assert ".url" not in zon, "build.zig.zon has a dependency this script can't check out"
open(zon_path, "w").write(zon)
PY
cd "$work"
zig build test -Doptimize=ReleaseFast -Dcpu=baseline --summary failures
if [ -n "$compiled" ]; then
	mkdir -p "$compiled"
	cp zig-out/bin/functional-tests zig-out/olaf.wasm "$compiled/"
fi
