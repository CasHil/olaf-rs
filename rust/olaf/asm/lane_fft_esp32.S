/* olaf-rs (AGPL-3.0-or-later), derived from PFFFT: see src/lane_fft.rs. Written by generate.ts. */
.section .rwtext.olaf_first_two_passes, "ax", @progbits
.align 4
.global olaf_first_two_passes
.type olaf_first_two_passes, @function
olaf_first_two_passes:
entry a1, 32
l32i a9, a1, 32
movi.n a10, 16
1:
addi.n a10, a10, -1
lsi f0, a6, 52
lsi f1, a4, 768
lsi f2, a6, 48
lsi f3, a4, 256
lsi f4, a5, 256
lsi f5, a9, 4
lsi f6, a3, 256
lsi f7, a9, 20
lsi f8, a6, 60
lsi f9, a6, 28
mul.s f9, f4, f9
lsi f4, a2, 256
lsi f10, a9, 24
lsi f11, a6, 24
mul.s f11, f3, f11
lsi f3, a6, 56
lsi f12, a3, 768
mul.s f3, f1, f3
mul.s f0, f12, f0
lsi f12, a6, 20
mul.s f12, f6, f12
lsi f6, a5, 768
mul.s f8, f6, f8
lsi f6, a9, 8
sub.s f1, f9, f12
add.s f9, f12, f9
lsi f12, a2, 768
mul.s f2, f12, f2
mul.s f12, f1, f6
mul.s f1, f1, f5
add.s f13, f0, f8
sub.s f0, f8, f0
add.s f8, f2, f3
sub.s f3, f2, f3
lsi f2, a6, 16
mul.s f2, f4, f2
mul.s f4, f3, f7
mul.s f3, f3, f10
mul.s f10, f0, f10
mul.s f7, f0, f7
sub.s f0, f2, f11
add.s f11, f2, f11
add.s f10, f4, f10
sub.s f3, f7, f3
mul.s f6, f0, f6
mul.s f5, f0, f5
add.s f0, f9, f11
sub.s f9, f11, f9
sub.s f6, f1, f6
add.s f12, f5, f12
add.s f5, f13, f8
sub.s f13, f8, f13
add.s f8, f6, f3
sub.s f3, f6, f3
sub.s f6, f5, f0
add.s f5, f0, f5
add.s f0, f9, f13
sub.s f9, f13, f9
ssi f6, a7, 32
add.s f6, f12, f10
sub.s f12, f10, f12
lsi f10, a6, 8
lsi f13, a6, 12
lsi f1, a6, 4
lsi f11, a6, 32
lsi f7, a6, 36
lsi f4, a6, 40
lsi f2, a9, 0
lsi f14, a3, 512
lsip f15, a3, 16
mul.s f7, f14, f7
mul.s f1, f15, f1
mul.s f9, f2, f9
mul.s f0, f2, f0
lsi f2, a2, 512
lsip f15, a2, 16
mul.s f11, f2, f11
lsi f2, a4, 512
lsip f14, a4, 16
mul.s f4, f2, f4
mul.s f10, f14, f10
lsi f14, a5, 512
lsip f2, a5, 16
mul.s f13, f2, f13
sub.s f2, f11, f4
add.s f4, f11, f4
sub.s f11, f13, f1
add.s f13, f1, f13
lsi f1, a6, 44
mul.s f1, f14, f1
lsip f14, a6, 64
mul.s f14, f15, f14
sub.s f15, f1, f7
add.s f1, f7, f1
add.s f7, f14, f10
sub.s f10, f14, f10
sub.s f14, f4, f1
add.s f4, f1, f4
add.s f1, f13, f7
sub.s f13, f7, f13
sub.s f7, f0, f14
add.s f14, f0, f14
add.s f0, f1, f4
sub.s f4, f1, f4
ssi f7, a7, 16
ssi f14, a7, 48
lsi f14, a9, 12
ssi f4, a7, 28
add.s f4, f9, f13
sub.s f9, f13, f9
lsi f13, a9, 16
ssi f4, a7, 12
ssi f9, a7, 44
mul.s f9, f15, f13
mul.s f15, f15, f14
mul.s f14, f2, f14
mul.s f13, f2, f13
sub.s f2, f0, f5
add.s f0, f5, f0
add.s f9, f14, f9
sub.s f13, f15, f13
ssi f2, a7, 60
add.s f2, f10, f9
sub.s f9, f10, f9
sub.s f10, f11, f13
add.s f13, f11, f13
add.s f11, f6, f2
sub.s f6, f2, f6
sub.s f2, f12, f10
add.s f10, f12, f10
ssi f11, a7, 4
ssi f6, a7, 52
ssi f2, a7, 24
ssi f10, a7, 40
sub.s f10, f9, f3
add.s f9, f3, f9
sub.s f3, f8, f13
add.s f13, f8, f13
ssi f10, a7, 20
ssi f9, a7, 36
ssi f3, a7, 56
ssi f13, a7, 8
ssip f0, a7, 64
bnez a10, 1b
retw.n
.size olaf_first_two_passes, . - olaf_first_two_passes

