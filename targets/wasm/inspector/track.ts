export interface Track {
	step: number;
	hz: Float64Array;
	peaks: { frame: number; bin: number; power: number }[];
	edges: { id: number; points: number[] }[];
}
