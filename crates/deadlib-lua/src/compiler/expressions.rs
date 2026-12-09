//! Expression scheduling with register results passed through continuations.
use super::{
    tasks::{CallState, TableState},
    *,
};
use crate::parser::{ConstantOperand, ListLiteral, NumberRecord, TableField};

pub(super) fn constructor_hint(mut count: usize) -> u16 {
    let mut exponent = 0u16;
    while count >= 16 {
        count = (count + 1) >> 1;
        exponent += 1;
    }
    if count < 8 {
        count as u16
    } else {
        ((exponent + 1) << 3) | (count as u16 - 8)
    }
}

impl<'a> Compiler<'a, '_> {
    fn leaf(expr: &Expr) -> bool {
        matches!(
            expr,
            Expr::Nil | Expr::Boolean(_) | Expr::Number(_) | Expr::String(_) | Expr::Name(_)
        )
    }

    fn emits_immediately(&self, id: ExprId) -> bool {
        Self::leaf(&self.ast.exprs[id].0) || self.ast.literal_number(id).is_some()
    }

    pub(super) fn expr(&mut self, id: ExprId, dst: u8) -> Result<(), Error> {
        let saved = self.function.next;
        let (expr, span) = &self.ast.exprs[id];
        self.line = span.discharge;
        // Constants either come straight from a number token or from
        // folding a compound expression. Other leaves have no fold to read.
        let leaf = Self::leaf(expr);
        let number = match expr {
            Expr::Number(number) if !number.is_nan() => Some(*number),
            _ if !leaf => self.ast.literal_number(id),
            _ => None,
        };
        if let Some(n) = number {
            self.load(dst, Constant::Number(n))?;
            self.result = dst;
            return Ok(());
        }
        // A leaf emits at once, so its end continuation runs here instead of
        // travelling through the task stack.
        if !leaf {
            self.tasks.try_push(Task::ExprEnd(saved, dst))?;
        }
        match expr {
            Expr::Nil => self.load(dst, Constant::Nil)?,
            Expr::Boolean(b) => self.load(dst, Constant::Boolean(*b))?,
            Expr::Number(n) => self.load(dst, Constant::Number(*n))?,
            Expr::String(s) => self.load_string(dst, s.view(self.ast))?,
            Expr::Name(_) => match self.resolve_name(id)? {
                Target::Local(src) => {
                    self.emit(Op::Move, dst, u16::from(src), 0)?;
                }
                Target::Upvalue(up) => {
                    self.emit(Op::GetUpvalue, dst, 0, u32::from(up))?;
                }
                Target::Global(k) => {
                    self.emit(Op::GetGlobal, dst, 0, k)?;
                }
                Target::Index(..) => unreachable!("name expression cannot use an index"),
            },
            Expr::Paren(inner, ..) => {
                self.tasks.try_push(Task::Paren(*inner, span.discharge))?;
                self.tasks.try_push(Task::Expr(*inner, dst))?;
            }
            Expr::Unary(op, inner, ..) => {
                if *op == Kind::Not
                    && let Some(truth) = self.constant_truth(*inner)
                {
                    self.load(dst, Constant::Boolean(!truth))?;
                    return Ok(());
                }
                let mut root = self.unparen(*inner);
                while let Expr::Unary(Kind::Not, inner, ..) = self.ast.exprs[root].0 {
                    root = self.unparen(inner);
                }
                if *op == Kind::Not
                    && matches!(
                        self.ast.exprs[root].0,
                        Expr::Binary(Kind::And | Kind::Or, ..)
                    )
                {
                    let work = self.work_register(dst)?;
                    self.tasks.try_push(Task::BooleanFinish(id, dst))?;
                    self.tasks.try_push(Task::BooleanNode(id, work))?;
                    return Ok(());
                }
                // Unary instructions can read a live local directly. Copying it
                // first adds an observable hook event and snapshots its value
                // before the unary instruction's own callback can mutate it.
                let local = self.local_operand(*inner);
                let work = if let Some(local) = local {
                    local
                } else {
                    self.work_register(dst)?
                };
                self.tasks.try_push(Task::Unary(id, dst, work))?;
                if local.is_none() {
                    self.tasks.try_push(Task::Expr(*inner, work))?;
                }
            }
            Expr::Binary(Kind::And | Kind::Or, left, _, _, ..) => {
                self.tasks.try_push(Task::LogicalLeft(id, dst))?;
                self.tasks.try_push(Task::Expr(*left, dst))?;
            }
            Expr::Binary(op, left, right, _, ..) => {
                let work = self.work_register(dst)?;
                let constant = if matches!(
                    op,
                    Kind::Plus
                        | Kind::Minus
                        | Kind::Star
                        | Kind::Slash
                        | Kind::Percent
                        | Kind::Caret
                ) && let Some(number) = self.ast.literal_number(*left)
                {
                    Some(self.constant(Constant::Number(number))?)
                } else if *op != Kind::Concat {
                    self.constant_operand(*left)?
                } else {
                    None
                };
                if let Some(constant) = constant
                    && (self.rk_operand(*left) || !self.eager_numeric_tree(id))
                {
                    self.tasks
                        .try_push(Task::BinaryConstant(id, dst, work, constant))?;
                    self.tasks.try_push(Task::Operand(*right, work))?;
                    return Ok(());
                }
                self.tasks.try_push(Task::BinaryLeft(id, dst, work))?;
                self.tasks.try_push(if *op == Kind::Concat {
                    Task::Expr(*left, work)
                } else {
                    Task::Operand(*left, work)
                })?;
            }
            Expr::Index(table, _) => {
                let work = self.work_register(dst)?;
                if self.emits_immediately(*table) {
                    self.operand(*table, work)?;
                    self.index_table(id, dst, work)?;
                } else {
                    self.tasks.try_push(Task::IndexTable(id, dst, work))?;
                    self.tasks.try_push(Task::Operand(*table, work))?;
                }
            }
            Expr::Table(fields, load_line) => {
                // Lua 5.1 reserves constructor slots before evaluating fields.
                // Those hints affect collision placement and thus pairs order.
                let fields = self.ast.fields(*fields);
                let records = fields.iter().filter(|field| field.is_record()).count();
                let mut array = fields.len() - records;
                if fields.last().is_some_and(|field| {
                    !field.is_record() && !field.is_packed_list() && {
                        let (key, value) = field.parts(self.ast);
                        key.is_none() && self.multiple(value)
                    }
                }) {
                    array -= 1;
                }
                let (array, records) = (constructor_hint(array), constructor_hint(records));
                let table = if self.top_temporary(dst) {
                    dst
                } else {
                    self.alloc(1)?
                };
                self.line = *load_line;
                self.emit(Op::NewTable, table, array, u32::from(records))?;
                self.tasks.try_push(Task::TableNext(TableState {
                    id,
                    index: 0,
                    flushed: 0,
                    pending: 0,
                    table,
                    dst,
                }))?;
            }
            Expr::Call(..) | Expr::Method(..) => self.tasks.try_push(Task::Call(id, dst, 1))?,
            Expr::Function(metadata) => {
                let metadata = self.ast.functions[*metadata];
                let (params, vararg, body, end_line) = (
                    &metadata.params,
                    &metadata.vararg,
                    &metadata.body,
                    &metadata.end_line,
                );
                let template = templates::Source::new(self.source, metadata.template_source);
                if let Some(source) = template
                    && let Some(child) = self.reuse_template(source, *end_line)?
                {
                    self.line = *end_line;
                    self.emit(Op::Closure, dst, 0, child)?;
                    return Ok(());
                }
                if template.is_some()
                    && let Some(child) =
                        self.reuse_numeric_template(id, metadata.stack, *end_line)?
                {
                    self.line = *end_line;
                    self.emit(Op::Closure, dst, 0, child)?;
                    return Ok(());
                }
                let mut child = self.fresh_function()?;
                child.vararg = *vararg;
                child.compat_arg = *vararg;
                child.defined = if metadata.template_line == 0 {
                    [span.start, *end_line]
                } else {
                    [
                        metadata.template_line,
                        metadata.template_line + (*end_line - span.start),
                    ]
                };
                child.debug_stack = metadata.stack;
                child.zero_sign = metadata.zero_sign;
                let parent = std::mem::replace(&mut self.function, child);
                self.parents.try_push(parent)?;
                self.function.params = params.len() as u16;
                let ast = self.ast;
                for name in ast.names(*params) {
                    let reg = self.alloc(1)?;
                    self.bind(name.bytes(self.source), reg)?;
                }
                if *vararg {
                    let reg = self.alloc(1)?;
                    self.bind(b"arg", reg)?;
                }
                self.tasks.try_push(Task::ChildEnd(
                    *end_line,
                    dst,
                    template,
                    metadata.template_line,
                ))?;
                self.tasks.try_push(Task::Block(ast.ids(*body)))?;
            }
            Expr::Vararg => self.vararg(dst, 1)?,
        }
        if leaf {
            self.reset(saved);
            self.result = dst;
        }
        Ok(())
    }
    pub(super) fn expr_results(&mut self, id: ExprId, dst: u8, wanted: u32) -> Result<(), Error> {
        self.line = self.ast.exprs[id].1.discharge;
        match &self.ast.exprs[id].0 {
            Expr::Call(..) | Expr::Method(..) => {
                self.tasks.try_push(Task::Call(id, dst, wanted))?
            }
            Expr::Vararg => self.vararg(dst, wanted)?,
            _ => {
                // The ordinary single result already has its destination.
                if wanted > 1 || u16::from(dst) + wanted as u16 > self.function.next {
                    self.tasks.try_push(Task::FillNil(dst, wanted))?;
                }
                self.expr(id, dst)?;
            }
        }
        Ok(())
    }
    fn vararg(&mut self, dst: u8, wanted: u32) -> Result<(), Error> {
        if !self.function.vararg {
            return Err(self.error(
                ErrorKind::Syntax,
                "cannot use '...' outside a vararg function",
            ));
        }
        self.function.compat_arg = false;
        let end = u16::from(dst) + if wanted == OPEN { 1 } else { wanted as u16 };
        if end > self.function.next {
            self.alloc(end - self.function.next)?;
        }
        self.emit(Op::Vararg, dst, 0, wanted)?;
        self.result = dst;
        Ok(())
    }
    pub(super) fn operand(&mut self, id: ExprId, dst: u8) -> Result<(), Error> {
        let reference = self.unparen(id);
        if let Some(reg) = self.local_operand(reference) {
            self.line = self.ast.exprs[id].1.discharge;
            self.result = reg;
            return Ok(());
        }
        if let Some(operand) = self.ast.constant_operand(id)
            && !matches!(operand, ConstantOperand::Number(_, None))
        {
            let constant = self.intern_operand(operand)?;
            if constant <= u32::from(u16::MAX) - RK {
                self.line = self.ast.exprs[id].1.discharge;
                self.emit(Op::Load, dst, RK_LOAD, constant)?;
                self.function.debug_hidden[usize::from(dst) / 64] |= 1u64 << (dst % 64);
                self.debug_line(0)?;
                self.result = dst;
                return Ok(());
            }
        }
        self.expr(id, dst)
    }
    pub(super) fn unparen(&self, mut id: ExprId) -> ExprId {
        while let Expr::Paren(inner, ..) = self.ast.exprs[id].0 {
            id = inner;
        }
        id
    }
    pub(super) fn local_operand(&self, id: ExprId) -> Option<u8> {
        self.local_register(self.unparen(id))
    }
    pub(super) fn constant_truth(&self, mut id: ExprId) -> Option<bool> {
        let mut invert = false;
        loop {
            id = self.unparen(id);
            let truth = match &self.ast.exprs[id].0 {
                Expr::Unary(Kind::Not, inner, ..) => {
                    invert = !invert;
                    id = *inner;
                    continue;
                }
                Expr::Nil => false,
                Expr::Boolean(value) => *value,
                Expr::String(_) => true,
                _ if self.ast.literal_number(id).is_some() => true,
                _ => return None,
            };
            return Some(truth ^ invert);
        }
    }
    pub(super) fn unary(&mut self, id: ExprId, dst: u8, work: u8) -> Result<(), Error> {
        let Expr::Unary(op, inner, ..) = self.ast.exprs[id].0 else {
            unreachable!("unary continuation")
        };
        self.line = self.ast.exprs[id].1.end;
        let mut source = self.unparen(inner);
        while let Expr::Unary(Kind::Not, inner, ..) = self.ast.exprs[source].0 {
            source = self.unparen(inner);
        }
        if op == Kind::Not
            && matches!(
                self.ast.exprs[source].0,
                Expr::Binary(
                    Kind::Eq | Kind::Ne | Kind::Lt | Kind::Le | Kind::Gt | Kind::Ge,
                    ..
                )
            )
            && let Some(tail) = self
                .function
                .code
                .last_mut()
                .filter(|i| i.op == Op::Bool && i.a == work)
        {
            // Invert the final boolean, not the comparison predicate: NaNs and
            // comparison metamethods must keep the original operation/order.
            tail.a = dst;
            tail.c ^= 1;
            let pc = self.function.code.len() - 1;
            self.live_register(u16::from(dst));
            let after = self.live_map()?;
            self.function.set_after_map(pc, after)?;
            self.function.set_code_line(pc, self.line)?;
            self.debug_line(self.line)?;
            return Ok(());
        }
        self.emit(
            match op {
                Kind::Minus => Op::Neg,
                Kind::Not => Op::Not,
                Kind::Hash => Op::Len,
                _ => unreachable!("unary operator"),
            },
            dst,
            u16::from(work),
            0,
        )?;
        Ok(())
    }
    fn work_register(&mut self, dst: u8) -> Result<u8, Error> {
        // A named destination must keep its previous value until the complete
        // expression finishes: callbacks and metamethods can inspect it.
        if self.function.debug_named[usize::from(dst) / 64] & (1u64 << (dst % 64)) != 0 {
            self.alloc(1)
        } else {
            Ok(dst)
        }
    }
    pub(super) fn top_temporary(&self, dst: u8) -> bool {
        u16::from(dst) + 1 == self.function.next
            && self.function.debug_named[usize::from(dst) / 64] & (1u64 << (dst % 64)) == 0
    }
    fn eager_numeric_tree(&self, id: ExprId) -> bool {
        let cost = u16::from(self.ast.exprs[id].1.scalar_cost());
        cost != 0 && cost <= 256 - self.function.next
    }
    pub(super) fn right_register(
        &mut self,
        right: ExprId,
        left: u8,
        work: u8,
        copy: bool,
    ) -> Result<u8, Error> {
        if left == work && (copy || self.local_operand(right).is_none()) {
            self.alloc(1)
        } else {
            Ok(work)
        }
    }
    pub(super) fn logical_left(&mut self, id: ExprId, dst: u8) -> Result<(), Error> {
        let Expr::Binary(op, left, right, op_line, ..) = self.ast.exprs[id].0 else {
            unreachable!()
        };
        self.discharge_line(left, op_line, LineUse::Condition)?;
        self.line = op_line;
        let and = op == Kind::And;
        let mut first = left;
        while let Expr::Paren(inner, ..) = self.ast.exprs[first].0 {
            first = inner;
        }
        let truth = match &self.ast.exprs[first].0 {
            Expr::Nil | Expr::Boolean(false) => Some(false),
            Expr::Boolean(true) | Expr::String(_) => Some(true),
            _ if self.ast.literal_number(first).is_some() => Some(true),
            _ => None,
        };
        let omitted = truth == Some(and);
        if omitted {
            self.debug_line(0)?;
        }
        let done = self.emit(if and { Op::JumpFalse } else { Op::JumpTrue }, dst, 0, 0)?;
        self.function.logical_tests.try_push(done)?;
        if omitted
            || matches!(
                self.ast.exprs[first].0,
                Expr::Binary(
                    Kind::Eq | Kind::Ne | Kind::Lt | Kind::Le | Kind::Gt | Kind::Ge,
                    ..
                )
            )
        {
            self.debug_line(0)?;
        }
        self.function.debug_hidden[usize::from(dst) / 64] |= 1u64 << (dst % 64);
        self.tasks.try_push(Task::LogicalEnd(
            right,
            self.ast.exprs[id].1.discharge,
            done,
        ))?;
        self.tasks.try_push(Task::Expr(right, dst))?;
        Ok(())
    }
    #[inline]
    pub(super) fn try_rk_right(
        &mut self,
        id: ExprId,
        dst: u8,
        left: u8,
        right: ExprId,
        reg: u8,
    ) -> Result<bool, Error> {
        let Some(literal) = self.ast.constant_operand(right) else {
            return Ok(false);
        };
        if matches!(literal, ConstantOperand::Number(_, None)) {
            return Ok(false);
        }
        let constant = self.intern_operand(literal)?;
        if constant > u32::from(u16::MAX) - RK {
            return Ok(false);
        }
        self.line = self.ast.exprs[right].1.discharge;
        // The Load was never observable: the consuming op folds it before
        // publication. Keep the same register high-water and hidden bit;
        // its unused temporary live map need not be generated.
        self.function.debug_hidden[usize::from(reg) / 64] |= 1u64 << (reg % 64);
        self.result = reg;
        self.binary_right_operand(id, dst, u16::from(left), RK + constant)?;
        Ok(true)
    }

    pub(super) fn binary_right(&mut self, id: ExprId, dst: u8, left: u16) -> Result<(), Error> {
        self.binary_right_operand(id, dst, left, u32::from(self.result))
    }

    fn binary_right_operand(
        &mut self,
        id: ExprId,
        dst: u8,
        left: u16,
        right: u32,
    ) -> Result<(), Error> {
        let Expr::Binary(op, _, right_id, _, ..) = self.ast.exprs[id].0 else {
            unreachable!()
        };
        self.line = self.ast.exprs[id].1.end;
        // Only a direct right-hand concatenation can be extended: a logical
        // expression may jump past its last CONCAT on another path.
        if op == Kind::Concat
            && matches!(
                self.ast.exprs[self.unparen(right_id)].0,
                Expr::Binary(Kind::Concat, ..)
            )
            && let Some(tail) = self.function.code.last().copied()
            && (tail.op == Op::ConcatRange
                || (tail.op == Op::Concat && tail.c == u32::from(tail.b) + 1))
            && u32::from(tail.a) == right
            && tail.b == left + 1
        {
            let pc = self.function.code.len() - 1;
            self.function.code[pc].instruction = Instruction {
                op: Op::ConcatRange,
                a: dst,
                b: left,
                c: tail.c,
            };
            // Keep the original before-map: all unevaluated range operands
            // remain roots through callbacks. The result has the outer scope.
            self.live_register(u16::from(dst));
            let after = self.live_map()?;
            self.function.set_after_map(pc, after)?;
            self.function.set_code_line(pc, self.line)?;
            self.debug_line(self.line)?;
            return Ok(());
        }
        let op = match op {
            Kind::Plus => Op::Add,
            Kind::Minus => Op::Sub,
            Kind::Star => Op::Mul,
            Kind::Slash => Op::Div,
            Kind::Percent => Op::Mod,
            Kind::Caret => Op::Pow,
            Kind::Concat => Op::Concat,
            Kind::Eq => Op::Eq,
            Kind::Ne => Op::Ne,
            Kind::Lt => Op::Lt,
            Kind::Le => Op::Le,
            Kind::Gt => Op::Gt,
            Kind::Ge => Op::Ge,
            _ => unreachable!("binary operator"),
        };
        if matches!(op, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge) {
            let boolean = self.alloc(1)?;
            self.emit(op, boolean, left, right)?;
            self.function.live[usize::from(boolean) / 64] &= !(1u64 << (boolean % 64));
            self.function.gc_last = None;
            self.line = self.ast.exprs[id].1.discharge;
            self.emit(Op::Bool, dst, u16::from(boolean), 0)?;
        } else {
            self.emit(op, dst, left, right)?;
        }
        Ok(())
    }
    pub(super) fn binary_constant(
        &mut self,
        id: ExprId,
        dst: u8,
        work: u8,
        constant: u32,
    ) -> Result<(), Error> {
        let Expr::Binary(_, left, _, _, ..) = self.ast.exprs[id].0 else {
            unreachable!("constant left operand")
        };
        let right = self.result;
        if self.rk_operand(left) && constant <= u32::from(u16::MAX) - RK {
            return self.binary_right(id, dst, (RK + constant) as u16);
        }
        let reg = if right == work { self.alloc(1)? } else { work };
        self.line = self.ast.exprs[left].1.discharge;
        self.emit(Op::Load, reg, 0, constant)?;
        self.binary_right(id, dst, u16::from(reg))
    }
    pub(super) fn index_table(&mut self, id: ExprId, dst: u8, work: u8) -> Result<(), Error> {
        let Expr::Index(_, key) = self.ast.exprs[id].0 else {
            unreachable!("indexed expression")
        };
        let table = self.result;
        let key_reg = self.right_register(key, table, work, false)?;
        // A constant key would create a hidden Load immediately consumed by
        // GETTABLE. Preserve its register reservation and hidden state, but
        // emit the already discharged operand directly.
        if let Some(operand) = self.ast.constant_operand(key)
            && !matches!(operand, ConstantOperand::Number(_, None))
        {
            let constant = self.intern_operand(operand)?;
            if constant <= u32::from(u16::MAX) - RK {
                self.function.debug_hidden[usize::from(key_reg) / 64] |= 1u64 << (key_reg % 64);
                self.result = key_reg;
                self.line = self.ast.exprs[id].1.discharge;
                self.emit(Op::GetTable, dst, u16::from(table), RK + constant)?;
                return Ok(());
            }
        }
        if self.emits_immediately(key) {
            self.operand(key, key_reg)?;
            self.index_key(id, dst, table)
        } else {
            self.tasks.try_push(Task::IndexKey(id, dst, table))?;
            self.tasks.try_push(Task::Operand(key, key_reg))
        }
    }
    pub(super) fn index_key(&mut self, id: ExprId, dst: u8, table: u8) -> Result<(), Error> {
        self.line = self.ast.exprs[id].1.discharge;
        self.emit(Op::GetTable, dst, u16::from(table), u32::from(self.result))?;
        Ok(())
    }
    pub(super) fn table_next(&mut self, state: TableState) -> Result<(), Error> {
        let Expr::Table(fields, _) = &self.ast.exprs[state.id].0 else {
            unreachable!()
        };
        let fields = self.ast.fields(*fields);
        if fields.len() >= WIDE_CONSTRUCTOR_FIELDS && !crate::memory::compilation::active() {
            self.emit_wide_constructor(state, fields)
        } else {
            self.emit_constructor_fields::<false>(state, fields)
        }
    }

    #[cold]
    #[inline(never)]
    fn emit_wide_constructor(
        &mut self,
        state: TableState,
        fields: &[TableField],
    ) -> Result<(), Error> {
        self.emit_constructor_fields::<true>(state, fields)
    }

    #[inline(always)]
    fn emit_constructor_fields<const WIDE: bool>(
        &mut self,
        mut state: TableState,
        fields: &[TableField],
    ) -> Result<(), Error> {
        while let Some(&field) = fields.get(state.index) {
            if WIDE && let Some(record) = field.number_record(self.ast) {
                self.emit_number_record(record, &mut state)?;
                continue;
            }
            if WIDE && let Some((line, literal)) = field.list_literal() {
                let reg = self.alloc(1)?;
                self.line = line;
                match literal {
                    ListLiteral::Number(number) => self.load(reg, Constant::Number(number))?,
                    ListLiteral::String(text) => self.load_string(reg, &text)?,
                }
                self.result = reg;
                self.finish_list_field(&mut state, false)?;
                continue;
            }
            let (key, value) = field.parts(self.ast);
            if let Some(key) = key {
                if let Some(constant) = self.constant_operand(key)? {
                    let reg = self.alloc(1)?;
                    const RK_LAST: u32 = u16::MAX as u32 - RK;
                    if constant <= RK_LAST
                        && let Some(literal) = self.ast.constant_operand(value)
                        && !matches!(literal, ConstantOperand::Number(_, None))
                    {
                        let value_constant = self.intern_operand(literal)?;
                        if value_constant <= RK_LAST {
                            // The temporary Load would be hidden and folded
                            // into this instruction. Keep the same register
                            // high-water mark without generating its dead map.
                            self.line = self.ast.exprs[value].1.discharge;
                            self.alloc(1)?;
                            self.emit(
                                Op::SetTable,
                                state.table,
                                (RK + constant) as u16,
                                RK + value_constant,
                            )?;
                            self.result = reg;
                            self.reset(u16::from(reg));
                            state.index += 1;
                            continue;
                        }
                    }
                    if self.emits_immediately(value) {
                        self.operand(value, reg)?;
                        self.finish_constant_field(&mut state, reg, constant)?;
                        continue;
                    }
                    self.tasks
                        .try_push(Task::TableConstant(state, reg, constant))?;
                    return self.operand(value, reg);
                }
                let regs = self.alloc(1)?;
                if self.emits_immediately(key) && self.emits_immediately(value) {
                    self.operand(key, regs)?;
                    let key = self.result;
                    let value_reg = self.right_register(value, key, regs, false)?;
                    self.operand(value, value_reg)?;
                    self.finish_record_field(&mut state, regs, key)?;
                    if WIDE && state.index == 512 && state.pending == 0 {
                        self.emit_constant_record_run(fields, &mut state)?;
                    }
                    continue;
                }
                self.tasks.try_push(Task::TableKey(state, regs))?;
                return self.operand(key, regs);
            }
            let reg = self.alloc(1)?;
            if self.emits_immediately(value) {
                // This field has one result and leaves no continuation.
                self.expr(value, reg)?;
                self.finish_list_field(&mut state, false)?;
                if WIDE && state.index == 50 && state.flushed == 50 {
                    self.emit_constant_list_batches(fields, &mut state)?;
                }
                continue;
            }
            let open = state.index + 1 == fields.len() && self.multiple(value);
            self.tasks.try_push(Task::TableList(state, open))?;
            return self.expr_results(value, reg, if open { OPEN } else { 1 });
        }
        if state.pending != 0 {
            self.line = self.ast.exprs[state.id].1.end;
            self.emit(Op::SetList, state.table, state.pending, state.flushed + 1)?;
        }
        if state.dst != state.table {
            self.emit(Op::Move, state.dst, u16::from(state.table), 0)?;
        }
        Ok(())
    }
    // A complete constant list batch leaves the register state at the same
    // boundary as its predecessor. Reuse the first batch's emission metadata.
    #[cold]
    fn emit_constant_list_batches(
        &mut self,
        fields: &[TableField],
        state: &mut TableState,
    ) -> Result<(), Error> {
        const BATCH: usize = 50;
        let f = &self.function;
        if f.code.len() < BATCH + 1 || f.hook_visible == 0 || !f.pending_jumps.is_empty() {
            return Ok(());
        }
        let template: [Emission; BATCH + 1] = f.code[f.code.len() - BATCH - 1..]
            .try_into()
            .expect("one completed list batch");
        if !template[..BATCH].iter().enumerate().all(|(offset, i)| {
            i.op == Op::Load
                && i.b == 0
                && usize::from(i.a) == usize::from(state.table) + 1 + offset
        }) || template[BATCH].op != Op::SetList
            || self.live_map()? != self.function.line_pairs.live(template[0].metadata) as u16
        {
            return Ok(());
        }

        for group in fields[state.index..].chunks_exact(BATCH) {
            if self.function.code.len() > u32::MAX as usize - BATCH - 1
                || !group.iter().all(|field| {
                    if field.is_packed_list() {
                        return true;
                    }
                    if field.is_record() {
                        return false;
                    }
                    let (key, value) = field.parts(self.ast);
                    key.is_none()
                        && (self.ast.literal_number(value).is_some()
                            || matches!(
                                self.ast.exprs[value].0,
                                Expr::Nil | Expr::Boolean(_) | Expr::Number(_) | Expr::String(_)
                            ))
                })
            {
                break;
            }
            let mut batch = template;
            let mut visible = 0;
            for (entry, field) in batch[..BATCH].iter_mut().zip(group) {
                let slot = if let Some((line, literal)) = field.list_literal() {
                    self.line = line;
                    match literal {
                        ListLiteral::Number(number) => self.constant(Constant::Number(number))?,
                        ListLiteral::String(text) => self.string_constant(&text)?,
                    }
                } else {
                    let (_, id) = field.parts(self.ast);
                    let (expr, span) = &self.ast.exprs[id];
                    self.line = span.discharge;
                    if let Some(n) = self.ast.literal_number(id) {
                        self.constant(Constant::Number(n))?
                    } else {
                        match expr {
                            Expr::Nil => self.constant(Constant::Nil)?,
                            Expr::Boolean(b) => self.constant(Constant::Boolean(*b))?,
                            Expr::Number(n) => self.constant(Constant::Number(*n))?,
                            Expr::String(text) => self.string_constant(text.view(self.ast))?,
                            _ => unreachable!("constant list batch"),
                        }
                    }
                };
                entry.instruction.c = slot;
                entry.metadata = self
                    .function
                    .line_pairs
                    .reline_visible(entry.metadata, self.line)?;
                visible += usize::from(self.line != 0);
            }
            let store = &mut batch[BATCH];
            store.instruction.c = state.flushed + 1;
            store.metadata = self
                .function
                .line_pairs
                .reline_visible(store.metadata, self.line)?;
            visible += usize::from(self.line != 0);
            self.function.code.try_extend_from_slice(&batch)?;
            self.function.hook_visible += visible;
            self.result = template[BATCH - 1].a;
            state.index += BATCH;
            state.flushed += BATCH as u32;
        }
        Ok(())
    }

    /// Reuse the metadata from one pair of constant loads and a store.
    /// Each successive record uses the same two scratch registers.
    #[cold]
    fn emit_constant_record_run(
        &mut self,
        fields: &[TableField],
        state: &mut TableState,
    ) -> Result<(), Error> {
        let f = &self.function;
        if f.code.len() < 3 || f.hook_visible == 0 || !f.pending_jumps.is_empty() {
            return Ok(());
        }
        let [first, second, store]: [Emission; 3] = f.code[f.code.len() - 3..]
            .try_into()
            .expect("record emission");
        if first.op != Op::Load
            || first.b != 0
            || second.op != Op::Load
            || second.b != 0
            || store.op != Op::SetTable
            || store.a != state.table
            || store.b != u16::from(first.a)
            || store.c != u32::from(second.a)
            || first.a == second.a
            || self.live_map()? != self.function.line_pairs.live(first.metadata) as u16
        {
            return Ok(());
        }

        for field in &fields[state.index..] {
            if self.function.code.len() > u32::MAX as usize - 3 {
                break;
            }
            let name;
            let (text, literal, key_line, value_line) =
                if let Some(record) = field.number_record(self.ast) {
                    name = record.name();
                    (
                        LexemeView::from(&name),
                        Constant::Number(record.number()),
                        record.line(),
                        record.line(),
                    )
                } else {
                    let (Some(key), id) = field.parts(self.ast) else {
                        break;
                    };
                    let (Expr::String(text), key_span) = &self.ast.exprs[key] else {
                        break;
                    };
                    let (value, value_span) = &self.ast.exprs[id];
                    if self.ast.constant_operand(key).is_some() || self.rk_operand(id) {
                        break;
                    }
                    let literal = match value {
                        Expr::Nil => Constant::Nil,
                        Expr::Boolean(value) => Constant::Boolean(*value),
                        Expr::Number(value) => Constant::Number(*value),
                        _ => {
                            let Some(number) = self.ast.literal_number(id) else {
                                break;
                            };
                            Constant::Number(number)
                        }
                    };
                    (
                        text.view(self.ast),
                        literal,
                        key_span.discharge,
                        value_span.discharge,
                    )
                };

            self.line = key_line;
            let key_id = self.string_constant(text)?;
            let mut key_code = first;
            key_code.metadata = self
                .function
                .line_pairs
                .reline_visible(key_code.metadata, self.line)?;
            key_code.instruction.c = key_id;

            self.line = value_line;
            let value_id = self.constant(literal)?;
            let mut value_code = second;
            value_code.metadata = self
                .function
                .line_pairs
                .reline_visible(value_code.metadata, self.line)?;
            value_code.instruction.c = value_id;
            let mut set_code = store;
            set_code.metadata = self
                .function
                .line_pairs
                .reline_visible(set_code.metadata, self.line)?;

            self.function
                .code
                .try_extend_from_slice(&[key_code, value_code, set_code])?;
            self.function.hook_visible +=
                usize::from(key_line != 0) + 2 * usize::from(self.line != 0);
            self.result = second.a;
            state.index += 1;
        }
        Ok(())
    }

    fn emit_number_record(
        &mut self,
        record: NumberRecord,
        state: &mut TableState,
    ) -> Result<(), Error> {
        let key = self.alloc(1)?;
        self.line = record.line();
        self.load_string(key, &record.name())?;
        let value = self.alloc(1)?;
        self.load(value, Constant::Number(record.number()))?;
        self.result = value;
        self.finish_record_field(state, key, key)
    }

    pub(super) fn finish_record_field(
        &mut self,
        state: &mut TableState,
        regs: u8,
        key: u8,
    ) -> Result<(), Error> {
        self.emit(
            Op::SetTable,
            state.table,
            u16::from(key),
            u32::from(self.result),
        )?;
        self.reset(u16::from(regs));
        state.index += 1;
        Ok(())
    }

    pub(super) fn finish_constant_field(
        &mut self,
        state: &mut TableState,
        scratch: u8,
        constant: u32,
    ) -> Result<(), Error> {
        let value = self.result;
        let key = if value == scratch {
            self.alloc(1)?
        } else {
            scratch
        };
        let key = if constant <= u32::from(u16::MAX) - RK {
            // SetTable can encode this key directly. A temporary load
            // would be removed by emit's operand folding.
            (RK + constant) as u16
        } else {
            let line = self.line;
            let Expr::Table(fields, _) = &self.ast.exprs[state.id].0 else {
                unreachable!()
            };
            let fields = self.ast.fields(*fields);
            let (key_expr, _) = fields[state.index].parts(self.ast);
            self.line = self.ast.exprs[key_expr.expect("constant key")].1.discharge;
            self.emit(Op::Load, key, 0, constant)?;
            self.function.debug_hidden[usize::from(key) / 64] |= 1u64 << (key % 64);
            self.debug_line(0)?;
            self.line = line;
            u16::from(key)
        };
        self.emit(Op::SetTable, state.table, key, u32::from(value))?;
        self.reset(u16::from(scratch));
        state.index += 1;
        Ok(())
    }

    pub(super) fn finish_list_field(
        &mut self,
        state: &mut TableState,
        open: bool,
    ) -> Result<(), Error> {
        state.pending += 1;
        if open || state.pending == 50 {
            self.emit(
                Op::SetList,
                state.table,
                if open { OPEN_ARGS } else { state.pending },
                state.flushed + 1,
            )?;
            state.flushed += u32::from(state.pending);
            state.pending = 0;
            self.reset(u16::from(state.table) + 1);
        }
        state.index += 1;
        Ok(())
    }

    pub(super) fn constant_operand(&mut self, id: ExprId) -> Result<Option<u32>, Error> {
        self.ast
            .constant_operand(id)
            .map(|operand| self.intern_operand(operand))
            .transpose()
    }
    fn intern_operand(&mut self, operand: ConstantOperand) -> Result<u32, Error> {
        let constant = match operand {
            ConstantOperand::Nil => Constant::Nil,
            ConstantOperand::Boolean(value) => Constant::Boolean(value),
            ConstantOperand::Number(value, Some(slot)) => {
                let number = self.normalized_number(value);
                return self
                    .function
                    .constants
                    .source_number(usize::from(slot), number)?
                    .ok_or_else(|| self.error(ErrorKind::Limit, "too many constants"));
            }
            ConstantOperand::Number(value, None) => Constant::Number(value),
            ConstantOperand::String(source) => {
                let Expr::String(bytes) = &self.ast.exprs[source].0 else {
                    unreachable!("constant key literal")
                };
                return self.string_constant(bytes.view(self.ast));
            }
            ConstantOperand::RetainedString(index) => {
                return self.string_constant(&self.ast.names[index]);
            }
        };
        self.constant(constant)
    }
    pub(super) fn rk_operand(&self, id: ExprId) -> bool {
        self.ast
            .constant_operand(id)
            .is_some_and(|operand| !matches!(operand, ConstantOperand::Number(_, None)))
    }
    fn call_parts(&self, id: ExprId) -> (ExprId, Option<&'a Lexeme>, &'a [ExprId], u32) {
        let ast = self.ast;
        match &ast.exprs[id].0 {
            Expr::Call(function, args, line) => (*function, None, ast.ids(*args), *line),
            Expr::Method(receiver, detail) => {
                let method = ast.methods[*detail];
                (
                    *receiver,
                    Some(&ast.names[method.name]),
                    ast.ids(method.args),
                    method.line,
                )
            }
            _ => unreachable!("call continuation"),
        }
    }
    pub(super) fn call(&mut self, id: ExprId, dst: u8, wanted: u32) -> Result<(), Error> {
        let (function, _, _, line) = self.call_parts(id);
        self.line = line;
        let saved = self.function.next;
        let base = if self.top_temporary(dst) {
            dst
        } else {
            self.alloc(1)?
        };
        let state = CallState {
            id,
            wanted,
            saved,
            index: 0,
            base,
            dst,
        };
        if Self::leaf(&self.ast.exprs[function].0) {
            self.expr(function, base)?;
            return self.call_callee(state);
        }
        self.tasks.try_push(Task::CallCallee(state))?;
        self.tasks.try_push(Task::Expr(function, base))?;
        Ok(())
    }

    pub(super) fn call_callee(&mut self, state: CallState) -> Result<(), Error> {
        let (_, method, _, _) = self.call_parts(state.id);
        if let Some(method) = method {
            let receiver = self.alloc(1)?;
            debug_assert_eq!(u16::from(receiver), u16::from(state.base) + 1);
            self.emit(Op::Move, receiver, u16::from(state.base), 0)?;
            let key = self.alloc(1)?;
            self.load_string(key, method)?;
            self.function.debug_hidden[usize::from(key) / 64] |= 1u64 << (key % 64);
            self.emit(
                Op::GetTable,
                state.base,
                u16::from(receiver),
                u32::from(key),
            )?;
            self.reset(u16::from(key));
        }
        self.call_args(state)
    }

    pub(super) fn call_args(&mut self, mut state: CallState) -> Result<(), Error> {
        let (_, method, args, _) = self.call_parts(state.id);
        while let Some(&id) = args.get(usize::from(state.index)) {
            let dst = self.alloc(1)?;
            debug_assert_eq!(
                usize::from(dst),
                usize::from(state.base)
                    + 1
                    + usize::from(method.is_some())
                    + usize::from(state.index)
            );
            state.index += 1;
            if self.emits_immediately(id) {
                self.expr(id, dst)?;
                continue;
            }
            let open = usize::from(state.index) == args.len() && self.multiple(id);
            self.tasks.try_push(Task::CallArgs(state))?;
            return self.expr_results(id, dst, if open { OPEN } else { 1 });
        }
        self.call_end(state)
    }
    pub(super) fn call_end(&mut self, state: CallState) -> Result<(), Error> {
        let CallState {
            id,
            wanted,
            saved,
            base,
            dst,
            ..
        } = state;
        let (function, method, args, line) = self.call_parts(id);
        let method = method.map(|name| name.bytes(self.source));
        self.line = line;
        let argc = if args.last().is_some_and(|id| self.multiple(*id)) {
            OPEN_ARGS
        } else {
            (args.len() + usize::from(method.is_some())) as u16
        };
        if wanted == TAIL {
            self.record_call(function, method, base)?;
            self.emit(Op::TailCall, base, argc, 0)?;
            self.emit(Op::Return, base, 0, OPEN)?;
        } else if wanted == OPEN {
            self.record_call(function, method, base)?;
            self.emit(Op::Call, base, argc, OPEN)?;
            if dst != base {
                self.emit(Op::Move, dst, u16::from(base), OPEN)?;
            }
        } else {
            let needed = u16::from(base) + wanted as u16;
            if needed > self.function.next {
                self.alloc(needed - self.function.next)?;
            }
            self.record_call(function, method, base)?;
            self.emit(Op::Call, base, argc, wanted)?;
            for i in 0..if dst != base { wanted } else { 0 } {
                self.emit(
                    Op::Move,
                    (u32::from(dst) + i) as u8,
                    u16::from(base) + i as u16,
                    0,
                )?;
            }
        }
        self.reset(if wanted < TAIL {
            saved.max(u16::from(dst) + wanted as u16)
        } else {
            saved
        });
        self.result = dst;
        Ok(())
    }
}
