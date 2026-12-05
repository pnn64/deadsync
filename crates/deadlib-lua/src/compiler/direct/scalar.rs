//! Interpret a small, fully parsed straight-line scalar chunk before it
//! acquires published code, runtime bindings or a closure.
use super::{Function, Op, RK};
use crate::{Value, bytecode::Constant};

#[derive(Clone, Copy)]
enum Scalar {
    Value(Value),
    Assert,
}

impl Scalar {
    fn truthy(self) -> bool {
        match self {
            Self::Value(value) => value.is_truthy(),
            Self::Assert => true,
        }
    }

    fn number(self) -> Option<f64> {
        match self {
            Self::Value(Value::Number(number)) => Some(number),
            _ => None,
        }
    }
}

pub(super) fn evaluate(
    function: &Function,
    builtin_assert: bool,
    register_room: usize,
) -> Option<Option<Value>> {
    const MAX_REGISTERS: usize = 16;
    let width = usize::from(function.max.max(function.debug_stack).max(2));
    if width > MAX_REGISTERS || width > register_room || !function.upvalues.is_empty() {
        return None;
    }
    let mut scratch = [Scalar::Value(Value::Nil); MAX_REGISTERS];
    let registers = &mut scratch[..width];
    let scalar = |index: usize| {
        Some(Scalar::Value(match function.constants.stored(index)?.0 {
            Constant::Nil => Value::Nil,
            Constant::Boolean(value) => Value::Boolean(*value),
            Constant::Number(number) => Value::Number(*number),
            _ => return None,
        }))
    };
    let operand = |registers: &[Scalar], index: u32| {
        if index < RK {
            registers.get(index as usize).copied()
        } else {
            scalar((index - RK) as usize)
        }
    };
    for (pc, instruction) in function.code.iter().enumerate() {
        let a = usize::from(instruction.a);
        let b = usize::from(instruction.b);
        let c = instruction.c as usize;
        let value = match instruction.op {
            Op::Load if instruction.b & 1 == 0 => scalar(c)?,
            Op::Load if a < width && matches!(function.constants.stored(c)?.0, Constant::Nil) => {
                continue;
            }
            Op::Move if instruction.c == 0 => *registers.get(b)?,
            Op::Bool if instruction.c <= 1 => {
                let previous = function.code.get(pc.checked_sub(1)?)?;
                if usize::from(previous.a) != b
                    || !matches!(
                        previous.op,
                        Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge
                    )
                {
                    return None;
                }
                let value = *registers.get(b)?;
                if instruction.c == 0 {
                    value
                } else {
                    Scalar::Value(Value::Boolean(!value.truthy()))
                }
            }
            Op::GetGlobal if builtin_assert => {
                let (constant, strings) = function.constants.stored(c)?;
                if constant.string(strings)? != b"assert" {
                    return None;
                }
                Scalar::Assert
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow => {
                let left = operand(registers, u32::from(instruction.b))?.number()?;
                let right = operand(registers, instruction.c)?.number()?;
                let result = match instruction.op {
                    Op::Add => left + right,
                    Op::Sub => left - right,
                    Op::Mul => left * right,
                    Op::Div => left / right,
                    Op::Mod => left - (left / right).floor() * right,
                    Op::Pow => left.powf(right),
                    _ => unreachable!(),
                };
                Scalar::Value(Value::Number(result))
            }
            Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                let left = operand(registers, u32::from(instruction.b))?.number()?;
                let right = operand(registers, instruction.c)?.number()?;
                let result = match instruction.op {
                    Op::Eq => left == right,
                    Op::Ne => left != right,
                    Op::Lt => left < right,
                    Op::Le => left <= right,
                    Op::Gt => left > right,
                    Op::Ge => left >= right,
                    _ => unreachable!(),
                };
                Scalar::Value(Value::Boolean(result))
            }
            Op::Neg => Scalar::Value(Value::Number(-registers.get(b)?.number()?)),
            Op::Not => Scalar::Value(Value::Boolean(!registers.get(b)?.truthy())),
            // Successful assert with one scalar argument is the identity.
            Op::Call if b == 1 && c <= 1 && matches!(registers.get(a)?, Scalar::Assert) => {
                let value = *registers.get(a + 1)?;
                if !value.truthy() {
                    return None;
                }
                value
            }
            Op::Close if a < width => continue,
            Op::Return if c <= 1 && a <= width => {
                // The direct frontend appends an implicit empty return. Do
                // not skip unrelated instructions from a terminated block.
                let rest = &function.code[pc + 1..];
                if !rest.is_empty()
                    && !matches!(rest, [next] if next.op == Op::Return && next.a == 0 && next.c == 0)
                {
                    return None;
                }
                if c == 0 {
                    return Some(None);
                }
                let Scalar::Value(value) = *registers.get(a)? else {
                    return None;
                };
                return Some(Some(value));
            }
            // No callbacks, branches, global writes, allocations, or dynamic
            // arguments can be executed without publishing the real chunk.
            _ => return None,
        };
        *registers.get_mut(a)? = value;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::{DirectOutput, Spare, evaluate_direct_scalar};

    #[test]
    fn scalar_execution_uses_parsed_constants_and_resources() {
        let mut spare = Spare::default();
        let mut evaluate = |source: &[u8], builtin_assert, room| match evaluate_direct_scalar(
            source,
            &mut spare,
            builtin_assert,
            room,
        )
        .unwrap()
        {
            Some(DirectOutput::Scalar(value)) => Some(value),
            _ => None,
        };
        for (source, expected) in [
            (b"local x=6; x=x*7; return x".as_slice(), Value::Number(42.)),
            (b"local x=-5; x=x%3; return x", Value::Number(1.)),
            (b"local x=12; return x/3", Value::Number(4.)),
            (b"local x=3; return x^3", Value::Number(27.)),
            (b"local x=0; return 1/x", Value::Number(f64::INFINITY)),
            (b"local x=-0; return 1/x", Value::Number(f64::NEG_INFINITY)),
            (b"local x=3; return x==3", Value::Boolean(true)),
            (b"local x=3; return x<0", Value::Boolean(false)),
            (b"local x=3; assert(x==3); return x", Value::Number(3.)),
            (b"local x=3; return nil", Value::Nil),
        ] {
            assert_eq!(
                evaluate(source, true, 16),
                Some(Some(expected)),
                "{source:?}"
            );
        }
        assert_eq!(evaluate(b"local x=5; assert(x==5)", true, 16), Some(None));
        assert_eq!(evaluate(b"local x=5; assert(x==5)", false, 16), None);
        assert_eq!(evaluate(b"local x=5; assert(x==5)", true, 1), None);
        for source in [
            b"local x=1; assert(x==2)".as_slice(),
            b"local x=1; f(x)",
            b"local x=1; G=x",
            b"local x=1; return 1, 2",
            b"local x=1; return ...",
            b"local x=1; @",
            b"local x={}; return 1",
            b"local x=1; if x==1 then x=2 end; return x",
        ] {
            assert_eq!(evaluate(source, true, 16), None, "{source:?}");
        }
        assert_eq!(
            evaluate(b"local x=4; x=x*10; return x+2", true, 16),
            Some(Some(Value::Number(42.)))
        );
    }

    #[test]
    fn scalar_execution_matches_published_numeric_chunks() {
        let mut spare = Spare::default();
        let mut vm = crate::Vm::new();
        let inputs = ["-0", "0", "1", "-4", "3", "2.5", "10000000000"];
        let mut checked = 0;
        for left in inputs {
            for right in inputs {
                for op in [
                    "+", "-", "*", "/", "%", "^", "==", "~=", "<", ">=", "<=", ">",
                ] {
                    let source = format!("local x={left}; local y={right}; return x{op}y");
                    let Some(DirectOutput::Scalar(Some(expected))) =
                        evaluate_direct_scalar(source.as_bytes(), &mut spare, true, 16).unwrap()
                    else {
                        continue;
                    };
                    let program =
                        crate::compile_named(source.as_bytes(), b"=scalar differential").unwrap();
                    let actual = vm.execute(&program).unwrap();
                    match (expected, actual) {
                        (Value::Number(expected), [Value::Number(actual)]) => {
                            assert!(
                                expected.to_bits() == actual.to_bits()
                                    || expected.is_nan() && actual.is_nan(),
                                "{source}: {expected:?} != {actual:?}"
                            );
                        }
                        (value, actual) => assert_eq!([value], actual, "{source}"),
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked >= 500);
    }
}
