// Checks js/match_tracker.js against olaf.wasm's real match reports: the built-in recording
// played from every half second, after up to 2 s of silence, clean and with two levels of noise.
// Music that repeats can give a wrong spot the most agreeing fingerprints for a moment, and no
// tracker can tell (upstream's built-in excerpt repeats every four seconds). The check: at most
// 6% of the reports after the page starts following a match may follow a wrong offset (more than
// half a second off), and the page must follow a match in at least 97% of the runs (the last
// seconds of the recording under loud noise can be too little). Requires ffmpeg to decode the recording.
//
//   node targets/wasm/match_tracker_test.mjs [olaf.wasm] [recording]
//
// The defaults are upstream's module and excerpt. For the demo site's module and recording:
//
//   rust/wasm/build_site.sh site
//   node targets/wasm/match_tracker_test.mjs site/js/olaf.wasm targets/wasm/listen/hungarian-dance-5.mp3
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { instantiateOlaf } from "./js/olaf_wasm.js";
import { MatchTracker } from "./js/match_tracker.js";

const RATE = 16000;
const MAX_WRONG = 0.06;
const wasmBytes = readFileSync(process.argv[2] ?? fileURLToPath(new URL("js/olaf.wasm", import.meta.url)));
const mp3 = process.argv[3] ?? fileURLToPath(new URL("1051039_34s-54s.mp3", import.meta.url));
const raw = execFileSync("ffmpeg", ["-loglevel", "error", "-i", mp3, "-ac", "1", "-ar", String(RATE), "-f", "f32le", "-"], { maxBuffer: 1 << 28 });
const recording = new Float32Array(raw.buffer, raw.byteOffset, raw.byteLength / 4);
const length = recording.length / RATE;

let seed = 7;
const random = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 0x100000000);

let runs = 0, unmatched = 0, followed = 0, wrong = 0, waited = 0;
for (let start = 0; start < length - 6; start += 0.5) {
	for (const noise of [0, 0.05, 0.15]) {
		const silence = random() * 2;
		const samples = new Float32Array(Math.round(silence * RATE) + recording.length - Math.round(start * RATE));
		samples.set(recording.subarray(Math.round(start * RATE)), Math.round(silence * RATE));
		for (let i = 0; i < samples.length; i++) samples[i] += noise * (random() * 2 - 1);
		const tracker = new MatchTracker({ length });
		let first = null;
		const olaf = await instantiateOlaf(wasmBytes, {
			onMatch: (match) => {
				if (!(match.query_time_start > 0)) return;
				const result = tracker.add(match);
				if (!result) return;
				first ??= match.query_time_stop - silence;
				followed++;
				if (Math.abs(result.delta - (start - silence)) > 0.5) wrong++;
			},
		});
		for (let offset = 0; offset + 128 <= samples.length; offset += 128) olaf.match(samples.subarray(offset, offset + 128));
		runs++;
		if (first === null) unmatched++;
		else waited += first;
	}
}
const share = wrong / followed;
console.log(`${runs} runs: ${(100 * share).toFixed(1)}% of followed reports wrong (at most ${100 * MAX_WRONG}%), ` +
	`${unmatched} runs without a match, ${(waited / (runs - unmatched)).toFixed(1)} s on average until the page follows a match`);
if (share > MAX_WRONG || unmatched > runs * 0.03) process.exit(1);
