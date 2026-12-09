//! Lua 5.1 math operations, binary scaling and the pinned MSVC random stream.
use super::*;
use std::cell::Cell;

pub(super) const MATH_FIRST: u64 = 32;
pub(super) const MATH_MIN: u64 = 43;
pub(super) const MATH_MAX: u64 = 44;
pub(super) const MATH_FMOD: u64 = 45;
pub(super) const MATH_LAST: u64 = 59;

#[inline]
pub(super) fn numeric_primitive(id: u64, args: &[Value]) -> Option<Value> {
    let number = match (id, args) {
        (32, [Value::Number(x)]) => x.abs(),
        (33, [Value::Number(x)]) => x.floor(),
        (34, [Value::Number(x)]) => x.ceil(),
        (35, [Value::Number(x)]) => x.sqrt(),
        (MATH_FMOD, [Value::Number(x), Value::Number(y)]) => x % y,
        _ => return None,
    };
    Some(Value::Number(number))
}

#[inline]
pub(super) fn numeric_extremum(first: Value, second: Value, minimum: bool) -> Option<Value> {
    let (Value::Number(first), Value::Number(second)) = (first, second) else {
        return None;
    };
    let replace = if minimum {
        second < first
    } else {
        second > first
    };
    Some(Value::Number(if replace { second } else { first }))
}

// The Windows CRT used by the reference keeps rand/srand state per OS thread,
// shared by Lua states on that thread. This stream is portable and deterministic;
// its byte-exact reference contract is the Windows MSVC build.
thread_local! {static RANDOM:Cell<u32>=const {Cell::new(1)};}

fn fail(message: impl Into<Box<str>>) -> Error {
    Error::new(ErrorKind::Runtime, 0, message)
}

fn frexp(n: f64) -> (f64, i32) {
    let bits = n.to_bits();
    let exponent = ((bits >> 52) & 2047) as i32;
    if exponent == 2047 {
        return (n, if cfg!(windows) { -1 } else { 0 });
    }
    if n == 0.0 {
        return (n, 0);
    }
    if exponent == 0 {
        let (fraction, e) = frexp(n * 18014398509481984.0);
        return (fraction, e - 54);
    }
    (
        f64::from_bits((bits & 0x800fffffffffffff) | (1022u64 << 52)),
        exponent - 1022,
    )
}

pub(super) fn ldexp(n: f64, exponent: i32) -> f64 {
    const FRACTION: u64 = (1 << 52) - 1;
    let bits = n.to_bits();
    let sign = bits & (1 << 63);
    let mut source = ((bits >> 52) & 2047) as i64;
    let mut fraction = bits & FRACTION;
    if source == 2047 {
        return n;
    }
    if source == 0 {
        if fraction == 0 {
            return n;
        }
        // Move the leading one into the implicit bit of a normal significand.
        let shift = fraction.leading_zeros() - 11;
        fraction = (fraction << shift) & FRACTION;
        source = 1 - i64::from(shift);
    }
    let target = source + i64::from(exponent);
    if target >= 2047 {
        return f64::from_bits(sign | (2047u64 << 52));
    }
    if target > 0 {
        return f64::from_bits(sign | ((target as u64) << 52) | fraction);
    }
    let shift = 1 - target;
    if shift > 53 {
        return f64::from_bits(sign);
    }
    let mantissa = fraction | (1 << 52);
    let mut rounded = mantissa >> shift;
    let remainder = mantissa & ((1u64 << shift) - 1);
    let half = 1u64 << (shift - 1);
    if remainder > half || (remainder == half && rounded & 1 != 0) {
        rounded += 1;
    }
    f64::from_bits(sign | rounded)
}

