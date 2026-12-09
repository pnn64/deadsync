//! Lua functions with straight-line numeric or comparison results.

use super::{FunctionId, Value, Vm, slot_index};
use crate::bytecode::{Instruction, Op, PrototypeBody, RK};

#[derive(Clone, Copy)]
pub(super) enum Input {
    Argument(usize),
    Constant(f64),
}

impl Input {
    fn number(self, arguments: &[Value]) -> Option<f64> {
        match self {
            Self::Constant(value) => Some(value),
            Self::Argument(index) => match *arguments.get(index)? {
                Value::Number(value) => Some(value),
                _ => None,
            },
        }
    }
}

fn decode_input(index: u32, params: u16, constants: &[Value]) -> Option<Input> {
    if index < u32::from(params) {
        Some(Input::Argument(index as usize))
    } else if index >= RK
        && let Value::Number(value) = constants[(index - RK) as usize]
    {
        Some(Input::Constant(value))
    } else {
        None
    }
}

#[derive(Clone, Copy)]
pub(super) enum Expression {
    Value(Input),
    Negate(Input),
    Binary(Op, Input, Input),
}

impl Expression {
    fn evaluate(self, arguments: &[Value]) -> Option<f64> {
        self.evaluate_with(|input| input.number(arguments))
    }

    pub(super) fn evaluate_with(
        self,
        mut operand: impl FnMut(Input) -> Option<f64>,
    ) -> Option<f64> {
        match self {
            Self::Value(input) => operand(input),
            Self::Negate(input) => Some(-operand(input)?),
            Self::Binary(op, left, right) => {
                Some(Vm::number_op(op, operand(left)?, operand(right)?))
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Leaf {
    pub registers: usize,
    pub first: Expression,
    pub second: Option<Expression>,
    line: u32,
}

#[derive(Clone, Copy)]
struct Comparison {
    op: Op,
    left: Input,
    right: Input,
    invert: bool,
    registers: usize,
    line: u32,
}

impl Comparison {
    fn evaluate(self, arguments: &[Value]) -> Option<bool> {
        let left = self.left.number(arguments)?;
        let right = self.right.number(arguments)?;
        let result = match self.op {
            Op::Eq => left == right,
            Op::Ne => left != right,
            Op::Lt => left < right,
            Op::Le => left <= right,
            Op::Gt => left > right,
            Op::Ge => left >= right,
            _ => unreachable!("decoded numeric comparison"),
        };
        Some(result ^ self.invert)
    }
}

#[derive(Clone, Copy)]
enum CallLeaf {
    Numbers(Leaf),
    Comparison(Comparison),
}

/// One live closure's decoded body. The generational ID includes its identity
/// across collections, and a cached body carries no references to Lua objects.
#[derive(Default)]
pub(super) struct Cache(Option<(FunctionId, Option<CallLeaf>)>);

impl Cache {
    fn get(&mut self, vm: &Vm, function: FunctionId) -> Option<CallLeaf> {
        if let Some((cached, leaf)) = self.0
            && cached == function
        {
            return leaf;
        }
        let leaf = vm.call_leaf(function, true);
        self.0 = Some((function, leaf));
        leaf
    }
}

impl Vm {
    pub(super) fn numeric_leaf(&self, function: FunctionId) -> Option<Leaf> {
        match self.call_leaf(function, false)? {
            CallLeaf::Numbers(leaf) => Some(leaf),
            CallLeaf::Comparison(_) => None,
        }
    }

    fn call_leaf(&self, function: FunctionId, allow_comparison: bool) -> Option<CallLeaf> {
        let closure = &self.functions[slot_index(function.0)];
        let program = &self.programs[closure.program];
        let prototype = &program.data.prototypes[closure.prototype];
        let code = prototype.code();
        let PrototypeBody {
            params,
            registers,
            vararg,
            compat_arg,
            ..
        } = &**prototype;
        if *vararg || *compat_arg {
            return None;
        }
        let constants = program.bound_constants(closure.prototype);
        let first = code[0];
        if allow_comparison
            && matches!(
                first.op,
                Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge
            )
        {
            let next = *code.get(1)?;
            let (ret, pc, result, invert) = if next.op == Op::Bool && next.b == u16::from(first.a) {
                (*code.get(2)?, 2, next.a, next.c != 0)
            } else {
                (next, 1, first.a, false)
            };
            if ret.op != Op::Return || ret.c != 1 || ret.a != result {
                return None;
            }
            return Some(CallLeaf::Comparison(Comparison {
                op: first.op,
                left: decode_input(u32::from(first.b), *params, constants)?,
                right: decode_input(first.c, *params, constants)?,
                invert,
                registers: usize::from(*registers),
                line: prototype.instruction_line(pc),
            }));
        }
        let decode = |instruction: Instruction, written: Option<u8>| {
            let operand = |index| {
                if written.map(u32::from) != Some(index) {
                    decode_input(index, *params, constants)
                } else {
                    None
                }
            };
            let left = u32::from(instruction.b);
            let right = instruction.c;
            Some(match instruction.op {
                Op::Load if instruction.b == 0 => {
                    let Value::Number(value) = constants[right as usize] else {
                        return None;
                    };
                    Expression::Value(Input::Constant(value))
                }
                Op::Move if right == 0 => Expression::Value(operand(left)?),
                Op::Neg => Expression::Negate(operand(left)?),
                op @ (Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow) => {
                    Expression::Binary(op, operand(left)?, operand(right)?)
                }
                _ => return None,
            })
        };
        let (first, second, return_pc) = if first.op == Op::Return {
            if !matches!(first.c, 1 | 2) || u32::from(first.a) + first.c > u32::from(*params) {
                return None;
            }
            let argument = |index| Expression::Value(Input::Argument(index));
            let start = usize::from(first.a);
            (
                argument(start),
                (first.c == 2).then(|| argument(start + 1)),
                0,
            )
        } else {
            let expression = decode(first, None)?;
            let next = *code.get(1)?;
            if next.op == Op::Return && next.c == 1 && next.a == first.a {
                (expression, None, 1)
            } else {
                let ret = *code.get(2)?;
                if ret.op != Op::Return
                    || ret.c != 2
                    || ret.a != first.a
                    || u16::from(next.a) != u16::from(first.a) + 1
                {
                    return None;
                }
                (expression, Some(decode(next, Some(first.a))?), 2)
            }
        };
        Some(CallLeaf::Numbers(Leaf {
            registers: usize::from(*registers),
            first,
            second,
            line: prototype.instruction_line(return_pc),
        }))
    }

    pub(super) fn has_numeric_call_space(&self, registers: usize) -> bool {
        self.frames.len() < self.frames.capacity()
            && self.frames.len() + 1 < usize::from(self.call_slots)
            && registers <= self.registers.capacity() - self.registers.len()
    }

    pub(super) fn numeric_call_ready(&mut self, registers: usize) -> bool {
        self.has_numeric_call_space(registers)
            && self.open_upvalues.is_empty()
            && self.sort_fast_context()
            && self.sort_gc_ready()
    }

    #[inline(never)]
    pub(super) fn try_numeric_leaf_call(
        &mut self,
        cache: &mut Cache,
        checkpoint_ready: bool,
        call: usize,
        count: usize,
        wanted: usize,
        error_line: &mut u32,
        carry_checkpoint: &mut bool,
    ) -> bool {
        let Value::Function(function) = self.registers[call] else {
            return false;
        };
        let Some(leaf) = cache.get(self, function) else {
            return false;
        };
        let arguments = &self.registers[call + 1..call + 1 + count];
        // Even a discarded result can invoke a metamethod or fail.
        let (first, second, registers, line) = match leaf {
            CallLeaf::Numbers(leaf) => {
                let Some(first) = leaf.first.evaluate(arguments) else {
                    return false;
                };
                let second = if let Some(expression) = leaf.second {
                    let Some(second) = expression.evaluate(arguments) else {
                        return false;
                    };
                    Value::Number(second)
                } else {
                    Value::Nil
                };
                (Value::Number(first), second, leaf.registers, leaf.line)
            }
            CallLeaf::Comparison(leaf) => {
                let Some(value) = leaf.evaluate(arguments) else {
                    return false;
                };
                (Value::Boolean(value), Value::Nil, leaf.registers, leaf.line)
            }
        };
        if !self.has_numeric_call_space(registers) {
            return false;
        }
        if !checkpoint_ready {
            // Evaluation above accepted numbers only and produced primitive
            // values. No new reference or frame observer is introduced.
            if !self.open_upvalues.is_empty() || !self.sort_fast_context() {
                return false;
            }
            let Some(full) = self.scalar_call_checkpoint() else {
                return false;
            };
            *carry_checkpoint = full;
        }
        if wanted != 0 {
            self.registers[call] = first;
        }
        if wanted == 2 {
            self.registers[call + 1] = second;
        }
        self.top = call + wanted;
        *error_line = line;
        true
    }
}
