//! A transactional interpreter for a completely emitted, unpublished chunk.
//! The environment may only stage scalar writes; no externally observable
//! call or mutation can take place until the whole execution succeeds.
use super::{Function, HOOK_JUMP, Op, RK};
use crate::{
    Value,
    bytecode::{BOOLEAN_SKIP, COMPARE_BRANCH, Constant, OPEN_ARGS},
};

pub(crate) trait ScalarEnvironment {
    fn read(&mut self, index: u32, name: &[u8]) -> Option<Value>;
    fn stage(&mut self, index: u32, name: &[u8], value: Value) -> Option<()>;
    fn call(&mut self, function: Value, args: &[Value], room: usize) -> Option<Value>;
}

#[inline]
fn primitive(value: Value) -> bool {
    matches!(value, Value::Nil | Value::Boolean(_) | Value::Number(_))
}
#[inline]
fn number(value: Value) -> Option<f64> {
    if let Value::Number(n) = value {
        Some(n)
    } else {
        None
    }
}

pub(super) fn evaluate(
    function: &Function,
    env: &mut dyn ScalarEnvironment,
    room: usize,
) -> Option<Option<Value>> {
    const MAX_REGISTERS: usize = 32;
    let width = usize::from(function.max.max(function.debug_stack).max(2));
    if width > MAX_REGISTERS
        || width > room
        || !function.upvalues.is_empty()
        || !function.pending_jumps.is_empty()
        || !function.loops.is_empty()
    {
        return None;
    }
    let mut scratch = [Value::Nil; MAX_REGISTERS];
    let regs = &mut scratch[..width];
    let constant = |index: usize| {
        Some(match function.constants.stored(index)?.0 {
            Constant::Nil => Value::Nil,
            Constant::Boolean(v) => Value::Boolean(*v),
            Constant::Number(n) => Value::Number(*n),
            _ => return None,
        })
    };
    let operand = |regs: &[Value], index: u32| {
        if index < RK {
            regs.get(index as usize).copied()
        } else {
            constant((index - RK) as usize)
        }
    };
    let global_name = |index: u32| {
        let (value, strings) = function.constants.stored(index as usize)?;
        value.string(strings)
    };
    let code = &function.code;
    let mut pc = 0usize;
    // An unbounded or complex loop simply executes through the published VM.
    for _ in 0..code.len().saturating_mul(3).min(2048) {
        let i = &code.get(pc)?.instruction;
        let a = usize::from(i.a);
        let b = usize::from(i.b);
        pc += 1;
        let value = match i.op {
            Op::Load if i.b == 0 => constant(i.c as usize)?,
            Op::Load if i.b == 1 && a < width && constant(i.c as usize)? == Value::Nil => continue,
            Op::Move if i.c == 0 => *regs.get(b)?,
            Op::GetGlobal => env.read(i.c, global_name(i.c)?)?,
            Op::SetGlobal => {
                let value = *regs.get(a)?;
                if !primitive(value) {
                    return None;
                }
                env.stage(i.c, global_name(i.c)?, value)?;
                continue;
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow => {
                let x = number(operand(regs, u32::from(i.b))?)?;
                let y = number(operand(regs, i.c)?)?;
                Value::Number(match i.op {
                    Op::Add => x + y,
                    Op::Sub => x - y,
                    Op::Mul => x * y,
                    Op::Div => x / y,
                    Op::Mod => x - (x / y).floor() * y,
                    Op::Pow => x.powf(y),
                    _ => unreachable!(),
                })
            }
            Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                let x = operand(regs, u32::from(i.b))?;
                let y = operand(regs, i.c)?;
                if !primitive(x) || !primitive(y) {
                    return None;
                }
                Value::Boolean(match i.op {
                    Op::Eq => x == y,
                    Op::Ne => x != y,
                    Op::Lt => number(x)? < number(y)?,
                    Op::Le => number(x)? <= number(y)?,
                    Op::Gt => number(x)? > number(y)?,
                    Op::Ge => number(x)? >= number(y)?,
                    _ => unreachable!(),
                })
            }
            Op::Neg => Value::Number(-number(*regs.get(b)?)?),
            Op::Not => Value::Boolean(!regs.get(b)?.is_truthy()),
            Op::Bool if i.c <= 1 => {
                let v = *regs.get(b)?;
                if i.c == 0 {
                    v
                } else {
                    Value::Boolean(!v.is_truthy())
                }
            }
            Op::Jump if matches!(i.b, 0 | HOOK_JUMP | BOOLEAN_SKIP) => {
                pc = i.c as usize;
                continue;
            }
            Op::JumpTrue | Op::JumpFalse if i.b == 0 || i.b == COMPARE_BRANCH => {
                if regs.get(a)?.is_truthy() == (i.op == Op::JumpTrue) {
                    pc = i.c as usize;
                }
                continue;
            }
            Op::Call if i.b != OPEN_ARGS && i.c <= 1 => {
                let function = *regs.get(a)?;
                let args = regs.get(a + 1..a + 1 + b)?;
                let result = env.call(function, args, room - width)?;
                if i.c == 0 { Value::Nil } else { result }
            }
            Op::Close if a < width => continue,
            Op::Return if i.c <= 1 && a <= width => {
                if i.c == 0 {
                    return Some(None);
                }
                let value = *regs.get(a)?;
                return primitive(value).then_some(Some(value));
            }
            _ => return None,
        };
        *regs.get_mut(a)? = value;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::{DirectOutput, Spare, evaluate_direct_effects};

    #[derive(Default)]
    struct Environment {
        writes: Vec<(Vec<u8>, Value)>,
        calls: usize,
    }

    impl ScalarEnvironment for Environment {
        fn read(&mut self, _index: u32, name: &[u8]) -> Option<Value> {
            if name == b"assert" {
                return Some(Value::Native(0));
            }
            if name == b"unknown" {
                return Some(Value::Native(1));
            }
            Some(
                self.writes
                    .iter()
                    .rev()
                    .find(|(n, _)| n == name)
                    .map_or(Value::Number(1.), |(_, v)| *v),
            )
        }

        fn stage(&mut self, _index: u32, name: &[u8], value: Value) -> Option<()> {
            self.writes.push((name.to_vec(), value));
            Some(())
        }

        fn call(&mut self, value: Value, args: &[Value], _room: usize) -> Option<Value> {
            self.calls += 1;
            let [v] = args else {
                return None;
            };
            if value == Value::Native(0) && v.is_truthy() {
                Some(*v)
            } else {
                None
            }
        }
    }

    fn run(source: &str, environment: &mut Environment) -> DirectOutput {
        let source = format!("local x=1; {}{}", " ".repeat(300), source);
        evaluate_direct_effects(source.as_bytes(), &mut Spare::default(), environment, 64)
            .unwrap()
            .unwrap_or_else(|| {
                panic!(
                    "direct compiler rejected {}",
                    String::from_utf8_lossy(source.as_bytes())
                )
            })
    }

    #[test]
    fn speculative_effects_execute_only_complete_supported_paths() {
        let mut env = Environment::default();
        assert!(matches!(
            run(
                "while x do a=7; x=false end; if a==7 then a=42 end; assert(a==42)",
                &mut env
            ),
            DirectOutput::Scalar(None)
        ));
        assert_eq!(
            env.writes,
            [
                (b"a".to_vec(), Value::Number(7.)),
                (b"a".to_vec(), Value::Number(42.))
            ]
        );
        assert_eq!(env.calls, 1);
        let mut env = Environment::default();
        assert!(matches!(
            run("a=2; unknown(a); a=3", &mut env),
            DirectOutput::Program(_)
        ));
        assert_eq!(env.writes, [(b"a".to_vec(), Value::Number(2.))]);
        assert_eq!(env.calls, 1);
        let mut env = Environment::default();
        assert!(matches!(
            run("a=2; assert(false); a=3", &mut env),
            DirectOutput::Program(_)
        ));
        assert_eq!(env.writes, [(b"a".to_vec(), Value::Number(2.))]);
        let mut env = Environment::default();
        assert!(matches!(
            run("while true do x=false end", &mut env),
            DirectOutput::Program(_)
        ));
        assert!(env.writes.is_empty());
    }
}
