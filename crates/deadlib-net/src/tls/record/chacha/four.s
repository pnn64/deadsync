// xmm0..15 each hold one ChaCha word across four blocks.
// xmm0 is spilled for the two shifts used to rotate each b word.
// Scalar multiplication follows Poly::block with h0..h2 in radix 2^64.
.macro ds_rotate b, left, right
movdqa xmm0, \b
pslld xmm0, \left
psrld \b, \right
por \b, xmm0
.endm

.macro ds_half b0,b1,b2,b3,c0,c1,c2,c3,d0,d1,d2,d3,mac
paddd xmm0, \b0
paddd xmm1, \b1
paddd xmm2, \b2
paddd xmm3, \b3
.if \mac
add {h0}, [{auth}]
adc {h1}, [{auth}+8]
adc {h2}, 1
mov rax, {h0}
mul {r0}
mov {low}, rax
mov {high}, rdx
.endif
pxor \d0, xmm0
pxor \d1, xmm1
pxor \d2, xmm2
pxor \d3, xmm3
movdqa [{work}+32], xmm0
.if {shuffle}
pshufb \d0, [{work}]
pshufb \d1, [{work}]
pshufb \d2, [{work}]
pshufb \d3, [{work}]
.else
pshuflw \d0, \d0, 177
pshufhw \d0, \d0, 177
pshuflw \d1, \d1, 177
pshufhw \d1, \d1, 177
pshuflw \d2, \d2, 177
pshufhw \d2, \d2, 177
pshuflw \d3, \d3, 177
pshufhw \d3, \d3, 177
.endif
.if \mac
mov rax, {h1}
mul {fold}
add {low}, rax
adc {high}, rdx
mov rax, {h0}
mul qword ptr [{work}+48]
mov {mid}, rax
mov {h0}, rdx
.endif
paddd \c0, \d0
paddd \c1, \d1
paddd \c2, \d2
paddd \c3, \d3
pxor \b0, \c0
pxor \b1, \c1
pxor \b2, \c2
pxor \b3, \c3
ds_rotate \b0, 12, 20
ds_rotate \b1, 12, 20
ds_rotate \b2, 12, 20
ds_rotate \b3, 12, 20
movdqa xmm0, [{work}+32]
.if \mac
mov rax, {h1}
mul {r0}
add {mid}, rax
adc {h0}, rdx
mov rax, {h2}
imul rax, {fold}
imul {h2}, {r0}
add {high}, rax
add {mid}, {high}
adc {h2}, {h0}
.endif
paddd xmm0, \b0
paddd xmm1, \b1
paddd xmm2, \b2
paddd xmm3, \b3
pxor \d0, xmm0
pxor \d1, xmm1
pxor \d2, xmm2
pxor \d3, xmm3
movdqa [{work}+32], xmm0
.if {shuffle}
pshufb \d0, [{work}+16]
pshufb \d1, [{work}+16]
pshufb \d2, [{work}+16]
pshufb \d3, [{work}+16]
.else
ds_rotate \d0, 8, 24
ds_rotate \d1, 8, 24
ds_rotate \d2, 8, 24
ds_rotate \d3, 8, 24
.endif
.if \mac
mov {h0}, {h2}
and {h2}, 3
shr {h0}, 2
lea {h0}, [{h0}+4*{h0}]
mov {h1}, {mid}
add {h0}, {low}
adc {h1}, 0
adc {h2}, 0
add {auth}, 16
.endif
paddd \c0, \d0
paddd \c1, \d1
paddd \c2, \d2
paddd \c3, \d3
pxor \b0, \c0
pxor \b1, \c1
pxor \b2, \c2
pxor \b3, \c3
ds_rotate \b0, 7, 25
ds_rotate \b1, 7, 25
ds_rotate \b2, 7, 25
ds_rotate \b3, 7, 25
movdqa xmm0, [{work}+32]
.endm

.macro ds_double mac
ds_half xmm4,xmm5,xmm6,xmm7,xmm8,xmm9,xmm10,xmm11,xmm12,xmm13,xmm14,xmm15,\mac
ds_half xmm5,xmm6,xmm7,xmm4,xmm10,xmm11,xmm8,xmm9,xmm15,xmm12,xmm13,xmm14,\mac
.endm
2:
ds_double 1
dec {count:e}
jnz 2b
ds_double 0
ds_double 0
.purgem ds_double
.purgem ds_half
.purgem ds_rotate
