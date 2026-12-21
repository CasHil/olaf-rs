// Runs the demo site's olaf-next module (rust/wasm-next) in node, through the same loader as the
// AudioWorklet: 12 s of the built-in recording from 10 s in, with noise added, must match at an
// offset of 10 s, and deterministic noise must not match. Requires ffmpeg to decode the recording.
//
//   node targets/wasm/olaf_next_test.ts olaf-next.wasm
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { instantiateOlaf } from "./js/olaf_wasm.js";

const wasmBytes = readFileSync(process.argv[2] ?? "olaf-next.wasm");
const recording = fileURLToPath(new URL("listen/hungarian-dance-5.mp3", import.meta.url));

function lcg(seed) {
	return () => (seed = (seed * 1664525 + 1013904223) >>> 0) / 0xFFFFFFFF - 0.5;
}

async function run(samples) {
	const matches = [];
	const olaf = await instantiateOlaf(wasmBytes, { onMatch: (m) => m.match_count > 0 && matches.push(m) });
	for (let offset = 0; offset + 128 <= samples.length; offset += 128) olaf.match(samples.subarray(offset, offset + 128));
	return matches;
}

const raw = execFileSync("ffmpeg", ["-loglevel", "error", "-ss", "10", "-t", "12", "-i", recording, "-ac", "1", "-ar", "16000", "-f", "f32le", "-"], { maxBuffer: 1 << 26 });
const clip = new Float32Array(raw.buffer, raw.byteOffset, raw.byteLength / 4).slice();
const rms = Math.sqrt(clip.reduce((s, v) => s + v * v, 0) / clip.length);
const noise = lcg(7);
for (let i = 0; i < clip.length; i++) clip[i] += noise() * rms; // about 5 dB SNR

const found = await run(clip);
const right = found.filter((m) => Math.abs(m.reference_time_start - m.query_time_start - 10) <= 1);
const wrong = found.length - right.length;
const silence = lcg(42);
const noiseOnly = await run(Float32Array.from({ length: 16000 * 10 }, () => silence() * 0.5));

console.log(`olaf-next: ${right.length} matches at 10 s (best ${Math.max(0, ...right.map((m) => m.match_count))} fingerprints), ${wrong} elsewhere, ${noiseOnly.length} on noise`);
if (right.length === 0 || right[0].match_name !== "hungarian-dance-5" || noiseOnly.length > 0) {
	console.error("FAIL");
	process.exit(1);
}
console.log("OK");
