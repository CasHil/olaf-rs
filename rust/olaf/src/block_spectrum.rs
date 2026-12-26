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

use crate::ep_extractor::BINS;
use crate::lean_kernels::amplify;
#[cfg(lean_engine)]
pub use lean::LeanBlock as Front;
#[cfg(not(lean_engine))]
pub use plain::PlainBlock as Front;

pub const BLOCK: usize = 1024;

pub trait Sample: Copy {
    type Gain: Copy;
    fn amplify(samples: &[Self], gain: Self::Gain, out: &mut [f32]);
}

impl Sample for f32 {
    type Gain = ();
    fn amplify(samples: &[f32], (): (), out: &mut [f32]) {
        out.copy_from_slice(samples);
    }
}

impl Sample for i16 {
    type Gain = u16;
    fn amplify(samples: &[i16], gain: u16, out: &mut [f32]) {
        amplify(samples, gain, out);
    }
}

pub trait BlockSpectrum: Sized {
    fn new(hop: usize) -> Option<Self>;
    fn fill<S: Sample>(&mut self, samples: &[S], gain: S::Gain) -> usize;
    fn is_full(&self) -> bool;
    fn power(&mut self, power: &mut [f32; BINS]);
    fn advance(&mut self);
}

#[cfg(not(lean_engine))]
mod plain {
    use super::{BlockSpectrum, Sample, BINS, BLOCK};
    use crate::pffft::Pffft;
    use crate::window::HAMMING_1024;
    use alloc::{vec, vec::Vec};

    pub struct PlainBlock {
        samples: Vec<f32>,
        filled: usize,
        hop: usize,
        fft: Pffft,
        input: Vec<f32>,
        output: Vec<f32>,
    }

    impl BlockSpectrum for PlainBlock {
        fn new(hop: usize) -> Option<Self> {
            Some(PlainBlock {
                samples: vec![0.0; BLOCK],
                filled: BLOCK - hop,
                hop,
                fft: Pffft::new(BLOCK)?,
                input: vec![0.0; BLOCK],
                output: vec![0.0; BLOCK],
            })
        }

        fn fill<S: Sample>(&mut self, samples: &[S], gain: S::Gain) -> usize {
            let room = &mut self.samples[self.filled..];
            let take = samples.len().min(room.len());
            S::amplify(&samples[..take], gain, &mut room[..take]);
            self.filled += take;
            take
        }

        fn is_full(&self) -> bool {
            self.filled == BLOCK
        }

        fn power(&mut self, power: &mut [f32; BINS]) {
            for ((x, &s), &w) in self.input.iter_mut().zip(&self.samples).zip(&HAMMING_1024) {
                *x = s * w;
            }
            self.fft.forward(&self.input, &mut self.output);
            for (p, c) in power.iter_mut().zip(self.output.chunks_exact(2)) {
                *p = c[0] * c[0] + c[1] * c[1];
            }
        }

        fn advance(&mut self) {
            self.samples.copy_within(self.hop.., 0);
            self.filled = BLOCK - self.hop;
        }
    }
}

#[cfg(lean_engine)]
mod lean {
    use super::{BlockSpectrum, Sample, BINS, BLOCK};
    use crate::lane_fft::LaneFft;
    use alloc::{vec, vec::Vec};

    const QUARTER: usize = BLOCK / 4;

    pub struct LeanBlock {
        quarters: Vec<[f32; QUARTER]>,
        oldest: usize,
        filled: usize,
        hop: usize,
        fft: LaneFft,
    }

    impl BlockSpectrum for LeanBlock {
        fn new(hop: usize) -> Option<Self> {
            Some(LeanBlock {
                quarters: vec![[0.0; QUARTER]; 4],
                oldest: 0,
                filled: BLOCK - hop,
                hop,
                fft: LaneFft::new(),
            })
        }

        fn fill<S: Sample>(&mut self, samples: &[S], gain: S::Gain) -> usize {
            let mut rest = samples;
            while !rest.is_empty() && !self.is_full() {
                let quarter = (self.oldest + self.filled / QUARTER) % 4;
                let room = &mut self.quarters[quarter][self.filled % QUARTER..];
                let take = rest.len().min(room.len());
                S::amplify(&rest[..take], gain, &mut room[..take]);
                self.filled += take;
                rest = &rest[take..];
            }
            samples.len() - rest.len()
        }

        fn is_full(&self) -> bool {
            self.filled == BLOCK
        }

        fn power(&mut self, power: &mut [f32; BINS]) {
            let quarters = core::array::from_fn(|q| &self.quarters[(self.oldest + q) % 4]);
            self.fft.power(quarters, power);
        }

        fn advance(&mut self) {
            if self.hop.is_multiple_of(QUARTER) {
                self.oldest = (self.oldest + self.hop / QUARTER) % 4;
            } else {
                self.quarters.as_flattened_mut().copy_within(self.hop.., 0);
            }
            self.filled = BLOCK - self.hop;
        }
    }
}
