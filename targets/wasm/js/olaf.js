// Creates the Olaf AudioWorklet node. The wasm module is fetched here, on the
// main thread (worklets cannot fetch), and handed to the processor. With
// visualize the node also posts spectra and event points (see olaf_processor.js).
export function createOlafNode(audioContext, { visualize = false } = {}) {
	return createNode(audioContext, { name: "olaf-processor", script: "olaf_processor.js", wasm: "olaf.wasm", build: "`zig build web`" }, { visualize });
}

// Creates a node that posts the same messages from olaf-next (rust/olaf-next).
export function createOlafNextNode(audioContext) {
	return createNode(audioContext, { name: "olaf-next-processor", script: "olaf_next_processor.js", wasm: "olaf-next.wasm", build: "rust/wasm/build_site.sh" });
}

async function createNode(audioContext, { name, script, wasm, build }, options = {}) {
	const [wasmBytes] = await Promise.all([
		fetch(new URL(wasm, import.meta.url)).then((response) => {
			if (!response.ok) throw new Error("fetching " + wasm + " failed: " + response.status + " (run " + build + ")");
			return response.arrayBuffer();
		}),
		audioContext.audioWorklet.addModule(new URL(script, import.meta.url).href),
	]);
	return new AudioWorkletNode(audioContext, name, {
		numberOfInputs: 1,
		numberOfOutputs: 0,
		processorOptions: { wasmBytes, ...options },
	});
}
