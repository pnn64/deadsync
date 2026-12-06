//! Independent comparison with the previous named-mask implementation.
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::{align_of, size_of};

macro_rules! define_reference_masks {
    ($macro:ident, $($debug:ident)?) => {
        $macro! {
            #[derive(Clone, Copy, Default, PartialEq, Eq, Hash $(, $debug)?)]
            pub struct Small: u8 {
                const FIRST = 1 << 0;
                const SECOND = 1 << 1;
            }
        }
        $macro! {
            #[derive(Clone, Copy, Default, PartialEq, Eq, Hash $(, $debug)?)]
            pub struct Full: u8 {
                const FIRST = 1 << 0;
                const SECOND = 1 << 1;
                const THIRD = 1 << 2;
                const FOURTH = 1 << 3;
                const FIFTH = 1 << 4;
                const SIXTH = 1 << 5;
                const SEVENTH = 1 << 6;
                const EIGHTH = 1 << 7;
            }
        }
        $macro! {
            #[derive(Clone, Copy, Default, PartialEq, Eq, Hash $(, $debug)?)]
            pub struct Wide: u16 {
                const A = 1 << 0;
                const B = 1 << 1;
                const C = 1 << 2;
                const D = 1 << 3;
                const E = 1 << 4;
                const F = 1 << 5;
                const G = 1 << 6;
                const H = 1 << 7;
                const I = 1 << 8;
                const J = 1 << 9;
            }
        }
    };
}

mod old {
    use bitflags::bitflags;
    define_reference_masks!(bitflags, Debug);
}

mod native {
    use deadlib_collection::bit_mask;
    define_reference_masks!(bit_mask,);
}

fn hash(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

macro_rules! compare_values {
    ($name:ident, $bits:ty, $range:expr) => {{
        assert_eq!(size_of::<old::$name>(), size_of::<native::$name>());
        assert_eq!(align_of::<old::$name>(), align_of::<native::$name>());
        assert_eq!(old::$name::all().bits(), native::$name::all().bits());
        assert_eq!(
            old::$name::default().bits(),
            native::$name::default().bits()
        );
        for raw in $range {
            let a = old::$name::from_bits_retain(raw);
            let b = native::$name::from_bits_retain(raw);
            assert_eq!(a.bits(), b.bits());
            assert_eq!(a.is_empty(), b.is_empty());
            assert_eq!(a.is_all(), b.is_all());
            assert_eq!(a.complement().bits(), b.complement().bits());
            assert_eq!(
                old::$name::from_bits(raw).map(|m| m.bits()),
                native::$name::from_bits(raw).map(|m| m.bits())
            );
            assert_eq!(
                old::$name::from_bits_truncate(raw).bits(),
                native::$name::from_bits_truncate(raw).bits()
            );
            assert_eq!(
                format!("{a:?}/{a:#?}/{a:20?}/{a:x?}/{a:X?}"),
                format!("{b:?}/{b:#?}/{b:20?}/{b:x?}/{b:X?}"),
            );
            assert_eq!(
                format!("{a:#b}/{a:#o}/{a:08x}/{a:08X}"),
                format!("{b:#b}/{b:#o}/{b:08x}/{b:08X}"),
            );
            assert_eq!(hash(a), hash(b));
            let mut a_names = a.iter_names();
            let mut b_names = b.iter_names();
            loop {
                assert_eq!(a_names.remaining().bits(), b_names.remaining().bits());
                let old_next = a_names.next().map(|(name, mask)| (name, mask.bits()));
                let new_next = b_names.next().map(|(name, mask)| (name, mask.bits()));
                assert_eq!(old_next, new_next);
                let Some((name, bits)) = old_next else { break };
                assert_eq!(old::$name::from_name(name).unwrap().bits(), bits);
                assert_eq!(native::$name::from_name(name).unwrap().bits(), bits);
            }
            assert_eq!(
                a.iter().map(|m| m.bits()).collect::<Vec<$bits>>(),
                b.iter().map(|m| m.bits()).collect::<Vec<$bits>>(),
            );
            assert_eq!(a.into_iter().collect::<old::$name>().bits(), raw);
            assert_eq!(b.into_iter().collect::<native::$name>().bits(), raw);
        }
        assert_eq!(native::$name::from_name(""), None);
        assert_eq!(native::$name::from_name("UNKNOWN"), None);
    }};
}

macro_rules! compare_pairs {
    ($name:ident, $pairs:expr) => {{
        for (a, b) in $pairs {
            let x = old::$name::from_bits_retain(a);
            let y = old::$name::from_bits_retain(b);
            let u = native::$name::from_bits_retain(a);
            let v = native::$name::from_bits_retain(b);
            assert_eq!(x.contains(y), u.contains(v));
            assert_eq!(x.intersects(y), u.intersects(v));
            assert_eq!((x | y).bits(), (u | v).bits());
            assert_eq!((x & y).bits(), (u & v).bits());
            assert_eq!((x ^ y).bits(), (u ^ v).bits());
            assert_eq!((x - y).bits(), (u - v).bits());
            assert_eq!((!x).bits(), (!u).bits());
            for value in [false, true] {
                let (mut o, mut n) = (x, u);
                o.set(y, value);
                n.set(v, value);
                assert_eq!(o.bits(), n.bits());
                o ^= y;
                n ^= v;
                assert_eq!(o.bits(), n.bits());
                o |= y;
                n |= v;
                assert_eq!(o.bits(), n.bits());
                o &= y;
                n &= v;
                assert_eq!(o.bits(), n.bits());
                o -= y;
                n -= v;
                assert_eq!(o.bits(), n.bits());
            }
        }
    }};
}

#[test]
fn every_raw_value_matches_previous_flags() {
    compare_values!(Small, u8, 0..=u8::MAX);
    compare_values!(Full, u8, 0..=u8::MAX);
    compare_values!(Wide, u16, 0..=u16::MAX);
}

#[test]
fn operations_preserve_unknown_bits_and_truncation() {
    compare_pairs!(
        Small,
        (0..=u8::MAX).flat_map(|a| (0..=u8::MAX).map(move |b| (a, b)))
    );
    compare_pairs!(
        Full,
        (0..=u8::MAX).flat_map(|a| (0..=u8::MAX).map(move |b| (a, b)))
    );
    compare_pairs!(
        Wide,
        (0..=u16::MAX).flat_map(|a| [0, 1, 0x3ff, 0x400, 0x8000, u16::MAX].map(|b| (a, b)))
    );
}
