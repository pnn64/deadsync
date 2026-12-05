//! Flat boolean lowering with pending short-circuit edges in instruction slots.
use super::*;

/// Resolve shared unconditional jumps once, including cycles in empty loops.
/// Boolean LOADBOOL skips remain adjacent to their two materializers.
pub(super) fn thread_jumps(code: &mut [Emission]) {
    let plain = |i: &Emission| i.op == Op::Jump && i.b == 0;
    let Some(first) = code.iter().position(plain) else {
        return;
    };
    const NO_LINK: u32 = u32::MAX;
    const VISITING: u16 = u16::MAX;
    const RESOLVED: u16 = u16::MAX - 1;
    for pc in first..code.len() {
        if !plain(&code[pc]) {
            continue;
        }
        let mut target = pc as u32;
        let mut back = NO_LINK;
        // While walking a chain, each jump's target becomes the link back to
        // the preceding jump. The marker also detects a cycle in this walk.
        while let Some(i) = code.get_mut(target as usize) {
            if !plain(i) {
                break;
            }
            let next = i.c;
            i.c = back;
            i.b = VISITING;
            back = target;
            target = next;
        }
        let destination = code
            .get(target as usize)
            .filter(|i| i.op == Op::Jump && i.b == RESOLVED)
            .map_or(target, |i| i.c);
        while back != NO_LINK {
            let i = &mut code[back as usize];
            back = i.c;
            i.c = destination;
            i.b = RESOLVED;
        }
    }
    for pc in 0..code.len() {
        let i = code[pc];
        if i.op == Op::Jump && i.b == RESOLVED {
            // Every plain jump already holds its resolved target.
            code[pc].b = 0;
        } else if matches!(i.op, Op::Jump | Op::JumpFalse | Op::JumpTrue)
            && i.b != BOOLEAN_SKIP
            && let Some(target) = code.get(i.c as usize)
            && target.op == Op::Jump
            && matches!(target.b, 0 | RESOLVED)
        {
            code[pc].c = target.c;
        }
    }
}

#[cfg(test)]
#[test]
fn jump_threading_preserves_cycles_and_boolean_skips() {
    let mut code = [
        (Op::JumpFalse, 0, 4),
        (Op::Load, 0, 0),
        (Op::Jump, 0, 3),
        (Op::Jump, 0, 2),
        (Op::Jump, 0, 2),
        (Op::Jump, BOOLEAN_SKIP, 4),
        (Op::Jump, direct::HOOK_JUMP, 8),
        (Op::ForLoop, 0, 4),
        (Op::Jump, 0, 9),
        (Op::Return, 0, 0),
    ]
    .map(|(op, b, c)| Emission {
        instruction: Instruction { op, a: 0, b, c },
        lines: LinePool::default().encode(1, 1).unwrap(),
        live: 0,
    });
    thread_jumps(&mut code);
    assert_eq!(code.map(|i| i.c), [2, 0, 2, 2, 2, 4, 9, 4, 9, 0]);
    assert_eq!(
        code.map(|i| i.b),
        [0, 0, 0, 0, 0, BOOLEAN_SKIP, direct::HOOK_JUMP, 0, 0, 0]
    );
    assert!(
        code.iter()
            .all(|i| LinePool::default().decode(i.lines) == [1, 1])
    );
}

#[derive(Clone, Copy, Default)]
pub(super) struct List {
    head: u32,
    tail: u32,
}
impl List {
    pub(super) fn join(&mut self, code: &mut [Emission], right: Self) {
        if right.is_empty() {
            return;
        }
        if self.is_empty() {
            self.head = right.head;
        } else {
            code[self.tail as usize - 1].c = right.head;
        }
        self.tail = right.tail;
    }

    pub(super) fn is_empty(self) -> bool {
        self.head == 0
    }

    pub(super) fn take(&mut self, code: &[Emission]) -> Option<usize> {
        let pc = self.head.checked_sub(1)? as usize;
        self.head = code[pc].c;
        Some(pc)
    }