impl Vm {
    pub(super) fn open_math(&mut self) -> Result<(), Error> {
        let table = self.try_new_table()?;
        for (i, name) in [
            b"abs".as_slice(),
            b"floor",
            b"ceil",
            b"sqrt",
            b"sin",
            b"cos",
            b"tan",
            b"exp",
            b"log",
            b"log10",
            b"pow",
            b"min",
            b"max",
            b"fmod",
            b"asin",
            b"acos",
            b"atan",
            b"sinh",
            b"cosh",
            b"tanh",
            b"atan2",
            b"deg",
            b"rad",
            b"modf",
            b"frexp",
            b"ldexp",
            b"random",
            b"randomseed",
        ]
        .iter()
        .enumerate()
        {
            let key = self.try_intern(name)?;
            self.raw_set(table, key, Value::Native(MATH_FIRST + i as u64))?;
        }
        for (name, value) in [
            (b"mod".as_slice(), Value::Native(45)),
            (b"pi", Value::Number(std::f64::consts::PI)),
            (b"huge", Value::Number(f64::INFINITY)),
        ] {
            let key = self.try_intern(name)?;
            self.raw_set(table, key, value)?;
        }
        self.set_global(b"math", Value::Table(table))?;
        Ok(())
    }
    #[inline]
    pub(super) fn math_unary(id: u64, x: f64) -> Option<f64> {
        Some(match id {
            32 => x.abs(),
            33 => x.floor(),
            34 => x.ceil(),
            35 => x.sqrt(),
            36 => x.sin(),
            37 => x.cos(),
            38 => x.tan(),
            39 => x.exp(),
            40 => x.ln(),
            41 => x.log10(),
            46 => x.asin(),
            47 => x.acos(),
            48 => x.atan(),
            49 => x.sinh(),
            50 => x.cosh(),
            51 => x.tanh(),
            53 => x / (std::f64::consts::PI / 180.0),
            54 => x * (std::f64::consts::PI / 180.0),
            _ => return None,
        })
    }
    pub(super) fn math_binary(id: u64, x: f64, y: f64) -> f64 {
        match id {
            42 => x.powf(y),
            45 => x % y,
            52 => x.atan2(y),
            _ => unreachable!("binary math IDs are fixed"),
        }
    }
    #[inline]
    pub(super) fn math_split(id: u64, x: f64) -> (f64, f64) {
        if id == 55 {
            let integral = x.trunc();
            let fraction = if x.is_infinite() {
                0.0f64.copysign(x)
            } else {
                (x - integral).copysign(x)
            };
            (integral, fraction)
        } else {
            let (fraction, exponent) = frexp(x);
            (fraction, f64::from(exponent))
        }
    }
    fn math_number(&self, base: usize, count: usize, index: usize) -> Result<f64, Error> {
        self.number(self.argument(base, count, index))
            .ok_or_else(|| self.argument_type_error(base, count, index, "number"))
    }
    #[inline(never)]
    pub(super) fn math_native(
        &mut self,
        id: u64,
        base: usize,
        count: usize,
    ) -> Result<usize, Error> {
        if id == 58 {
            // Lua 5.1 draws before checking bounds or argument count, including errors.
            let r = RANDOM.with(|state| {
                let next = state.get().wrapping_mul(214013).wrapping_add(2531011);
                state.set(next);
                f64::from(((next >> 16) & 32767) % 32767) / 32767.0
            });
            let value = match count {
                0 => r,
                1 => {
                    let upper = self.integer_argument(base, count, 0, None)? as i32;
                    if upper < 1 {
                        return Err(self.argument_error(0, b"interval is empty"));
                    }
                    (r * f64::from(upper)).floor() + 1.0
                }
                2 => {
                    let lower = self.integer_argument(base, count, 0, None)? as i32;
                    let upper = self.integer_argument(base, count, 1, None)? as i32;
                    if lower > upper {
                        return Err(self.argument_error(1, b"interval is empty"));
                    }
                    (r * f64::from(upper.wrapping_sub(lower).wrapping_add(1))).floor()
                        + f64::from(lower)
                }
                _ => return Err(fail("wrong number of arguments")),
            };
            self.registers[base] = Value::Number(value);
            return Ok(1);
        }
        if id == 59 {
            let seed = self.integer_argument(base, count, 0, None)? as u32;
            RANDOM.with(|state| state.set(seed));
            return Ok(0);
        }
        if id == 57 {
            // The pinned MSVC Lua 5.1 build evaluates ldexp's exponent check
            // before its mantissa check. This determines which error is raised
            // when both arguments are invalid, including a missing exponent.
            let exponent = self.integer_argument(base, count, 1, None)? as i32;
            let x = self.math_number(base, count, 0)?;
            self.registers[base] = Value::Number(ldexp(x, exponent));
            return Ok(1);
        }
        if matches!(id, 42 | 45 | 52) {
            // The pinned Linux/glibc GCC oracle checks the second C-call
            // operand first; the MSVC oracle checks the first operand first.
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            let (x, y) = {
                let y = self.math_number(base, count, 1)?;
                (self.math_number(base, count, 0)?, y)
            };
            #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
            let (x, y) = {
                let x = self.math_number(base, count, 0)?;
                (x, self.math_number(base, count, 1)?)
            };
            self.registers[base] = Value::Number(Self::math_binary(id, x, y));
            return Ok(1);
        }
        let x = self.math_number(base, count, 0)?;
        let result = match id {
            MATH_MIN | MATH_MAX => {
                let mut best = x;
                for index in 1..count {
                    let n = self.math_number(base, count, index)?;
                    if if id == MATH_MIN { n < best } else { n > best } {
                        best = n;
                    }
                }
                best
            }
            55 | 56 => {
                let (first, second) = Self::math_split(id, x);
                self.resize_registers(self.registers.len().max(base + 2));
                self.registers[base] = Value::Number(first);
                self.registers[base + 1] = Value::Number(second);
                return Ok(2);
            }
            _ => Self::math_unary(id, x).expect("math ID range is fixed"),
        };
        self.registers[base] = Value::Number(result);
        Ok(1)
    }
    #[cold]
    #[inline(never)]
    pub(super) fn tonumber_native(&mut self, base: usize, count: usize) -> Result<Value, Error> {
        let radix = self.integer_argument(base, count, 1, Some(10))? as i32;
        if radix == 10 {
            if count == 0 {
                return Err(self.argument_error(0, b"value expected"));
            }
            return Ok(self
                .number(self.argument(base, count, 0))
                .map_or(Value::Nil, Value::Number));
        }
        let string = self.string_argument(base, count, 0)?;
        if !(2..=36).contains(&radix) {
            return Err(self.argument_error(1, b"base out of range"));
        }
        let radix = radix as u8;
        let text = &self.strings.bytes[slot_index(string.0)];
        let text = crate::locale::trim_number_text(text);
        let (negative, text) = match text.first() {
            Some(b'-') => (true, &text[1..]),
            Some(b'+') => (false, &text[1..]),
            _ => (false, text),
        };
        let text = if radix == 16 && (text.starts_with(b"0x") || text.starts_with(b"0X")) {
            &text[2..]
        } else {
            text
        };
        if text.is_empty() {
            return Ok(Value::Nil);
        }
        let text = if text.len() >= 64 && text.starts_with(b"00000000") {
            &text[crate::pattern::byte_run(text, b'0')..]
        } else {
            text
        };
        let maximum = if std::mem::size_of::<std::ffi::c_ulong>() == 4 {
            u64::from(u32::MAX)
        } else {
            u64::MAX
        };
        let mut value = 0u64;
        let mut digits = text.iter();
        while let Some(&byte) = digits.next() {
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'z' => byte - b'a' + 10,
                b'A'..=b'Z' => byte - b'A' + 10,
                _ => return Ok(Value::Nil),
            };
            if digit >= radix {
                return Ok(Value::Nil);
            }
            let Some(next) = value
                .checked_mul(u64::from(radix))
                .and_then(|v| v.checked_add(u64::from(digit)))
                .filter(|&v| v <= maximum)
            else {
                // strtoul has already saturated, but an invalid trailing
                // byte still makes the conversion fail.
                let tail = digits.as_slice();
                let decimal = radix.min(10);
                let alpha = radix.saturating_sub(10);
                let end = crate::pattern::scan_boundary(tail, |byte| {
                    (byte.wrapping_sub(b'0') >= decimal)
                        & ((byte | 0x20).wrapping_sub(b'a') >= alpha)
                });
                return Ok(if end == tail.len() {
                    Value::Number(maximum as f64)
                } else {
                    Value::Nil
                });
            };
            value = next;
        }
        if negative {
            value = value.wrapping_neg() & maximum;
        }
        Ok(Value::Number(value as f64))
    }
}
