//! Native, read-only byte views of GPU upload records.
//!
//! These are host-endian views, not a serialization format. No conversion,
//! allocation, alignment check or copy is needed to expose the bytes.

/// A copyable value whose entire representation consists of initialized bytes.
///
/// # Safety
///
/// Implementors must have a stable layout, no padding (including between
/// fields and at the end), no pointers or interior mutability, and permit
/// every bit pattern. Use [`crate::upload_record!`] for C-layout records.
pub unsafe trait UploadBytes: Copy + 'static {}

macro_rules! primitives {
    ($($ty:ty),* $(,)?) => {
        $(// SAFETY: primitive integers/floats have no padding or invalid bits.
        unsafe impl UploadBytes for $ty {})*
    };
}

primitives!(u8, u16, u32, u64, u128, i8, i16, i32, i64, i128, f32, f64);

// SAFETY: arrays have the layout of consecutive elements with no extra padding.
unsafe impl<T: UploadBytes, const N: usize> UploadBytes for [T; N] {}

/// Borrows the complete native representation of a value.
#[inline(always)]
pub fn bytes_of<T: UploadBytes>(value: &T) -> &[u8] {
    // SAFETY: UploadBytes guarantees all bytes are initialized; u8 needs no
    // extra alignment. The view cannot outlive the shared reference.
    unsafe {
        core::slice::from_raw_parts(core::ptr::from_ref(value).cast(), core::mem::size_of::<T>())
    }
}

/// Borrows the complete native representation of a slice.
#[inline(always)]
pub fn as_bytes<T: UploadBytes>(values: &[T]) -> &[u8] {
    // SAFETY: the original slice supplies a valid contiguous allocation and
    // length (also for empty slices and zero-sized arrays). Every byte is valid.
    unsafe { core::slice::from_raw_parts(values.as_ptr().cast(), core::mem::size_of_val(values)) }
}

/// Compares complete native representations, including NaN payloads and
/// signed zeros. Small fixed-size records use branch-free integer SIMD.
#[inline(always)]
pub fn bytes_equal<T: UploadBytes>(a: &T, b: &T) -> bool {
    let a = bytes_of(a);
    let b = bytes_of(b);
    #[cfg(all(
        any(target_arch = "x86", target_arch = "x86_64"),
        target_feature = "sse2"
    ))]
    {
        const LANES: usize = 16;
        let len = core::mem::size_of::<T>();
        if len >= LANES && len <= 256 {
            #[cfg(target_arch = "x86")]
            use core::arch::x86::*;
            #[cfg(target_arch = "x86_64")]
            use core::arch::x86_64::*;
            // SAFETY: every load covers sixteen initialized bytes. The
            // optional final load overlaps the preceding one but ends at len.
            unsafe {
                let a = a.as_ptr();
                let b = b.as_ptr();
                let mut diff = _mm_setzero_si128();
                let mut offset = 0;
                while offset + LANES <= len {
                    let x = _mm_loadu_si128(a.add(offset).cast());
                    let y = _mm_loadu_si128(b.add(offset).cast());
                    diff = _mm_or_si128(diff, _mm_xor_si128(x, y));
                    offset += LANES;
                }
                if len % LANES != 0 {
                    let x = _mm_loadu_si128(a.add(len - LANES).cast());
                    let y = _mm_loadu_si128(b.add(len - LANES).cast());
                    diff = _mm_or_si128(diff, _mm_xor_si128(x, y));
                }
                return _mm_movemask_epi8(_mm_cmpeq_epi8(diff, _mm_setzero_si128())) == 0xffff;
            }
        }
    }
    a == b
}

/// Declares a C-layout upload record and checks every field and byte offset
/// at compile time. Padding is rejected even on a different target ABI.
///
/// ```compile_fail
/// deadlib_render_core::upload_record! {
///     #[derive(Clone, Copy)]
///     struct Padded { a: u8, b: u32 }
/// }
/// ```
/// ```compile_fail
/// deadlib_render_core::upload_record! {
///     #[derive(Clone, Copy)]
///     struct TailPadding { a: u32, b: u8 }
/// }
/// ```
/// ```compile_fail
/// deadlib_render_core::upload_record! {
///     #[derive(Clone, Copy)]
///     struct Invalid { flag: bool }
/// }
/// ```
#[macro_export]
macro_rules! upload_record {
    (#[derive($($derive:path),+ $(,)?)] $vis:vis struct $name:ident {
        $($(#[doc = $doc:expr])* $field_vis:vis $field:ident: $ty:ty),+ $(,)?
    }) => {
        #[repr(C)]
        #[derive($($derive),+)]
        $vis struct $name {
            $($(#[doc = $doc])* $field_vis $field: $ty,)+
        }

        const _: () = {
            fn check_field<T: $crate::upload::UploadBytes>() {}
            fn check_fields() {
                $(check_field::<$ty>();)+
            }
            let _ = check_fields as fn();
            let mut offset = 0;
            $(
                assert!(::core::mem::offset_of!($name, $field) == offset);
                offset += ::core::mem::size_of::<$ty>();
            )+
            assert!(::core::mem::size_of::<$name>() == offset);
        };

        // SAFETY: repr(C), the field marker bounds and the compile-time offset
        // and size checks guarantee that every byte belongs to a valid field.
        unsafe impl $crate::upload::UploadBytes for $name {}
    };
}
