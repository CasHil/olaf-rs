import { $, clock, colour, dot, inSong, reason, say, sheet, type Picture, type Scene } from "./page.ts";
import type { Tone } from "./match.ts";

const SEARCH_MS = 1600, SAME = 46, OTHERS = 60, EDGE = 7;
let shownAt = 0, settled = false;
let same: { clip: Tone; song: Tone }[] = [], others: { clip: Tone[]; song: Tone[] } = { clip: [], song: [] };
const clip = sheet("clip-tones"), song = sheet("song-tones"), whole = sheet("whole-song");

const strongest = <Item>(items: Item[], power: (item: Item) => number, count: number) => [...items].sort((a, b) => power(b) - power(a)).slice(0, count);

export const picture: Picture = {
	wait() { say("song-name", "The song"); say("place", "Searching the song"); say("why", "Olaf compares the loudest tones."); },
	show(scene) {
		shownAt = matchMedia("(prefers-reduced-motion: reduce)").matches ? -SEARCH_MS : performance.now();
		settled = false;
		this.wait();
		const { answer } = scene, power = (tone: Tone) => tone.power;
		same = strongest(answer.pairs.map(([from, to]) => ({ clip: answer.clip[from]!, song: answer.song[to]! })), (pair) => pair.clip.power, SAME);
		const paired = { clip: new Set(answer.pairs.map(([from]) => answer.clip[from]!)), song: new Set(answer.pairs.map(([, to]) => answer.song[to]!)) };
		others = {
			clip: strongest(answer.clip.filter((tone) => !paired.clip.has(tone)), power, OTHERS),
			song: strongest(answer.song.filter((tone) => !paired.song.has(tone)), power, Math.round(OTHERS * scene.song.duration / scene.clip.duration)),
		};
		$("play-song").dataset.from = String(inSong(scene, 0));
	},
	draw(scene: Scene, { sound, time }) {
		const bright = colour("--found"), quiet = colour("--quiet-on-ink"), mark = colour("--mark");
		const part = Math.min(1, (performance.now() - shownAt) / SEARCH_MS), arrived = part === 1, { found } = scene.answer;
		const span = inSong(scene, scene.clip.duration) - inSong(scene, 0), end = found?.offset ?? 0;
		const from = end * (1 - (1 - part) ** 3), to = Math.min(scene.song.duration, from + span);
		if (arrived && !settled) {
			settled = true;
			say("place", found ? `Found: ${clock(from)} to ${clock(to)}` : "Not in this song");
			say("song-name", found ? `The song from ${clock(from)}` : "The song");
			say("why", found ? reason() : "Olaf didn’t hear the same tones anywhere.");
		}
		const strips = [
			{ sheet: clip(), x: (tone: Tone) => tone.time / scene.clip.duration, rest: others.clip, shared: same.map((pair) => pair.clip), head: sound === "clip" ? time / scene.clip.duration : -1 },
			{ sheet: song(), x: (tone: Tone) => (tone.time - from) / span, rest: others.song, shared: same.map((pair) => pair.song), head: sound === "song" ? (time - from) / span : -1 },
		];
		for (const { sheet: { pen, width, height }, x, rest, shared, head } of strips) {
			const put = (tone: Tone, radius: number) => { const across = x(tone); if (across >= 0 && across <= 1) dot(pen, EDGE + across * (width - 2 * EDGE), EDGE + (1 - tone.pitch) * (height - 2 * EDGE), radius); };
			pen.fillStyle = quiet;
			for (const tone of rest) put(tone, 2);
			pen.fillStyle = arrived && found ? bright : quiet;
			for (const tone of shared) put(tone, arrived && found ? 4 : 2);
			if (head >= 0 && head <= 1) { pen.fillStyle = mark; pen.fillRect(EDGE + head * (width - 2 * EDGE), 0, 2, height); }
		}
		const { pen, width, height } = whole(), scale = width / scene.song.duration;
		pen.fillStyle = quiet;
		pen.fillRect(0, height / 2 - 2, width, 4);
		if (!found && arrived) return;
		pen.fillStyle = arrived ? bright : mark;
		pen.fillRect(from * scale, height / 2 - 6, span * scale, 12);
	},
};
