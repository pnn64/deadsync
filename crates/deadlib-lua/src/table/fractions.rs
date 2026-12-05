//! Lossless storage for dense arrays that share a small denominator.
use crate::{
    Error, Value,
    memory::{Buffer, Memory},
};

pub(super) struct Fractions {
    pub(super) values: Buffer<u16>,
    pub(super) divisor: u16,
}

impl Fractions {
    pub(super) const NIL: u16 = u16::MAX;
    const FALSE: u16 = u16::MAX - 1;
    const TRUE: u16 = u16::MAX - 2;
    const MAX_NUMERATOR: u16 = u16::MAX - 3;

    pub(super) fn try_appending(
        values: &[Value],
        last: Value,
        memory: &Memory,
    ) -> Result<Option<Self>, Error> {
        let mut divisor = 1u32;
        // Sample the prefix to infer a representation, then validate every
        // value before committing. Large integer arrays already use scalars.
        for &value in values.iter().take(16) {
            match value {
                Value::Number(number) if (0.0..=1.0).contains(&number) => {
                    if Self::encode(value, divisor as u16).is_some() {
                        continue;
                    }
                    let Some(next) = Self::small_denominator(number) else {
                        return Ok(None);
                    };
                    let next = u32::from(next);
                    divisor = divisor / gcd(divisor, next) * next;
                    if divisor > u32::from(Self::MAX_NUMERATOR) {
                        return Ok(None);
                    }
                }
                Value::Nil | Value::Boolean(_) => {}
                _ => return Ok(None),
            }
        }
        if divisor == 1 {
            return Ok(None);
        }
        let divisor = divisor as u16;
        let Some(last) = Self::encode(last, divisor) else {
            return Ok(None);
        };
        if !values
            .iter()
            .all(|&value| Self::encode(value, divisor).is_some())
        {
            return Ok(None);
        }
        let mut packed = Buffer::new_in(memory.clone());
        packed.try_reserve_exact(values.len().saturating_mul(2))?;
        packed.extend_with(values.len(), |index| {
            Self::encode(values[index], divisor).expect("validated fraction")
        });
        packed.push(last);
        Ok(Some(Self {
            values: packed,
            divisor,
        }))
    }

    fn small_denominator(number: f64) -> Option<u16> {
        // The convergents of a continued fraction visit increasingly large
        // denominators. Accept only candidates with identical binary64 bits.
        let mut remainder = number;
        let (mut previous_n, mut n) = (0u32, 1u32);
        let (mut previous_d, mut d) = (1u32, 0u32);
        loop {
            let whole = remainder as u32;
            let next_n = n.checked_mul(whole)?.checked_add(previous_n)?;
            let next_d = d.checked_mul(whole)?.checked_add(previous_d)?;
            if next_d > u32::from(Self::MAX_NUMERATOR) {
                return None;
            }
            if (f64::from(next_n) / f64::from(next_d)).to_bits() == number.to_bits() {
                return Some(next_d as u16);
            }
            let tail = remainder - f64::from(whole);
            if tail <= 0.0 {
                return None;
            }
            (previous_n, n) = (n, next_n);
            (previous_d, d) = (d, next_d);
            remainder = 1.0 / tail;
        }
    }

    #[inline]
    pub(super) fn encode(value: Value, divisor: u16) -> Option<u16> {
        Some(match value {
            Value::Nil => Self::NIL,
            Value::Boolean(false) => Self::FALSE,
            Value::Boolean(true) => Self::TRUE,
            Value::Number(number) => {
                let divisor = f64::from(divisor);
                let numerator = (number * divisor + 0.5) as u16;
                if numerator > Self::MAX_NUMERATOR
                    || (f64::from(numerator) / divisor).to_bits() != number.to_bits()
                {
                    return None;
                }
                numerator
            }
            _ => return None,
        })
    }

    #[inline]
    pub(super) fn value(code: u16, divisor: u16) -> Value {
        match code {
            Self::NIL => Value::Nil,
            Self::FALSE => Value::Boolean(false),
            Self::TRUE => Value::Boolean(true),
            _ => Value::Number(f64::from(code) / f64::from(divisor)),
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn get(&self, index: usize) -> Option<Value> {
        self.values
            .get(index)
            .map(|&code| Self::value(code, self.divisor))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn replace(&mut self, index: usize, value: Value) -> bool {
        let (Some(slot), Some(code)) = (
            self.values.get_mut(index),
            Self::encode(value, self.divisor),
        ) else {
            return false;
        };
        *slot = code;
        true
    }

    pub(super) fn number(code: u16) -> bool {
        code <= Self::MAX_NUMERATOR
    }
}

fn gcd(mut left: u32, mut right: u32) -> u32 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}
