import { LENGTH, loadPeaks } from "./listening.ts";
import { openPage } from "./listen_page.ts";

const print = document.getElementById("print")!;
const TURNS = 19, INNER = 3, OUTER = 92, PIECES = 420, STEPS = 7, QUIETEST = 0.13;
const peaks = await loadPeaks();
const seconds = LENGTH / PIECES;
const loudness = Array.from({ length: PIECES }, (_, i) => peaks.filter(({ time }) => Math.abs(time - (i + 0.5) * seconds) < seconds).length);
const quiet = [...loudness].sort((a, b) => a - b)[Math.floor(PIECES * QUIETEST)]!;

function ridge(at: number): string {
	const out = Math.sqrt(at), angle = out * TURNS * 2 * Math.PI - Math.PI / 2;
	const radius = INNER + out * (OUTER - INNER);
	const x = radius * 0.8 * Math.cos(angle), y = radius * Math.sin(angle);
	const bend = 1 - out * 0.72, ripple = 1 - out * 0.8;
	const dx = 5 * Math.sin(y / 17 + 0.6) * bend + 2.2 * Math.sin((x + y) / 11) * ripple;
	const dy = 6 * Math.sin(x / 19 + 1.1) * bend + 2 * Math.cos((x - y) / 13) * ripple;
	return `${(x + dx).toFixed(2)} ${(y + dy).toFixed(2)}`;
}

const pieces = loudness.map((loud, i) => {
	const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
	const until = loud <= quiet ? 0.45 : 1;
	path.setAttribute("d", "M" + Array.from({ length: STEPS }, (_, step) => ridge((i + (until * step) / (STEPS - 1)) / PIECES)).join("L"));
	return path;
});
print.append(...pieces);

let last = -1;
const TIP = 5;
openPage(({ phase, position }) => {
	if (phase !== "found") {
		last = -1;
		pieces.forEach((piece) => piece.setAttribute("class", phase === "listening" ? "" : "heard"));
	}
	if (position === null) return;
	const at = Math.min(PIECES - 1, Math.floor(position / seconds));
	const from = last < 0 || at < last ? Math.max(0, at - Math.round(0.5 / seconds)) : Math.max(0, last - TIP);
	for (let i = from; i <= at; i++) pieces[i]!.setAttribute("class", i > at - TIP ? "now" : "heard");
	last = at;
});
