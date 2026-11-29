//! Lua 5.1 literal arithmetic folding, without reassociation or speculative coercion.

use crate::{
    lexer::Kind,
    parser::{Ast, Expr},
};

/// NaN represents a nonconstant expression. Lua arithmetic folding already
/// excludes NaNs, leaving finite numbers, infinities and signed zeros intact.
#[derive(Default)]
pub(crate) struct Folded(Vec<f64>);

impl Folded {
    pub(crate) fn get(&self, id: usize) -> Option<f64> {
        let value = self.0[id];
        (!value.is_nan()).then_some(value)
    }

    pub(crate) fn values(&self) -> &[f64] {
        &self.0
    }
}

/// Fold every node into `folded`, replacing its contents.
pub(crate) fn literals_into(ast: &Ast, folded: &mut Folded) -> Result<(), crate::Error> {
    // Children precede parents in the flat arena, so no recursive walk is needed.
    folded.0.clear();
    crate::memory::fallible::reserve(&mut folded.0, ast.exprs.len())?;
    for (expr, _) in &ast.exprs {
        let result = match expr {
            Expr::Number(n) => *n,
            Expr::Paren(id) => folded.0[*id],
            Expr::Unary(Kind::Minus, id) => -folded.0[*id],
            Expr::Binary(
                op @ (Kind::Plus
                | Kind::Minus
                | Kind::Star
                | Kind::Slash
                | Kind::Percent
                | Kind::Caret),
                left,
                right,
                _,
            ) => folded
                .get(*left)
                .zip(folded.get(*right))
                .and_then(|(x, y)| fold_arithmetic(*op, x, y))
                .unwrap_or(f64::NAN),
            _ => f64::NAN,
        };
        folded.0.push(result);
    }
    Ok(())
}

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
