import { LENGTH, loadPeaks } from "./listening.ts";
import { openPage } from "./listen_page.ts";

const flake = document.getElementById("flake")!;
const ARMS = 6, RINGS = 11, INNER = 15, OUTER = 94;
const PER_ARM = LENGTH / ARMS, PER_RING = PER_ARM / RINGS;
const peaks = await loadPeaks();
const counts = Array.from({ length: ARMS * RINGS }, (_, i) => peaks.filter(({ time }) => Math.floor(time / PER_RING) === i).length);
const [least, most] = [Math.min(...counts), Math.max(...counts)];

const line = (d: string) => {
	const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
	path.setAttribute("d", d);
	return path;
};
const parts = counts.map((count, i) => {
	const arm = Math.floor(i / RINGS), ring = i % RINGS;
	const step = (OUTER - INNER) / RINGS, at = INNER + ring * step;
	const reach = Math.min((3 + 21 * ((count - least) / (most - least))) * Math.sin(Math.PI * (0.16 + 0.76 * ((ring + 1) / RINGS))), at * 0.6);
	const [out, side] = [reach * 0.5, reach * 0.866];
	const part = line(`M0 ${-at}V${-(at + step)}M${-side} ${-(at + step * 0.5 + out)}L0 ${-(at + step * 0.5)}L${side} ${-(at + step * 0.5 + out)}`);
	part.setAttribute("transform", `rotate(${arm * 60})`);
	return part;
});
const hub = line(`M0 -${INNER}L${INNER * 0.866} -${INNER / 2}V${INNER / 2}L0 ${INNER}L-${INNER * 0.866} ${INNER / 2}V-${INNER / 2}Z`);
flake.append(hub, ...parts);

let last = -1;
openPage(({ phase, position }) => {
	hub.setAttribute("class", phase === "listening" ? "" : "heard");
	if (phase !== "found") {
		last = -1;
		parts.forEach((part) => part.setAttribute("class", phase === "listening" ? "" : "heard"));
	}
	if (position === null) return;
	const at = Math.min(parts.length - 1, Math.floor(position / PER_RING));
	const from = last < 0 || at < last ? Math.max(0, at - 1) : last;
	for (let i = from; i <= at; i++) parts[i]!.setAttribute("class", i === at ? "now" : "heard");
	last = at;
});
