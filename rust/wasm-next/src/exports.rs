// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

use std::cell::RefCell;

use olaf::ep_extractor::EventPoint;
use olaf::matcher::Match;

use crate::Module;

const INPUT_CAPACITY: usize = 4096;

#[link(wasm_import_module = "env")]
extern "C" {
    fn on_match(
        match_count: i32,
        query_start: f32,
        query_stop: f32,
        reference_start: f32,
        reference_stop: f32,
    );
    fn on_peak(hop: i32, bin: i32);
}

fn show(peak: &EventPoint) {
    // SAFETY: a plain call into JavaScript with numbers only.
    unsafe { on_peak(peak.time_index, peak.frequency_bin) }
}

fn report(m: &Match<'_>) {
    // SAFETY: a plain call into JavaScript with numbers only.
    unsafe {
        on_match(
            m.match_count,
            m.query_start,
            m.query_stop,
            m.reference_start,
            m.reference_stop,
        );
    }
}

struct Stream {
    module: Module<fn(&Match<'_>)>,
    input: Vec<f32>,
}

thread_local! {
    static STREAM: RefCell<Option<Stream>> = const { RefCell::new(None) };
}

/// Starts a stream at `sample_rate` Hz. Returns where to write its samples,
/// at most 4096 at a time, or null when the rate isn't supported.
#[no_mangle]
pub extern "C" fn start(sample_rate: u32) -> *mut f32 {
    let on_match: fn(&Match<'_>) = report;
    let Some(module) = Module::new(sample_rate, on_match) else {
        return core::ptr::null_mut();
    };
    let input = vec![0.0; INPUT_CAPACITY];
    STREAM.with_borrow_mut(|stream| stream.insert(Stream { module, input }).input.as_mut_ptr())
}

/// Matches the first `len` samples written to the input and returns how
/// many blocks were matched so far.
#[no_mangle]
pub extern "C" fn push(len: usize) -> usize {
    STREAM.with_borrow_mut(|stream| match stream {
        Some(Stream { module, input }) => module.push(&input[..len.min(INPUT_CAPACITY)], show),
        None => 0,
    })
}
