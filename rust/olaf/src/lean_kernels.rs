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

#[cfg(target_arch = "xtensa")]
mod kernels {
    core::arch::global_asm!(include_str!("../asm/integer_esp32.S"));

    extern "C" {
        fn olaf_amplify(samples: *const i16, out: *mut f32, count: usize, gain: u32);
        fn olaf_block_tops(values: *const f32, tops: *mut u32, blocks: usize) -> u32;
    }

    pub fn amplify(samples: &[i16], gain: u16, out: &mut [f32]) {
        assert!(samples.len() == out.len());
        // SAFETY: both slices have the length the routine is given.
        unsafe {
            olaf_amplify(
                samples.as_ptr(),
                out.as_mut_ptr(),
                samples.len(),
                gain.into(),
            )
        }
    }

    pub fn block_tops(blocks: &[[f32; 8]], tops: &mut [u32]) -> u32 {
        assert!(blocks.len() == tops.len());
        // SAFETY: the routine reads that many blocks and writes as many tops.
        unsafe { olaf_block_tops(blocks.as_ptr().cast(), tops.as_mut_ptr(), blocks.len()) }
    }
}

#[cfg(not(target_arch = "xtensa"))]
mod kernels {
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
}

pub use kernels::amplify;
#[cfg(any(lean_engine, test))]
pub use kernels::block_tops;
