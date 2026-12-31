import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { brotliCompressSync } from "node:zlib";

const { chromium } = createRequire(import.meta.url)("playwright");

const HELP = `node rust/bench/browser/browser_demo.ts OLD_SITE NEW_SITE [--runs N] [--memory-runs N] [--starts 0,5,10] [--hold SECONDS] [--kbps N]

Compares the Listen page of two built demo sites (rust/wasm/build_site.sh) in Chromium, which hears the
built-in recording as its microphone. Each run is a fresh browser.

Time: from the click on "Start listening" to the first processed sample and to "match found", one browser at a time.
Memory (Linux only): anonymous memory of the page's process, which leaves out the picture of the page itself, in silence and while the recording plays. Most of
that is the browser and the page. To see what Olaf adds, each site also runs as a stand-in whose worklet
does nothing but post the messages the real one posted, at the same moments. The four run at the same time.`;

const args = process.argv.slice(2);
const option = (name: string, fallback: string) => {
	const at = args.indexOf("--" + name);
	return at < 0 ? fallback : args.splice(at, 2)[1];
};
const runs = Number(option("runs", "3"));
const starts = option("starts", "0,5,10,15").split(",").map(Number);
const memoryRunsAsked = Number(option("memory-runs", String(runs)));
const memoryRuns = process.platform === "linux" ? memoryRunsAsked : 0;
const hold = Number(option("hold", "14"));
const kbps = Number(option("kbps", "0"));
if (args.length !== 2) { console.error(HELP); process.exit(2); }

const root = resolve(import.meta.dirname, "../../..");
const work = mkdtempSync(join(tmpdir(), "olaf-browser-demo-"));
const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
const median = (values: number[]) => {
	const sorted = [...values].sort((a, b) => a - b);
	return (sorted[(sorted.length - 1) >> 1] + sorted[sorted.length >> 1]) / 2;
};

function wav(name: string, input: string[]): string {
	const path = join(work, name);
	execFileSync("ffmpeg", ["-loglevel", "error", ...input, "-ac", "1", "-ar", "48000", "-c:a", "pcm_s16le", path]);
	return path;
}
const recording = join(root, "targets/wasm/listen/hungarian-dance-5.mp3");
const silence = wav("silence.wav", ["-f", "lavfi", "-i", "anullsrc=r=48000:cl=mono", "-t", "30"]);
const songs = new Map(starts.map((s) => [s, wav(`song-${s}.wav`, ["-ss", String(s), "-i", recording])]));

const TYPES: Record<string, string> = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".svg": "image/svg+xml", ".mp3": "audio/mpeg", ".woff2": "font/woff2" };
const servers: { close(): void }[] = [];
async function serve(site: string): Promise<string> {
	const packed = new Map<string, Buffer>();
	const server = createServer(async (request, response) => {
		const path = join(site, new URL(request.url ?? "/", "http://x").pathname);
		if (!existsSync(path)) { response.writeHead(404).end(); return; }
		const compress = /\.(html|js|css|wasm|svg)$/.test(path);
		if (!packed.has(path)) packed.set(path, compress ? brotliCompressSync(readFileSync(path)) : readFileSync(path));
		const body = packed.get(path)!;
		response.writeHead(200, { "Content-Type": TYPES[extname(path)] ?? "application/octet-stream", "Content-Length": body.length, ...(compress ? { "Content-Encoding": "br" } : {}) });
		const chunk = 16384;
		for (let at = 0; at < body.length; at += chunk) {
			if (kbps > 0) await sleep((Math.min(chunk, body.length - at) * 8) / kbps);
			response.write(body.subarray(at, at + chunk));
		}
		response.end();
	});
	await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
	servers.push(server);
	return `http://localhost:${(server.address() as { port: number }).port}/basic.html`;
}

const MARKS = `addEventListener("DOMContentLoaded", () => {
	const marks = window.marks = {};
	document.getElementById("toggle").addEventListener("click", () => { marks.click = performance.now(); }, true);
	const mark = (name) => { marks[name] ??= performance.now() - marks.click; };
	new MutationObserver((records) => { for (const r of records) for (const n of r.addedNodes) {
		if (n.textContent.includes("processing audio")) mark("sample");
	} }).observe(document.getElementById("log"), { childList: true });
	new MutationObserver(() => { if (document.body.dataset.phase === "found" || document.getElementById("badge_text")?.textContent === "match found") mark("match"); })
		.observe(document.body, { attributes: true, attributeFilter: ["data-phase"], childList: true, characterData: true, subtree: true });
});`;
const RECORD = `{
	const port = MessagePort.prototype, get = port.__lookupGetter__("onmessage"), set = port.__lookupSetter__("onmessage");
	let first;
	window.posted = [];
	Object.defineProperty(port, "onmessage", { get, set(handler) { set.call(this, handler && ((event) => {
		if (event.data.time !== undefined) first ??= performance.now();
		posted.push([first === undefined ? 0 : (performance.now() - first) / 1000, { ...event.data }]);
		return handler.call(this, event);
	})); } });
}`;

