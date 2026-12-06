//! Owned JSON values, strict UTF-8 parsing, and deterministic JSON writing.
//!
//! Objects use sorted string keys; repeated keys keep the last value. Numbers
//! retain their unsigned, signed or floating-point representation (including
//! negative zero), and floating point values must be finite. The reader accepts
//! exactly one document and limits nesting to 127 containers.

mod de;
mod decode;
mod encode;
mod float;
mod scan;
mod ser;
mod value;

pub use de::{Error, from_slice, from_str};
pub use decode::{
    ArrayReader, Decode, DecodeError, DecodeResult, ObjectReader, Reader, decode_slice, decode_str,
};
pub use encode::{
    ArrayWriter, Encode, FieldName, ObjectWriter, Writer, encode_pretty_string_object_into,
};
pub use ser::{
    append, append_pretty, append_string, encode_u64_bool_map_into, to_string, to_string_pretty,
    to_vec, to_vec_pretty, to_writer, to_writer_pretty, try_append, try_to_vec, try_to_vec_pretty,
};
pub use value::{Map, Number, Value};
