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

use crate::listener::i16_sample;

pub fn amplify(samples: &[i16], gain: u16, out: &mut [f32]) {
    for (out, &sample) in out.iter_mut().zip(samples) {
        *out = i16_sample(sample, gain);
    }
}

#[cfg(any(lean_engine, test))]
pub fn block_tops(blocks: &[[f32; 8]], tops: &mut [u32]) -> u32 {
    blocks.iter().zip(tops).fold(0, |highest, (block, top)| {
        *top = block.iter().fold(0, |top, v| top.max(v.to_bits()));
        highest.max(*top)
    })
}
