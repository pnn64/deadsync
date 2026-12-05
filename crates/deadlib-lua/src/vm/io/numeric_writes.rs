//! Buffered file writes from numeric loops with no observable intermediate state.
use super::{Cell, FrameKind, Value, Vm, WRITE, native, slot_index};
use crate::{
    bytecode::{Instruction, Op, RK},
    vm::{
        numeric_leaf::{Expression, Input},
        reductions::{Reduction, integer, integer_loop_bounds},
    },
};

const MAX_STEPS: usize = 16;
const MAX_ARGUMENTS: usize = 12;

#[derive(Clone, Copy)]
enum Part<'a> {
    Text(&'a [u8]),
    Number(Input),
}

impl Part<'_> {
    fn number(self) -> Option<Input> {
        match self {
            Self::Number(number) => Some(number),
            Self::Text(_) => None,
        }
    }
}

impl Vm {
    #[inline(never)]
    pub(in crate::vm) fn reduce_numeric_file_writes(
        &mut self,
        base: usize,
        control: usize,
        body: &[Instruction],
        program: usize,
        prototype: usize,
    ) -> Option<Reduction> {
        let [global, member, rest @ ..] = body else {
            return None;
        };
        let index = control + 3;
        let rest = match rest.split_last()? {
            (last, before) if last.op == Op::Close && usize::from(last.a) == index => before,
            _ => rest,
        };
        let (call, steps) = rest.split_last()?;
        let count = usize::from(call.b);
        let arg_start = usize::from(call.a) + 1;
        if call.op != Op::Call
            || call.c != 0
            || !(1..=MAX_ARGUMENTS).contains(&count)
            || steps.len() > MAX_STEPS
            || global.op != Op::GetGlobal
            || global.a != call.a
            || usize::from(global.a) <= index
            || member.op != Op::GetTable
            || member.a != call.a
            || member.b != u16::from(call.a)
            || member.c < RK
            || !self.sort_fast_context()
            || !self.registers.memory().uses_global_allocator()
            || self.open_upvalues.iter().any(|&id| {
                matches!(self.upvalues[id as usize], Cell::Open(thread, reg)
                    if thread == self.thread && reg >= base + index)
            })
        {
            return None;
        }

        let internal = base + control;
        let previous = integer(self.registers[internal])?;
        let limit = integer(self.registers[internal + 1])?;
        let step = integer(self.registers[internal + 2])?;
        let (first, iterations) = integer_loop_bounds(previous, limit, step)?;
        let FrameKind::Lua(function) = self.frames.last()?.function() else {
            return None;
        };
        let closure = &self.functions[slot_index(function.0)];
        let constants = self.programs[program].bound_constants(prototype);
        let Value::Table(library) =
            self.tables[slot_index(closure.env.0)].get(constants[global.c as usize])
        else {
            return None;
        };
        if self.tables[slot_index(library.0)].get(constants[(member.c - RK) as usize])
            != Value::Native(WRITE)
        {
            return None;
        }
        let env = self.builtin_environment(WRITE);
        let file = self.tables[slot_index(env.0)].get_integer(2);
        let key = self.file_key(file, false)?;
        if !self.has_numeric_call_space(count + 1) || !self.gc_checkpoint_idle() {
            return Some(Reduction::Retry);
        }

        let constants = self.programs[program].bound_constants(prototype);
        let strings = &self.strings.bytes;
        let literal = |value| match value {
            Value::String(id) => Some(Part::Text(strings.get(id.0)?.as_ref())),
            Value::Number(number) => Some(Part::Number(Input::Constant(number))),
            _ => None,
        };
        let mut parts = [None; MAX_ARGUMENTS];
        let mut expressions = [Expression::Value(Input::Argument(0)); MAX_STEPS];
        let mut expressions_len = 0;
        for &instruction in steps {
            let dest = usize::from(instruction.a).checked_sub(arg_start)?;
            let operand = |operand: u32| {
                let reg = operand as usize;
                if operand >= RK {
                    literal(constants[(operand - RK) as usize])
                } else if reg == index {
                    Some(Part::Number(Input::Argument(0)))
                } else if reg < control {
                    literal(self.registers[base + reg])
                } else {
                    parts.get(reg.checked_sub(arg_start)?).copied().flatten()
                }
            };
            let expression = match instruction.op {
                Op::Load if instruction.b == 0 => {
                    *parts.get_mut(dest)? = Some(literal(constants[instruction.c as usize])?);
                    continue;
                }
                Op::Move if instruction.c == 0 => {
                    let value = operand(u32::from(instruction.b))?;
                    *parts.get_mut(dest)? = Some(value);
                    continue;
                }
                Op::Neg => Expression::Negate(operand(u32::from(instruction.b))?.number()?),
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow => Expression::Binary(
                    instruction.op,
                    operand(u32::from(instruction.b))?.number()?,
                    operand(instruction.c)?.number()?,
                ),
                _ => return None,
            };
            expressions[expressions_len] = expression;
            expressions_len += 1;
            *parts.get_mut(dest)? = Some(Part::Number(Input::Argument(expressions_len)));
        }
        let parts = &parts[..count];
        if parts.iter().any(Option::is_none) {
            return None;
        }

        let mut written = 0;
        let mut next = first as i64;
        let mut values = [0.0; MAX_STEPS + 1];
        let appended = self.io.files.get_mut(key)?.try_write_buffered(|write| {
            if expressions_len == 0
                && let [Some(Part::Text(bytes))] = parts
            {
                let rows = usize::try_from(iterations - 1).unwrap_or(usize::MAX);
                written = write.repeat(bytes, rows) as i128;
                next = (first + written * step) as i64;
                return Some(());
            }
            // Stop before a flush, a resize, or the final ordinary iteration.
            while written < iterations - 1 {
                values[0] = next as f64;
                for (i, expression) in expressions[..expressions_len].iter().enumerate() {
                    values[i + 1] = expression.evaluate_with(|operand| read(operand, &values))?;
                }
                if !write.attempt(|row| {
                    for part in parts.iter().flatten() {
                        match *part {
                            Part::Text(bytes) => row.append(bytes)?,
                            Part::Number(number) if crate::locale::decimal_is_dot() => {
                                row.append(native::number_text(read(number, &values)?).as_bytes())?;
                            }
                            Part::Number(_) => return None,
                        }
                    }
                    Some(())
                }) {
                    break;
                }
                next += step as i64;
                written += 1;
            }
            Some(())
        });
        if !appended || written == 0 {
            return Some(Reduction::Retry);
        }
        let last = Value::Number((next - step as i64) as f64);
        self.registers[internal] = last;
        self.registers[base + index] = last;
        self.gc.pending = false;
        Some(Reduction::Partial)
    }
}

fn read(operand: Input, values: &[f64]) -> Option<f64> {
    Some(match operand {
        Input::Argument(index) => values[index],
        Input::Constant(value) => value,
    })
}
