// Follows one match while audio plays (the Listen and spectrogram pages).
//
// After each audio block Olaf reports every offset (reference time minus stream time) that enough
// fingerprints agree on. Music that repeats gives wrong offsets too, and for a moment a wrong one
// can lead. The right offset keeps being reported while the audio plays, so each report adds its
// fingerprints to its offset's score, scores fade with stream time, and the page follows the
// highest score. It waits until an offset has been reported twice and switches only to a clearly
// higher score. The live matcher checks a match before it reports one, so for that one the
// page sets minReports to 1. A report past the end of the reference is left out. match_tracker_test.mjs picked
// the settings below on the built-in recording.
const BUCKET = 0.5; // seconds: offsets this close count as the same
const HALF_LIFE = 2; // seconds of stream time for a score to halve
const SWITCH = 1.25; // another offset needs this many times the score to take over
const MIN_REPORTS = 2; // a lone report can be a repeat elsewhere in the music

export class MatchTracker {
	constructor({ length = Infinity, minReports = MIN_REPORTS } = {}) {
		this.length = length;
		this.minReports = minReports;
		this.reset();
	}

	reset() {
		this.offsets = new Map(); // bucket -> { score, reports, delta, match }
		this.current = null; // the bucket the page follows
		this.clock = 0; // latest stream time reported: reports of one block can go back in time
	}

	// Takes one match report (olaf_wasm.js) and returns the followed offset:
	// { delta, score, match } with delta = reference time - stream time, or null.
	add(match) {
		const now = Math.max(this.clock, match.query_time_stop);
		const fade = Math.pow(0.5, (now - this.clock) / HALF_LIFE);
		this.clock = now;
		for (const [key, entry] of this.offsets) {
			entry.score *= fade;
			if (entry.score < 1) this.offsets.delete(key);
		}
		if (match.reference_time_stop <= this.length + BUCKET) {
			const delta = match.reference_time_start - match.query_time_start;
			const key = Math.round(delta / BUCKET);
			const entry = this.offsets.get(key) ?? { score: 0, reports: 0 };
			Object.assign(entry, { score: entry.score + match.match_count, reports: entry.reports + 1, delta, match });
			this.offsets.set(key, entry);
		}
		let best = null;
		for (const [key, entry] of this.offsets) {
			if (entry.reports >= this.minReports && (best === null || entry.score > this.offsets.get(best).score)) best = key;
		}
		const current = this.offsets.get(this.current);
		if (best !== null && (!current || this.offsets.get(best).score > current.score * SWITCH)) this.current = best;
		if (!this.offsets.has(this.current)) this.current = null;
		return this.current === null ? null : this.offsets.get(this.current);
	}
}