.section .rwtext.olaf_pass_16, "ax", @progbits
.align 4
.global olaf_pass_16
.type olaf_pass_16, @function
olaf_pass_16:
entry a1, 32
lsi f0, a2, 768
lsi f1, a2, 316
lsi f2, a2, 828
lsi f3, a2, 256
add.s f4, f1, f2
sub.s f1, f2, f1
lsi f2, a4, 0
add.s f5, f3, f0
lsi f6, a2, 512
mul.s f4, f2, f4
mul.s f1, f2, f1
lsi f2, a2, 0
lsi f7, a2, 572
lsi f8, a2, 60
sub.s f9, f2, f6
add.s f6, f2, f6
add.s f2, f1, f8
sub.s f3, f0, f3
sub.s f1, f8, f1
sub.s f8, f4, f7
add.s f7, f4, f7
ssi f2, a3, 60
ssi f1, a3, 188
add.s f1, f5, f6
ssi f9, a3, 124
sub.s f5, f6, f5
ssi f7, a3, 192
ssi f8, a3, 64
ssi f3, a3, 128
ssi f1, a3, 0
ssi f5, a3, 252
addi a5, a3, 116
addi.n a2, a2, 4
addi.n a3, a3, 4
addi.n a4, a4, 4
movi.n a6, 7
loopnez a6, 2f
lsi f0, a2, 260
lsi f1, a2, 768
lsi f2, a2, 512
lsi f3, a2, 516
lsi f4, a2, 256
lsi f5, a4, 20
lsi f6, a4, 8
lsi f7, a4, 12
lsi f8, a4, 16
lsi f9, a4, 4
lsi f10, a2, 772
lsip f11, a4, 24
mul.s f12, f3, f7
mul.s f3, f3, f6
mul.s f7, f2, f7
mul.s f6, f2, f6
mul.s f2, f1, f8
mul.s f8, f10, f8
mul.s f10, f10, f5
mul.s f5, f1, f5
mul.s f1, f0, f9
mul.s f9, f4, f9
mul.s f0, f0, f11
mul.s f11, f4, f11
add.s f10, f2, f10
sub.s f5, f8, f5
sub.s f7, f3, f7
add.s f1, f11, f1
add.s f12, f6, f12
sub.s f9, f0, f9
lsi f0, a2, 4
lsip f6, a2, 8
add.s f11, f0, f7
sub.s f7, f0, f7
add.s f0, f9, f5
sub.s f5, f9, f5
add.s f9, f6, f12
sub.s f12, f6, f12
add.s f6, f1, f10
sub.s f1, f10, f1
sub.s f10, f0, f11
add.s f11, f0, f11
add.s f0, f5, f12
sub.s f5, f12, f5
sub.s f12, f1, f7
add.s f7, f1, f7
add.s f1, f6, f9
sub.s f6, f9, f6
ssi f5, a5, 0
ssi f10, a5, 132
ssi f12, a5, 4
ssi f11, a3, 4
ssi f7, a3, 132
ssi f0, a3, 128
ssi f6, a5, 128
ssip f1, a3, 8
addi a5, a5, -8
2:
retw.n
.size olaf_pass_16, . - olaf_pass_16

