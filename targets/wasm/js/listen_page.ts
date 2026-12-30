import { Listening, type Phase } from "./listening.ts";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const STATUS: Record<Phase, string> = {
	idle: "",
	listening: "Olaf is listening. Now play the recording.",
	found: "",
	blocked: "Olaf can’t hear anything, because this page may not use the microphone. Allow it in your browser and try again.",
};

interface Words { position?: boolean }

export function openPage(draw: (listening: Listening) => void, words: Words = {}): Listening {
	const log = $("log"), toggle = $("toggle"), status = $("status"), found = $("found");
	const player = $<HTMLAudioElement>("player"), play = $("play");

	const lines = (matcher: Listening["active"][number]) => {
		const { position, agree, after } = listening.reading(matcher);
		const both = listening.active.length > 1;
		if (position === null) return both ? [matcher.name + " is still listening"] : [];
		const where = `${position.toFixed(1)} seconds into the recording`, how = `${agree} fingerprints agree`;
		if (both) return [`${matcher.name} found it in ${after!.toFixed(1)} seconds`];
		if (words.position === false) return [`Found in ${after!.toFixed(1)} seconds`];
		return [where, `Found in ${after!.toFixed(1)} seconds, ${how}`];
	};
	const answer = () => {
		const texts = listening.phase === "found" ? listening.active.flatMap(lines) : [];
		while (found.children.length > texts.length) found.lastElementChild!.remove();
		while (found.children.length < texts.length) found.append(document.createElement("p"));
		texts.forEach((text, i) => { found.children[i]!.textContent = text; });
	};

	const update = () => {
		document.body.dataset.phase = listening.phase;
		toggle.textContent = listening.active.length ? "Stop" : "Start listening";
		status.textContent = listening.phase === "listening" && !player.paused ? "Olaf is listening." : STATUS[listening.phase];
		answer();
		document.body.toggleAttribute("data-both", listening.chosen.length > 1);
		draw(listening);
	};

	const listening = new Listening(update, (line) => {
		const row = document.createElement("p");
		row.textContent = line;
		log.append(row);
		log.scrollTop = log.scrollHeight;
	});

	const tick = () => {
		if (listening.phase === "found") answer();
		draw(listening);
		requestAnimationFrame(tick);
	};

	toggle.addEventListener("click", () => { void (listening.active.length ? listening.stop() : listening.start()); });
	for (const choice of document.querySelectorAll<HTMLInputElement>("[name=matcher]")) {
		choice.addEventListener("change", () => { void listening.choose(choice.value); });
	}
	play.addEventListener("click", () => { void (player.paused ? player.play() : player.pause()); });
	for (const event of ["play", "pause", "ended"]) {
		player.addEventListener(event, () => { play.textContent = player.paused ? "Play recording" : "Pause recording"; update(); });
	}
	$("reports").addEventListener("click", ({ currentTarget }) => {
		log.hidden = !log.hidden;
		(currentTarget as HTMLElement).textContent = log.hidden ? "Show every report" : "Hide the reports";
	});
	void fetch(player.src).then((r) => r.blob()).then((clip) => { if (player.paused) player.src = URL.createObjectURL(clip); });

	update();
	tick();
	return listening;
}
