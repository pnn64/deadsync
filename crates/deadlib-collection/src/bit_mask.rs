//! Compact named masks whose flags occupy consecutive individual bits.
use core::fmt;

/// Implementation detail shared by masks generated in other crates.
#[doc(hidden)]
pub trait Mask: Copy {
    const NAMES: &'static [&'static str];
    const ALL: u16;
    fn raw(self) -> u16;
    fn from_raw(raw: u16) -> Self;
}

/// Iterates only named set bits, preserving any unknown bits in the remainder.
pub struct MaskNames<M> {
    remaining: M,
}

impl<M> MaskNames<M> {
    #[doc(hidden)]
    pub const fn new(remaining: M) -> Self {
        Self { remaining }
    }

    pub const fn remaining(&self) -> &M {
        &self.remaining
    }
}

impl<M: Mask> Iterator for MaskNames<M> {
    type Item = (&'static str, M);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let raw = self.remaining.raw();
        let known = raw & M::ALL;
        if known == 0 {
            return None;
        }
        let index = known.trailing_zeros() as usize;
        let bit = 1u16 << index;
        self.remaining = M::from_raw(raw ^ bit);
        Some((M::NAMES[index], M::from_raw(bit)))
    }
}

impl<M: Mask> core::iter::FusedIterator for MaskNames<M> {}

/// Iterates named set bits followed by all unknown bits as one value.
pub struct MaskValues<M> {
    remaining: M,
}

impl<M> MaskValues<M> {
    #[doc(hidden)]
    pub const fn new(remaining: M) -> Self {
        Self { remaining }
    }
}

impl<M: Mask> Iterator for MaskValues<M> {
    type Item = M;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let raw = self.remaining.raw();
        if raw == 0 {
            return None;
        }
        let known = raw & M::ALL;
        let bits = if known != 0 {
            known & known.wrapping_neg()
        } else {
            raw
        };
        self.remaining = M::from_raw(raw ^ bits);
        Some(M::from_raw(bits))
    }
}

impl<M: Mask> core::iter::FusedIterator for MaskValues<M> {}

struct NamedDebug<M>(M);

impl<M: Mask> fmt::Debug for NamedDebug<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let raw = self.0.raw();
        if raw == 0 {
            return f.write_str("0x0");
        }
        let mut known = raw & M::ALL;
        let unknown = raw & !M::ALL;
        while known != 0 {
            let index = known.trailing_zeros() as usize;
            f.write_str(M::NAMES[index])?;
            known &= known - 1;
            if known != 0 || unknown != 0 {
                f.write_str(" | ")?;
            }
        }
        if unknown != 0 {
            write!(f, "{unknown:#x}")?;
        }
        Ok(())
    }
}

#[doc(hidden)]
#[inline]
pub fn debug_mask<M: Mask>(value: M, name: &str, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let named = NamedDebug(value);
    // A tuple builder is needed for indented, alternate Debug, but the
    // common compact form can avoid its formatter state entirely.
    if f.alternate() {
        f.debug_tuple(name).field(&named).finish()
    } else {
        f.write_str(name)?;
        f.write_str("(")?;
        fmt::Debug::fmt(&named, f)?;
        f.write_str(")")
    }
}

