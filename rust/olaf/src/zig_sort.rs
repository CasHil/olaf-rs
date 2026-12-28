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

//! The `qsort` of Zig's libc, as the C browser module (built with zig for
//! `wasm32-wasi`) sorts: Zig 0.17's `std.sort.pdqContext`, a pattern-defeating
//! quicksort. It is not stable, so items that compare equal end up in an
//! order of its own. The C code sorts event points and match results with
//! comparators that have ties, so a byte-exact WebAssembly build has to sort
//! the same way. glibc's `qsort` (the desktop builds) is a stable merge
//! sort instead.
//!
//! A line-by-line port of `lib/std/sort/pdq.zig` and the insertion and heap
//! sorts it falls back on (`lib/std/sort.zig`), Zig 0.17.1. Zig is MIT
//! licensed: Copyright (c) Zig contributors.
#![allow(
    clippy::similar_names,
    clippy::many_single_char_names,
    reason = "keeps Zig's names, to compare line by line"
)]

/// Sorts `items` so that no item is `less` than the one before it, in the
/// order Zig's `qsort` leaves them. `less(a, b)` is `compare(a, b) < 0`.
pub fn sort<T>(items: &mut [T], mut less: impl FnMut(&T, &T) -> bool) {
    let mut s = Sorter {
        items,
        less: &mut less,
    };
    let len = s.items.len();
    s.pdq(len);
}

struct Sorter<'s, T, L: FnMut(&T, &T) -> bool> {
    items: &'s mut [T],
    less: &'s mut L,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hint {
    Increasing,
    Decreasing,
    Unknown,
}

#[derive(Clone, Copy)]
struct Range {
    a: usize,
    b: usize,
    limit: usize,
    leftmost: bool,
    balanced: bool,
    partitioned: bool,
}

enum Step {
    Sorted,
    Again(Range),
    Split { larger: Range, smaller: Range },
}

const MAX_INSERTION: usize = 24;

