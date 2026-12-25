/* olaf-rs (AGPL-3.0-or-later). See lib.rs. */
.option push
.option arch, +m, +c
.macro add_ordered large, small
srli t2, t0, 24
srli t3, t1, 24
beqz t3, olaf_soft_add_rare
sub t3, t2, t3
li t4, 26
bgeu t3, t4, 7f
lui t5, 0x80000
slli t0, \large, 8
or t0, t0, t5
srli t0, t0, 1
slli t1, \small, 8
or t1, t1, t5
srli t1, t1, 1
srl t4, t1, t3
sll t6, t4, t3
sub t6, t1, t6
snez t6, t6
or t4, t4, t6
xor t6, a0, a1
bltz t6, 3f
add t0, t0, t4
bgez t0, 2f
andi t1, t0, 1
srli t0, t0, 1
or t0, t0, t1
addi t2, t2, 1
2:
addi t2, t2, -1
li t6, 253
bgeu t2, t6, olaf_soft_add_rare
addi t1, t0, 64
srli t1, t1, 7
andi t3, t0, 127
li t4, 64
beq t3, t4, 5f
6:
slli t2, t2, 23
add t1, t1, t2
and a0, \large, t5
or a0, a0, t1
ret
5:
andi t1, t1, -2
j 6b
3:
sub t0, t0, t4
beqz t0, 8f
slli t1, t0, 1
bltz t1, 2b
li t4, 255
beq t2, t4, olaf_soft_add_rare
4:
slli t0, t0, 1
addi t2, t2, -1
slli t1, t0, 1
bgez t1, 4b
bgtz t2, 2b
j olaf_soft_add_rare
7:
li t4, 255
beq t2, t4, olaf_soft_add_rare
mv a0, \large
ret
8:
li t4, 255
beq t2, t4, olaf_soft_add_rare
li a0, 0
ret
.endm

.section .rwtext.olaf_soft_add, "ax", @progbits
.balign 4
.global olaf_soft_add
.type olaf_soft_add, @function
olaf_soft_add:
slli t0, a0, 1
slli t1, a1, 1
bltu t0, t1, 1f
add_ordered a0, a1
1:
mv t2, t0
mv t0, t1
mv t1, t2
add_ordered a1, a0
.size olaf_soft_add, . - olaf_soft_add

.section .rwtext.olaf_soft_multiply, "ax", @progbits
.balign 4
.global olaf_soft_multiply
.type olaf_soft_multiply, @function
olaf_soft_multiply:
slli t0, a0, 1
srli t0, t0, 24
slli t1, a1, 1
srli t1, t1, 24
li t6, 254
addi t2, t0, -1
bgeu t2, t6, olaf_soft_multiply_rare
addi t3, t1, -1
bgeu t3, t6, olaf_soft_multiply_rare
lui t5, 0x80000
slli t2, a0, 8
or t2, t2, t5
slli t3, a1, 8
or t3, t3, t5
mulhu t4, t2, t3
add t0, t0, t1
li t6, 253
bgez t4, 1f
addi t0, t0, -127
bgeu t0, t6, olaf_soft_multiply_rare
addi t1, t4, 128
srli t1, t1, 8
andi t4, t4, 255
addi t4, t4, -128
beqz t4, 3f
2:
slli t0, t0, 23
add t1, t1, t0
xor a0, a0, a1
and a0, a0, t5
or a0, a0, t1
ret
1:
addi t0, t0, -128
bgeu t0, t6, olaf_soft_multiply_rare
addi t1, t4, 64
srli t1, t1, 7
andi t4, t4, 127
addi t4, t4, -64
bnez t4, 2b
3:
mul t4, t2, t3
bnez t4, 2b
andi t1, t1, -2
j 2b
.size olaf_soft_multiply, . - olaf_soft_multiply

.macro rare name, target
.section .rwtext.\name, "ax", @progbits
.balign 4
.type \name, @function
\name:
addi sp, sp, -48
sw ra, 0(sp)
sw a1, 4(sp)
sw a2, 8(sp)
sw a3, 12(sp)
sw a4, 16(sp)
sw a5, 20(sp)
sw a6, 24(sp)
sw a7, 28(sp)
call \target
lw ra, 0(sp)
lw a1, 4(sp)
lw a2, 8(sp)
lw a3, 12(sp)
lw a4, 16(sp)
lw a5, 20(sp)
lw a6, 24(sp)
lw a7, 28(sp)
addi sp, sp, 48
ret
.size \name, . - \name
.endm

rare olaf_soft_add_rare, __addsf3
rare olaf_soft_multiply_rare, __mulsf3
.option pop
