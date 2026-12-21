// Follows one match while audio plays (the Listen and spectrogram pages).
//
// Olaf reports every offset that enough fingerprints agree on, so music that repeats can give a
// wrong spot as many votes as the right one for a moment. While the audio plays at normal speed
// the right offset (reference time minus stream time) stays the same, and wrong ones move around.
// So each report votes for its offset, votes fade over a few seconds, and the page follows the
// offset with the most votes, once at least two reports have named it. A report that would put
// the position past the end of the reference is left out.
const BUCKET = 0.5; // seconds: offsets this close count as the same
const HALF_LIFE = 6; // seconds of stream time for a vote to lose half its weight
const MIN_REPORTS = 2; // a lone report can be a repeat elsewhere in the music

export class MatchTracker {
	constructor({ length = Infinity } = {}) {
		this.length = length;
		this.reset();
	}

	reset() {
		this.offsets = new Map(); // bucket -> { score, delta, at, match }
	}

	// Takes one match report (olaf_wasm.js) and returns the followed one:
	// { delta, score, match } with delta = reference time - stream time, or null.
	add(match) {
		const now = match.query_time_stop;
		const delta = match.reference_time_start - match.query_time_start;
		if (match.reference_time_stop > this.length + BUCKET) return this.best();
		for (const [key, entry] of this.offsets) {
			entry.score *= Math.pow(0.5, Math.max(0, now - entry.at) / HALF_LIFE);
			entry.at = now;
			if (entry.score < 1) this.offsets.delete(key);
		}
		const key = Math.round(delta / BUCKET);
		const entry = this.offsets.get(key) ?? { score: 0, reports: 0 };
		Object.assign(entry, { score: entry.score + match.match_count, reports: entry.reports + 1, delta, at: now, match });
		this.offsets.set(key, entry);
		return this.best();
	}

	best() {
		let best = null;
		for (const entry of this.offsets.values()) {
			if (entry.reports >= MIN_REPORTS && (!best || entry.score > best.score)) best = entry;
		}
		return best;
	}
}
