#!/usr/bin/env node
// SPDX-License-Identifier: MIT
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";

type Split = "tune" | "held-out";
type Workload = { name: string; exe: string; args: (track: string, out: string) => string[] };

const usage = "node rust/bench/climb.ts OLD_DIR NEW_DIR [RUNS]: each folder holds an olaf_rs and a gabor_run";
const [oldDir, newDir, runsArg = "11"] = process.argv.slice(2);
if (!oldDir || !newDir || !(Number(runsArg) >= 5)) throw new Error(usage);
const runs = Number(runsArg);
const programs = { old: resolve(oldDir), "old again": resolve(oldDir), new: resolve(newDir) };
type Program = keyof typeof programs;
const names = Object.keys(programs) as Program[];

const raw = join(import.meta.dirname, "corpus/raw");
const tracks = readdirSync(raw).filter((f) => f.endsWith(".raw")).sort();
const splits: Record<Split, string[]> = {
	tune: tracks.filter((_, i) => i % 2 === 0),
	"held-out": tracks.filter((_, i) => i % 2 === 1),
};
const gabor = (preset: string): Workload => ({
	name: preset,
	exe: "gabor_run",
	args: (track, out) => ["cache", preset, track, join(out, "cache"), join(out, "meta")],
});
const workloads: Workload[] = [
	{ name: "olaf (FFT)", exe: "olaf_rs", args: (track) => ["print", "--threads", "1", track, "track"] },
	gabor("gabor-triplet"),
	gabor("robust"),
];

const work = mkdtempSync(join(tmpdir(), "climb-"));
mkdirSync(join(work, ".olaf/db"), { recursive: true });
const run = (cmd: string, args: string[]): string => {
	const r = spawnSync(cmd, args, { env: { HOME: work, PATH: process.env.PATH }, encoding: "utf8", maxBuffer: 1 << 28 });
	if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} exited with ${r.status}: ${r.stderr}`);
	return r.stdout;
};
const outputOf = (p: Program, w: Workload, track: string): string => {
	const stdout = run(join(programs[p], w.exe), w.args(join(raw, track), work));
	return w.exe === "gabor_run" ? stdout + readFileSync(join(work, "cache"), "utf8") + readFileSync(join(work, "meta"), "utf8") : stdout;
};
const instructions = (p: Program, w: Workload, track: string): number => {
	const profile = join(work, "callgrind.out");
	run("valgrind", ["--tool=callgrind", `--callgrind-out-file=${profile}`, join(programs[p], w.exe), ...w.args(join(raw, track), work)]);
	const total = /^(?:summary|totals): (\d+)/m.exec(readFileSync(profile, "utf8"));
	if (!total) throw new Error("callgrind reported no total");
	return Number(total[1]);
};
const milliseconds = (p: Program, w: Workload, files: string[]): number => {
	const start = performance.now();
	for (const track of files) run(join(programs[p], w.exe), w.args(join(raw, track), work));
	return performance.now() - start;
};
const median = (v: number[]): number => [...v].sort((a, b) => a - b)[v.length >> 1];
const shuffled = <T>(v: T[]): T[] => v.map((x) => ({ x, k: Math.random() })).sort((a, b) => a.k - b.k).map(({ x }) => x);
const smallest = (files: string[]): string =>
	files.map((f) => ({ f, size: readFileSync(join(raw, f)).length })).filter(({ size }) => size > 800_000).sort((a, b) => a.size - b.size)[0].f;

execFileSync("valgrind", ["--version"]);
console.log("| Workload | Tracks | Instructions, new/old | Time, new/old | Noise, old/old |\n|---|---|---:|---:|---:|");
for (const w of workloads) {
	for (const [split, files] of Object.entries(splits)) {
		for (const track of files) {
			if (outputOf("old", w, track) !== outputOf("new", w, track)) throw new Error(`${w.name}: ${basename(track)} gives a different output`);
		}
		const counted = smallest(files);
		const work_ratio = instructions("new", w, counted) / instructions("old", w, counted);
		const times: Record<Program, number[]> = { old: [], "old again": [], new: [] };
		for (let i = 0; i < runs; i++) for (const p of shuffled(names)) times[p].push(milliseconds(p, w, files));
		const old = median(times.old);
		console.log(`| ${w.name} | ${split} | ${work_ratio.toFixed(3)} | ${(median(times.new) / old).toFixed(3)} | ${(median(times["old again"]) / old).toFixed(3)} |`);
	}
}
rmSync(work, { recursive: true, force: true });
