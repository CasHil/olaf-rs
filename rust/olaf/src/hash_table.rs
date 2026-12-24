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

// This file follows c-algorithms hash-table.c, which carries this notice:
//
// Copyright (c) 2005-2008, Simon Howard
//
// Permission to use, copy, modify, and/or distribute this software
// for any purpose with or without fee is hereby granted, provided
// that the above copyright notice and this permission notice appear
// in all copies.
//
// THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL
// WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
// AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR
// CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM
// LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT,
// NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN
// CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

//! Chained hash table with the iteration order of Simon Howard's
//! c-algorithms `hash-table.c`, which the C matcher uses.
//!
//! Result order among equal match counts depends on that iteration order, so
//! this keeps its prime sizes, its growth rule (enlarge when more than a
//! third full) and its chains (new entries at the head).

use alloc::{vec, vec::Vec};

const PRIMES: [u32; 24] = [
    193,
    389,
    769,
    1543,
    3079,
    6151,
    12_289,
    24_593,
    49_157,
    98_317,
    196_613,
    393_241,
    786_433,
    1_572_869,
    3_145_739,
    6_291_469,
    12_582_917,
    25_165_843,
    50_331_653,
    100_663_319,
    201_326_611,
    402_653_189,
    805_306_457,
    1_610_612_741,
];

/// No entry: the end of a chain, or an empty bucket.
const NIL: u32 = u32::MAX;

/// A key split in halves, so a node is aligned to its value, not to eight
/// bytes: on a 32-bit microcontroller that saves the padding of every node.
struct Node<V> {
    key_low: u32,
    key_high: u32,
    value: V,
    next: u32,
}

impl<V> Node<V> {
    fn new(key: u64, value: V, next: u32) -> Node<V> {
        #[expect(clippy::cast_possible_truncation, reason = "the low half")]
        let key_low = key as u32;
        Node {
            key_low,
            key_high: (key >> 32) as u32,
            value,
            next,
        }
    }

    fn key(&self) -> u64 {
        (u64::from(self.key_high) << 32) + u64::from(self.key_low)
    }
}

/// Nodes per slab chunk.
const CHUNK: usize = 64;

/// Node storage in fixed chunks. A growing `Vec` would at times hold twice
/// the nodes it needs, and for a moment old and new buffers both; chunks
/// keep the peak at the nodes in use plus one chunk.
struct Slab<V> {
    chunks: Vec<Vec<Node<V>>>,
    len: usize,
}

impl<V> Slab<V> {
    fn push(&mut self, node: Node<V>) {
        if self.len.is_multiple_of(CHUNK) {
            self.chunks.push(Vec::with_capacity(CHUNK));
        }
        let last = self.chunks.len() - 1;
        self.chunks[last].push(node);
        self.len += 1;
    }
}

impl<V> core::ops::Index<usize> for Slab<V> {
    type Output = Node<V>;
    fn index(&self, i: usize) -> &Node<V> {
        &self.chunks[i / CHUNK][i % CHUNK]
    }
}

impl<V> core::ops::IndexMut<usize> for Slab<V> {
    fn index_mut(&mut self, i: usize) -> &mut Node<V> {
        &mut self.chunks[i / CHUNK][i % CHUNK]
    }
}

/// A `u64`-keyed table. Like the C table, each bucket is a singly linked
/// chain with new entries at its head. The nodes live in one slab and freed
/// nodes are reused, so memory stays at the peak number of entries plus four
/// bytes per bucket, which matters on a microcontroller.
pub struct HashTable<V> {
    heads: Vec<u32>,
    nodes: Slab<V>,
    free: u32,
    entries: u32,
    prime_index: usize,
    /// Buckets per entry the table keeps at least (3 in c-algorithms).
    spread: u32,
}

/// Buckets after the `prime_index`-th enlargement: the next prime, and ten
/// per entry once the primes run out, as in c-algorithms.
fn bucket_count(prime_index: usize, entries: u32) -> usize {
    match PRIMES.get(prime_index) {
        Some(&p) => p as usize,
        None => entries as usize * 10,
    }
}

/// The slab index of a node. A table never holds 2^32 entries: the
/// buckets alone would not fit in memory.
fn node_id(i: usize) -> u32 {
    u32::try_from(i).expect("fewer than 2^32 entries")
}

#[inline]
fn hash(key: u64) -> u32 {
    ((key ^ (key >> 32)) & 0xFFFF_FFFF) as u32
}

impl<V> Default for HashTable<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> HashTable<V> {
    /// An empty table of 193 buckets.
    #[must_use]
    pub fn new() -> HashTable<V> {
        Self::with_spread(3)
    }

    /// An empty table that grows once it has fewer than `spread` buckets
    /// per entry. c-algorithms (and [`Self::new`]) keep three; one needs a
    /// third of the bucket memory at the cost of longer chains. The order
    /// of [`Self::iter`] depends on it.
    #[must_use]
    pub fn with_spread(spread: u32) -> HashTable<V> {
        HashTable {
            heads: vec![NIL; PRIMES[0] as usize],
            nodes: Slab {
                chunks: Vec::new(),
                len: 0,
            },
            free: NIL,
            entries: 0,
            prime_index: 0,
            spread,
        }
    }

    fn index(&self, key: u64) -> usize {
        (hash(key) % node_id(self.heads.len())) as usize
    }

    fn enlarge(&mut self) {
        self.prime_index += 1;
        let size = bucket_count(self.prime_index, self.entries);
        let old = core::mem::replace(&mut self.heads, vec![NIL; size]);
        // Walk each old chain from its head, linking every entry at the head
        // of its new chain, as the C table does.
        for head in old {
            let mut n = head;
            while n != NIL {
                let next = self.nodes[n as usize].next;
                let i = self.index(self.nodes[n as usize].key());
                self.nodes[n as usize].next = self.heads[i];
                self.heads[i] = n;
                n = next;
            }
        }
    }

