use deadlib_text::Decimal;

pub(crate) struct IndexedKey {
    prefix: &'static str,
    common: [&'static str; 18],
}

// Style columns are normally in 1..=16. The reverse query accepts one extra
// column, and ArrowEffects can query zero or arbitrary signed integers.
macro_rules! indexed_key {
    ($prefix:literal) => {
        crate::indexed_key::IndexedKey::new(
            $prefix,
            [
                concat!($prefix, "0"),
                concat!($prefix, "1"),
                concat!($prefix, "2"),
                concat!($prefix, "3"),
                concat!($prefix, "4"),
                concat!($prefix, "5"),
                concat!($prefix, "6"),
                concat!($prefix, "7"),
                concat!($prefix, "8"),
                concat!($prefix, "9"),
                concat!($prefix, "10"),
                concat!($prefix, "11"),
                concat!($prefix, "12"),
                concat!($prefix, "13"),
                concat!($prefix, "14"),
                concat!($prefix, "15"),
                concat!($prefix, "16"),
                concat!($prefix, "17"),
            ],
        )
    };
}
pub(crate) use indexed_key;

impl IndexedKey {
    pub(crate) const fn new(prefix: &'static str, common: [&'static str; 18]) -> Self {
        Self { prefix, common }
    }

    #[inline]
    pub(crate) fn get<'a>(&self, index: i64, storage: &'a mut [u8; 40]) -> &'a str {
        if (index as u64) < self.common.len() as u64 {
            return self.common[index as usize];
        }
        self.format(index, storage)
    }

    #[cold]
    fn format<'a>(&self, index: i64, storage: &'a mut [u8; 40]) -> &'a str {
        let mut number = Decimal::new();
        self.join(number.signed(index), storage)
    }

    #[inline]
    pub(crate) fn unsigned<'a>(&self, index: usize, storage: &'a mut [u8; 40]) -> &'a str {
        if let Some(name) = self.common.get(index) {
            return name;
        }
        let mut number = Decimal::new();
        self.join(number.unsigned(index as u64), storage)
    }

    #[inline]
    fn join<'a>(&self, suffix: &str, storage: &'a mut [u8; 40]) -> &'a str {
        let end = self.prefix.len() + suffix.len();
        storage[..self.prefix.len()].copy_from_slice(self.prefix.as_bytes());
        storage[self.prefix.len()..end].copy_from_slice(suffix.as_bytes());
        // SAFETY: Concatenating the full contents of two valid UTF-8 strings.
        unsafe { std::str::from_utf8_unchecked(&storage[..end]) }
    }
}
