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
//
// Derived from PFFFT, Copyright (c) 2013 Julien Pommier, and FFTPACK; their license is in ../src/lane_fft.rs.

import { writeFileSync } from "node:fs";
import { join } from "node:path";

const FLOAT_REGISTERS = 16;
const LAST_OFFSET = 1020;
const LATENCY = { load: 2, math: 4, store: 0, bump: 0 } as const;

type Kind = keyof typeof LATENCY;
type Pointer = { register: string; stride: number; far?: string };
type Operation = {
  kind: Kind;
  name: string;
  inputs: Operation[];
  pointer?: Pointer;
  offset: number;
  phase: number;
};
type Schedule = { order: Operation[]; cycles: number };

function mulberry(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

type Complex = { re: Operation; im: Operation };

class Kernel {
  readonly operations: Operation[] = [];
  readonly pointers: Pointer[] = [];
  phase = 0;

  private add(kind: Kind, name: string, inputs: Operation[], pointer?: Pointer, offset = 0) {
    const operation = { kind, name, inputs, pointer, offset, phase: this.phase };
    this.operations.push(operation);
    return operation;
  }

  pointer(register: string, stride: number, far?: string): Pointer {
    const pointer = { register, stride, far };
    this.pointers.push(pointer);
    return pointer;
  }

  load(pointer: Pointer, offset: number) {
    return this.add("load", "lsi", [], pointer, offset);
  }

  store(value: Operation, pointer: Pointer, offset: number) {
    this.add("store", "ssi", [value], pointer, offset);
  }

  plus(a: Operation, b: Operation) {
    return this.add("math", "add.s", [a, b]);
  }

  minus(a: Operation, b: Operation) {
    return this.add("math", "sub.s", [a, b]);
  }

  times(a: Operation, b: Operation) {
    return this.add("math", "mul.s", [a, b]);
  }

  bumpWherePossible() {
    for (const pointer of this.pointers) {
      if (pointer.stride < 0) this.add("bump", "addi", [], pointer);
    }
  }
}

function offsetAfter(pointer: Pointer, bumped: Set<Pointer>, offset: number): number {
  return bumped.has(pointer) ? offset - pointer.stride : offset;
}

function reachable(offset: number, pointer: Pointer, isStore: boolean): boolean {
  return (offset >= 0 && offset <= LAST_OFFSET) || (isStore && offset === 1024 && !!pointer.far);
}

function trySchedule(kernel: Kernel, random: () => number, limit: number): Schedule | undefined {
  const { operations } = kernel;
  const users = new Map<Operation, number>(operations.map((o) => [o, 0]));
  for (const o of operations) for (const i of new Set(o.inputs)) users.set(i, users.get(i)! + 1);
  const depth = new Map<Operation, number>();
  for (const o of [...operations].reverse()) {
    const later = operations.filter((u) => u.inputs.includes(o)).map((u) => depth.get(u) ?? 0);
    depth.set(o, LATENCY[o.kind] + Math.max(0, ...later));
  }
  const left = new Set(operations);
  const readyAt = new Map<Operation, number>();
  const bumped = new Set<Pointer>();
  const order: Operation[] = [];
  const [pressureWeight, depthWeight, phaseWeight, stallWeight, noise] = [
    random() * 6, random() * 1.5, random() * 8, 1 + random() * 6, random() * 6,
  ];
  let [clock, live] = [0, 0];
  while (left.size > 0) {
    let best: { o: Operation; score: number; start: number; live: number } | undefined;
    for (const o of left) {
      if (o.inputs.some((i) => left.has(i))) continue;
      if (o.pointer) {
        const last = [...left].every((u) => u === o || u.pointer !== o.pointer);
        const offset = offsetAfter(o.pointer, bumped, o.offset);
        if (o.kind === "bump") {
          const valid = [...left].every(
            (u) => u === o || u.pointer !== o.pointer ||
              reachable(u.offset - o.pointer!.stride, o.pointer!, u.kind === "store"),
          );
          if (!valid) continue;
        } else if (o.pointer.stride > 0 && o.offset === 0 && !last) continue;
        else if (!reachable(offset, o.pointer, o.kind === "store")) continue;
      }
      const freed = [...new Set(o.inputs)].filter((i) => users.get(i) === 1).length;
      const after = live - freed + (o.kind === "load" || o.kind === "math" ? 1 : 0);
      if (after > FLOAT_REGISTERS) continue;
      const start = Math.max(clock, ...o.inputs.map((i) => readyAt.get(i)!));
      if (start + left.size > limit) continue;
      const score = pressureWeight * (after - live) * (live / 16) - depthWeight * depth.get(o)! +
        phaseWeight * o.phase + stallWeight * (start - clock) + noise * random();
      if (!best || score < best.score) best = { o, score, start, live: after };
    }
    if (!best) return undefined;
    const { o } = best;
    left.delete(o);
    order.push(o);
    clock = best.start + 1;
    live = best.live;
    for (const i of new Set(o.inputs)) users.set(i, users.get(i)! - 1);
    readyAt.set(o, best.start + Math.max(1, LATENCY[o.kind]));
    if (o.pointer && o.pointer.stride !== 0 && (o.kind === "bump" || (o.pointer.stride > 0 && o.offset === 0))) {
      bumped.add(o.pointer);
    }
  }
  return { order, cycles: clock };
}

function schedule(kernel: Kernel, name: string, tries: number): Schedule {
  kernel.bumpWherePossible();
  const random = mulberry(1);
  let best: Schedule | undefined;
  for (let i = 0; i < tries; i++) {
    const found = trySchedule(kernel, random, best ? best.cycles - 1 : Infinity);
    if (found) best = found;
    if (best && best.cycles === kernel.operations.length) break;
  }
  if (!best) throw new Error(`${name}: no order fits ${FLOAT_REGISTERS} registers`);
  console.log(`${name}: ${kernel.operations.length} instructions, ${best.cycles} modelled cycles`);
  return best;
}

function emit({ order }: Schedule): string[] {
  const lastUse = new Map<Operation, Operation>();
  for (const o of order) for (const i of o.inputs) lastUse.set(i, o);
  const free = Array.from({ length: FLOAT_REGISTERS }, (_, i) => `f${i}`).reverse();
  const registers = new Map<Operation, string>();
  const bumped = new Set<Pointer>();
  return order.map((o) => {
    const inputs = o.inputs.map((i) => registers.get(i)!);
    for (const i of new Set(o.inputs)) if (lastUse.get(i) === o) free.push(registers.get(i)!);
    let result = "";
    if (o.kind === "load" || o.kind === "math") {
      result = free.pop()!;
      registers.set(o, result);
      if (!lastUse.has(o)) throw new Error("unused result");
    }
    if (o.kind === "math") return `${o.name} ${result}, ${inputs.join(", ")}`;
    const pointer = o.pointer!;
    if (o.kind === "bump") {
      bumped.add(pointer);
      return `addi ${pointer.register}, ${pointer.register}, ${pointer.stride}`;
    }
    const value = o.kind === "load" ? result : inputs[0];
    const offset = offsetAfter(pointer, bumped, o.offset);
    if (pointer.stride > 0 && o.offset === 0) {
      bumped.add(pointer);
      return `${o.kind === "load" ? "lsip" : "ssip"} ${value}, ${pointer.register}, ${pointer.stride}`;
    }
    if (offset > LAST_OFFSET) return `ssx ${value}, ${pointer.register}, ${pointer.far}`;
    return `${o.name} ${value}, ${pointer.register}, ${offset}`;
  });
}

function timesConjugate(k: Kernel, a: Complex, w: Complex): Complex {
  return {
    re: k.plus(k.times(a.re, w.re), k.times(a.im, w.im)),
    im: k.minus(k.times(a.im, w.re), k.times(a.re, w.im)),
  };
}

function timesPlain(k: Kernel, a: Complex, w: Complex): Complex {
  return {
    re: k.minus(k.times(a.re, w.re), k.times(a.im, w.im)),
    im: k.plus(k.times(a.im, w.re), k.times(a.re, w.im)),
  };
}

function complexOf(k: Kernel, pointer: Pointer, offset: number): Complex {
  return { re: k.load(pointer, offset), im: k.load(pointer, offset + 4) };
}

type Four = [Operation, Operation, Operation, Operation];

function head(k: Kernel, a: Four, out: Pointer, ido: number) {
  const odd = k.plus(a[1], a[3]);
  const even = k.plus(a[0], a[2]);
  k.store(k.plus(odd, even), out, 0);
  k.store(k.minus(a[0], a[2]), out, 4 * (2 * ido - 1));
  k.store(k.minus(a[3], a[1]), out, 4 * (2 * ido));
  k.store(k.minus(even, odd), out, 4 * (4 * ido - 1));
}

function tail(k: Kernel, a: Four, minusHalfRoot: Operation, out: Pointer, ido: number) {
  const ti = k.times(minusHalfRoot, k.plus(a[1], a[3]));
  const tr = k.times(minusHalfRoot, k.minus(a[3], a[1]));
  k.store(k.plus(tr, a[0]), out, 4 * (ido - 1));
  k.store(k.minus(a[0], tr), out, 4 * (3 * ido - 1));
  k.store(k.minus(ti, a[2]), out, 4 * ido);
  k.store(k.plus(ti, a[2]), out, 4 * (3 * ido));
}

function middle(
  k: Kernel,
  [a, b, c, d]: [Complex, Complex, Complex, Complex],
  up: [Pointer, number],
  down: [Pointer, number],
  gap: number,
) {
  const tr1 = k.plus(b.re, d.re);
  const tr4 = k.minus(d.re, b.re);
  const ti1 = k.plus(b.im, d.im);
  const ti4 = k.minus(b.im, d.im);
  const tr2 = k.plus(a.re, c.re);
  const tr3 = k.minus(a.re, c.re);
  const ti2 = k.plus(a.im, c.im);
  const ti3 = k.minus(a.im, c.im);
  k.store(k.plus(tr1, tr2), up[0], up[1]);
  k.store(k.plus(ti1, ti2), up[0], up[1] + 4);
  k.store(k.plus(ti4, tr3), up[0], up[1] + gap);
  k.store(k.plus(tr4, ti3), up[0], up[1] + gap + 4);
  k.store(k.minus(tr3, ti4), down[0], down[1]);
  k.store(k.minus(tr4, ti3), down[0], down[1] + 4);
  k.store(k.minus(tr2, tr1), down[0], down[1] + gap);
  k.store(k.minus(ti1, ti2), down[0], down[1] + gap + 4);
}

function section(name: string, body: string[]): string {
  return [
    `.section .rwtext.${name}, "ax", @progbits`,
    ".align 4",
    `.global ${name}`,
    `.type ${name}, @function`,
    `${name}:`,
    "entry a1, 32",
    ...body,
    "retw.n",
    `.size ${name}, . - ${name}`,
    "",
  ].join("\n");
}

function firstTwoPasses(): string {
  const k = new Kernel();
  const quarters = ["a2", "a3", "a4", "a5"].map((r) => k.pointer(r, 16));
  const window = k.pointer("a6", 64);
  const twiddles = k.pointer("a9", 0);
  const out = k.pointer("a7", 64);
  const butterfly = (t: number): Four => {
    const [a0, a1, a2, a3] = quarters.map((quarter, m) =>
      k.times(k.load(quarter, 256 * t), k.load(window, 4 * (4 * t + m)))) as Four;
    const odd = k.plus(a1, a3);
    const even = k.plus(a0, a2);
    return [k.plus(odd, even), k.minus(a0, a2), k.minus(a3, a1), k.minus(even, odd)];
  };
  const w = (m: number) => complexOf(k, twiddles, 4 + 8 * m);
  const z = (a: Four): Complex => ({ re: a[1], im: a[2] });
  k.phase = 0;
  const b = butterfly(1);
  const d = butterfly(3);
  const [b1, d1] = [timesConjugate(k, z(b), w(0)), timesConjugate(k, z(d), w(2))];
  k.phase = 1;
  const a = butterfly(0);
  k.phase = 2;
  const c = butterfly(2);
  const c1 = timesConjugate(k, z(c), w(1));
  head(k, [a[0], b[0], c[0], d[0]], out, 4);
  tail(k, [a[3], b[3], c[3], d[3]], k.load(twiddles, 0), out, 4);
  middle(k, [z(a), b1, c1, d1], [out, 4], [out, 20], 32);
  for (const o of k.operations) {
    const early = (x: Operation) => x.inputs.length > 0 && x.inputs.every((i) => i.phase === 0);
    if (early(o)) o.phase = 0;
  }
  return section("olaf_first_two_passes", [
    "l32i a9, a1, 32",
    "movi.n a10, 16",
    "1:",
    "addi.n a10, a10, -1",
    ...emit(schedule(k, "first two passes", 60000)),
    "bnez a10, 1b",
  ]);
}

function pass(ido: number): string {
  const edges = new Kernel();
  const [input, out, constant] = [edges.pointer("a2", 0), edges.pointer("a3", 0), edges.pointer("a4", 0)];
  const read = (i: number) => [0, 1, 2, 3].map((m) => edges.load(input, 256 * m + 4 * i)) as Four;
  head(edges, read(0), out, ido);
  tail(edges, read(ido - 1), edges.load(constant, 0), out, ido);

  const k = new Kernel();
  const [from, up, down, twiddles] = [
    k.pointer("a2", 8), k.pointer("a3", 8), k.pointer("a5", -8), k.pointer("a4", 24),
  ];
  const z = [0, 1, 2, 3].map((m) => complexOf(k, from, 256 * m));
  const w = [0, 1, 2].map((m) => complexOf(k, twiddles, 8 * m));
  middle(k, [
    z[0],
    timesConjugate(k, z[1], w[0]),
    timesConjugate(k, z[2], w[1]),
    timesConjugate(k, z[3], w[2]),
  ], [up, 0], [down, 0], 8 * ido);
  return section(`olaf_pass_${ido}`, [
    ...emit(schedule(edges, `pass ${ido}, edges`, 20000)),
    `addi a5, a3, ${ido === 16 ? 116 : 127}`,
    ...(ido === 16 ? [] : ["addmi a5, a5, 256", "addi a5, a5, 117"]),
    "addi.n a2, a2, 4",
    "addi.n a3, a3, 4",
    "addi.n a4, a4, 4",
    `movi.n a6, ${ido / 2 - 1}`,
    "loopnez a6, 2f",
    ...emit(schedule(k, `pass ${ido}`, 60000)),
    "2:",
  ]);
}

function combineLanes(): string {
  const k = new Kernel();
  const lanes = ["a2", "a5", "a6", "a7"].map((r) => k.pointer(r, 8));
  const twiddles = k.pointer("a3", 24);
  const [up, far, down] = [k.pointer("a4", 4), k.pointer("a8", 4), k.pointer("a9", -4, "a10")];
  const z = lanes.map((lane) => complexOf(k, lane, 0));
  const w = [0, 1, 2].map((m) => complexOf(k, twiddles, 8 * m));
  const [a, b, c, d] = [
    z[0], timesPlain(k, z[1], w[0]), timesPlain(k, z[2], w[1]), timesPlain(k, z[3], w[2]),
  ];
  const [sr0, dr0] = [k.plus(a.re, c.re), k.minus(a.re, c.re)];
  const [si0, di0] = [k.plus(a.im, c.im), k.minus(a.im, c.im)];
  const [sr1, dr1] = [k.plus(b.re, d.re), k.minus(d.re, b.re)];
  const [si1, di1] = [k.plus(b.im, d.im), k.minus(d.im, b.im)];
  const power = (re: Operation, im: Operation) => k.plus(k.times(re, re), k.times(im, im));
  k.store(power(k.plus(sr0, sr1), k.plus(si0, si1)), up, 0);
  k.store(power(k.minus(dr0, di1), k.plus(dr1, di0)), far, 0);
  k.store(power(k.plus(dr0, di1), k.minus(dr1, di0)), down, 0);
  k.store(power(k.minus(sr0, sr1), k.minus(si1, si0)), down, 1024);
  return section("olaf_combine_lanes", [
    "addi.n a2, a2, 4",
    "addmi a5, a2, 1024",
    "addmi a6, a5, 1024",
    "addmi a7, a6, 1024",
    "addmi a8, a4, 1024",
    "addi a9, a8, -4",
    "addi.n a4, a4, 4",
    "addi.n a8, a8, 4",
    "movi a10, 1024",
    "movi a11, 127",
    "loopnez a11, 2f",
    ...emit(schedule(k, "combine lanes", 60000)),
    "2:",
  ]);
}

const header = "/* olaf-rs (AGPL-3.0-or-later), derived from PFFFT: see src/lane_fft.rs. Written by generate.ts. */";
const source = [header, firstTwoPasses(), pass(16), pass(64), combineLanes()].join("\n");
writeFileSync(join(import.meta.dirname, "lane_fft_esp32.S"), source);
