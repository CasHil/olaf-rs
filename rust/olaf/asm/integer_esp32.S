/* olaf-rs (AGPL-3.0-or-later). See lib.rs. */
.section .rwtext.olaf_amplify, "ax", @progbits
.align 4
.global olaf_amplify
.type olaf_amplify, @function
olaf_amplify:
entry a1, 32
loopnez a4, 1f
l16ui a6, a2, 0
addi.n a2, a2, 2
mull a6, a6, a5
sext a6, a6, 15
float.s f0, a6, 15
ssip f0, a3, 4
1:
retw.n
.size olaf_amplify, . - olaf_amplify

.section .rwtext.olaf_block_tops, "ax", @progbits
.align 4
.global olaf_block_tops
.type olaf_block_tops, @function
olaf_block_tops:
entry a1, 32
movi.n a12, 0
loopnez a4, 1f
l32i.n a5, a2, 0
l32i.n a6, a2, 4
l32i.n a7, a2, 8
l32i.n a8, a2, 12
maxu a5, a5, a6
maxu a7, a7, a8
l32i.n a6, a2, 16
l32i.n a8, a2, 20
maxu a5, a5, a7
l32i.n a9, a2, 24
l32i.n a10, a2, 28
maxu a6, a6, a8
addi a2, a2, 32
maxu a9, a9, a10
maxu a5, a5, a6
maxu a5, a5, a9
s32i.n a5, a3, 0
addi.n a3, a3, 4
maxu a12, a12, a5
1:
mov.n a2, a12
retw.n
.size olaf_block_tops, . - olaf_block_tops
