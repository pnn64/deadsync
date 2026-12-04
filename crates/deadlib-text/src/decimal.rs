const PAIRS: [[u8; 2]; 100] = {
    let mut pairs = [[0; 2]; 100];
    let mut n = 0;
    while n < pairs.len() {
        pairs[n] = [b'0' + (n / 10) as u8, b'0' + (n % 10) as u8];
        n += 1;
    }
    pairs
};

/// Two digits, including a leading zero. Panics when `value` exceeds 99.
#[inline]
#[must_use]
pub const fn decimal_pair(value: u8) -> [u8; 2] {
    PAIRS[value as usize]
}

/// Stack storage for any signed or unsigned 64-bit decimal integer.
#[derive(Default)]
pub struct Decimal([u8; 20]);

impl Decimal {
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self([0; 20])
    }

    #[inline]
    pub fn unsigned(&mut self, value: u64) -> &str {
        if value < 100 {
            return small_unsigned(value as usize);
        }
        let start = write_magnitude(&mut self.0, value);
        // SAFETY: write_magnitude initializes the suffix with ASCII digits.
        unsafe { core::str::from_utf8_unchecked(&self.0[start..]) }
    }

    #[inline]
    pub fn signed(&mut self, value: i64) -> &str {
        if value >= 0 {
            return self.unsigned(value as u64);
        }
        let start = write_magnitude(&mut self.0, value.unsigned_abs()) - 1;
        self.0[start] = b'-';
        // SAFETY: The suffix contains an ASCII minus sign and ASCII digits.
        unsafe { core::str::from_utf8_unchecked(&self.0[start..]) }
    }
}

#[inline]
fn small_unsigned(value: usize) -> &'static str {
    let digits = &PAIRS[value];
    // SAFETY: PAIRS contains ASCII digits exclusively.
    unsafe { core::str::from_utf8_unchecked(&digits[usize::from(value < 10)..]) }
}

#[inline]
fn write_magnitude(buffer: &mut [u8; 20], mut value: u64) -> usize {
    let mut end = buffer.len();
    while value >= 10_000 {
        let group = (value % 10_000) as usize;
        value /= 10_000;
        let [a, b] = PAIRS[group / 100];
        let [c, d] = PAIRS[group % 100];
        buffer[end - 4..end].copy_from_slice(&[a, b, c, d]);
        end -= 4;
    }
    let mut value = value as usize;
    if value >= 100 {
        buffer[end - 2..end].copy_from_slice(&PAIRS[value % 100]);
        end -= 2;
        value /= 100;
    }
    let [a, b] = PAIRS[value];
    buffer[end - 1] = b;
    if value >= 10 {
        buffer[end - 2] = a;
        end -= 1;
    }
    end - 1
}
