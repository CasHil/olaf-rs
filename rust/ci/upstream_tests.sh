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
import os, re, shutil, subprocess, sys, tempfile, time
work, checkouts = sys.argv[1:]
WAITS_BEFORE_RETRY = [15, 30, 60, 120, 240]
PINNED = re.compile(r'\.(\w+) = \.\{\s*\.url = "git\+([^"?#]+)[^"#]*#([0-9a-f]+)",\s*\.hash = "([^"]*)",(\s*\.lazy = true,)?\s*\}')
def fetched_with_git(url, commit, dest):
    subprocess.run(["git", "init", "-q", dest], check=True)
    fetched = subprocess.run(["git", "-C", dest, "fetch", "-q", "--depth", "1", url, commit]).returncode == 0
    return fetched and subprocess.run(["git", "-C", dest, "checkout", "-q", commit]).returncode == 0
def fetched_as_archive(url, commit, pinned_hash, dest):
    with tempfile.TemporaryDirectory() as folder:
        archive = f"{folder}/package.tar.gz"
        source = f"{url.removesuffix('.git')}/archive/{commit}.tar.gz"
        if subprocess.run(["curl", "-fsSL", "--max-time", "120", "-o", archive, source]).returncode != 0:
            return False
        found = subprocess.run(["zig", "fetch", archive], capture_output=True, text=True, check=True).stdout.strip()
        assert found == pinned_hash, f"{source} has hash {found}, build.zig.zon pins {pinned_hash}"
        os.makedirs(dest)
        subprocess.run(["tar", "-xzf", archive, "--strip-components=1", "-C", dest], check=True)
    return True
def fetch_commit(url, commit, pinned_hash, dest):
    for wait in [*WAITS_BEFORE_RETRY, None]:
        shutil.rmtree(dest, ignore_errors=True)
        if fetched_with_git(url, commit, dest):
            return
        shutil.rmtree(dest, ignore_errors=True)
        if fetched_as_archive(url, commit, pinned_hash, dest):
            return
        assert wait is not None, f"{url} can't be fetched"
        print(f"fetching {url} failed, next try in {wait} s", flush=True)
        time.sleep(wait)
def checked_out(package, m):
    name, url, commit, pinned_hash, lazy = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5) or ""
    checkout = f"{checkouts}/{name}-{commit}"
    if not os.path.isdir(checkout):
        unfinished = f"{checkout}.unfinished"
        fetch_commit(url, commit, pinned_hash, unfinished)
        os.rename(unfinished, checkout)
    dependency = f"{package}/deps/{name}"
    shutil.copytree(checkout, dependency, symlinks=True)
    use_checkouts(dependency)
    return f'.{name} = .{{ .path = "deps/{name}",{lazy} }}'
def use_checkouts(package):
    zon_path = f"{package}/build.zig.zon"
    if not os.path.isfile(zon_path):
        return
    zon = PINNED.sub(lambda m: checked_out(package, m), open(zon_path).read())
    assert '"git+' not in zon, f"{zon_path} has a dependency this script can't check out"
    open(zon_path, "w").write(zon)
use_checkouts(work)
PY
cd "$work"
zig build test -Doptimize=ReleaseFast -Dcpu=baseline --summary failures
if [ -n "$compiled" ]; then
	mkdir -p "$compiled"
	cp zig-out/bin/functional-tests zig-out/olaf.wasm "$compiled/"
fi
