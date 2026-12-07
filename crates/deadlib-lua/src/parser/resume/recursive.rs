//! Recursive descent over complete source.
//!
//! Each grammar action, binding update and resource check runs in the order of
//! the resumable continuations, so both parsers build the same tree. Any
//! syntax, limit or nesting failure abandons the attempt: the caller restarts
//! the resumable parser, which reports the reference diagnostic.
use super::*;

mod numeric_leaves;
pub(super) use numeric_leaves::NumericLeaf;

// Larger chunks can amortize the lookup cost across repeated short bodies.
const MIN_TEMPLATE_SOURCE: usize = 2048;
const LEAF_SLOTS: usize = 32;

/// Position data of a consumed token.
#[derive(Clone, Copy)]
struct Taken {
    kind: Kind,
    line: u32,
    end_line: u32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ParsedLeaf {
    id: ExprId,
    offsets: [u32; 2],
    depth: u16,
    stack: u16,
    zero_sign: Option<bool>,
}

fn leaf_slot(input: &[u8], start: usize) -> Option<usize> {
    Some(crate::hash::hash_bytes(input.get(start..start + 24)?) as usize % LEAF_SLOTS)
}

// Both closed-parser entry points restart the ordinary parser on every
// non-memory failure. A full diagnostic is only needed at that boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecursiveFault {
    Abandon,
    Memory,
}
type RecursiveResult<T = ()> = Result<T, RecursiveFault>;

impl From<Error> for RecursiveFault {
    #[cold]
    fn from(error: Error) -> Self {
        if error.kind() == ErrorKind::Memory {
            debug_assert_eq!(error, Error::memory());
            Self::Memory
        } else {
            Self::Abandon
        }
    }
}
impl From<crate::parser::bindings::BindingFault> for RecursiveFault {
    #[inline]
    fn from(fault: crate::parser::bindings::BindingFault) -> Self {
        use crate::parser::bindings::BindingFault;
        match fault {
            BindingFault::Memory => Self::Memory,
            BindingFault::UpvalueLimit(_) => Self::Abandon,
        }
    }
}
impl RecursiveFault {
    #[cold]
    fn into_error(self) -> Error {
        match self {
            RecursiveFault::Memory => Error::memory(),
            RecursiveFault::Abandon => {
                Error::new_static(ErrorKind::Syntax, 0, "recursive parse abandoned")
            }
        }
    }
}
#[inline]
fn abandon() -> RecursiveFault {
    RecursiveFault::Abandon
}

