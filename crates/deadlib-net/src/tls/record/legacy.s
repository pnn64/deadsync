// AES-NI and PCLMULQDQ with two-operand instructions. Same registers
// and six-block pipeline as bulk.rs. Unaligned sources use movdqu.
.macro ds_pair even, odd, offset
movdqu \even, [{mask}+\offset]
pxor \even, xmm6
movdqa \odd, \even
pxor \odd, xmm7
.endm
.macro ds_aes round
movdqa xmm11, [{keys}+16*\round]
aesenc xmm0, xmm11
aesenc xmm1, xmm11
aesenc xmm2, xmm11
aesenc xmm3, xmm11
aesenc xmm4, xmm11
aesenc xmm5, xmm11
.endm
.macro ds_hash i
movdqu xmm12, [{src}+16*\i]
pshufb xmm12, xmm14
.if \i == 0
pxor xmm12, xmm15
.endif
movdqa xmm11, [{powers}+16*(5-\i)]
movdqa xmm13, xmm12
pclmulqdq xmm13, xmm11, 0
.if \i == 0
movdqa xmm8, xmm13
.else
pxor xmm8, xmm13
.endif
movdqa xmm13, xmm12
pclmulqdq xmm13, xmm11, 17
.if \i == 0
movdqa xmm10, xmm13
.else
pxor xmm10, xmm13
.endif
movdqa xmm13, xmm12
pclmulqdq xmm13, xmm11, 1
pclmulqdq xmm12, xmm11, 16
.if \i == 0
movdqa xmm9, xmm13
.else
pxor xmm9, xmm13
.endif
pxor xmm9, xmm12
.endm
.macro ds_store v,i
movdqu xmm12, [{input}+16*\i]
pxor xmm12, xmm11
aesenclast \v, xmm12
movdqu [{dst}+16*\i], \v
.endm
ds_pair xmm0, xmm1, 0
ds_pair xmm2, xmm3, 16
ds_pair xmm4, xmm5, 32
ds_aes 1
ds_hash 0
ds_aes 2
ds_hash 1
ds_aes 3
ds_hash 2
ds_aes 4
ds_hash 3
ds_aes 5
ds_hash 4
ds_aes 6
ds_hash 5
ds_aes 7
movdqa xmm12, xmm9
pslldq xmm12, 8
psrldq xmm9, 8
pxor xmm8, xmm12
pxor xmm10, xmm9
movdqu xmm13, [{poly}]
ds_aes 8
pshufd xmm12, xmm8, 78
pclmulqdq xmm8, xmm13, 0
ds_aes 9
pxor xmm8, xmm12
pshufd xmm15, xmm8, 78
pclmulqdq xmm8, xmm13, 0
.if {last} == 14
ds_aes 10
ds_aes 11
.endif
pxor xmm15, xmm8
pxor xmm15, xmm10
.if {last} == 14
ds_aes 12
ds_aes 13
.endif
movdqa xmm11, [{keys}+16*{last}]
ds_store xmm0,0
ds_store xmm1,1
ds_store xmm2,2
ds_store xmm3,3
ds_store xmm4,4
ds_store xmm5,5
.purgem ds_store
.purgem ds_hash
.purgem ds_aes
.purgem ds_pair
