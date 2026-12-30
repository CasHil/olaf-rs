import { LENGTH, loadPeaks } from "./listening.ts";
import { openPage } from "./listen_page.ts";

interface Note { start: number; end: number; pitch: number }
const HIGHEST = 0.82, SAME_PITCH = 0.013, GAP = 0.2, SHORTEST = 0.06;
const canvas = document.getElementById("song") as HTMLCanvasElement;
const player = document.getElementById("player") as HTMLAudioElement;
const marker = document.getElementById("marker")!;
const colour = (name: string) => getComputedStyle(canvas).getPropertyValue(name);

const notes: Note[] = [];
for (const { time, pitch } of await loadPeaks()) {
	if (pitch > HIGHEST) continue;
	const held = notes.findLast((note) => Math.abs(note.pitch - pitch) < SAME_PITCH && time - note.end < GAP);
	if (held) held.end = time;
	else notes.push({ start: time, end: time + SHORTEST, pitch });
}

let shown = 0;
let from: number | null = null;
const wide = () => canvas.clientWidth > 700;
const perSecond = () => wide() ? 104 : 58;
const needle = () => wide() ? canvas.clientWidth / 2 - Math.min(520, canvas.clientWidth / 2 - 20) : 20;

openPage(({ position }) => {
	const { clientWidth: width, clientHeight: height } = canvas, scale = devicePixelRatio;
	if (canvas.width !== Math.round(width * scale)) [canvas.width, canvas.height] = [Math.round(width * scale), Math.round(height * scale)];
	const pen = canvas.getContext("2d")!, thick = wide() ? 9 : 7;
	from = position === null ? null : Math.min(from ?? position, position);
	const reach = (wide() ? 380 : 130) / perSecond();
	const goal = position === null ? 0 : Math.max(0, position - reach);
	shown += Math.abs(goal - shown) < 0.02 ? goal - shown : (goal - shown) * 0.12;
	const x = (time: number) => needle() + (time - shown) * perSecond();
	const y = (pitch: number) => height - thick - (pitch / HIGHEST) * (height - 2 * thick);
	pen.setTransform(scale, 0, 0, scale, 0, 0);
	pen.clearRect(0, 0, width, height);
	pen.lineWidth = thick;
	pen.lineCap = "round";
	const stroke = (note: Note, until: number, ink: string) => {
		pen.strokeStyle = ink;
		pen.beginPath();
		pen.moveTo(x(note.start), y(note.pitch));
		pen.lineTo(x(until), y(note.pitch));
		pen.stroke();
	};
	const [quiet, indigo, sunflower] = [colour("--quiet"), colour("--indigo"), colour("--sunflower")];
	for (const note of notes) {
		stroke(note, note.end, quiet);
		if (position === null || note.start > position || note.end < from!) continue;
		stroke(note, Math.min(position, note.end), position < note.end + 0.15 ? sunflower : indigo);
	}
	marker.hidden = position === null;
	if (position === null) return;
	marker.style.transform = `translateX(${x(position)}px)`;
	marker.firstElementChild!.textContent = `${position.toFixed(1)} s`;
}, { position: false });

canvas.addEventListener("click", ({ offsetX }) => {
	player.currentTime = Math.min(LENGTH, Math.max(0, shown + (offsetX - needle()) / perSecond()));
	void player.play();
});
