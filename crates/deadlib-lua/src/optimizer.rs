//! Lua 5.1 literal arithmetic folding, without reassociation or speculative coercion.

use crate::lexer::Kind;

pub(crate) fn fold_arithmetic(op: Kind, x: f64, y: f64) -> Option<f64> {
    let value = match op {
        Kind::Plus => x + y,
        Kind::Minus => x - y,
        Kind::Star => x * y,
        Kind::Slash if y != 0.0 => x / y,
        Kind::Percent if y != 0.0 => x - (x / y).floor() * y,
        Kind::Caret => x.powf(y),
        _ => return None,
    };
    (!value.is_nan()).then_some(value)
}
