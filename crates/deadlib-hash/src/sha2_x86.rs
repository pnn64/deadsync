//! Shared BMI2 rounds for the AVX2 message schedules. 32-bit and 64-bit
//! SHA-2 have identical operations with different rotation constants.
//! A round updates d and h. Rotating register names instead of values
//! restores the initial order after eight rounds. x and y alternate,
//! passing a ^ b into the next round as b ^ c for the majority function.
macro_rules! reg_name {
    ($name:ident,$w:expr) => {
        concat!("{", stringify!($name), ":", $w, "}")
    };
}
#[rustfmt::skip]
macro_rules! step_x86 {
    ($w:expr,$a:ident,$b:ident,$c:ident,$d:ident,$e:ident,$f:ident,$g:ident,$h:ident,$tmp:ident,$prev:ident,$i:literal)=>{
        concat!(
            "add ",reg_name!($h,$w),", [{wk} + ",$i,"*{bytes}]\n",
            "rorx {u:",$w,"}, ",reg_name!($e,$w),", {e0}\n",
            "rorx {v:",$w,"}, ",reg_name!($e,$w),", {e1}\n",
            "mov ",reg_name!($tmp,$w),", ",reg_name!($f,$w),"\n",
            "xor ",reg_name!($tmp,$w),", ",reg_name!($g,$w),"\n",
            "xor {u:",$w,"}, {v:",$w,"}\n",
            "rorx {v:",$w,"}, ",reg_name!($e,$w),", {e2}\n",
            "and ",reg_name!($tmp,$w),", ",reg_name!($e,$w),"\n",
            "xor ",reg_name!($tmp,$w),", ",reg_name!($g,$w),"\n",
            "xor {u:",$w,"}, {v:",$w,"}\n",
            "add ",reg_name!($h,$w),", ",reg_name!($tmp,$w),"\n",
            "rorx {v:",$w,"}, ",reg_name!($a,$w),", {a0}\n",
            "add ",reg_name!($h,$w),", {u:",$w,"}\n",
            "rorx {u:",$w,"}, ",reg_name!($a,$w),", {a1}\n",
            "mov ",reg_name!($tmp,$w),", ",reg_name!($a,$w),"\n",
            "xor ",reg_name!($tmp,$w),", ",reg_name!($b,$w),"\n",
            "add ",reg_name!($d,$w),", ",reg_name!($h,$w),"\n",
            "xor {v:",$w,"}, {u:",$w,"}\n",
            "rorx {u:",$w,"}, ",reg_name!($a,$w),", {a2}\n",
            "and ",reg_name!($prev,$w),", ",reg_name!($tmp,$w),"\n",
            "xor ",reg_name!($prev,$w),", ",reg_name!($b,$w),"\n",
            "xor {v:",$w,"}, {u:",$w,"}\n",
            "add ",reg_name!($h,$w),", ",reg_name!($prev,$w),"\n",
            "add ",reg_name!($h,$w),", {v:",$w,"}\n"
        )
    };
}
macro_rules! kernel {
    ($name:ident,$ty:ty,$w:expr,$e0:expr,$e1:expr,$e2:expr,$a0:expr,$a1:expr,$a2:expr)=>{
        /// # Safety
        /// The CPU must support BMI2.
        #[inline(always)]
        pub(crate) unsafe fn $name<const N:usize>(state: &mut [$ty;8], wk:&[$ty;N]){
            const {assert!(N > 0 && N.is_multiple_of(8));}
            let [mut a,mut b,mut c,mut d,mut e,mut f,mut g,mut h]=*state;
            // SAFETY: each group of eight words is inside wk. All operands
            // except that shared array are registers, with no writes to memory.
            unsafe {core::arch::asm!(
                ".rept {batches}",
                step_x86!($w,a,b,c,d,e,f,g,h,x,y,0),
                step_x86!($w,h,a,b,c,d,e,f,g,y,x,1),
                step_x86!($w,g,h,a,b,c,d,e,f,x,y,2),
                step_x86!($w,f,g,h,a,b,c,d,e,y,x,3),
                step_x86!($w,e,f,g,h,a,b,c,d,x,y,4),
                step_x86!($w,d,e,f,g,h,a,b,c,y,x,5),
                step_x86!($w,c,d,e,f,g,h,a,b,x,y,6),
                step_x86!($w,b,c,d,e,f,g,h,a,y,x,7),

                "add {wk}, 8*{bytes}",".endr",
                batches=const N/8,
                wk=inout(reg) wk.as_ptr()=>_,bytes=const core::mem::size_of::<$ty>(),
                a=inout(reg) a,b=inout(reg) b,c=inout(reg) c,d=inout(reg) d,
                e=inout(reg) e,f=inout(reg) f,g=inout(reg) g,h=inout(reg) h,
                u=out(reg) _,v=out(reg) _,x=out(reg) _,y=inout(reg) (b^c)=>_,
                a0=const $a0,a1=const $a1,a2=const $a2,
                e0=const $e0,e1=const $e1,e2=const $e2,
                options(pure,readonly,nostack)
            )};
            *state=[a,b,c,d,e,f,g,h];
        }
    };
}
kernel!(step32, u32, "e", 6, 11, 25, 2, 13, 22);
kernel!(step64, u64, "r", 14, 18, 41, 28, 34, 39);
