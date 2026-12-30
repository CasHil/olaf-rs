import { LENGTH, loadPeaks, pitch, SECONDS_PER_HOP, Song, type Peak } from "./listening.ts";
import { colour, dot, openPage, sheet } from "./listen_page.ts";

const ROWS = 3, ROW_HOPS = LENGTH / ROWS / SECONDS_PER_HOP, FLIGHT = 900;
const song = new Song(await loadPeaks());
const [known, matched, fresh] = [colour("--known"), colour("--sunflower"), colour("--fresh")];
const drawSong = sheet("song"), drawHeard = sheet("heard"), drawFlight = sheet("flight");
const place = (id: string) => document.getElementById(id)!;
const within = (id: string) => ({ left: place(id).offsetLeft - place("flight").offsetLeft, top: place(id).offsetTop - place("flight").offsetTop });
const lit = new Set<number>();
let foundAt: number | null = null;

const easeInOut = (t: number) => t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2;

openPage({
	idle: ["Each dot is a loud tone", "Olaf remembers only these."],
	comparing: ["Where are these dots in the song?", "Olaf compares them with all three lines."],
	found: () => "The same dots are there, in the same order.",
}, (listening, now) => {
	const { pen, width, height } = drawSong();
	const row = height / ROWS, radius = Math.max(1.5, width / 400), tall = row * 0.8;
	const spot = ({ hop, bin }: Peak) => ({
		x: (hop % ROW_HOPS) / ROW_HOPS * width,
		y: Math.floor(hop / ROW_HOPS) * row + row * 0.9 - pitch(bin) * tall,
	});
	const shift = listening.shift;
	if (listening.phase !== "found") { lit.clear(); foundAt = null; }
	if (shift !== null) foundAt ??= now;
	const flight = foundAt === null ? 0 : Math.min(1, (now - foundAt) / FLIGHT);

	const low = drawHeard(), from = Math.max(0, listening.hop - ROW_HOPS);
	const lane = ({ hop, bin }: Peak) => ({ x: (hop - from) / ROW_HOPS * low.width, y: low.height * 0.92 - pitch(bin) * tall });
	if (listening.phase === "idle") {
		low.pen.font = "400 16px Figtree, sans-serif";
		low.pen.fillStyle = known;
		low.pen.fillText("Dots appear here when Olaf hears the song.", 0, low.height / 2);
	}
	const flying: Peak[] = [];
	for (const peak of listening.heard) {
		const twin = shift === null ? undefined : song.twin(peak, shift);
		if (twin !== undefined) { if (flight === 1) lit.add(twin); else flying.push(peak); }
		if (peak.hop < from) continue;
		const { x, y } = lane(peak);
		low.pen.fillStyle = twin !== undefined ? matched : shift === null ? fresh : known;
		dot(low.pen, x, y, radius);
	}
	song.peaks.forEach((peak, i) => {
		const { x, y } = spot(peak);
		pen.fillStyle = lit.has(i) ? matched : known;
		dot(pen, x, y, lit.has(i) ? radius * 1.25 : radius);
	});
	const air = drawFlight().pen, [above, below] = [within("song"), within("heard")];
	air.fillStyle = pen.fillStyle = matched;
	for (const peak of flying) {
		const start = lane(peak), end = spot({ hop: peak.hop + shift!, bin: peak.bin }), t = easeInOut(flight);
		const height = below.top + start.y;
		dot(air, below.left + start.x + (end.x - start.x) * t, height + (above.top + end.y - height) * t, radius * 1.25);
	}
	if (shift !== null && flight === 1) {
		const { x } = spot({ hop: listening.hop + shift, bin: 9 }), top = Math.floor((listening.hop + shift) / ROW_HOPS) * row;
		pen.fillRect(x, top + 2, 2, row - 4);
	}
});