    /// The value for `key`, read-only.
    #[must_use]
    pub fn get(&self, key: u64) -> Option<&V> {
        let mut n = self.heads[self.index(key)];
        while n != NIL {
            if self.nodes[n as usize].key() == key {
                return Some(&self.nodes[n as usize].value);
            }
            n = self.nodes[n as usize].next;
        }
        None
    }

    /// The value for `key`.
    pub fn get_mut(&mut self, key: u64) -> Option<&mut V> {
        let mut n = self.heads[self.index(key)];
        while n != NIL {
            if self.nodes[n as usize].key() == key {
                return Some(&mut self.nodes[n as usize].value);
            }
            n = self.nodes[n as usize].next;
        }
        None
    }

    /// Inserts a key that is not in the table yet.
    pub fn insert_new(&mut self, key: u64, value: V) {
        if u64::from(self.entries) * u64::from(self.spread) >= self.heads.len() as u64 {
            self.enlarge();
        }
        let i = self.index(key);
        let next = self.heads[i];
        let n = if self.free == NIL {
            self.nodes.push(Node::new(key, value, next));
            node_id(self.nodes.len - 1)
        } else {
            let n = self.free;
            self.free = self.nodes[n as usize].next;
            self.nodes[n as usize] = Node::new(key, value, next);
            n
        };
        self.heads[i] = n;
        self.entries += 1;
    }

    /// Visits every entry in C iteration order: bucket by bucket, each chain
    /// from its head.
    pub fn iter(&self) -> impl Iterator<Item = (u64, &V)> {
        let node = |n: u32| (n != NIL).then(|| &self.nodes[n as usize]);
        self.heads
            .iter()
            .flat_map(move |&head| core::iter::successors(node(head), move |at| node(at.next)))
            .map(|at| (at.key(), &at.value))
    }

    /// Removes the entries for which `remove` returns true.
    pub fn remove_where(&mut self, mut remove: impl FnMut(&V) -> bool) {
        for bucket in 0..self.heads.len() {
            self.remove_from(bucket, &mut remove);
        }
    }

    fn remove_from(&mut self, bucket: usize, remove: &mut impl FnMut(&V) -> bool) {
        let mut prev = NIL;
        let mut n = self.heads[bucket];
        while n != NIL {
            let next = self.nodes[n as usize].next;
            if remove(&self.nodes[n as usize].value) {
                self.unlink(bucket, prev, n);
            } else {
                prev = n;
            }
            n = next;
        }
    }

    fn unlink(&mut self, bucket: usize, prev: u32, n: u32) {
        let next = self.nodes[n as usize].next;
        if prev == NIL {
            self.heads[bucket] = next;
        } else {
            self.nodes[prev as usize].next = next;
        }
        self.nodes[n as usize].next = self.free;
        self.free = n;
        self.entries -= 1;
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries as usize
    }

    /// Buckets per entry the table keeps at least.
    #[cfg(test)]
    pub(crate) fn spread(&self) -> u32 {
        self.spread
    }

    /// Whether the table is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colliding_keys_share_a_chain() {
        crate::test_util::time_limited(|| {
            let mut t = HashTable::new();
            // 193 buckets: these three land in the same one.
            for (i, key) in [5u64, 5 + 193, 5 + 2 * 193].into_iter().enumerate() {
                t.insert_new(key, i);
            }
            assert_eq!(t.len(), 3);
            assert_eq!(t.get_mut(5).copied(), Some(0));
            assert_eq!(t.get_mut(5 + 193).copied(), Some(1));
            assert_eq!(t.get_mut(5 + 2 * 193).copied(), Some(2));
            assert_eq!(t.get_mut(6), None);
            assert_eq!(t.get(5 + 193).copied(), Some(1));
            assert_eq!(t.get(6), None);
            t.remove_where(|&v| v == 1);
            assert_eq!(t.len(), 2);
            assert_eq!(t.get_mut(5 + 193), None);
            t.insert_new(7, 9);
            assert_eq!(t.get_mut(7).copied(), Some(9));
            assert_eq!(t.get_mut(5 + 2 * 193).copied(), Some(2));
            let mut keys: Vec<u64> = t.iter().map(|(k, _)| k).collect();
            keys.sort_unstable();
            assert_eq!(keys, [5, 7, 5 + 2 * 193]);
        });
    }

    #[test]
    fn grows_and_keeps_every_entry() {
        crate::test_util::time_limited(|| {
            let mut t = HashTable::new();
            for key in 0..5000u64 {
                t.insert_new(key * 7919, key);
            }
            assert_eq!(t.len(), 5000);
            for key in 0..5000u64 {
                assert_eq!(t.get_mut(key * 7919).copied(), Some(key));
            }
        });
    }

    fn filled(spread: u32, entries: u64) -> HashTable<u64> {
        let mut t = HashTable::with_spread(spread);
        for key in 0..entries {
            t.insert_new(key, key);
        }
        t
    }

    #[test]
    fn spread_sets_when_the_table_grows() {
        crate::test_util::time_limited(|| {
            for (spread, grows_at) in [(3, 65), (1, 193)] {
                let mut t = filled(spread, grows_at);
                assert_eq!(t.heads.len(), 193, "spread {spread}");
                t.insert_new(1000, 0);
                assert_eq!(t.heads.len(), 389, "spread {spread}");
            }
        });
    }

    #[test]
    fn bucket_counts() {
        assert_eq!(bucket_count(0, 0), 193);
        assert_eq!(bucket_count(1, 100), 389);
        assert_eq!(bucket_count(PRIMES.len(), 7), 70);
    }
}