/// Defines a transparent u8/u16 named mask with consecutive, individual bits.
///
/// Named flags are declared in ascending bit order starting at zero. Unknown
/// bits are retained by ordinary bitwise operations; truncating constructors
/// and complement explicitly discard them. No allocation is needed to store
/// or iterate a mask. The macro implements Debug; callers may derive their
/// other traits.
#[macro_export]
macro_rules! bit_mask {
    (
        $(#[$attr:meta])*
        $vis:vis struct $name:ident: $bits:ident {
            $(const $flag:ident = 1 << $pos:literal;)+
        }
    ) => {
        $(#[$attr])*
        #[repr(transparent)]
        $vis struct $name($bits);

        const _: () = {
            assert!(<$bits>::MIN == 0 && <$bits>::BITS <= 16);
            let positions: &[u32] = &[$($pos),+];
            let mut i = 0;
            while i < positions.len() {
                assert!(positions[i] as usize == i);
                i += 1;
            }
        };

        impl $name {
            $(pub const $flag: Self = Self((1 as $bits) << $pos);)+
            const ALL_BITS: $bits = 0 $(| Self::$flag.0)+;

            #[inline(always)]
            pub const fn empty() -> Self { Self(0) }
            #[inline(always)]
            pub const fn all() -> Self { Self(Self::ALL_BITS) }
            #[inline(always)]
            pub const fn bits(&self) -> $bits { self.0 }
            #[inline(always)]
            pub const fn from_bits(bits: $bits) -> Option<Self> {
                if bits & !Self::ALL_BITS == 0 { Some(Self(bits)) } else { None }
            }
            #[inline(always)]
            pub const fn from_bits_truncate(bits: $bits) -> Self {
                Self(bits & Self::ALL_BITS)
            }
            #[inline(always)]
            pub const fn from_bits_retain(bits: $bits) -> Self { Self(bits) }
            #[inline]
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $(stringify!($flag) => Some(Self::$flag),)+
                    _ => None,
                }
            }
            #[inline(always)]
            pub const fn is_empty(&self) -> bool { self.0 == 0 }
            #[inline(always)]
            pub const fn is_all(&self) -> bool { self.0 & Self::ALL_BITS == Self::ALL_BITS }
            #[inline(always)]
            pub const fn contains_unknown_bits(&self) -> bool { self.0 & !Self::ALL_BITS != 0 }
            #[inline(always)]
            pub const fn contains(&self, other: Self) -> bool { self.0 & other.0 == other.0 }
            #[inline(always)]
            pub const fn intersects(&self, other: Self) -> bool { self.0 & other.0 != 0 }
            #[inline(always)]
            pub const fn insert(&mut self, other: Self) { self.0 |= other.0; }
            #[inline(always)]
            pub const fn remove(&mut self, other: Self) { self.0 &= !other.0; }
            #[inline(always)]
            pub const fn toggle(&mut self, other: Self) { self.0 ^= other.0; }
            #[inline(always)]
            pub const fn set(&mut self, other: Self, value: bool) {
                self.0 = (self.0 & !other.0) | (other.0 & (0 as $bits).wrapping_sub(value as $bits));
            }
            #[inline(always)]
            pub const fn clear(&mut self) { self.0 = 0; }
            #[inline(always)]
            pub const fn intersection(self, other: Self) -> Self { Self(self.0 & other.0) }
            #[inline(always)]
            pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
            #[inline(always)]
            pub const fn difference(self, other: Self) -> Self { Self(self.0 & !other.0) }
            #[inline(always)]
            pub const fn symmetric_difference(self, other: Self) -> Self { Self(self.0 ^ other.0) }
            #[inline(always)]
            pub const fn complement(self) -> Self { Self(!self.0 & Self::ALL_BITS) }
            #[inline]
            pub const fn iter(&self) -> $crate::bit_mask::MaskValues<Self> {
                $crate::bit_mask::MaskValues::new(*self)
            }
            #[inline]
            pub const fn iter_names(&self) -> $crate::bit_mask::MaskNames<Self> {
                $crate::bit_mask::MaskNames::new(*self)
            }
        }

        impl $crate::bit_mask::Mask for $name {
            const NAMES: &'static [&'static str] = &[$(stringify!($flag)),+];
            const ALL: u16 = Self::ALL_BITS as u16;
            #[inline(always)]
            fn raw(self) -> u16 { self.0 as u16 }
            #[inline(always)]
            fn from_raw(raw: u16) -> Self { Self(raw as $bits) }
        }

        impl core::fmt::Debug for $name {
            #[inline]
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                if !f.alternate() && self.is_empty() {
                    return f.write_str(concat!(stringify!($name), "(0x0)"));
                }
                $crate::bit_mask::debug_mask(*self, stringify!($name), f)
            }
        }
        $crate::__mask_format!($name, Binary, Octal, LowerHex, UpperHex);
        $crate::__mask_op!($name, BitOr, bitor, BitOrAssign, bitor_assign, union, insert);
        $crate::__mask_op!($name, BitAnd, bitand, BitAndAssign, bitand_assign, intersection);
        $crate::__mask_op!($name, BitXor, bitxor, BitXorAssign, bitxor_assign, symmetric_difference, toggle);
        $crate::__mask_op!($name, Sub, sub, SubAssign, sub_assign, difference, remove);
        impl core::ops::Not for $name {
            type Output = Self;
            #[inline(always)]
            fn not(self) -> Self { self.complement() }
        }
        impl core::iter::IntoIterator for $name {
            type Item = Self;
            type IntoIter = $crate::bit_mask::MaskValues<Self>;
            #[inline]
            fn into_iter(self) -> Self::IntoIter { self.iter() }
        }
        impl core::iter::Extend<Self> for $name {
            #[inline]
            fn extend<I: IntoIterator<Item = Self>>(&mut self, iter: I) {
                for value in iter { self.insert(value); }
            }
        }
        impl core::iter::FromIterator<Self> for $name {
            #[inline]
            fn from_iter<I: IntoIterator<Item = Self>>(iter: I) -> Self {
                let mut mask = Self::empty();
                mask.extend(iter);
                mask
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __mask_format {
    ($name:ident, $($trait:ident),+) => {
        $(impl core::fmt::$trait for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                core::fmt::$trait::fmt(&self.bits(), f)
            }
        })+
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __mask_op {
    ($name:ident, $trait:ident, $op:ident, $assign:ident, $assign_op:ident, $method:ident $(, $mut_method:ident)?) => {
        impl core::ops::$trait for $name {
            type Output = Self;
            #[inline(always)]
            fn $op(self, other: Self) -> Self { self.$method(other) }
        }
        impl core::ops::$assign for $name {
            #[inline(always)]
            fn $assign_op(&mut self, other: Self) {
                $crate::__mask_op!(@assign self, other, $method $(, $mut_method)?);
            }
        }
    };
    (@assign $self:ident, $other:ident, $method:ident, $mut_method:ident) => {
        $self.$mut_method($other);
    };
    (@assign $self:ident, $other:ident, $method:ident) => {
        *$self = $self.$method($other);
    };
}