impl<T, L: FnMut(&T, &T) -> bool> Sorter<'_, T, L> {
    fn lt(&mut self, a: usize, b: usize) -> bool {
        (self.less)(&self.items[a], &self.items[b])
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.items.swap(a, b);
    }

    /// `pdqContext(0, b, context)`: libc's `qsort` sorts whole arrays.
    fn pdq(&mut self, b: usize) {
        let max_limit = if b > 0 { b.ilog2() as usize } else { 0 };
        let mut stack = [Range {
            a: 0,
            b,
            limit: max_limit,
            leftmost: true,
            balanced: true,
            partitioned: true,
        }; usize::BITS as usize];
        let mut pending = 1;
        while pending > 0 {
            pending -= 1;
            match self.pdq_step(stack[pending]) {
                Step::Sorted => {}
                Step::Again(range) => {
                    stack[pending] = range;
                    pending += 1;
                }
                Step::Split { larger, smaller } => {
                    stack[pending] = larger;
                    stack[pending + 1] = smaller;
                    pending += 2;
                }
            }
        }
    }

    fn pdq_step(&mut self, mut range: Range) -> Step {
        let len = range.b - range.a;
        if len <= MAX_INSERTION {
            if range.leftmost {
                self.insertion(range.a, range.b);
            } else {
                self.unguarded_insertion(range.a, range.b);
            }
            return Step::Sorted;
        }
        if range.limit == 0 {
            self.heap(range.a, range.b);
            return Step::Sorted;
        }
        if !range.balanced {
            self.break_patterns(range.a, range.b);
            range.limit -= 1;
        }
        let mut pivot = 0;
        let mut hint = self.chose_pivot(range.a, range.b, &mut pivot);
        if hint == Hint::Decreasing {
            self.reverse_range(range.a, range.b);
            pivot = (range.b - 1) - (pivot - range.a);
            hint = Hint::Increasing;
        }
        if range.balanced
            && range.partitioned
            && hint == Hint::Increasing
            && self.partial_insertion_sort(range.a, range.b)
        {
            return Step::Sorted;
        }
        if range.a > 0 && !self.lt(range.a - 1, pivot) {
            range.a = self.partition_equal(range.a, range.b, pivot);
            return Step::Again(range);
        }
        let mut mid = pivot;
        let partitioned = self.partition(range.a, range.b, &mut mid);
        let left = Range {
            b: mid,
            partitioned,
            ..range
        };
        let right = Range {
            a: mid + 1,
            leftmost: false,
            partitioned,
            ..range
        };
        let (left_len, right_len) = (left.b - left.a, right.b - right.a);
        let (mut smaller, mut larger) = if left_len < right_len {
            (left, right)
        } else {
            (right, left)
        };
        smaller.balanced = true;
        larger.balanced = left_len.min(right_len) >= len / 8;
        Step::Split { larger, smaller }
    }

    /// `std.sort.insertionContext`.
    fn insertion(&mut self, a: usize, b: usize) {
        for i in a + 1..b {
            let mut j = i;
            while j > a && self.lt(j, j - 1) {
                self.swap(j, j - 1);
                j -= 1;
            }
        }
    }

    fn unguarded_insertion(&mut self, a: usize, b: usize) {
        for i in a + 1..b {
            let mut j = i;
            while self.lt(j, j - 1) {
                self.swap(j, j - 1);
                j -= 1;
            }
        }
    }

    /// `std.sort.heapContext`.
    fn heap(&mut self, a: usize, b: usize) {
        let mut i = a + (b - a) / 2;
        while i > a {
            i -= 1;
            self.sift_down(a, i, b);
        }
        i = b;
        while i > a {
            i -= 1;
            self.swap(a, i);
            self.sift_down(a, a, i);
        }
    }

    fn sift_down(&mut self, a: usize, target: usize, b: usize) {
        let mut cur = target;
        while let Some(child) = (cur - a).checked_mul(2) {
            let mut child = child + a + 1;
            if child >= b {
                break;
            }
            let next_child = child + 1;
            if next_child < b && self.lt(child, next_child) {
                child = next_child;
            }
            if self.lt(child, cur) {
                break;
            }
            self.swap(child, cur);
            cur = child;
        }
    }

    fn partition(&mut self, a: usize, b: usize, pivot: &mut usize) -> bool {
        const BLOCK: usize = 64;
        self.swap(a, *pivot);
        let mut i = a + 1;
        let mut j = b - 1;
        while i <= j && self.lt(i, a) {
            i += 1;
        }
        while i <= j && !self.lt(j, a) {
            j -= 1;
        }
        if i > j {
            self.swap(j, a);
            *pivot = j;
            return true;
        }
        self.swap(i, j);
        i += 1;
        j -= 1;

        let mut offsets_l = [0u8; BLOCK];
        let mut offsets_r = [0u8; BLOCK];
        let mut offsets_l_base = i;
        let mut offsets_r_base = j;
        let mut num_l = 0usize;
        let mut num_r = 0usize;
        let mut start_l = 0usize;
        let mut start_r = 0usize;
        while i <= j {
            let num_unknown = j + 1 - i;
            let left_split = match (num_l, num_r) {
                (0, 0) => BLOCK.min(num_unknown / 2),
                (0, _) => BLOCK.min(num_unknown),
                _ => 0,
            };
            let right_split = if num_r == 0 {
                BLOCK.min(num_unknown - left_split)
            } else {
                0
            };
            for k in 0..left_split {
                offsets_l[num_l] = u8::try_from(k).expect("k < 64"); // INFALLIBLE: k < BLOCK
                num_l += usize::from(!self.lt(i + k, a));
            }
            i += left_split;
            for k in 0..right_split {
                offsets_r[num_r] = u8::try_from(k).expect("k < 64"); // INFALLIBLE: k < BLOCK
                num_r += usize::from(self.lt(j - k, a));
            }
            j -= right_split;
            let num = num_l.min(num_r);
            for m in 0..num {
                self.swap(
                    offsets_l_base + usize::from(offsets_l[start_l + m]),
                    offsets_r_base - usize::from(offsets_r[start_r + m]),
                );
            }
            num_l -= num;
            num_r -= num;
            start_l += num;
            start_r += num;
            if num_l == 0 {
                start_l = 0;
                offsets_l_base = i;
            }
            if num_r == 0 {
                start_r = 0;
                offsets_r_base = j;
            }
        }
        if num_l > 0 {
            while num_l > 0 {
                num_l -= 1;
                self.swap(offsets_l_base + usize::from(offsets_l[start_l + num_l]), j);
                j -= 1;
            }
            i = j + 1;
        }
        if num_r > 0 {
            while num_r > 0 {
                num_r -= 1;
                self.swap(offsets_r_base - usize::from(offsets_r[start_r + num_r]), i);
                i += 1;
            }
            j = i - 1;
        }
        self.swap(j, a);
        *pivot = j;
        false
    }

    fn partition_equal(&mut self, a: usize, b: usize, pivot: usize) -> usize {
        self.swap(a, pivot);
        let mut i = a + 1;
        let mut j = b - 1;
        loop {
            while i <= j && !self.lt(a, i) {
                i += 1;
            }
            while i <= j && self.lt(a, j) {
                j -= 1;
            }
            if i > j {
                break;
            }
            self.swap(i, j);
            i += 1;
            j -= 1;
        }
        i
    }

    fn partial_insertion_sort(&mut self, a: usize, b: usize) -> bool {
        const MAX_STEPS: usize = 5;
        const SHORTEST_SHIFTING: usize = 50;
        let mut i = a + 1;
        for _ in 0..MAX_STEPS {
            while i < b && !self.lt(i, i - 1) {
                i += 1;
            }
            if i == b {
                return true;
            }
            if b - a < SHORTEST_SHIFTING {
                return false;
            }
            self.swap(i, i - 1);
            let mut j = i - 1;
            while j > a && self.lt(j, j - 1) {
                self.swap(j, j - 1);
                j -= 1;
            }
            j = i + 1;
            while j < b && self.lt(j, j - 1) {
                self.swap(j, j - 1);
                j += 1;
            }
        }
        false
    }

    fn break_patterns(&mut self, a: usize, b: usize) {
        let len = b - a;
        if len < 8 {
            return;
        }
        let mut rand = len as u64;
        let modulus = (len as u64).next_power_of_two();
        let mut i = a + (len / 4) * 2 - 1;
        while i <= a + (len / 4) * 2 + 1 {
            rand ^= rand << 13;
            rand ^= rand >> 7;
            rand ^= rand << 17;
            #[expect(clippy::cast_possible_truncation, reason = "below len")]
            let mut other = (rand & (modulus - 1)) as usize;
            if other >= len {
                other -= len;
            }
            self.swap(i, a + other);
            i += 1;
        }
    }

    fn chose_pivot(&mut self, a: usize, b: usize, pivot: &mut usize) -> Hint {
        const SHORTEST_NINTHER: usize = 50;
        const MAX_SWAPS: usize = 4 * 3;
        let len = b - a;
        let i = a + len / 4;
        let j = a + len / 4 * 2;
        let k = a + len / 4 * 3;
        let mut swaps = 0;
        if len >= 8 {
            if len >= SHORTEST_NINTHER {
                self.sort3(i - 1, i, i + 1, &mut swaps);
                self.sort3(j - 1, j, j + 1, &mut swaps);
                self.sort3(k - 1, k, k + 1, &mut swaps);
            }
            self.sort3(i, j, k, &mut swaps);
        }
        *pivot = j;
        match swaps {
            0 => Hint::Increasing,
            MAX_SWAPS => Hint::Decreasing,
            _ => Hint::Unknown,
        }
    }

    fn sort3(&mut self, a: usize, b: usize, c: usize, swaps: &mut usize) {
        if self.lt(b, a) {
            *swaps += 1;
            self.swap(b, a);
        }
        if self.lt(c, b) {
            *swaps += 1;
            self.swap(c, b);
        }
        if self.lt(b, a) {
            *swaps += 1;
            self.swap(b, a);
        }
    }

    fn reverse_range(&mut self, a: usize, b: usize) {
        let mut i = a;
        let mut j = b - 1;
        while i < j {
            self.swap(i, j);
            i += 1;
            j -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// Cases recorded from Zig 0.17.1 (rust/zig-sort-cases/record_cases.zig): a
    /// line `pdq|heap|heap3 keys...`, then the line `pdq|heap|heap3 indexes...` with the
    /// original positions in the order Zig left them.
    const CASES: &str = include_str!("../../zig-sort-cases/cases.txt");

    fn numbers(line: &str) -> (&str, Vec<i64>) {
        let mut words = line.split(' ');
        let kind = words.next().expect("kind");
        (kind, words.map(|w| w.parse().expect("number")).collect())
    }

    fn by_key(a: &(i64, i64), b: &(i64, i64)) -> bool {
        a.0 < b.0
    }

    fn heap(items: &mut [(i64, i64)], from: usize) {
        let len = items.len();
        Sorter {
            items,
            less: &mut by_key,
        }
        .heap(from, len);
    }

    #[test]
    fn orders_ties_as_zig_does() {
        crate::test_util::time_limited(|| {
            let lines: Vec<&str> = CASES.lines().collect();
            let mut checked = 0;
            for pair in lines.chunks_exact(2) {
                let (kind, keys) = numbers(pair[0]);
                let (_, expected) = numbers(pair[1]);
                let mut items: Vec<(i64, i64)> = keys.iter().copied().zip(0..).collect();
                match kind {
                    "heap" => heap(&mut items, 0),
                    "heap3" => heap(&mut items, 3),
                    _ => sort(&mut items, by_key),
                }
                let order: Vec<i64> = items.iter().map(|i| i.1).collect();
                assert_eq!(order, expected, "{kind} {} keys", keys.len());
                checked += 1;
            }
            assert_eq!(checked, 205);
        });
    }

    const GENERATED: &str = include_str!("../../zig-sort-cases/generated.txt");

    fn next(x: &mut u64) -> u64 {
        *x ^= *x << 13;
        *x ^= *x >> 7;
        *x ^= *x << 17;
        *x
    }

    fn fnv(h: u32, b: u8) -> u32 {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    }

    /// The inputs of rust/zig-sort-cases/record_generated.zig.
    fn keys(pattern: u64, n: u64, seed: u64) -> Vec<i64> {
        let mut x = 0x9E37_79B9_7F4A_7C15 ^ (seed * 1_000_003 + n * 31 + pattern);
        (0..n)
            .map(|i| {
                let r = next(&mut x);
                let v = match pattern {
                    0 => r % 4,
                    1 => r % (4 * n + 1),
                    4 => (n - i) / 3,
                    5 => i % 8,
                    6 => i.min(n - i),
                    8 => 7,
                    11 => r % 2,
                    13 => (n - i) / 2,
                    7 if r.is_multiple_of(16) => r % (n + 1),
                    9 if i % 2 == 1 => n + i,
                    10 if i % 7 == 3 => n - i + 1,
                    12 if r.is_multiple_of(3) => 0,
                    14 if i % 5 == 0 => n,
                    2 | 7 | 9 | 12 => i,
                    _ => n - i,
                };
                i64::try_from(v).expect("small")
            })
            .collect()
    }

    #[test]
    fn orders_generated_inputs_as_zig_does() {
        crate::test_util::time_limited(|| {
            let mut checked = 0;
            for line in GENERATED.lines() {
                let f: Vec<&str> = line.split(' ').collect();
                let (pattern, n, seed) = (
                    f[0].parse().expect("pattern"),
                    f[1].parse().expect("n"),
                    f[2].parse().expect("seed"),
                );
                let expected = u32::from_str_radix(f[3], 16).expect("hash");
                let mut items: Vec<(i64, u32)> =
                    keys(pattern, n, seed).into_iter().zip(0..).collect();
                sort(&mut items, |a, b| a.0 < b.0);
                assert!(items.windows(2).all(|w| w[0].0 <= w[1].0), "{line}");
                let order = items.iter().flat_map(|(_, i)| i.to_le_bytes());
                let h = order.fold(0x811c_9dc5, fnv);
                assert_eq!(h, expected, "pattern {pattern}, {n} items, seed {seed}");
                checked += 1;
            }
            assert_eq!(checked, 4740);
        });
    }

    #[test]
    fn pdq_step_decrements_limit_when_unbalanced_and_clears_leftmost_on_right() {
        let mut items: Vec<(i64, i64)> = (0..30).rev().zip(0..).collect();
        let mut sorter = Sorter {
            items: &mut items,
            less: &mut by_key,
        };
        let Step::Split { larger, smaller } = sorter.pdq_step(Range {
            a: 0,
            b: 30,
            limit: 3,
            leftmost: true,
            balanced: false,
            partitioned: false,
        }) else {
            panic!("expected split");
        };
        assert_eq!(larger.limit, 2);
        assert_eq!(smaller.limit, 2);
        let (left, right) = if larger.a == 0 {
            (larger, smaller)
        } else {
            (smaller, larger)
        };
        assert_eq!(left.a, 0);
        assert!(left.leftmost);
        assert!(right.a > 0);
        assert!(!right.leftmost);
    }
}
