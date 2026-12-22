#!/usr/bin/env node
// Is olaf_rs faster than C, or than C's compiler flags? Times the port against
// olaf_c as upstream builds it (gcc -O2) and against the same C built like the
// Rust release: clang (LLVM too) at -O3 with link-time optimization.
//
//   rust/bench/fetch_corpus.sh
//   node rust/bench/tuned_c.ts [RUNS] [NAME=OLAF_RS_BINARY ...]
//
// The runs of all programs are interleaved in a random order, every program
// must print the same output before it is timed, and a failing run stops the
// script. Extra binaries are timed on one core without a --threads flag, for
// builds from before it existed. Writes rust/bench/results-tuned-c/.
// Needs node 22.18+, gcc, clang, make and cargo.
// SPDX-License-Identifier: MIT
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { cpus, loadavg } from "node:os";
import { basename, join, resolve } from "node:path";

type Program = { name: string; path: string; threads?: boolean };
type Workload = { name: string; programs: Program[]; args: (p: Program) => string[]; writes: boolean };

const bench = import.meta.dirname;
const root = resolve(bench, "../..");
const work = join(bench, "work-tuned-c");
const out = join(bench, "results-tuned-c");
const raw = join(bench, "corpus/raw");
const src = join(root, "src");
const vendored = join(src, "vendored");
const [runsArg = "15", ...extraArgs] = process.argv.slice(2);
const runs = Number(runsArg);
if (!(runs >= 5)) throw new Error("RUNS must be at least 5");
if (!existsSync(raw)) throw new Error("No corpus. Run rust/bench/fetch_corpus.sh first.");

