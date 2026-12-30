// Runs the demo site's olaf-next module (rust/wasm-next) in node at a browser's sample rate: the built-in
// recording from every half second, after up to 2 s of silence, clean and with two levels of noise,
// followed as the Listen page does. The same limits as match_tracker_test.mjs, and half of the clean
// runs must match within a second. Noise alone must never match. Requires ffmpeg.
//
//   node targets/wasm/olaf_next_test.ts olaf-next.wasm
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { MatchTracker } from "./js/match_tracker.js";

type Match = { match_count: number; query_time_start: number; query_time_stop: number; reference_time_start: number; reference_time_stop: number };

const RATE = 48000;
const MAX_WRONG = 0.06;
const MAX_UNMATCHED = 0.03;
const MAX_WAIT = 1;
const NOISES = [0, 0.05, 0.15];

const module = await WebAssembly.compile(readFileSync(process.argv[2] ?? "olaf-next.wasm"));
const mp3 = fileURLToPath(new URL("listen/hungarian-dance-5.mp3", import.meta.url));
const raw = execFileSync("ffmpeg", ["-loglevel", "error", "-i", mp3, "-ac", "1", "-ar", String(RATE), "-f", "f32le", "-"], { maxBuffer: 1 << 28 });
const recording = new Float32Array(raw.buffer, raw.byteOffset, raw.byteLength / 4);
const length = recording.length / RATE;

let seed = 7;
const random = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 0x100000000);

async function listen(samples: Float32Array, onMatch: (match: Match, heard: number) => void) {
	let heard = 0;
	const { exports } = await WebAssembly.instantiate(module, { env: {
		on_peak() {},
		on_match(match_count: number, query_time_start: number, query_time_stop: number, reference_time_start: number, reference_time_stop: number) {
			if (match_count > 0) onMatch({ match_count, query_time_start, query_time_stop, reference_time_start, reference_time_stop }, heard / RATE);
		},
	} });
	const { start, push, memory } = exports as { start(rate: number): number; push(length: number): number; memory: WebAssembly.Memory };
	const input = start(RATE);
	while (heard + 128 <= samples.length) {
		new Float32Array(memory.buffer, input, 128).set(samples.subarray(heard, heard + 128));
		heard += 128;
		push(128);
	}
}

let followed = 0, wrong = 0, unmatched = 0;
const waits: number[][] = NOISES.map(() => []);
for (let start = 0; start < length - 6; start += 0.5) for (const [level, noise] of NOISES.entries()) {
	const silence = random() * 2;
	const music = recording.subarray(Math.round(start * RATE));
	const samples = new Float32Array(Math.round(silence * RATE) + music.length);
	samples.set(music, samples.length - music.length);
	for (let i = 0; i < samples.length; i++) samples[i] += noise * (random() * 2 - 1);
	const tracker = new MatchTracker({ length, minReports: 1 });
	let first: number | null = null;
	await listen(samples, (match, heard) => {
		const result = tracker.add(match);
		if (!result) return;
		first ??= heard - silence;
		followed++;
		if (Math.abs(result.delta - (start - silence)) > 0.5) wrong++;
	});
	if (first === null) unmatched++;
	else waits[level].push(first);
}
const noiseOnly = Float32Array.from({ length: RATE * 30 }, () => random() - 0.5);
let alarms = 0;
await listen(noiseOnly, () => alarms++);

const runs = waits.flat().length + unmatched;
const median = (values: number[]) => values.sort((a, b) => a - b)[values.length >> 1];
const typical = waits.map(median);
console.log(`${runs} runs: ${(100 * wrong / followed).toFixed(1)}% of followed reports wrong (at most ${100 * MAX_WRONG}%), ${unmatched} without a match, ` +
	`first match after ${typical.map((s, i) => `${s.toFixed(2)} s with noise ${NOISES[i]}`).join(", ")}, ${alarms} matches on noise alone`);
if (wrong / followed > MAX_WRONG || unmatched > runs * MAX_UNMATCHED || typical[0] > MAX_WAIT || alarms > 0) process.exit(1);
