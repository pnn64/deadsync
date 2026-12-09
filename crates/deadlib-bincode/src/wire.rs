//! Declarative wire schemas for DeadSync's persistence types.
//!
//! Field order and enum tags are part of the file format. These macros emit
//! the same straight-line trait implementations as the previous derives,
//! without a procedural macro, parser, or build-time generated files.

/// Declare a named-field structure and its bincode-compatible codecs.
///
/// The declaration is the wire schema: fields encode and decode in the exact
/// order written. Moving a field changes the format. For borrowed structures
/// with one lifetime, prefix the declaration with `encode;`, `borrow;`, or
/// `encode_borrow;` to select the supported traits. Apply a conditional
/// `#[cfg]` to the entire invocation rather than to the declaration.
///
/// ```
/// bincode::wire_struct! {
///     #[derive(Debug, PartialEq)]
///     struct Record { name: String, score: u32 }
/// }
/// let value = Record { name: "P1".into(), score: 42 };
/// let bytes = bincode::encode_to_vec(&value, bincode::config::standard()).unwrap();
/// assert_eq!(bincode::decode_from_slice::<Record, _>(&bytes, bincode::config::standard()).unwrap().0, value);
/// ```
#[macro_export]
macro_rules! wire_struct {
    (
        $(#[$meta:meta])* $vis:vis struct $name:ident {
            $($(#[$field_meta:meta])* $field_vis:vis $field:ident : $ty:ty),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis struct $name {
            $($(#[$field_meta])* $field_vis $field: $ty,)*
        }
        $crate::__wire_struct_encode!($name; $($field),*);
        impl<__Context> $crate::Decode<__Context> for $name {
            #[inline]
            fn decode<__D: $crate::de::Decoder<Context = __Context>>(
                decoder: &mut __D,
            ) -> ::core::result::Result<Self, $crate::error::DecodeError> {
                ::core::result::Result::Ok(Self { $($field: $crate::Decode::decode(decoder)?,)* })
            }
        }
        $crate::__wire_struct_borrow!($name; $($field),*);
    };
    (
        $mode:ident;
        $(#[$meta:meta])* $vis:vis struct $name:ident <$lt:lifetime> {
            $($(#[$field_meta:meta])* $field_vis:vis $field:ident : $ty:ty),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis struct $name<$lt> {
            $($(#[$field_meta])* $field_vis $field: $ty,)*
        }
        $crate::__wire_struct_borrowed!($mode; $name<$lt>; $($field),*);
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __wire_struct_encode {
    ($name:ident $(<$lt:lifetime>)?; $($field:ident),*) => {
        impl $(<$lt>)? $crate::Encode for $name $(<$lt>)? {
            #[inline]
            fn encode<__E: $crate::enc::Encoder>(
                &self,
                encoder: &mut __E,
            ) -> ::core::result::Result<(), $crate::error::EncodeError> {
                $($crate::Encode::encode(&self.$field, encoder)?;)*
                ::core::result::Result::Ok(())
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __wire_struct_borrow {
    ($name:ident $(<$lt:lifetime>)?; $($field:ident),*) => {
        impl<'__de, $( $lt, )? __Context> $crate::BorrowDecode<'__de, __Context>
            for $name $(<$lt>)? $(where '__de: $lt)?
        {
            #[inline]
            fn borrow_decode<__D: $crate::de::BorrowDecoder<'__de, Context = __Context>>(
                decoder: &mut __D,
            ) -> ::core::result::Result<Self, $crate::error::DecodeError> {
                ::core::result::Result::Ok(Self { $($field: $crate::BorrowDecode::<'_, __Context>::borrow_decode(decoder)?,)* })
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __wire_struct_borrowed {
    (encode; $name:ident <$lt:lifetime>; $($field:ident),*) => {
        $crate::__wire_struct_encode!($name<$lt>; $($field),*);
    };
    (borrow; $name:ident <$lt:lifetime>; $($field:ident),*) => {
        $crate::__wire_struct_borrow!($name<$lt>; $($field),*);
    };
    (encode_borrow; $name:ident <$lt:lifetime>; $($field:ident),*) => {
        $crate::__wire_struct_encode!($name<$lt>; $($field),*);
        $crate::__wire_struct_borrow!($name<$lt>; $($field),*);
    };
}

// Both old diagnostics described a contiguous ordinal range, but the previous
// derive used an explicit Allowed list if the declaration had a discriminant.
#[doc(hidden)]
#[macro_export]
macro_rules! __wire_enum_allowed {
    (range; $($tag:literal),+) => {{
        const ALLOWED: &$crate::error::AllowedEnumVariants =
            &$crate::error::AllowedEnumVariants::Range {
                min: 0,
                max: [$($tag as u32),+].len() as u32 - 1,
            };
        ALLOWED
    }};
    (list; $($tag:literal),+) => {{
        const ALLOWED: &$crate::error::AllowedEnumVariants =
            &$crate::error::AllowedEnumVariants::Allowed(&[$($tag),+]);
        ALLOWED
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __wire_enum_ordinals {
    ($($tag:literal),+) => {
        const _: () = {
            let tags: &[u32] = &[$($tag),+];
            let mut i = 0;
            while i < tags.len() {
                assert!(tags[i] == i as u32, "wire enum tags must be contiguous from zero");
                i += 1;
            }
        };
    };
}

/// Declare a copyable fieldless enum with explicit bincode ordinal tags.
///
/// `range;` retains the original implicit-discriminant diagnostic;
/// `list;` retains the explicit-discriminant diagnostic. The explicit
/// contiguous values make the wire format auditable and allow encoding the
/// discriminant directly, instead of dispatching to a separate encoding arm
/// for every variant. Both configurations still encode the tag as a u32.
///
/// ```
/// bincode::wire_unit_enum! {
///     range;
///     #[derive(Clone, Copy, Debug, PartialEq)]
///     enum State { Idle = 0, Active = 1 }
/// }
/// assert_eq!(bincode::encode_to_vec(State::Active, bincode::config::standard()).unwrap(), [1]);
/// ```
#[macro_export]
macro_rules! wire_unit_enum {
    ($diagnostic:ident; $(#[$meta:meta])* $vis:vis enum $name:ident {
        $($(#[$variant_meta:meta])* $variant:ident = $tag:literal),+ $(,)?
    }) => {
        $(#[$meta])*
        $vis enum $name { $($(#[$variant_meta])* $variant = $tag,)+ }
        $crate::__wire_enum_ordinals!($($tag),+);

        impl $crate::Encode for $name {
            #[inline]
            fn encode<__E: $crate::enc::Encoder>(
                &self,
                encoder: &mut __E,
            ) -> ::core::result::Result<(), $crate::error::EncodeError> {
                // All tags in a small contiguous enum have a one-byte u32
                // varint representation. Skip the general integer marker
                // selection (including in the encoded_size pass).
                if [$($tag as u32),+].len() <= 251
                    && matches!(
                        $crate::config::Config::int_encoding(encoder.config()),
                        $crate::config::IntEncoding::Variable,
                    )
                {
                    <u8 as $crate::Encode>::encode(&(*self as u8), encoder)
                } else {
                    <u32 as $crate::Encode>::encode(&(*self as u32), encoder)
                }
            }
        }
        impl<__Context> $crate::Decode<__Context> for $name {
            #[inline]
            fn decode<__D: $crate::de::Decoder<Context = __Context>>(
                decoder: &mut __D,
            ) -> ::core::result::Result<Self, $crate::error::DecodeError> {
                match <u32 as $crate::Decode<__Context>>::decode(decoder)? {
                    $($tag => ::core::result::Result::Ok(Self::$variant),)+
                    found => ::core::result::Result::Err($crate::error::DecodeError::UnexpectedVariant {
                        found,
                        type_name: stringify!($name),
                        allowed: $crate::__wire_enum_allowed!($diagnostic; $($tag),+),
                    }),
                }
            }
        }
        $crate::impl_borrow_decode!($name);
    };
}

/// Declare an enum with explicit bincode ordinal tags and optional payloads.
///
/// Tuple payloads name their bindings in the wire schema, e.g.
/// `1 => Number(value: u32)`; these remain ordinary Rust tuple variants.
/// Named fields retain their declared order.
///
/// ```
/// bincode::wire_enum! {
///     #[derive(Debug, PartialEq)]
///     enum State {
///         0 => Idle,
///         1 => Number(value: u32),
///         2 => Point { x: i32, y: i32 },
///     }
/// }
/// assert_eq!(bincode::encode_to_vec(State::Number(42), bincode::config::standard()).unwrap(), [1, 42]);
/// ```
#[macro_export]
macro_rules! wire_enum {
    ($(#[$meta:meta])* $vis:vis enum $name:ident {
        $($tag:literal => $variant:ident
            $(($($tuple_binding:ident: $tuple_ty:ty),* $(,)?))?
            $({$($field:ident: $field_ty:ty),* $(,)?})?
        ),+ $(,)?
    }) => {
        $(#[$meta])*
        $vis enum $name {
            $($variant $(($($tuple_ty),*))? $({$($field: $field_ty),*})?,)+
        }
        $crate::__wire_enum_ordinals!($($tag),+);

        impl $crate::Encode for $name {
            fn encode<__E: $crate::enc::Encoder>(
                &self,
                encoder: &mut __E,
            ) -> ::core::result::Result<(), $crate::error::EncodeError> {
                match self {
                    $(Self::$variant $(($($tuple_binding),*))? $({$($field),*})? => {
                        <u32 as $crate::Encode>::encode(&$tag, encoder)?;
                        $($($crate::Encode::encode($tuple_binding, encoder)?;)*)?
                        $($($crate::Encode::encode($field, encoder)?;)*)?
                        ::core::result::Result::Ok(())
                    },)+
                }
            }
        }
        impl<__Context> $crate::Decode<__Context> for $name {
            fn decode<__D: $crate::de::Decoder<Context = __Context>>(
                decoder: &mut __D,
            ) -> ::core::result::Result<Self, $crate::error::DecodeError> {
                match <u32 as $crate::Decode<__Context>>::decode(decoder)? {
                    $($tag => ::core::result::Result::Ok(Self::$variant
                        $(($(<$tuple_ty as $crate::Decode<__Context>>::decode(decoder)?),*))?
                        $({$($field: <$field_ty as $crate::Decode<__Context>>::decode(decoder)?),*})?
                    ),)+
                    found => ::core::result::Result::Err($crate::error::DecodeError::UnexpectedVariant {
                        found,
                        type_name: stringify!($name),
                        allowed: $crate::__wire_enum_allowed!(range; $($tag),+),
                    }),
                }
            }
        }
        impl<'__de, __Context> $crate::BorrowDecode<'__de, __Context> for $name {
            fn borrow_decode<__D: $crate::de::BorrowDecoder<'__de, Context = __Context>>(
                decoder: &mut __D,
            ) -> ::core::result::Result<Self, $crate::error::DecodeError> {
                match <u32 as $crate::Decode<__Context>>::decode(decoder)? {
                    $($tag => ::core::result::Result::Ok(Self::$variant
                        $(($(<$tuple_ty as $crate::BorrowDecode<'__de, __Context>>::borrow_decode(decoder)?),*))?
                        $({$($field: <$field_ty as $crate::BorrowDecode<'__de, __Context>>::borrow_decode(decoder)?),*})?
                    ),)+
                    found => ::core::result::Result::Err($crate::error::DecodeError::UnexpectedVariant {
                        found,
                        type_name: stringify!($name),
                        allowed: $crate::__wire_enum_allowed!(range; $($tag),+),
                    }),
                }
            }
        }
    };
}