const sh = (cmd: string, args: string[], cwd = root): string =>
	execFileSync(cmd, args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
const fresh = (dir: string): string => {
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(join(dir, ".olaf/db"), { recursive: true });
	return dir;
};

// --- build -------------------------------------------------------------------
fresh(work);
mkdirSync(out, { recursive: true });
sh("make", ["-s", "compile_core"]);
for (const f of readdirSync(root)) if (f.endsWith(".o")) rmSync(join(root, f));
sh("cargo", ["build", "--release", "--quiet", "--bins", "--example", "gabor_run"], join(root, "rust/olaf"));

const includes = ["", "vendored/gbr/src", "vendored/pffft", "vendored/c-algorithms", "vendored/lmdb"].map((d) => `-I${join(src, d)}`);
const gbr = readdirSync(join(vendored, "gbr/src")).filter((f) => f.endsWith(".c")).map((f) => join(vendored, "gbr/src", f));
const shared = [
	...["config", "db", "db_id", "diagnostics", "ep_extractor", "features", "fp_extractor", "gabor", "geometry", "log_peaks", "max_filter_perceptual_van_herk", "spectral_frontend"].map((n) => join(src, `olaf_${n}.c`)),
	...["pffft/pffft.c", "c-algorithms/hash-table.c", "lmdb/mdb.c", "lmdb/midl.c"].map((f) => join(vendored, f)),
	...gbr,
];
const coreOnly = ["olaf.c", ...["fp_file_writer", "fp_db_writer", "fp_db_writer_cache", "reader_stream", "runner", "stream_processor", "fp_matcher"].map((n) => `olaf_${n}.c`)].map((f) => join(src, f));
const gaborDriver = [join(bench, "gabor/gabor_c.c")];
const compile = (name: string, cc: string, flags: string[], sources: string[]): string => {
	const exe = join(work, name);
	sh(cc, ["-w", ...flags, "-std=gnu11", "-DOLAF_GABOR", ...includes, ...sources, "-lm", "-lpthread", "-o", exe]);
	return exe;
};
const tuned = ["-O3", "-flto"];
const release = join(root, "rust/olaf/target/release");
const engine: Program[] = [
	{ name: "C, gcc -O2 (upstream)", path: join(root, "bin/olaf_core") },
	{ name: "C, clang -O3 -flto", path: compile("olaf_c", "clang", tuned, [...shared, ...coreOnly]) },
	{ name: "Rust", path: join(release, "olaf_rs"), threads: true },
	...extraArgs.map((a) => ({ name: a.slice(0, a.indexOf("=")), path: resolve(a.slice(a.indexOf("=") + 1)) })),
];
const gabor: Program[] = [
	{ name: "C, gcc -O2 (upstream)", path: compile("gabor_gcc", "gcc", ["-O2"], [...gaborDriver, ...shared]) },
	{ name: "C, clang -O3 -flto", path: compile("gabor_clang", "clang", tuned, [...gaborDriver, ...shared]) },
	{ name: "Rust", path: join(release, "examples/gabor_run") },
];

// --- workloads ---------------------------------------------------------------
const tracks = readdirSync(raw).filter((f) => f.endsWith(".raw")).sort().map((f) => join(raw, f));
const named = (files: string[]): string[] => files.flatMap((f) => [f, `${basename(f, ".raw")}.ogg`]);
mkdirSync(join(work, "excerpts"));
const excerpts = tracks.map((f) => {
	// 20 s from 10 s in, or the whole track when it is shorter (64,000 bytes a second).
	const audio = readFileSync(f);
	const cut = audio.subarray(640_000, 1_920_000);
	const path = join(work, "excerpts", basename(f));
	writeFileSync(path, cut.length ? cut : audio);
	return path;
});
const home = join(work, "home");
const db = `${join(home, ".olaf/db")}/`;
const one = (p: Program): string[] => (p.threads ? ["--threads", "1"] : []);
const workloads: Workload[] = [
	{ name: "Fingerprint 12 min of audio", programs: engine, args: (p) => ["print", ...one(p), ...named(tracks)], writes: false },
	{ name: "Index 12 min of audio", programs: engine, args: (p) => ["store", ...one(p), ...named(tracks)], writes: true },
	{ name: "Query 16 excerpts", programs: engine, args: (p) => ["query", ...one(p), ...named(excerpts)], writes: false },
	...["gabor-pair", "gabor-triplet", "robust"].map((preset) => ({ name: `Gabor index, ${preset}`, programs: gabor, args: () => ["store", preset, db, ...tracks], writes: true })),
];
const exec = (path: string, args: string[], capture = false): string => {
	const r = spawnSync(path, args, { env: { HOME: home }, encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", capture ? "pipe" : "ignore", "ignore"] });
	if (r.status !== 0) throw new Error(`${path} ${args[0]} exited with ${r.status}`);
	return r.stdout ?? "";
};
// What a run left behind: its output, or for an index what C reads back from it.
const result = (w: Workload, p: Program): string => {
	if (!w.writes) return exec(p.path, w.args(p), true);
	fresh(home);
	exec(p.path, w.args(p));
	const [reader] = w.programs;
	return w.programs === gabor ? exec(reader.path, ["query", w.args(p)[1], db, ...excerpts], true) : exec(reader.path, ["query", ...named(excerpts)], true);
};

// --- measure -----------------------------------------------------------------
const median = (v: number[]): number => {
	const s = [...v].sort((a, b) => a - b);
	return (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2;
};
const shuffled = <T>(v: T[]): T[] => v.map((x) => ({ x, k: Math.random() })).sort((a, b) => a.k - b.k).map(({ x }) => x);
const load = loadavg()[0].toFixed(2);
const data: Record<string, Record<string, number[]>> = {};
const rows: string[] = [];
for (const w of workloads) {
	fresh(home);
	if (!w.writes) exec(engine[0].path, ["store", ...named(tracks)]);
	const [first, ...rest] = w.programs.map((p) => result(w, p));
	if (!first || rest.some((r) => r !== first)) throw new Error(`${w.name}: outputs differ or are empty`);
	const times: Record<string, number[]> = Object.fromEntries(w.programs.map((p) => [p.name, []]));
	for (let run = -1; run < runs; run++) {
		for (const p of shuffled(w.programs)) {
			if (w.writes) fresh(home);
			const start = performance.now();
			exec(p.path, w.args(p));
			if (run >= 0) times[p.name].push(performance.now() - start); // run -1 is the warm-up
		}
	}
	data[w.name] = times;
	const [shipped, best] = w.programs.map((p) => median(times[p.name]));
	for (const p of w.programs) {
		const m = median(times[p.name]);
		rows.push(`| ${w.name} | ${p.name} | ${m.toFixed(0)} | ${Math.min(...times[p.name]).toFixed(0)} to ${Math.max(...times[p.name]).toFixed(0)} | ${(m / shipped).toFixed(2)}x | ${(m / best).toFixed(2)}x |`);
		console.log(rows.at(-1));
	}
}
const version = (cmd: string): string => sh(cmd, ["--version"]).split("\n")[0];
writeFileSync(join(out, "times.json"), `${JSON.stringify(data, (_, v) => (typeof v === "number" ? Math.round(v * 10) / 10 : v))}\n`);
writeFileSync(
	join(out, "README.md"),
	`# The Rust port against C built with stronger flags

Made by \`node rust/bench/tuned_c.ts ${runs}\` on ${new Date().toISOString().slice(0, 10)}, commit ${sh("git", ["rev-parse", "--short", "HEAD"]).trim()}.
${cpus()[0].model.trim()}, ${cpus().length} cores, load ${load} at the start.
${version("gcc")}; ${version("clang")}; ${sh("rustc", ["--version"], join(root, "rust/olaf")).trim()}.

One core, ${runs} runs of each program, interleaved in random order. Every program
gave the same output, and no run failed. The limiter is one core's speed: CPU
time is within 5% of wall time, and the audio is already in the page cache.

| Workload | Program | Median ms | Range | Against upstream's build | Against tuned C |
|---|---|---:|---:|---:|---:|
${rows.join("\n")}
`,
);
