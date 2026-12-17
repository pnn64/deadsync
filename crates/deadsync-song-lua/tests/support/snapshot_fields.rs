// Compare the named fields in the order recorded by the reference build.
macro_rules! snapshot_fields {
    ($snapshot:ident, $value:ident, $($field:ident),+ $(,)?) => {
        $($snapshot.field(stringify!($field), &$value.$field);)+
    };
}
