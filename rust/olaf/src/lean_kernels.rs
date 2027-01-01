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

#[cfg(all(test, not(target_arch = "xtensa")))]
mod tests {
    use super::{amplify, block_tops};

    #[test]
    fn amplify_scales_each_sample_by_gain() {
        let mut out = [9.0f32; 3];
        amplify(&[16384, -16384, 0], 1, &mut out);
        assert_eq!(out.map(f32::to_bits), [0.5f32, -0.5, 0.0].map(f32::to_bits));
        amplify(&[8192, -8192, 100], 2, &mut out);
        assert_eq!(
            out.map(f32::to_bits),
            [0.5f32, -0.5, 200.0 / 32768.0].map(f32::to_bits)
        );
    }

    #[test]
    fn block_tops_reports_each_block_maximum_and_the_highest() {
        let mut blocks = [[0.0f32; 8]; 3];
        blocks[0][3] = 2.0;
        blocks[1][7] = 8.0;
        blocks[1][0] = 4.0;
        blocks[2][0] = 1.0;
        let mut tops = [u32::MAX; 3];
        let highest = block_tops(&blocks, &mut tops);
        assert_eq!(tops, [2.0f32.to_bits(), 8.0f32.to_bits(), 1.0f32.to_bits()]);
        assert_eq!(highest, 8.0f32.to_bits());
    }

    #[test]
    fn block_tops_of_silent_blocks_is_zero() {
        let mut tops = [u32::MAX; 2];
        assert_eq!(block_tops(&[[0.0; 8]; 2], &mut tops), 0);
        assert_eq!(tops, [0, 0]);
    }
}
