import { LENGTH, loadPeaks, pitch, SECONDS_PER_HOP, type Peak } from "./listening.ts";
import { colour, dot, openPage, sheet } from "./listen_page.ts";

const EXAMPLE_AT = 9 / SECONDS_PER_HOP;
const PAIR_HOPS = 17, PAIR_BINS = 128, WINDOW_HOPS = 190, PLACES = 60;
const HOPS = LENGTH / SECONDS_PER_HOP;

function* pairs(peaks: Peak[], to: number): Generator<[Peak, Peak]> {
	const end = peaks[to]!;
	for (let i = to - 1; i >= 0 && end.hop - peaks[i]!.hop <= PAIR_HOPS; i--) {
		const start = peaks[i]!, apart = Math.abs(start.bin - end.bin);
		if (start.hop < end.hop && apart >= 1 && apart <= PAIR_BINS) yield [start, end];
	}
}
const easyToSee = ([start, end]: [Peak, Peak]) => end.hop - start.hop >= PAIR_HOPS / 2 && Math.abs(pitch(start.bin) - pitch(end.bin)) > 0.12;
const key = ([start, end]: [Peak, Peak]) => (start.bin * 512 + end.bin) * 32 + end.hop - start.hop;

const known = new Map<number, number[]>();
const song = await loadPeaks();
song.forEach((_, i) => {
	for (const pair of pairs(song, i)) known.set(key(pair), [...known.get(key(pair)) ?? [], pair[0].hop]);
});

interface Vote { heard: number; shift: number }
interface Clue { pair: [Peak, Peak]; shifts: number[]; at: number }
const votes: Vote[] = [];
const CLUE_LASTS = 800, FITS = 6;
let clue: Clue | null = null, newest: Omit<Clue, "at"> | null = null;
let counted: Peak | undefined;
const count = (heard: Peak[]) => {
	const from = counted ? heard.lastIndexOf(counted) + 1 : 0;
	for (let i = from; i < heard.length; i++) {
		for (const pair of pairs(heard, i)) {
			const shifts = (known.get(key(pair)) ?? []).map((place) => place - pair[0].hop);
			for (const shift of shifts) votes.push({ heard: pair[1].hop, shift });
			if (shifts.length > 1 && shifts.length <= FITS && easyToSee(pair)) newest = { pair, shifts };
		}
	}
	counted = heard.at(-1);
};

const [ink, winner, quiet] = [colour("--ink"), colour("--sunflower"), colour("--known")];
const draw = sheet("votes");
const LANE = 72, LANE_HOPS = 1.8 / SECONDS_PER_HOP, STRIP = 0.62, FULL = 460, FEW_HOPS = 40;
const example = (): Clue => {
	for (let i = song.findIndex(({ hop }) => hop > EXAMPLE_AT); i < song.length; i++) for (const pair of pairs(song, i)) {
		const places = known.get(key(pair))!;
		if (places.length === 4 && easyToSee(pair)) return { pair, shifts: places.map((place) => place - pair[0].hop), at: 0 };
	}
	throw new Error("no clue in the song fits four places");
};
const first = example();
const EXAMPLE_HOP = first.pair[1].hop + LANE_HOPS / 6;
const fewVotes = song.flatMap((peak, i) => peak.hop > EXAMPLE_HOP || peak.hop < EXAMPLE_HOP - FEW_HOPS ? [] : [...pairs(song, i)].flatMap((pair) => known.get(key(pair))!.map((place) => ({ heard: peak.hop, shift: place - pair[0].hop }))));
let tallest = FULL;

openPage({
	idle: ["Two tones make a clue", "Each clue fits a few places in the song."],
	comparing: ["Which place keeps coming back?", "Each clue fits a few places in the song."],
	found: () => "Most clues point there.",
}, (listening, now) => {
	const idle = listening.phase === "idle";
	if (!listening.heard.length) { votes.length = 0; counted = undefined; clue = idle ? first : null; newest = null; tallest = FULL; }
	else count(listening.heard);
	if (newest && (!clue || clue === first || now - clue.at > CLUE_LASTS)) { clue = { ...newest, at: now }; newest = null; }
	while (votes.length && votes[0]!.heard < listening.hop - WINDOW_HOPS) votes.shift();

	const { pen, width, height } = draw();
	const strip = Math.min(width * STRIP, 420), song0 = LANE + 62;
	const floor = height - 26, room = floor - song0 - 24, wide = HOPS / PLACES;
	const hop = idle ? EXAMPLE_HOP : listening.hop, shift = listening.shift;
	const slot = (of: number) => Math.round((of - (shift ?? 0)) / wide);
	const bins = new Map<number, number>();
	for (const vote of idle ? fewVotes : votes) bins.set(slot(vote.shift), (bins.get(slot(vote.shift)) ?? 0) + 1);
	tallest = Math.max(FULL, tallest, ...bins.values());
	const across = (at: number) => at / HOPS * width;
	const middle = (bin: number) => across(bin * wide + (shift ?? 0) + hop);
	const tall = (bin: number) => (bins.get(bin) ?? 0) / tallest * room;
	const bar = Math.min(width / PLACES - 1, 10);

	const lane = ({ hop: at, bin }: Peak) => ({ x: strip - (hop - at) / LANE_HOPS * strip, y: LANE - 4 - pitch(bin) * (LANE - 12) });
	pen.fillStyle = quiet;
	for (const peak of idle ? song : listening.heard) if (peak.hop <= hop && peak.hop > hop - LANE_HOPS) dot(pen, lane(peak).x, lane(peak).y, 2);
	if (clue && lane(clue.pair[0]).x > 0) {
		const [left, right] = [lane(clue.pair[0]), lane(clue.pair[1])];
		const from = { x: (left.x + right.x) / 2, y: LANE + 6 };
		pen.lineWidth = 1.5;
		for (const fit of clue.shifts) {
			const own = shift !== null && slot(fit) === 0, x = middle(slot(fit));
			if (x < 0 || x > width) continue;
			pen.strokeStyle = own ? winner : quiet;
			pen.beginPath();
			pen.moveTo(from.x, from.y);
			pen.lineTo(x, floor - tall(slot(fit)) - 4);
			pen.stroke();
		}
		pen.strokeStyle = pen.fillStyle = ink;
		pen.lineWidth = 2;
		pen.beginPath();
		pen.moveTo(left.x, left.y);
		pen.lineTo(right.x, right.y);
		pen.stroke();
		dot(pen, left.x, left.y, 5);
		dot(pen, right.x, right.y, 5);
	}
	for (const bin of bins.keys()) {
		const x = middle(bin);
		if (x < 0 || x > width) continue;
		pen.fillStyle = shift !== null && bin === 0 ? winner : ink;
		pen.fillRect(x - bar / 2, floor - tall(bin), bar, tall(bin));
	}
	pen.fillStyle = quiet;
	pen.fillRect(0, floor, width, 2);
	pen.font = "600 16px Figtree, sans-serif";
	pen.fillStyle = ink;
	pen.textAlign = "left";
	pen.lineWidth = 6;
	pen.strokeStyle = colour("--panel");
	pen.strokeText("The song", 0, song0 - 14);
	pen.fillText("The song", 0, song0 - 14);
	pen.font = "600 15px Figtree, sans-serif";
	pen.fillStyle = ink;
	for (const second of [0, 10, 20, 30]) {
		pen.textAlign = second === 0 ? "left" : second === LENGTH ? "right" : "center";
		pen.fillText(`${second} s`, second / LENGTH * width, height - 6);
	}
});