.section .rwtext.olaf_pass_64, "ax", @progbits
.align 4
.global olaf_pass_64
.type olaf_pass_64, @function
olaf_pass_64:
entry a1, 32
lsi f0, a2, 768
lsi f1, a2, 508
lsi f2, a2, 1020
lsi f3, a2, 256
add.s f4, f1, f2
sub.s f1, f2, f1
lsi f2, a4, 0
add.s f5, f3, f0
lsi f6, a2, 512
mul.s f4, f2, f4
mul.s f1, f2, f1
lsi f2, a2, 0
lsi f7, a2, 764
lsi f8, a2, 252
sub.s f9, f2, f6
add.s f6, f2, f6
add.s f2, f1, f8
sub.s f3, f0, f3
sub.s f1, f8, f1
sub.s f8, f4, f7
add.s f7, f4, f7
ssi f2, a3, 252
ssi f1, a3, 764
add.s f1, f5, f6
ssi f9, a3, 508
sub.s f5, f6, f5
ssi f7, a3, 768
ssi f8, a3, 256
ssi f3, a3, 512
ssi f1, a3, 0
ssi f5, a3, 1020
addi a5, a3, 127
addmi a5, a5, 256
addi a5, a5, 117
addi.n a2, a2, 4
addi.n a3, a3, 4
addi.n a4, a4, 4
movi.n a6, 31
loopnez a6, 2f
lsi f0, a2, 260
lsi f1, a2, 768
lsi f2, a2, 512
lsi f3, a2, 516
lsi f4, a2, 256
lsi f5, a4, 20
lsi f6, a4, 8
lsi f7, a4, 12
lsi f8, a4, 16
lsi f9, a4, 4
lsi f10, a2, 772
lsip f11, a4, 24
mul.s f12, f3, f7
mul.s f3, f3, f6
mul.s f7, f2, f7
mul.s f6, f2, f6
mul.s f2, f1, f8
mul.s f8, f10, f8
mul.s f10, f10, f5
mul.s f5, f1, f5
mul.s f1, f0, f9
mul.s f9, f4, f9
mul.s f0, f0, f11
mul.s f11, f4, f11
add.s f10, f2, f10
sub.s f5, f8, f5
sub.s f7, f3, f7
add.s f1, f11, f1
add.s f12, f6, f12
sub.s f9, f0, f9
lsi f0, a2, 4
lsip f6, a2, 8
add.s f11, f0, f7
sub.s f7, f0, f7
add.s f0, f9, f5
sub.s f5, f9, f5
add.s f9, f6, f12
sub.s f12, f6, f12
add.s f6, f1, f10
sub.s f1, f10, f1
sub.s f10, f0, f11
add.s f11, f0, f11
add.s f0, f5, f12
sub.s f5, f12, f5
sub.s f12, f1, f7
add.s f7, f1, f7
add.s f1, f6, f9
sub.s f6, f9, f6
ssi f5, a5, 0
ssi f10, a5, 516
ssi f12, a5, 4
ssi f11, a3, 4
ssi f7, a3, 516
ssi f0, a3, 512
ssi f6, a5, 512
ssip f1, a3, 8
addi a5, a5, -8
2:
retw.n
.size olaf_pass_64, . - olaf_pass_64

.section .rwtext.olaf_combine_lanes, "ax", @progbits
.align 4
.global olaf_combine_lanes
.type olaf_combine_lanes, @function
olaf_combine_lanes:
entry a1, 32
addi.n a2, a2, 4
addmi a5, a2, 1024
addmi a6, a5, 1024
addmi a7, a6, 1024
addmi a8, a4, 1024
addi a9, a8, -4
addi.n a4, a4, 4
addi.n a8, a8, 4
movi a10, 1024
movi a11, 127
loopnez a11, 2f
lsi f0, a3, 20
lsi f1, a3, 12
lsi f2, a7, 4
lsi f3, a3, 8
lsip f4, a7, 8
lsi f5, a6, 4
lsi f6, a3, 16
lsi f7, a5, 4
lsip f8, a5, 8
lsip f9, a6, 8
lsi f10, a3, 4
lsip f11, a3, 24
mul.s f12, f8, f10
mul.s f10, f7, f10
mul.s f7, f7, f11
mul.s f11, f8, f11
mul.s f8, f4, f6
mul.s f6, f2, f6
mul.s f2, f2, f0
mul.s f0, f4, f0
mul.s f4, f5, f3
mul.s f3, f9, f3
mul.s f5, f5, f1
mul.s f1, f9, f1
add.s f0, f6, f0
sub.s f10, f11, f10
sub.s f2, f8, f2
sub.s f5, f3, f5
add.s f12, f7, f12
add.s f1, f4, f1
lsi f4, a2, 4
sub.s f7, f2, f10
lsip f3, a2, 8
add.s f2, f10, f2
sub.s f10, f4, f1
add.s f1, f4, f1
add.s f4, f3, f5
sub.s f5, f3, f5
sub.s f3, f0, f12
add.s f0, f12, f0
sub.s f12, f4, f2
add.s f2, f4, f2
sub.s f4, f5, f3
add.s f3, f5, f3
add.s f5, f7, f10
sub.s f10, f7, f10
sub.s f7, f0, f1
add.s f0, f1, f0
mul.s f4, f4, f4
mul.s f10, f10, f10
mul.s f5, f5, f5
mul.s f0, f0, f0
mul.s f7, f7, f7
mul.s f12, f12, f12
mul.s f3, f3, f3
mul.s f2, f2, f2
add.s f5, f4, f5
add.s f7, f12, f7
add.s f10, f3, f10
add.s f0, f2, f0
ssip f5, a8, 4
ssx f7, a9, a10
addi a9, a9, -4
ssi f10, a9, 4
ssip f0, a4, 4
2:
retw.n
.size olaf_combine_lanes, . - olaf_combine_lanes
