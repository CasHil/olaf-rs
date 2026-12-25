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

use core::ops::{Add, Mul, Neg, Sub};

const SIGN: u32 = 1 << 31;

#[derive(Clone, Copy, Default)]
#[repr(transparent)]
pub struct SoftF32(u32);

impl From<f32> for SoftF32 {
    #[inline]
    fn from(value: f32) -> SoftF32 {
        SoftF32(value.to_bits())
    }
}

impl From<SoftF32> for f32 {
    #[inline]
    fn from(value: SoftF32) -> f32 {
        f32::from_bits(value.0)
    }
}

#[cfg(target_arch = "riscv32")]
mod routines {
    core::arch::global_asm!(include_str!("../asm/soft_float_riscv32.S"));

    macro_rules! routine {
        ($name:ident, $symbol:literal) => {
            #[inline(always)]
            pub fn $name(a: u32, b: u32) -> u32 {
                let result;
                // SAFETY: the routine changes only a0 and the registers named here.
                unsafe {
                    core::arch::asm!(
                        concat!("call ", $symbol),
                        inlateout("a0") a => result,
                        in("a1") b,
                        out("ra") _, out("t0") _, out("t1") _, out("t2") _, out("t3") _,
                        out("t4") _, out("t5") _, out("t6") _,
                    );
                }
                result
            }
        };
    }

    routine!(add, "olaf_soft_add");
    routine!(multiply, "olaf_soft_multiply");
}

#[cfg(not(target_arch = "riscv32"))]
mod routines {
    use super::SIGN;

    fn is_ordinary(exponent: u32) -> bool {
        exponent.wrapping_sub(1) < 254
    }

    #[inline(never)]
    pub fn multiply(a: u32, b: u32) -> u32 {
        let (ea, eb) = (a >> 23 & 0xff, b >> 23 & 0xff);
        if !is_ordinary(ea) || !is_ordinary(eb) {
            return slow_multiply(a, b);
        }
        let (ma, mb) = (a << 8 | SIGN, b << 8 | SIGN);
        let mut high = ((u64::from(ma) * u64::from(mb)) >> 32) as u32;
        let mut exponent = (ea + eb).wrapping_sub(126);
        let mut low = ma.wrapping_mul(mb);
        if high & SIGN == 0 {
            high = high << 1 | low >> 31;
            low <<= 1;
            exponent = exponent.wrapping_sub(1);
        }
        if exponent.wrapping_sub(1) >= 253 {
            return slow_multiply(a, b);
        }
        let discarded = high & 0xff;
        let mut rounded = ((exponent - 1) << 23) + (high >> 8);
        if discarded > 0x80 || (discarded == 0x80 && (low != 0 || rounded & 1 != 0)) {
            rounded += 1;
        }
        (a ^ b) & SIGN | rounded
    }

    #[cold]
    #[inline(never)]
    fn slow_multiply(a: u32, b: u32) -> u32 {
        (f32::from_bits(a) * f32::from_bits(b)).to_bits()
    }

    #[inline(never)]
    pub fn add(a: u32, b: u32) -> u32 {
        let (mut large, mut small) = (a, b);
        if large << 1 < small << 1 {
            (large, small) = (small, large);
        }
        let (el, es) = (large >> 23 & 0xff, small >> 23 & 0xff);
        if !is_ordinary(el) || es == 0 {
            return slow_add(a, b);
        }
        let shift = el - es;
        if shift > 25 {
            return large;
        }
        let ml = (large << 8 | SIGN) >> 2;
        let aligned = (small << 8 | SIGN) >> 2;
        let ms = aligned >> shift;
        let lost = u32::from(ms << shift != aligned);
        let (mut exponent, mut mantissa, mut below) = (el, ml + ms, lost);
        if (large ^ small) & SIGN == 0 {
            let carry = mantissa >> 30;
            below |= mantissa & carry;
            mantissa >>= carry;
            exponent += carry;
        } else {
            mantissa = ml - ms - lost;
            if mantissa == 0 {
                return 0;
            }
            let shift = mantissa.leading_zeros() - 2;
            if exponent <= shift {
                return slow_add(a, b);
            }
            mantissa <<= shift;
            exponent -= shift;
        }
        if exponent >= 254 {
            return slow_add(a, b);
        }
        let discarded = mantissa & 0x3f;
        let mut rounded = ((exponent - 1) << 23) + (mantissa >> 6);
        if discarded > 0x20 || (discarded == 0x20 && (below != 0 || rounded & 1 != 0)) {
            rounded += 1;
        }
        large & SIGN | rounded
    }

    #[cold]
    #[inline(never)]
    fn slow_add(a: u32, b: u32) -> u32 {
        (f32::from_bits(a) + f32::from_bits(b)).to_bits()
    }
}
use routines::{add, multiply};

impl Add for SoftF32 {
    type Output = SoftF32;
    #[inline]
    fn add(self, other: SoftF32) -> SoftF32 {
        SoftF32(add(self.0, other.0))
    }
}

impl Sub for SoftF32 {
    type Output = SoftF32;
    #[inline]
    #[expect(
        clippy::suspicious_arithmetic_impl,
        reason = "flips the sign of the second number"
    )]
    fn sub(self, other: SoftF32) -> SoftF32 {
        SoftF32(add(self.0, other.0 ^ SIGN))
    }
}

impl Mul for SoftF32 {
    type Output = SoftF32;
    #[inline]
    fn mul(self, other: SoftF32) -> SoftF32 {
        SoftF32(multiply(self.0, other.0))
    }
}

impl Neg for SoftF32 {
    type Output = SoftF32;
    #[inline]
    fn neg(self) -> SoftF32 {
        SoftF32(self.0 ^ SIGN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(state: &mut u64) -> u32 {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*state >> 32) as u32
    }

    fn agrees(a: u32, b: u32) {
        let (x, y) = (f32::from_bits(a), f32::from_bits(b));
        for (name, soft, hard) in [("+", add(a, b), x + y), ("*", multiply(a, b), x * y)] {
            assert!(
                soft == hard.to_bits() || (hard.is_nan() && f32::from_bits(soft).is_nan()),
                "{a:#x} {name} {b:#x}: {soft:#x}, not {:#x}",
                hard.to_bits()
            );
        }
    }

    #[test]
    fn rounds_like_the_hardware() {
        let mut state = 7;
        let special = [
            0,
            1,
            0x7f_ffff,
            0x80_0000,
            0x80_0001,
            0x3f80_0000,
            0x3f7f_ffff,
            0x4b7f_ffff,
            0x4b80_0000,
            0x7f7f_ffff,
            0x7f80_0000,
            0x7fc0_0000,
        ];
        for (a, b) in special.into_iter().flat_map(|a| special.map(|b| (a, b))) {
            for signs in 0..4 {
                agrees(a | signs << 31, b | signs >> 1 << 31);
            }
        }
        for _ in 0..ROUNDS {
            let a = next(&mut state);
            let any = next(&mut state);
            agrees(a, any);
            let near = (a & 0xff80_0000)
                .wrapping_add(((any >> 23) % 60) << 23)
                .wrapping_sub(30 << 23);
            agrees(a, near ^ any & 0x807f_ffff);
            agrees(a & 0xffff_f000, near ^ any & 0x807f_f000);
            agrees(a, a ^ SIGN ^ (any & 0xff));
        }
    }

    const ROUNDS: usize = if cfg!(debug_assertions) {
        1_000_000
    } else {
        20_000_000
    };
}