    pub(super) fn push(&mut self, code: &mut [Emission], pc: usize) {
        let link = pc as u32 + 1;
        if self.tail != 0 {
            code[self.tail as usize - 1].c = link;
        } else {
            self.head = link;
        }
        self.tail = link;
        code[pc].c = 0;
    }
}
#[derive(Clone, Copy)]
enum Value {
    Constant(ExprId),
    Boolean(bool),
    Local(u8),
    Register(u8),
    Comparison(u8, bool),
}
#[derive(Clone, Copy)]
pub(super) struct Boolean {
    value: Value,
    origin: ExprId,
    yes: List,
    no: List,
}
impl Default for Boolean {
    fn default() -> Self {
        Self {
            value: Value::Boolean(false),
            origin: 0,
            yes: List::default(),
            no: List::default(),
        }
    }
}
impl Compiler<'_> {
    pub(super) fn list_push(&mut self, list: &mut List, pc: usize) {
        list.push(&mut self.function.code, pc);
    }
    pub(super) fn list_join(&mut self, left: &mut List, right: List) {
        left.join(&mut self.function.code, right);
    }
    pub(super) fn list_patch(&mut self, mut list: List, target: usize) {
        while list.head != 0 {
            let pc = list.head as usize - 1;
            list.head = self.function.code[pc].c;
            self.function.code[pc].c = target as u32;
        }
    }
    fn pop_boolean_code(&mut self) -> Instruction {
        let removed = self.function.code.pop().unwrap();
        self.function.hook_visible -=
            usize::from(self.function.line_pairs.hook(removed.lines) != 0);
        removed.instruction
    }
    pub(super) fn boolean_node(&mut self, id: ExprId, work: u8) -> Result<(), Error> {
        let inner = self.unparen(id);
        match self.ast.exprs[inner].0 {
            Expr::Binary(Kind::And | Kind::Or, left, ..) => {
                self.tasks.try_push(Task::BooleanLeft(inner, work))?;
                self.tasks.try_push(Task::BooleanNode(left, work))?;
            }
            Expr::Unary(Kind::Not, child, ..) => {
                self.tasks.try_push(Task::BooleanNot(inner, work))?;
                self.tasks.try_push(Task::BooleanNode(child, work))?;
            }
            _ if self.constant_truth(inner).is_some() => {
                self.boolean = Boolean {
                    value: Value::Constant(inner),
                    origin: id,
                    ..Boolean::default()
                };
            }
            _ if self.local_operand(inner).is_some() => {
                self.boolean = Boolean {
                    value: Value::Local(self.local_operand(inner).unwrap()),
                    origin: id,
                    ..Boolean::default()
                };
            }
            _ => {
                self.tasks.try_push(Task::BooleanLeaf(id, work))?;
                self.tasks.try_push(Task::Expr(id, work))?;
            }
        }
        Ok(())
    }
    pub(super) fn boolean_leaf(&mut self, id: ExprId, work: u8) {
        let value = if matches!(
            self.ast.exprs[self.unparen(id)].0,
            Expr::Binary(
                Kind::Eq | Kind::Ne | Kind::Lt | Kind::Le | Kind::Gt | Kind::Ge,
                ..
            )
        ) {
            let materializer = self.pop_boolean_code();
            assert!(
                materializer.op == Op::Bool && materializer.a == work,
                "comparison leaf materializer"
            );
            Value::Comparison(materializer.b as u8, materializer.c != 0)
        } else {
            Value::Register(work)
        };
        self.boolean = Boolean {
            value,
            origin: id,
            ..Boolean::default()
        };
    }
    pub(super) fn boolean_not(&mut self, id: ExprId, work: u8) -> Result<(), Error> {
        let mut value = self.boolean;
        std::mem::swap(&mut value.yes, &mut value.no);
        self.line = self.ast.exprs[id].1.end;
        value.value = match value.value {
            Value::Constant(id) => Value::Boolean(!self.constant_truth(id).unwrap()),
            Value::Boolean(v) => Value::Boolean(!v),
            Value::Comparison(reg, invert) => Value::Comparison(reg, !invert),
            Value::Local(reg) | Value::Register(reg) => {
                self.emit(Op::Not, work, u16::from(reg), 0)?;
                Value::Register(work)
            }
        };
        value.origin = id;
        self.boolean = value;
        Ok(())
    }
    fn boolean_condition(
        &mut self,
        value: &mut Boolean,
        wanted: bool,
        work: u8,
        line: u32,
    ) -> Result<(), Error> {
        self.line = line;
        let (reg, invert, comparison) = match value.value {
            Value::Constant(id) => {
                if self.constant_truth(id) == Some(!wanted) {
                    return Ok(());
                }
                match &self.ast.exprs[id].0 {
                    Expr::Nil => self.load(work, Constant::Nil)?,
                    Expr::Boolean(v) => self.load(work, Constant::Boolean(*v))?,
                    Expr::String(v) => self.load_string(work, v)?,
                    _ => self.load(work, Constant::Number(self.ast.literal_number(id).unwrap()))?,
                }
                (work, false, false)
            }
            Value::Boolean(v) => {
                if v != wanted {
                    return Ok(());
                }
                self.load(work, Constant::Boolean(v))?;
                (work, false, false)
            }
            Value::Local(reg) => (reg, false, false),
            Value::Comparison(reg, invert) => (reg, invert, true),
            Value::Register(reg) => {
                if self
                    .function
                    .code
                    .last()
                    .is_some_and(|i| i.op == Op::Not && i.a == reg)
                {
                    let instruction = self.pop_boolean_code();
                    (instruction.b as u8, true, false)
                } else {
                    self.discharge_line(value.origin, line, LineUse::Condition)?;
                    (reg, false, false)
                }
            }
        };
        let pc = self.emit(
            if wanted ^ invert {
                Op::JumpTrue
            } else {
                Op::JumpFalse
            },
            reg,
            if comparison { COMPARE_BRANCH } else { 0 },
            0,
        )?;
        if comparison {
            self.debug_line(0)?;
        }
        self.list_push(
            if wanted {
                &mut value.yes
            } else {
                &mut value.no
            },
            pc,
        );
        Ok(())
    }
    pub(super) fn boolean_left(&mut self, id: ExprId, work: u8) -> Result<(), Error> {
        let Expr::Binary(op, _, right, line, ..) = self.ast.exprs[id].0 else {
            unreachable!("boolean logical node")
        };
        let mut value = self.boolean;
        self.boolean_condition(&mut value, op == Kind::Or, work, line)?;
        let (pending, continuing) = if op == Kind::Or {
            (value.yes, value.no)
        } else {
            (value.no, value.yes)
        };
        self.list_patch(continuing, self.function.code.len());
        self.tasks.try_push(Task::BooleanRight(op, pending))?;
        self.tasks.try_push(Task::BooleanNode(right, work))?;
        Ok(())
    }
    pub(super) fn boolean_right(&mut self, op: Kind, pending: List) {
        let mut value = self.boolean;
        self.list_join(
            if op == Kind::Or {
                &mut value.yes
            } else {
                &mut value.no
            },
            pending,
        );
        self.boolean = value;
    }
    pub(super) fn predicate_finish(&mut self, id: ExprId, work: u8) -> Result<List, Error> {
        let mut value = self.boolean;
        // Lua's statement condition converts a terminal nil descriptor to
        // false before generating its test (also visible in debug slots).
        if let Value::Constant(id) = value.value
            && matches!(self.ast.exprs[id].0, Expr::Nil)
        {
            value.value = Value::Boolean(false);
        }
        self.boolean_condition(&mut value, false, work, self.ast.exprs[id].1.discharge)?;
        self.list_patch(value.yes, self.function.code.len());
        Ok(value.no)
    }
    pub(super) fn boolean_finish(&mut self, id: ExprId, dst: u8) -> Result<(), Error> {
        let mut value = self.boolean;
        self.line = self.ast.exprs[id].1.end;
        let comparison = matches!(value.value, Value::Comparison(..));
        if comparison {
            self.boolean_condition(&mut value, true, dst, self.line)?;
        } else {
            match value.value {
                Value::Boolean(v) => self.load(dst, Constant::Boolean(v))?,
                Value::Register(reg) => {
                    assert!(
                        self.function
                            .code
                            .last()
                            .is_some_and(|i| i.op == Op::Not && i.a == reg),
                        "final boolean negation"
                    );
                    let pc = self.function.code.len() - 1;
                    self.function.code[pc].a = dst;
                    self.live_register(u16::from(dst));
                    let after = self.live_map()?;
                    self.function.code[pc].live =
                        (self.function.code[pc].live & 0xffff) | (u32::from(after) << 16);
                }
                _ => unreachable!("negated boolean result"),
            }
        }
        if value.yes.head != 0 || value.no.head != 0 {
            let done = if comparison {
                None
            } else {
                Some(self.emit(Op::Jump, 0, 0, 0)?)
            };
            let no = self.function.code.len();
            self.load(dst, Constant::Boolean(false))?;
            let skip = self.emit(Op::Jump, 0, BOOLEAN_SKIP, 0)?;
            self.debug_line(0)?;
            let yes = self.function.code.len();
            self.load(dst, Constant::Boolean(true))?;
            self.patch(skip);
            if let Some(done) = done {
                self.patch(done);
            }
            self.list_patch(value.no, no);
            self.list_patch(value.yes, yes);
        }
        self.result = dst;
        Ok(())
    }
}