async function open(url: string, audio: string, script: string) {
	const browser = await chromium.launch({ args: ["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", `--use-file-for-fake-audio-capture=${audio}`] });
	const page = await browser.newPage();
	await page.addInitScript(script);
	await page.goto(url);
	await page.waitForLoadState("networkidle");
	await sleep(500);
	return { browser, page };
}

async function standIn(name: string, url: string, site: string, audio: string): Promise<string> {
	const { browser, page } = await open(url, audio, RECORD);
	await page.click("#toggle");
	await sleep((hold + 2) * 1000);
	const posted = await page.evaluate("posted");
	await browser.close();
	const copy = join(work, name);
	cpSync(site, copy, { recursive: true });
	const worklet = `const POSTED = ${JSON.stringify(posted)};
class StandIn extends AudioWorkletProcessor {
	process(inputs) {
		if (!inputs[0][0]) return true;
		this.calls = (this.calls ?? 0) + 1;
		this.next ??= 0;
		while (this.next < POSTED.length && POSTED[this.next][0] <= this.calls * 128 / sampleRate) {
			const message = POSTED[this.next++][1];
			this.port.postMessage(message.message === "processing audio" ? { ...message, time: currentTime } : message);
		}
		return true;
	}
}
for (const name of ["olaf-processor", "olaf-next-processor"]) registerProcessor(name, StandIn);`;
	for (const script of ["olaf_processor.js", "olaf_next_processor.js"]) writeFileSync(join(copy, "js", script), worklet);
	return serve(copy);
}

const heldMiB = (pid: number) => Number(/Anonymous:\s+(\d+)/.exec(readFileSync(`/proc/${pid}/smaps_rollup`, "utf8"))![1]) / 1024;

async function memory(url: string, audio: string): Promise<{ usual: number; peak: number }> {
	const { browser, page } = await open(url, audio, MARKS);
	const info = await (await browser.newBrowserCDPSession()).send("SystemInfo.getProcessInfo");
	const renderers = info.processInfo.filter((p: { type: string }) => p.type === "renderer").map((p: { id: number }) => p.id);
	const pid = renderers.sort((a: number, b: number) => heldMiB(b) - heldMiB(a))[0];
	await page.click("#toggle");
	const samples: number[] = [];
	for (const end = Date.now() + hold * 1000; Date.now() < end; await sleep(100)) samples.push(heldMiB(pid));
	await browser.close();
	return { usual: median(samples.slice(samples.length >> 1)), peak: Math.max(...samples) };
}

async function time(url: string, audio: string): Promise<{ sample: number; match: number }> {
	const { browser, page } = await open(url, audio, MARKS);
	await page.click("#toggle");
	await page.waitForFunction("marks.match !== undefined", undefined, { polling: 50, timeout: 20_000 });
	const marks = await page.evaluate("marks");
	await browser.close();
	return marks;
}

const sites = { old: resolve(args[0]), new: resolve(args[1]) };
const urls = { old: await serve(sites.old), new: await serve(sites.new) };
const names = ["old", "new"] as const;

const times = { old: [], new: [] } as Record<"old" | "new", { start: number; sample: number; match: number }[]>;
for (let run = 0; run < runs; run++) for (const start of starts) for (const name of names) {
	times[name].push({ start, ...await time(urls[name], songs.get(start)!) });
}
if (runs > 0) console.log(`from the click, median of ${runs * starts.length} runs each:`);
if (runs > 0) for (const name of names) {
	const row = (key: "sample" | "match") => times[name].map((t) => t[key]);
	const each = starts.map((s) => `${s} s: ${median(times[name].filter((t) => t.start === s).map((t) => t.match)).toFixed(0)}`);
	console.log(`${name}: first sample ${median(row("sample")).toFixed(0)} ms, first match ${median(row("match")).toFixed(0)} ms (from ${each.join(", ")})`);
}

if (memoryRuns > 0) for (const [what, audio] of [["idle", silence], ["playing", songs.get(starts[0])!]]) {
	const [oldStandIn, newStandIn] = await Promise.all(names.map((name) => standIn(`${what}-${name}`, urls[name], sites[name], audio)));
	const found: Record<string, { usual: number; peak: number }[]> = { old: [], oldStandIn: [], new: [], newStandIn: [] };
	for (let run = 0; run < memoryRuns; run++) {
		await Promise.all(Object.entries({ old: urls.old, oldStandIn, new: urls.new, newStandIn }).map(async ([name, url]) => found[name].push(await memory(url, audio))));
	}
	for (const name of names) for (const key of ["usual", "peak"] as const) {
		const process = found[name].map((f) => f[key]), browser = found[name + "StandIn"].map((f) => f[key]);
		const added = process.map((value, run) => value - browser[run]);
		console.log(`${what}, ${name}, ${key}: process ${median(process).toFixed(1)} MiB, same without Olaf ${median(browser).toFixed(1)}, Olaf adds ${median(added).toFixed(1)} (${added.map((a) => a.toFixed(1)).join(" ")})`);
	}
}
for (const server of servers) server.close();
