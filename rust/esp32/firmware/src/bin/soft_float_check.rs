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

#![no_std]
#![no_main]

use core::ops::{Add, Mul};

use esp_backtrace as _;
use esp_hal::main;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

core::arch::global_asm!(include_str!("../../../../olaf/asm/soft_float_riscv32.S"));

extern "C" {
    fn olaf_soft_add(a: u32, b: u32) -> u32;
    fn olaf_soft_multiply(a: u32, b: u32) -> u32;
}

const ROUNDS: u32 = 300_000;
const EDGES: [u32; 12] = [
    0, 1, 0x7f_ffff, 0x80_0000, 0x80_0001, 0x3f80_0000, 0x3f7f_ffff, 0x4b7f_ffff, 0x4b80_0000, 0x7f7f_ffff,
    0x7f80_0000, 0x7fc0_0000,
];

fn same(a: u32, b: u32) -> bool {
    let (x, y) = (f32::from_bits(a), f32::from_bits(b));
    // SAFETY: both routines follow the C calling convention and touch no memory but the stack.
    let ours = unsafe { [olaf_soft_add(a, b), olaf_soft_multiply(a, b)] };
    let theirs = [x.add(y), x.mul(y)];
    let mut fine = true;
    for (ours, theirs) in ours.into_iter().zip(theirs) {
        fine &= ours == theirs.to_bits() || (theirs.is_nan() && f32::from_bits(ours).is_nan());
    }
    if !fine {
        println!("{:08x} {:08x}: {:08x?}, not {:08x?}", a, b, ours, theirs.map(f32::to_bits));
    }
    fine
}

#[main]
fn main() -> ! {
    let _peripherals = esp_hal::init(esp_hal::Config::default());
    println!("[OLAF] selftest start");
    let mut wrong = 0u32;
    for a in EDGES {
        for b in EDGES {
            for signs in 0..4 {
                wrong += u32::from(!same(a | (signs << 31), b | ((signs >> 1) << 31)));
            }
        }
    }
    let mut state = 7u32;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    for _ in 0..ROUNDS {
        let (a, any) = (next(), next());
        let near = (a & 0xff80_0000).wrapping_add(((any >> 23) % 60) << 23).wrapping_sub(30 << 23);
        for b in [any, near ^ (any & 0x807f_ffff), near ^ (any & 0x807f_f000), a ^ (1 << 31) ^ (any & 0xff)] {
            wrong += u32::from(!same(a, b));
        }
        if wrong > 20 {
            break;
        }
    }
    println!("soft float: {} differences", wrong);
    println!("[OLAF] selftest done");
    loop {}
}