impl Parser {
    // Complete source restarts through the streaming grammar after a syntax
    // failure and has no native reader roots to publish while parsing.
    fn raccount<T>(
        &mut self,
        input: &[u8],
        action: impl FnOnce(&mut Resources, &Context<'_>) -> Result<T, Error>,
    ) -> RecursiveResult<T> {
        self.account_with::<false, T>(input, action)
            .map_err(Into::into)
    }

    /// Parse complete `input` from the parser's initial state.
    pub(super) fn recursive(&mut self, input: &[u8], presize: bool) -> Result<Ast, Error> {
        self.recursive_inner(input, presize)
            .map_err(RecursiveFault::into_error)
    }
    fn recursive_inner(&mut self, input: &[u8], presize: bool) -> RecursiveResult<Ast> {
        if self.keep && !crate::memory::compilation::active() {
            self.scanner.begin_closed(input);
        }
        self.token = Some(self.rtoken(input)?);
        if presize {
            self.presized = true;
            // The lexer already crossed the leading trivia and the first
            // token. Oversized names and comments add no further AST nodes.
            let consumed = self.scanner.position().saturating_sub(64);
            self.presize(input.len().saturating_sub(consumed), true)?;
        }
        let body = self.rblock(input)?;
        self.ast.end_line = self.previous_line;
        if self.kind() != Kind::Eof {
            return Err(abandon());
        }
        self.ast.body = body;
        self.resources.finish(&mut self.ast);
        Ok(std::mem::take(&mut self.ast))
    }

    pub(crate) fn can_visit_statements(&self) -> bool {
        !self.started && self.keep && self.native_events.is_none()
    }

    /// # Safety
    /// The synchronous work must not move the AST or any syntax arena out
    /// of this parser, or expose its storage to another thread. It may grow,
    /// clear, read and write the arenas normally.
    #[allow(unsafe_code)]
    pub(crate) unsafe fn with_closed_scratch<T>(
        &mut self,
        source_len: usize,
        work: impl FnOnce(&mut Self) -> T,
    ) -> T {
        // The same bounded stack arenas cover smaller multi-statement
        // sources without separate temporary heap allocations.
        if !(32..=512).contains(&(source_len / 32 + 8))
            || source_len / 64 + 4 > 256
            || crate::memory::compilation::active()
            || self.syntax_workspace_ready()
        {
            return work(self);
        }
        // SAFETY: the caller accepts the same scoped-workspace contract.
        unsafe { self.with_stack_syntax(work) }
    }

    fn syntax_workspace_ready(&self) -> bool {
        self.ast.exprs.capacity() != 0
            && self.ast.owned_expr_text.capacity() != 0
            && self.ast.methods.capacity() != 0
            && self.ast.folded_numbers.capacity() != 0
            && self.ast.stmts.capacity() != 0
            && self.ast.ids.capacity() != 0
            && self.ast.names.capacity() != 0
            && self.resources.value_capacity() != 0
            && self.resources.pool_workspace_ready()
            && self.bindings.workspace_ready()
    }

    /// # Safety
    /// The caller may move the completed AST into a synchronous compiler,
    /// but must destroy its attached arenas or clear and detach all of them
    /// before returning, including on unwinding. No borrowed syntax may be
    /// returned, shared with another thread or retained in Spare.
    #[allow(unsafe_code)]
    pub(crate) unsafe fn with_small_complete_scratch<T>(
        &mut self,
        work: impl FnOnce(&mut Self) -> T,
    ) -> T {
        if crate::memory::compilation::active() || self.syntax_workspace_ready() {
            return work(self);
        }
        // SAFETY: the caller accepts the temporary complete-AST contract.
        // Any returned AST has either been consumed or detached by the
        // synchronous compiler; the parser guard detaches its own arenas.
        unsafe { self.with_stack_syntax(work) }
    }

    #[allow(unsafe_code)]
    #[inline(never)]
    unsafe fn with_stack_syntax<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        use std::{mem::MaybeUninit, ptr::NonNull};
        let mut expressions = [const { MaybeUninit::<(Expr, SourceSpan)>::uninit() }; 512];
        let mut owned = [const { MaybeUninit::<Text>::uninit() }; 48];
        let mut methods = [const { MaybeUninit::<MethodDetails>::uninit() }; 96];
        let mut folded = [const { MaybeUninit::<(ExprId, f64)>::uninit() }; 64];
        let mut statements = [const { MaybeUninit::<(Stmt, u32)>::uninit() }; 256];
        let mut ids = [const { MaybeUninit::<usize>::uninit() }; 1024];
        let mut names = [const { MaybeUninit::<Lexeme>::uninit() }; 256];
        let mut values = [const { MaybeUninit::<crate::parser::resources::Value>::uninit() }; 256];
        let mut pool_entries =
            [const { MaybeUninit::<crate::parser::resources::Key>::uninit() }; 128];
        let mut pool_buckets = [const { MaybeUninit::<u32>::uninit() }; 256];
        let mut binding_workspace = crate::parser::bindings::Workspace::default();
        let mut resource_lists = crate::parser::resources::ListWorkspace::default();
        let mut functions = [const { MaybeUninit::<FunctionMetadata>::uninit() }; 32];
        let mut fields = [const { MaybeUninit::<TableField>::uninit() }; 256];
        let mut parsed_leaves = [const { MaybeUninit::<Option<ParsedLeaf>>::uninit() }; LEAF_SLOTS];
        let mut scratch_ids = [const { MaybeUninit::<usize>::uninit() }; 256];
        let mut scratch_names = [const { MaybeUninit::<Lexeme>::uninit() }; 64];
        let mut scratch_fields = [const { MaybeUninit::<TableField>::uninit() }; 128];
        let mut scratch_arms = [const { MaybeUninit::<(ExprId, Block)>::uninit() }; 32];
        let mut arms = [const { MaybeUninit::<(ExprId, Block)>::uninit() }; 32];
        struct Detach<'a>(&'a mut Parser);
        impl Drop for Detach<'_> {
            fn drop(&mut self) {
                // A failed compilation can leave heap-owned expression nodes
                // referring to scoped details. Retire those nodes before
                // releasing the referenced workspace. The fallback restarts.
                let ast = &mut self.0.ast;
                if (!ast.exprs.is_empty() || !ast.stmts.is_empty())
                    && ((!ast.methods.is_empty() && ast.methods.allocated_capacity() == 0)
                        || (!ast.folded_numbers.is_empty()
                            && ast.folded_numbers.allocated_capacity() == 0)
                        || (!ast.owned_expr_text.is_empty()
                            && ast.owned_expr_text.allocated_capacity() == 0)
                        || (!ast.fields.is_empty() && ast.fields.allocated_capacity() == 0)
                        || (!ast.functions.is_empty() && ast.functions.allocated_capacity() == 0)
                        || (!ast.arms.is_empty() && ast.arms.allocated_capacity() == 0)
                        || (!ast.constant_operands.is_empty()
                            && ast.constant_operands.allocated_capacity() == 0))
                {
                    ast.clear_statement();
                }
                self.0.ast.exprs.detach();
                self.0.ast.methods.detach();
                self.0.ast.owned_expr_text.detach();
                self.0.ast.folded_numbers.detach();
                self.0.ast.stmts.detach();
                self.0.ast.ids.detach();
                self.0.ast.names.detach();
                self.0.ast.fields.detach();
                self.0.ast.functions.detach();
                self.0.ast.arms.detach();
                self.0.scratch.ids.detach();
                self.0.scratch.names.detach();
                self.0.scratch.fields.detach();
                self.0.scratch.arms.detach();
                self.0.ast.constant_operands.detach();
                self.0.parsed_leaves.detach();
                self.0.resources.detach_values();
                self.0.resources.detach_pools();
                self.0.resources.detach_lists();
                self.0.bindings.detach_workspace();
            }
        }
        let attached = Detach(self);
        // SAFETY: the arrays have stable addresses for this synchronous work.
        // The guard clears any remaining attached values before the arrays go
        // out of scope, including on errors and unwinding. A spilled arena
        // owns its heap storage and is preserved for subsequent compilation.
        unsafe {
            if attached.0.ast.exprs.capacity() == 0 {
                attached.0.ast.exprs.attach(
                    NonNull::new(expressions.as_mut_ptr().cast()).unwrap(),
                    expressions.len(),
                );
            }
            if attached.0.ast.owned_expr_text.capacity() == 0 {
                attached.0.ast.owned_expr_text.attach(
                    NonNull::new(owned.as_mut_ptr().cast()).unwrap(),
                    owned.len(),
                );
            }
            if attached.0.ast.methods.capacity() == 0 {
                attached.0.ast.methods.attach(
                    NonNull::new(methods.as_mut_ptr().cast()).unwrap(),
                    methods.len(),
                );
            }
            if attached.0.ast.folded_numbers.capacity() == 0 {
                attached.0.ast.folded_numbers.attach(
                    NonNull::new(folded.as_mut_ptr().cast()).unwrap(),
                    folded.len(),
                );
            }
            if attached.0.ast.stmts.capacity() == 0 {
                attached.0.ast.stmts.attach(
                    NonNull::new(statements.as_mut_ptr().cast()).unwrap(),
                    statements.len(),
                );
            }
            if attached.0.ast.ids.capacity() == 0 {
                attached
                    .0
                    .ast
                    .ids
                    .attach(NonNull::new(ids.as_mut_ptr().cast()).unwrap(), ids.len());
            }
            if attached.0.ast.functions.capacity() == 0 {
                attached.0.ast.functions.attach(
                    NonNull::new(functions.as_mut_ptr().cast()).unwrap(),
                    functions.len(),
                );
            }
            if attached.0.ast.fields.capacity() == 0 {
                attached.0.ast.fields.attach(
                    NonNull::new(fields.as_mut_ptr().cast()).unwrap(),
                    fields.len(),
                );
            }
            if attached.0.scratch.ids.capacity() == 0 {
                attached.0.scratch.ids.attach(
                    NonNull::new(scratch_ids.as_mut_ptr().cast()).unwrap(),
                    scratch_ids.len(),
                );
            }
            if attached.0.scratch.names.capacity() == 0 {
                attached.0.scratch.names.attach(
                    NonNull::new(scratch_names.as_mut_ptr().cast()).unwrap(),
                    scratch_names.len(),
                );
            }
            if attached.0.scratch.fields.capacity() == 0 {
                attached.0.scratch.fields.attach(
                    NonNull::new(scratch_fields.as_mut_ptr().cast()).unwrap(),
                    scratch_fields.len(),
                );
            }
            if attached.0.scratch.arms.capacity() == 0 {
                attached.0.scratch.arms.attach(
                    NonNull::new(scratch_arms.as_mut_ptr().cast()).unwrap(),
                    scratch_arms.len(),
                );
            }
            if attached.0.ast.arms.capacity() == 0 {
                attached
                    .0
                    .ast
                    .arms
                    .attach(NonNull::new(arms.as_mut_ptr().cast()).unwrap(), arms.len());
            }
            if attached.0.parsed_leaves.capacity() == 0 {
                attached.0.parsed_leaves.attach(
                    NonNull::new(parsed_leaves.as_mut_ptr().cast()).unwrap(),
                    parsed_leaves.len(),
                );
            }
            attached.0.resources.attach_lists(&mut resource_lists);
            attached.0.resources.attach_values(&mut values);
            attached.0.bindings.attach_workspace(&mut binding_workspace);
            attached
                .0
                .resources
                .attach_root_pool(&mut pool_entries, &mut pool_buckets);
            if attached.0.ast.names.capacity() == 0 {
                attached.0.ast.names.attach(
                    NonNull::new(names.as_mut_ptr().cast()).unwrap(),
                    names.len(),
                );
            }
        }
        work(&mut *attached.0)
    }

    /// Parse batches of statements at the root and within unconditional
    /// blocks, recycling syntax while preserving scopes and resource counts.
    pub(crate) fn visit_statement_batches(
        &mut self,
        input: &[u8],
        visit: impl FnMut(StatementBatch<'_>) -> Result<(), Error>,
    ) -> Result<(u32, u16), Error> {
        self.visit_statement_batches_inner(input, visit)
            .map_err(RecursiveFault::into_error)
    }
    fn visit_statement_batches_inner(
        &mut self,
        input: &[u8],
        mut visit: impl FnMut(StatementBatch<'_>) -> Result<(), Error>,
    ) -> RecursiveResult<(u32, u16)> {
        debug_assert!(self.can_visit_statements());
        self.started = true;
        self.scanner.begin_closed(input);
        self.token = Some(self.rtoken(input)?);
        // A single return may be a reusable constructor template.
        if matches!(self.kind(), Kind::Return | Kind::Eof) {
            return Err(abandon());
        }
        // A fraction of the normal arena estimate handles most individual
        // statements without reserving space for the whole syntax tree.
        let expressions = input.len() / 32 + 8;
        self.ast.exprs.try_reserve(expressions)?;
        self.ast.stmts.try_reserve(input.len() / 64 + 4)?;
        self.ast.ids.try_reserve(input.len() / 16 + 8)?;
        self.ast.names.try_reserve(input.len() / 64 + 4)?;
        self.resources.reserve_values(expressions.min(256))?;
        self.resources.begin_statements();
        let mut stack = 2;
        let batch_nodes = if input.len() < 4096 {
            256
        } else {
            (input.len() / 64).max(128)
        };
        self.visit_closed_block(input, batch_nodes, &mut stack, &mut visit)?;
        if self.kind() != Kind::Eof {
            return Err(abandon());
        }
        self.finished = true;
        Ok((self.previous_line, stack))
    }

    fn visit_closed_block(
        &mut self,
        input: &[u8],
        batch_nodes: usize,
        stack: &mut u16,
        visit: &mut impl FnMut(StatementBatch<'_>) -> Result<(), Error>,
    ) -> RecursiveResult<()> {
        self.renter()?;
        let locals = self.locals;
        while !self.end_block() {
            let terminal = matches!(self.kind(), Kind::Break | Kind::Return);
            if self.kind() == Kind::Do {
                self.visit_closed_batch(stack, visit)?;
                let line = self.line();
                self.bump(input)?;
                visit(StatementBatch::EnterScope(line))?;
                self.visit_closed_block(input, batch_nodes, stack, visit)?;
                self.rexpect(input, Kind::End)?;
                visit(StatementBatch::LeaveScope)?;
            } else {
                let id = self.rstatement(input)?;
                self.scratch.ids.try_push(id)?;
            }
            self.resources.reset();
            self.resources.discard_values(self.ast.exprs.len());
            if self.kind() == Kind::Semi {
                self.bump(input)?;
            }
            if terminal {
                break;
            }
            if self.ast.node_count() >= batch_nodes {
                self.visit_closed_batch(stack, visit)?;
            }
        }
        self.visit_closed_batch(stack, visit)?;
        self.depth -= 1;
        self.restore_locals(locals);
        Ok(())
    }

    fn visit_closed_batch(
        &mut self,
        stack: &mut u16,
        visit: &mut impl FnMut(StatementBatch<'_>) -> Result<(), Error>,
    ) -> RecursiveResult<()> {
        if !self.scratch.ids.is_empty() {
            self.ast.body = self.publish_ids(0)?;
            self.resources.finish(&mut self.ast);
            *stack = self.ast.root_stack;
            visit(StatementBatch::Statements(&self.ast))?;
            self.resources.retire_statement_batch(&mut self.ast)?;
            self.parsed_leaves.fill(None);
            self.numeric_leaves.clear();
        }
        Ok(())
    }

    /// Return to the initial state after an abandoned attempt.
    pub(super) fn restart(&mut self) -> Result<(), Error> {
        self.scanner.restart();
        self.parsed_leaves.clear();
        self.numeric_leaves.clear();
        self.token = None;
        self.lookahead = None;
        self.previous_line = 1;
        self.depth = 0;
        self.loops = 0;
        self.vararg = true;
        self.locals = 0;
        self.function_line = 0;
        self.bindings.reset()?;
        self.resources.clear();
        self.tasks.clear();
        self.ast.clear();
        self.scratch.ids.clear();
        self.scratch.names.clear();
        self.scratch.fields.clear();
        self.scratch.arms.clear();
        self.expr = 0;
        self.stmt = 0;
        self.list = Span::default();
        self.body = Span::default();
        Ok(())
    }

    /// Borrowed names keep source offsets until the grammar needs a symbol.
    fn rscan(
        scanner: &mut Scanner,
        bindings: &mut Bindings,
        input: &[u8],
        out: &mut Token,
    ) -> RecursiveResult<()> {
        scanner.next_closed(input, out)?;
        if out.kind == Kind::Name && matches!(out.text, Lexeme::Owned(_)) {
            let (start, end) = scanner.name_span();
            out.symbol = bindings.intern_compact(input, start, end)?;
        }
        Ok(())
    }

    fn rtoken(&mut self, input: &[u8]) -> RecursiveResult<Token> {
        let mut token = Token::default();
        Self::rscan(&mut self.scanner, &mut self.bindings, input, &mut token)?;
        Ok(token)
    }

    /// Consume the current token and fetch its successor.
    #[inline]
    fn bump(&mut self, input: &[u8]) -> RecursiveResult<Taken> {
        let current = self.token.as_mut().expect("current token");
        if current.kind == Kind::Eof {
            return Err(abandon());
        }
        let taken = Taken {
            kind: current.kind,
            line: current.line,
            end_line: current.end_line,
        };
        match self.lookahead.take() {
            Some(next) => *current = next,
            None => Self::rscan(&mut self.scanner, &mut self.bindings, input, current)?,
        }
        self.previous_line = taken.end_line;
        Ok(taken)
    }
    /// Consume the current token and return its text.
    fn bump_text(&mut self, input: &[u8]) -> RecursiveResult<Lexeme> {
        let text = std::mem::take(&mut self.token.as_mut().expect("current token").text);
        self.bump(input)?;
        Ok(text)
    }
    /// Consume a name token and return its text.
    fn rname(&mut self, input: &[u8]) -> RecursiveResult<Lexeme> {
        if self.kind() != Kind::Name {
            return Err(abandon());
        }
        self.bump_text(input)
    }
    fn rsymbol(&mut self, input: &[u8]) -> RecursiveResult<(Lexeme, u32)> {
        let name = self.rname(input)?;
        let symbol = self.bindings.intern_lexeme_compact(input, &name)?;
        Ok((name, symbol))
    }
    fn rexpect(&mut self, input: &[u8], kind: Kind) -> RecursiveResult<Taken> {
        if self.kind() != kind {
            return Err(abandon());
        }
        self.bump(input)
    }
    fn renter(&mut self) -> RecursiveResult<()> {
        if self.depth >= MAX_RECURSIVE_DEPTH
            || self.base_depth.wrapping_add(self.depth).wrapping_add(1) > MAX_SYNTAX_DEPTH
        {
            return Err(abandon());
        }
        self.depth += 1;
        Ok(())
    }
    fn rlocals(total: usize) -> RecursiveResult<()> {
        if total > 200 { Err(abandon()) } else { Ok(()) }
    }
    fn restore_locals(&mut self, count: u16) {
        self.locals = count;
        self.resources.locals(count);
        self.bindings.truncate(count);
    }
    fn rstatement_node(&mut self, stmt: Stmt, line: u32) -> RecursiveResult<StmtId> {
        let id = self.ast.stmts.len();
        self.ast.try_push_stmt((stmt, line))?;
        Ok(id)
    }

    fn rblock(&mut self, input: &[u8]) -> RecursiveResult<Block> {
        self.renter()?;
        let locals = self.locals;
        let body = self.rstatements(input)?;
        self.restore_locals(locals);
        Ok(body)
    }
    /// Statements up to a block terminator; the caller has entered a level.
    fn rstatements(&mut self, input: &[u8]) -> RecursiveResult<Block> {
        let root = self.depth == 1;
        let mark = self.scratch.ids.len();
        while !self.end_block() {
            let terminal = matches!(self.kind(), Kind::Break | Kind::Return);
            let stmt = self.rstatement(input)?;
            self.resources.reset();
            if root {
                self.resources.discard_values(self.ast.exprs.len());
            }
            self.scratch.ids.try_push(stmt)?;
            if self.kind() == Kind::Semi {
                self.bump(input)?;
            }
            if terminal {
                break;
            }
        }
        self.depth -= 1;
        self.publish_ids(mark).map_err(Into::into)
    }

    fn rstatement(&mut self, input: &[u8]) -> RecursiveResult<StmtId> {
        let line = self.line();
        match self.kind() {
            Kind::Local => {
                self.bump(input)?;
                self.rlocal(input, line)
            }
            Kind::Function => {
                self.bump(input)?;
                self.rfunction_statement(input, line)
            }
            Kind::Return => {
                self.bump(input)?;
                let values = if self.end_block() || self.kind() == Kind::Semi {
                    Span::default()
                } else {
                    let values = self.rlist(input)?;
                    self.raccount(input, |r, cx| r.return_values(cx.ast.ids(values), cx))?;
                    values
                };
                self.rstatement_node(Stmt::Return(values, self.previous_line), line)
            }
            Kind::Break => {
                self.bump(input)?;
                if self.loops == 0 {
                    return Err(abandon());
                }
                self.rstatement_node(Stmt::Break, line)
            }
            Kind::Do => {
                self.bump(input)?;
                let body = self.rblock(input)?;
                self.rexpect(input, Kind::End)?;
                self.rstatement_node(Stmt::Do(body), line)
            }
            Kind::While => {
                self.bump(input)?;
                let cond = self.rexpr(input, 0)?;
                self.raccount(input, |r, cx| r.condition(cond, cx))?;
                self.rexpect(input, Kind::Do)?;
                self.loops += 1;
                let body = self.rblock(input)?;
                self.rexpect(input, Kind::End)?;
                self.loops -= 1;
                self.rstatement_node(Stmt::While(cond, body), line)
            }
            Kind::Repeat => {
                self.bump(input)?;
                self.loops += 1;
                let locals = self.locals;
                self.renter()?;
                let body = self.rstatements(input)?;
                self.rexpect(input, Kind::Until)?;
                let cond = self.rexpr(input, 0)?;
                self.raccount(input, |r, cx| r.condition(cond, cx))?;
                self.loops -= 1;
                let stmt = self.rstatement_node(Stmt::Repeat(body, cond), line)?;
                self.restore_locals(locals);
                Ok(stmt)
            }
            Kind::If => {
                self.bump(input)?;
                self.rif(input, line)
            }
            Kind::For => {
                self.bump(input)?;
                self.rfor(input, line)
            }
            _ => self.rexpression_statement(input, line),
        }
    }

    fn rif(&mut self, input: &[u8], line: u32) -> RecursiveResult<StmtId> {
        let mark = self.scratch.arms.len();
        loop {
            let cond = self.rexpr(input, 0)?;
            self.raccount(input, |r, cx| r.condition(cond, cx))?;
            self.rexpect(input, Kind::Then)?;
            let body = self.rblock(input)?;
            self.scratch.arms.try_push((cond, body))?;
            match self.kind() {
                Kind::ElseIf => {
                    self.bump(input)?;
                }
                Kind::Else => {
                    self.bump(input)?;
                    let other = self.rblock(input)?;
                    self.rexpect(input, Kind::End)?;
                    let arms = publish_syntax(&mut self.ast.arms, &mut self.scratch.arms, mark)?;
                    return self.rstatement_node(Stmt::If(arms, Some(other)), line);
                }
                _ => {
                    self.rexpect(input, Kind::End)?;
                    let arms = publish_syntax(&mut self.ast.arms, &mut self.scratch.arms, mark)?;
                    return self.rstatement_node(Stmt::If(arms, None), line);
                }
            }
        }
    }

    fn rfor(&mut self, input: &[u8], line: u32) -> RecursiveResult<StmtId> {
        let name = self.rname(input)?;
        if matches!(self.kind(), Kind::Comma | Kind::In) {
            return self.rfor_in(input, line, name);
        }
        if self.kind() != Kind::Assign {
            return Err(abandon());
        }
        Self::rlocals(usize::from(self.locals) + 4)?;
        self.bump(input)?;
        let start = self.rexpr(input, 0)?;
        self.raccount(input, |r, cx| r.next(start, cx))?;
        self.rexpect(input, Kind::Comma)?;
        let limit = self.rexpr(input, 0)?;
        self.raccount(input, |r, cx| r.next(limit, cx))?;
        let step = if self.kind() == Kind::Comma {
            self.bump(input)?;
            let step = self.rexpr(input, 0)?;
            self.raccount(input, |r, cx| r.next(step, cx))?;
            Some(step)
        } else {
            self.raccount(input, |r, cx| r.default_step(cx))?;
            None
        };
        let do_line = self.rexpect(input, Kind::Do)?.end_line;
        self.loops += 1;
        self.locals += 4;
        self.resources.locals(self.locals);
        self.bindings.hidden_compact(3)?;
        self.bindings.declare_compact(input, &name)?;
        let body = self.rblock(input)?;
        self.rexpect(input, Kind::End)?;
        self.loops -= 1;
        self.locals -= 4;
        self.resources.locals(self.locals);
        self.bindings.truncate(self.locals);
        let name = self.ast.add_name(name)?;
        let values = self.for_values(start, limit, step)?;
        self.rstatement_node(
            Stmt::For {
                name,
                values,
                do_line,
                body,
            },
            line,
        )
    }

    fn rfor_in(&mut self, input: &[u8], line: u32, first: Lexeme) -> RecursiveResult<StmtId> {
        let mark = self.scratch.names.len();
        self.scratch.names.try_push(first)?;
        loop {
            let count = self.scratch.names.len() - mark;
            Self::rlocals(usize::from(self.locals) + 3 + count)?;
            if self.kind() != Kind::Comma {
                self.rexpect(input, Kind::In)?;
                break;
            }
            self.bump(input)?;
            let name = self.rname(input)?;
            self.scratch.names.try_push(name)?;
        }
        let iter_line = self.current().end_line;
        let values = self.rlist(input)?;
        self.raccount(input, |r, cx| {
            r.adjust(3, cx.ast.ids(values), cx)?;
            r.check(3)
        })?;
        let do_line = self.rexpect(input, Kind::Do)?.end_line;
        self.loops += 1;
        let names = self.publish_names(mark)?;
        self.locals += names.len() as u16 + 3;
        self.resources.locals(self.locals);
        self.bindings.hidden_compact(3)?;
        self.declare_names(input, names)?;
        let body = self.rblock(input)?;
        self.rexpect(input, Kind::End)?;
        self.loops -= 1;
        self.locals -= names.len() as u16 + 3;
        self.resources.locals(self.locals);
        self.bindings.truncate(self.locals);
        self.rstatement_node(Stmt::ForIn(names, values, body, [do_line, iter_line]), line)
    }

    fn rlocal(&mut self, input: &[u8], line: u32) -> RecursiveResult<StmtId> {
        if self.kind() == Kind::Function {
            self.bump(input)?;
            let name = self.rname(input)?;
            Self::rlocals(usize::from(self.locals) + 1)?;
            self.raccount(input, |r, _| r.reserve(1))?;
            self.locals += 1;
            self.resources.locals(self.locals);
            self.bindings.declare_compact(input, &name)?;
            let function_line = self.current().end_line;
            let value = self.rfunction(input, function_line, false)?;
            return self.rstatement_node(Stmt::LocalFunction(name, value), line);
        }
        let mark = self.scratch.names.len();
        let name = self.rname(input)?;
        self.scratch.names.try_push(name)?;
        loop {
            let count = self.scratch.names.len() - mark;
            Self::rlocals(usize::from(self.locals) + count)?;
            if self.kind() != Kind::Comma {
                break;
            }
            self.bump(input)?;
            let name = self.rname(input)?;
            self.scratch.names.try_push(name)?;
        }
        let count = self.scratch.names.len() - mark;
        let values = if self.kind() == Kind::Assign {
            self.bump(input)?;
            let values = self.rlist(input)?;
            self.raccount(input, |r, cx| r.adjust(count, cx.ast.ids(values), cx))?;
            values
        } else {
            self.raccount(input, |r, cx| r.adjust(count, &[], cx))?;
            Span::default()
        };
        self.locals += count as u16;
        self.resources.locals(self.locals);
        let names = self.publish_names(mark)?;
        self.declare_names(input, names)?;
        self.rstatement_node(Stmt::Local(names, values), line)
    }

    fn rfunction_statement(&mut self, input: &[u8], line: u32) -> RecursiveResult<StmtId> {
        let mut target = self.rresolved_name(input, line)?;
        let mut method = false;
        while matches!(self.kind(), Kind::Dot | Kind::Colon) {
            self.raccount(input, |r, cx| r.any(target, cx))?;
            method = self.bump(input)?.kind == Kind::Colon;
            let field = self.rname(input)?;
            let key = self.rstring(input, field, line)?;
            target = self.expression_with::<false>(input, Expr::Index(target, key), line)?;
            if method {
                break;
            }
        }
        let value = self.rfunction(input, line, method)?;
        self.raccount(input, |r, cx| r.assignment(&[target], &[value], cx))?;
        let targets = self.one(target)?;
        let values = self.one(value)?;
        self.rstatement_node(Stmt::FunctionDefinition(targets, values), line)
    }

    fn rexpression_statement(&mut self, input: &[u8], line: u32) -> RecursiveResult<StmtId> {
        let first = self.rprefix(input)?;
        if matches!(self.ast.exprs[first].0, Expr::Call(..) | Expr::Method(..)) {
            return self.rstatement_node(Stmt::Call(first), line);
        }
        let mark = self.scratch.ids.len();
        self.scratch.ids.try_push(first)?;
        loop {
            let last = *self.scratch.ids.last().expect("assignment target");
            if !matches!(self.ast.exprs[last].0, Expr::Name(_) | Expr::Index(..)) {
                return Err(abandon());
            }
            if self.kind() != Kind::Comma {
                break;
            }
            self.bump(input)?;
            let target = self.rprefix(input)?;
            // Taking the scratch stack moves no elements and lets the
            // accounting closure borrow the open target list.
            let open = std::mem::take(&mut self.scratch.ids);
            let conflict = self.raccount(input, |r, _| r.conflict(&open[mark..], target));
            self.scratch.ids = open;
            conflict?;
            let limit =
                i32::from(MAX_SYNTAX_DEPTH) - i32::from(self.base_depth.wrapping_add(self.depth));
            if (self.scratch.ids.len() - mark) as i32 > limit {
                return Err(abandon());
            }
            self.scratch.ids.try_push(target)?;
        }
        self.rexpect(input, Kind::Assign)?;
        let values = self.rlist(input)?;
        let targets = self.publish_ids(mark)?;
        self.raccount(input, |r, cx| {
            r.assignment(cx.ast.ids(targets), cx.ast.ids(values), cx)
        })?;
        self.rstatement_node(Stmt::Assign(targets, values), line)
    }

    fn rlist(&mut self, input: &[u8]) -> RecursiveResult<Span> {
        let mark = self.scratch.ids.len();
        loop {
            let value = self.rexpr(input, 0)?;
            self.scratch.ids.try_push(value)?;
            if self.kind() != Kind::Comma {
                break;
            }
            let separator = self.bump(input)?;
            self.ast.exprs[value].1.discharge = separator.end_line;
            self.raccount(input, |r, cx| r.next(value, cx))?;
        }
        self.publish_ids(mark).map_err(Into::into)
    }

    fn rexpr(&mut self, input: &[u8], min: u8) -> RecursiveResult<ExprId> {
        self.renter()?;
        let line = self.line();
        let mut left = match self.kind() {
            Kind::Not | Kind::Minus | Kind::Hash => {
                let op = self.bump(input)?.kind;
                let inner = self.rexpr(input, 7)?;
                self.expression_with::<false>(input, self.ast.unary(op, inner), line)?
            }
            Kind::Nil => {
                self.bump(input)?;
                self.expression_with::<false>(input, Expr::Nil, line)?
            }
            Kind::True | Kind::False => {
                let value = self.bump(input)?.kind == Kind::True;
                self.expression_with::<false>(input, Expr::Boolean(value), line)?
            }
            Kind::Number => {
                let number = self.current().number;
                self.bump(input)?;
                self.rnumber(input, number, line)?
            }
            Kind::String => {
                let text = self.bump_text(input)?;
                self.rstring(input, text, line)?
            }
            Kind::Dots => {
                if !self.vararg {
                    return Err(abandon());
                }
                self.bump(input)?;
                self.expression_with::<false>(input, Expr::Vararg, line)?
            }
            Kind::Function => {
                self.bump(input)?;
                self.rfunction(input, line, false)?
            }
            Kind::LBrace => self.rtable(input)?,
            _ => self.rprefix(input)?,
        };
        while let Some((left_power, right_power)) = precedence(self.kind())
            && left_power > min
        {
            let token = self.bump(input)?;
            self.raccount(input, |r, cx| r.infix(left, token.kind, cx))?;
            let right = self.rexpr(input, right_power)?;
            left = self.expression_with::<false>(
                input,
                Expr::Binary(token.kind, left, right, token.end_line),
                line,
            )?;
        }
        self.depth -= 1;
        Ok(left)
    }

    fn rresolved_name(&mut self, input: &[u8], line: u32) -> RecursiveResult<ExprId> {
        let (mut name, symbol) = self.rsymbol(input)?;
        let reference = self.bindings.reference_symbol_compact(symbol)?;
        let binding = reference.binding();
        if let Some(slot) = self.raccount(input, |r, cx| r.push_reference(reference, cx))? {
            name.set_string_slot(slot);
        }
        let name = self.ast.expr_text(name)?;
        self.rpush_expr(Expr::Name(name), line, 1, binding)
    }

    fn rnumber(&mut self, input: &[u8], number: f64, line: u32) -> RecursiveResult<ExprId> {
        self.raccount(input, |r, _| r.push_number(number))?;
        self.rpush_expr(Expr::Number(number), line, 1, NameBinding::default())
    }

    fn rstring(&mut self, input: &[u8], text: Lexeme, line: u32) -> RecursiveResult<ExprId> {
        self.rstring_with::<false>(input, text, line)
    }

    fn rstring_with<const RK_ONLY: bool>(
        &mut self,
        input: &[u8],
        text: Lexeme,
        line: u32,
    ) -> RecursiveResult<ExprId> {
        let text = self.ast.expr_text(text)?;
        let id = self.rpush_expr(Expr::String(text), line, 0, NameBinding::default())?;
        let slot = self.raccount(input, |r, cx| r.push_string::<RK_ONLY>(id, cx))?;
        let Expr::String(text) = &mut self.ast.exprs[id].0 else {
            unreachable!("string expression")
        };
        text.set_string_slot(slot);
        Ok(id)
    }

    fn rpush_expr(
        &mut self,
        expr: Expr,
        line: u32,
        scalar_cost: u8,
        binding: NameBinding,
    ) -> RecursiveResult<ExprId> {
        let id = self.ast.exprs.len();
        self.ast.try_push_expr((
            expr,
            SourceSpan {
                start: line,
                end: self.previous_line,
                discharge: self.previous_line,
                scalar_cost,
                operand: 0,
                binding,
            },
        ))?;
        Ok(id)
    }

    fn rprefix(&mut self, input: &[u8]) -> RecursiveResult<ExprId> {
        let line = self.line();
        let mut id = match self.kind() {
            Kind::Name => self.rresolved_name(input, line)?,
            Kind::LParen => {
                self.bump(input)?;
                let inner = self.rexpr(input, 0)?;
                self.rexpect(input, Kind::RParen)?;
                self.expression_with::<false>(input, self.ast.parenthesized(inner), line)?
            }
            _ => return Err(abandon()),
        };
        loop {
            match self.kind() {
                Kind::Dot => {
                    self.raccount(input, |r, cx| r.any(id, cx))?;
                    self.bump(input)?;
                    let name = self.rname(input)?;
                    let key = self.rstring(input, name, line)?;
                    id = self.expression_with::<false>(input, Expr::Index(id, key), line)?;
                }
                Kind::LBracket => {
                    self.raccount(input, |r, cx| r.any(id, cx))?;
                    self.bump(input)?;
                    let key = self.rexpr(input, 0)?;
                    self.raccount(input, |r, cx| r.val(key, cx))?;
                    self.rexpect(input, Kind::RBracket)?;
                    id = self.expression_with::<false>(input, Expr::Index(id, key), line)?;
                }
                Kind::Colon => {
                    self.bump(input)?;
                    let (mut name, symbol) = self.rsymbol(input)?;
                    let slot = self.raccount(input, |r, cx| r.method(id, symbol, cx))?;
                    name.set_string_slot(slot);
                    let call_line = self.current().end_line;
                    let args = self.rargs(input)?;
                    let name = self.ast.add_name(name)?;
                    let expr = self.ast.method(id, name, args, call_line)?;
                    id = self.expression_with::<false>(input, expr, line)?;
                }
                Kind::LParen | Kind::LBrace | Kind::String => {
                    self.raccount(input, |r, cx| r.next(id, cx))?;
                    let call_line = self.current().end_line;
                    let args = self.rargs(input)?;
                    id = self.expression_with::<false>(
                        input,
                        Expr::Call(id, args, call_line),
                        line,
                    )?;
                }
                _ => return Ok(id),
            }
        }
    }

    fn rargs(&mut self, input: &[u8]) -> RecursiveResult<Span> {
        match self.kind() {
            Kind::LParen => {
                if self.line() != self.previous_line {
                    return Err(abandon());
                }
                self.bump(input)?;
                if self.kind() == Kind::RParen {
                    self.bump(input)?;
                    return Ok(Span::default());
                }
                let values = self.rlist(input)?;
                self.raccount(input, |r, cx| r.arguments(cx.ast.ids(values)))?;
                self.rexpect(input, Kind::RParen)?;
                let last = *self.ast.ids(values).last().expect("nonempty argument list");
                self.ast.exprs[last].1.discharge = self.previous_line;
                Ok(values)
            }
            Kind::LBrace => {
                let table = self.rtable(input)?;
                self.one(table).map_err(Into::into)
            }
            Kind::String => {
                let line = self.line();
                let text = self.bump_text(input)?;
                let id = self.rstring(input, text, line)?;
                self.one(id).map_err(Into::into)
            }
            _ => Err(abandon()),
        }
    }

    fn discharge_last_field(&mut self, mark: usize, line: u32) {
        let Some(field) = self.scratch.fields[mark..].last_mut() else {
            return;
        };
        if field.is_packed_list() {
            field.set_list_line(line);
        } else if !field.is_record() {
            let (_, value) = field.parts(&self.ast);
            self.ast.exprs[value].1.discharge = line;
        }
    }

    fn rtable(&mut self, input: &[u8]) -> RecursiveResult<ExprId> {
        if input.len() > crate::parser::SOURCE_REUSE_LIMIT
            && self.native_events.is_none()
            && !crate::memory::compilation::active()
        {
            return self.rwide_table(input);
        }
        self.rtable_impl::<false>(input)
    }

    #[cold]
    #[inline(never)]
    fn rwide_table(&mut self, input: &[u8]) -> RecursiveResult<ExprId> {
        self.rtable_impl::<true>(input)
    }

    #[inline(always)]
    fn rtable_impl<const WIDE: bool>(&mut self, input: &[u8]) -> RecursiveResult<ExprId> {
        self.raccount(input, |r, _| r.begin_table())?;
        let previous = self.previous_line;
        let line = self.rexpect(input, Kind::LBrace)?.line;
        let mark = self.scratch.fields.len();
        let value_mark = WIDE.then(|| self.resources.value_mark());
        let compact_fields = WIDE && input.len() > COMPACT_CONSTRUCTOR_SOURCE;
        loop {
            let field_count = self.scratch.fields.len() - mark;
            if self.kind() != Kind::RBrace {
                if compact_fields && field_count >= WIDE_CONSTRUCTOR_FIELDS {
                    self.discharge_packed_field(input, false)?;
                }
                self.raccount(input, |r, cx| r.prepare_field_for_source::<WIDE>(cx))?;
                // Accounting has consumed the preceding list field. Keep the
                // surrounding expression's values while reusing the fields' slots.
                if let Some(mark) = value_mark {
                    self.resources.reuse_fields(mark, self.ast.exprs.len())?;
                }
            }
            let first = self.ast.exprs.len();
            let operands = self.resources.saved_operands();
            let direct_key = if self.kind() == Kind::Name && self.lookahead.is_none() {
                self.rrecord_name::<WIDE>(input)?
            } else {
                None
            };
            if direct_key.is_none() && self.kind() == Kind::Name && self.lookahead.is_none() {
                self.lookahead = Some(self.rtoken(input)?);
            }
            if direct_key.is_none() && self.kind() == Kind::RBrace {
                let end_line = self.current().end_line;
                self.discharge_last_field(mark, end_line);
                self.bump(input)?;
                if compact_fields && field_count >= WIDE_CONSTRUCTOR_FIELDS {
                    self.discharge_packed_field(input, true)?;
                }
                break;
            }
            let key = if direct_key.is_some() {
                direct_key
            } else if self.kind() == Kind::Name
                && self
                    .lookahead
                    .as_ref()
                    .is_some_and(|t| t.kind == Kind::Assign)
            {
                let line = self.line();
                let text = self.bump_text(input)?;
                let key = self.rstring(input, text, line)?;
                self.rexpect(input, Kind::Assign)?;
                self.raccount(input, |r, cx| r.record_key(key, cx))?;
                Some(key)
            } else if self.kind() == Kind::LBracket {
                self.bump(input)?;
                let key = self.rexpr(input, 0)?;
                self.raccount(input, |r, cx| r.val(key, cx))?;
                self.rexpect(input, Kind::RBracket)?;
                self.rexpect(input, Kind::Assign)?;
                self.raccount(input, |r, cx| r.record_key(key, cx))?;
                Some(key)
            } else {
                None
            };
            let compact_field = compact_fields && field_count + 1 >= WIDE_CONSTRUCTOR_FIELDS;
            let compact_record = compact_field
                && key == Some(first)
                && self.resources.can_compact_number_record(operands);
            let field =
                if compact_record && let Some(field) = self.direct_number_record(input, first)? {
                    field
                } else if compact_field
                    && key.is_none()
                    && self.resources.wide_pool_is_full()
                    && let Some(field) = self.direct_list_literal(input)?
                {
                    field
                } else {
                    let value = self.rexpr(input, 0)?;
                    if WIDE {
                        self.raccount(input, |r, cx| r.wide_field(key, value, cx))?;
                    } else {
                        self.raccount(input, |r, cx| r.field(key, value, cx))?;
                    }
                    if compact_record
                        && value == first + 1
                        && let Some(field) = self.compact_number_record(first)?
                    {
                        field
                    } else {
                        TableField::try_new(key, value, &mut self.ast)?
                    }
                };
            self.scratch.fields.try_push(field)?;
            if matches!(self.kind(), Kind::Comma | Kind::Semi) {
                let separator = self.bump(input)?;
                self.discharge_last_field(mark, separator.end_line);
            } else {
                let end_line = self.current().end_line;
                self.discharge_last_field(mark, end_line);
                self.rexpect(input, Kind::RBrace)?;
                if compact_field {
                    self.discharge_packed_field(input, true)?;
                }
                break;
            }
        }
        let fields = publish_syntax(&mut self.ast.fields, &mut self.scratch.fields, mark)?;
        if WIDE && self.function_line == 0 && fields.len() >= WIDE_CONSTRUCTOR_FIELDS {
            let records = self
                .ast
                .fields(fields)
                .iter()
                .filter(|field| field.is_record())
                .count();
            // Each record needs a store. Array stores batch up to 50 entries.
            self.ast.entry_code_adjustment +=
                (records + (fields.len() - records).div_ceil(50)) as isize;
        }
        let id = self.expression_with::<false>(input, Expr::Table(fields, previous), line)?;
        if let Some(mark) = value_mark {
            self.resources.keep_constructor(mark, id)?;
        }
        Ok(id)
    }

    #[inline]
    fn discharge_packed_field(&mut self, input: &[u8], last: bool) -> RecursiveResult<()> {
        if let Some((_, literal)) = self
            .scratch
            .fields
            .last()
            .and_then(|field| field.list_literal())
        {
            self.raccount(input, |resources, cx| {
                resources.discharge_packed_field(literal, last, cx)
            })?;
        }
        Ok(())
    }

    #[inline]
    fn direct_list_literal(&mut self, input: &[u8]) -> RecursiveResult<Option<TableField>> {
        // A trailing separator can move the discharge line to the closing brace.
        if input.len() >= (TableField::LIST_LINE - 4) as usize {
            return Ok(None);
        }
        let current = self.current();
        let field = match current.kind {
            Kind::Number => TableField::pack_list_number(current.number, current.end_line),
            Kind::String => TableField::pack_list_string(&current.text, current.end_line),
            _ => None,
        };
        let Some(field) = field else {
            return Ok(None);
        };
        if self.lookahead.is_some() || !self.at_literal_field_end(input) {
            return Ok(None);
        }
        self.renter()?;
        self.bump(input)?;
        self.depth -= 1;
        self.resources.packed_field();
        if self.function_line == 0 {
            self.ast.entry_code_adjustment += 1;
        }
        Ok(Some(field))
    }

    #[inline]
    fn at_literal_field_end(&self, input: &[u8]) -> bool {
        matches!(
            input[self.scanner.position()..]
                .iter()
                .copied()
                .find(|byte| !matches!(byte, b' ' | b'\t')),
            Some(b',' | b';' | b'}')
        )
    }

    #[inline]
    fn direct_number_record(
        &mut self,
        input: &[u8],
        first: ExprId,
    ) -> RecursiveResult<Option<TableField>> {
        let current = self.current();
        if current.kind != Kind::Number || self.lookahead.is_some() {
            return Ok(None);
        }
        let [
            (
                Expr::String(ExprText::Source {
                    start,
                    end,
                    string_id: 0,
                }),
                name,
            ),
        ] = &self.ast.exprs[first..]
        else {
            return Ok(None);
        };
        if name.discharge != current.end_line || !self.at_literal_field_end(input) {
            return Ok(None);
        }
        let number = current.number;
        let Some(record) = NumberRecord::try_new(*start, *end, name.discharge, number) else {
            return Ok(None);
        };
        self.renter()?;
        self.bump(input)?;
        self.depth -= 1;
        if let Err(error) = self.resources.finish_wide_number_record(number) {
            return Err(error.into());
        }
        self.publish_number_record(first, 1, record).map(Some)
    }

    #[inline]
    fn compact_number_record(&mut self, first: ExprId) -> RecursiveResult<Option<TableField>> {
        let [
            (
                Expr::String(ExprText::Source {
                    start,
                    end,
                    string_id: 0,
                }),
                name,
            ),
            (Expr::Number(number), value),
        ] = &self.ast.exprs[first..]
        else {
            return Ok(None);
        };
        if name.discharge != value.discharge {
            return Ok(None);
        }
        let Some(record) = NumberRecord::try_new(*start, *end, name.discharge, *number) else {
            return Ok(None);
        };
        self.publish_number_record(first, 2, record).map(Some)
    }

    fn publish_number_record(
        &mut self,
        first: ExprId,
        count: usize,
        record: NumberRecord,
    ) -> RecursiveResult<TableField> {
        self.resources.discard_record_values(first, count);
        let field = TableField::try_number(record, &mut self.ast)?;
        self.ast.exprs.truncate(first);
        Ok(field)
    }

    #[inline]
    fn rrecord_name<const WIDE: bool>(&mut self, input: &[u8]) -> RecursiveResult<Option<ExprId>> {
        if !WIDE && !self.scanner.closed_history_idle() {
            return Ok(None);
        }
        let mut position = self.scanner.position();
        while matches!(input.get(position), Some(b' ' | b'\t')) {
            position += 1;
        }
        if input.get(position) != Some(&b'=') || input.get(position + 1) == Some(&b'=') {
            return Ok(None);
        }
        // An assignment with only horizontal padding has the same line as
        // the name. The lexer has no active replay/recording for this source.
        let current = self.token.as_mut().expect("current name");
        let line = current.line;
        let end_line = current.end_line;
        let text = std::mem::take(&mut current.text);
        self.previous_line = end_line;
        let key = self.rstring_with::<WIDE>(input, text, line)?;
        self.scanner.skip_closed_bytes(position + 1, end_line);
        let current = self.token.as_mut().expect("current name");
        Self::rscan(&mut self.scanner, &mut self.bindings, input, current)?;
        self.raccount(input, |r, cx| r.record_key(key, cx))?;
        Ok(Some(key))
    }

    fn repeated_leaf(
        &mut self,
        input: &[u8],
        line: u32,
        start: usize,
        old: ParsedLeaf,
    ) -> RecursiveResult<Option<ExprId>> {
        if self.depth > old.depth {
            return Ok(None);
        }
        let old_line = self.ast.exprs[old.id].1.start;
        let [old_start, old_end] = old.offsets.map(|offset| offset as usize);
        let end = start + old_end - old_start;
        if input.get(start..end) != Some(&input[old_start..old_end])
            || input
                .get(end)
                .is_some_and(|&byte| byte == b'_' || crate::locale::is_alnum(byte))
        {
            return Ok(None);
        }
        let Expr::Function(metadata) = self.ast.exprs[old.id].0 else {
            unreachable!("parsed leaf function");
        };
        let FunctionMetadata {
            params,
            vararg,
            body,
            end_line,
            ..
        } = self.ast.functions[metadata];
        let Some(new_end) = line.checked_add(end_line - old_line) else {
            return Ok(None);
        };
        // The first parse checked this body at an equal or greater nesting
        // depth. Every name binds within the leaf.
        self.scanner.skip_closed_bytes(end, new_end);
        self.bump(input)?;
        self.previous_line = new_end;
        let metadata = self
            .ast
            .add_function(old.stack, old.zero_sign, old.offsets, old_line)?;
        let expr = self
            .ast
            .function_expr(params, vararg, body, new_end, metadata);
        self.expression_with::<false>(input, expr, line)
            .map(Some)
            .map_err(Into::into)
    }

    /// Parse a parameter list and body after `function`.
    fn rfunction(&mut self, input: &[u8], line: u32, method: bool) -> RecursiveResult<ExprId> {
        let source_start = self.scanner.position();
        let source_candidate = input.len() >= MIN_TEMPLATE_SOURCE
            && !method
            && self.lookahead.is_none()
            && self.kind() == Kind::LParen
            && self.line() == line;
        let slot = source_candidate
            .then(|| leaf_slot(input, source_start))
            .flatten();
        if let Some(slot) = slot
            && let Some(&Some(old)) = self.parsed_leaves.get(slot)
            && let Some(id) = self.repeated_leaf(input, line, source_start, old)?
        {
            return Ok(id);
        }
        if source_candidate
            && self.keep
            && let Some(id) = self.repeated_numeric_leaf(input, line, source_start)?
        {
            return Ok(id);
        }
        let first_expr = self.ast.exprs.len();
        let children = self.ast.functions.len();
        let saved_operands = self.resources.saved_operands();
        self.rexpect(input, Kind::LParen)?;
        let mark = self.scratch.names.len();
        if method {
            self.scratch
                .names
                .try_push(Lexeme::Owned(Text::new(b"self")?))?;
        }
        let mut allow_end = true;
        let vararg = loop {
            if self.kind() == Kind::Dots {
                self.bump(input)?;
                break true;
            }
            if self.kind() == Kind::RParen && allow_end {
                break false;
            }
            if self.kind() != Kind::Name {
                return Err(abandon());
            }
            let name = self.bump_text(input)?;
            self.scratch.names.try_push(name)?;
            Self::rlocals(self.scratch.names.len() - mark)?;
            if self.kind() != Kind::Comma {
                break false;
            }
            self.bump(input)?;
            allow_end = false;
        };
        let count = self.scratch.names.len() - mark + usize::from(vararg);
        Self::rlocals(count)?;
        self.rexpect(input, Kind::RParen)?;
        let params = self.publish_names(mark)?;
        self.bindings
            .enter_compact(input, line, self.ast.names(params), vararg)?;
        let parent = (self.loops, self.vararg, self.locals, self.function_line);
        self.enter_child_function(line);
        self.loops = 0;
        self.vararg = vararg;
        self.locals = count as u16;
        self.resources.enter(self.locals)?;
        let body = self.rblock(input)?;
        let source_end = self.scanner.position();
        let leaf = source_candidate
            && self.lookahead.is_none()
            && self.ast.functions.len() == children
            && !self.bindings.has_captures();
        let end_line = self.rexpect(input, Kind::End)?.end_line;
        let template_source = if leaf
            && source_end - source_start <= MAX_TEMPLATE_BODY as usize
            && let Ok(end) = u32::try_from(source_end)
        {
            [source_start as u32, end]
        } else {
            [0; 2]
        };
        (self.loops, self.vararg, self.locals) = (parent.0, parent.1, parent.2);
        self.leave_child_function(parent.3);
        self.bindings.leave();
        let (sign, stack) = self.resources.leave();
        let id = self.ast.exprs.len();
        let parsed = ParsedLeaf {
            id,
            offsets: template_source,
            depth: self.depth,
            stack,
            zero_sign: sign,
        };
        if template_source[0] != template_source[1]
            && let Some(slot) = slot
            && self.ast.exprs[first_expr..].iter().all(|(expr, span)| {
                !matches!(expr, Expr::Name(_)) || span.binding.local_index().is_some()
            })
        {
            if self.parsed_leaves.is_empty() {
                self.parsed_leaves.try_resize_copy(LEAF_SLOTS, None)?;
            }
            self.parsed_leaves[slot] = Some(parsed);
        }
        let metadata = self.ast.add_function(stack, sign, template_source, 0)?;
        let expr = self
            .ast
            .function_expr(params, vararg, body, end_line, metadata);
        let id = self.expression_with::<false>(input, expr, line)?;
        // A cloned body does not populate the parser's deferred operand map.
        if self.keep
            && template_source[0] != template_source[1]
            && self.resources.saved_operands() == saved_operands
        {
            self.remember_numeric_leaf(input, first_expr, parsed);
        }
        Ok(id)
    }
}

#[cfg(test)]
#[test]
#[allow(unsafe_code)]
fn complete_scoped_syntax_releases_every_borrow_before_spare_reuse() {
    let mut spare = super::Spare::default();
    let mut parser = Parser::try_new_in(&mut spare, 0).unwrap();
    // SAFETY: keep_ast clears and detaches borrowed arenas before the
    // callback returns; only independent empty storage is kept.
    unsafe {
        parser.with_small_complete_scratch(|parser| {
            let ast = parser
                .resume(b"local x=...; return x", true)
                .unwrap()
                .unwrap();
            assert!(ast.exprs.capacity() > 0);
            assert_eq!(ast.exprs.allocated_capacity(), 0);
            spare.keep_ast(ast);
            assert_eq!(
                spare.ast.exprs.capacity(),
                spare.ast.exprs.allocated_capacity()
            );
            assert_eq!(
                spare.ast.stmts.capacity(),
                spare.ast.stmts.allocated_capacity()
            );
            assert_eq!(spare.ast.ids.capacity(), spare.ast.ids.allocated_capacity());
            assert_eq!(
                spare.ast.names.capacity(),
                spare.ast.names.allocated_capacity()
            );
        });
    }
    parser.recycle(&mut spare);
    let mut again = Parser::try_new_in(&mut spare, 0).unwrap();
    assert!(
        again
            .resume(b"local y=1; return y", true)
            .unwrap()
            .is_some()
    );
}
