//! Flat grammar continuations for fixed and reader-supplied source.
use super::bindings::{Bindings, Reference};
use super::resources::{Context, Resources};
use super::*;
use crate::lexer::Scanner;
use crate::memory::fallible::{self, SliceExt, VecExt};

mod recursive;

const MAX_TEMPLATE_BODY: u32 = 256;

#[derive(Clone, Copy, Debug, Default)]
struct TemplateCandidate {
    start: u32,
    children: u32,
}

/// Grammar continuations. List-building tasks hold a mark into one of the
/// parser's scratch stacks; finished lists are published to the AST pools.
#[derive(Clone, Copy, Debug)]
enum Task {
    RootEnd,
    Expect(Kind),
    Block,
    BlockKeepLocals,
    BlockNext(usize),
    BlockAfter(usize, bool),
    BlockEnd(usize),
    RestoreLocals(u16),
    Statement,
    Local(u32),
    LocalName(u32, usize),
    LocalNames(u32, usize),
    LocalEnd(u32, usize),
    LocalFunctionName(u32),
    LocalFunctionBody(u32, usize),
    LocalFunctionEnd(u32, usize),
    FunctionName(u32),
    FunctionTarget(u32, ExprId),
    FunctionField(u32, ExprId, bool),
    FunctionAssign(u32, ExprId),
    Return(u32),
    ReturnEnd(u32),
    Break(u32),
    DoEnd(u32),
    WhileCond(u32),
    WhileEnd(u32, ExprId),
    RepeatBody(u32),
    RepeatEnd(u32, Block),
    IfCond(u32, usize),
    IfArm(u32, usize, ExprId),
    IfElse(u32, usize),
    ForName(u32),
    ForChoice(u32, usize),
    ForStart(u32, usize),
    ForLimit(u32, usize, ExprId),
    ForStep(u32, usize, ExprId, ExprId),
    ForEnd(u32, usize, ExprId, ExprId, Option<ExprId>, u32),
    ForNames(u32, usize),
    ForMoreName(u32, usize),
    ForBegin(u32, usize),
    ForValues(u32, usize, u32),
    ForInEnd(u32, Span, Span, [u32; 2]),
    ExpressionStatement(u32),
    AssignTargets(u32, usize),
    AssignTarget(u32, usize),
    AssignEnd(u32, usize),
    List,
    ListAfter(usize),
    Function(u32, bool),
    Params(u32, usize, bool, TemplateCandidate),
    ParamAfter(u32, usize, TemplateCandidate),
    ParamsEnd(u32, usize, bool, TemplateCandidate),
    FunctionEnd(u32, Span, bool, u16, bool, u16, u32, TemplateCandidate),
    FunctionAfterEnd(u32, Span, bool, u16, bool, u16, u32, u32, [u32; 2]),
    Expr(u8),
    ExprLoop(u8, u32),
    Unary(Kind, u32),
    Binary(u8, u32, ExprId, Kind, u32),
    Prefix,
    ResolveName(ExprId, u32),
    Paren(u32),
    ParenEnd(u32),
    Suffix(u32, ExprId),
    Field(u32, ExprId),
    FieldName(u32, ExprId, usize, Option<bool>),
    Index(u32, ExprId),
    IndexEnd(u32, ExprId, ExprId),
    FunctionFieldEnd(u32, ExprId, ExprId, bool),
    ResourceNext(ExprId),
    ResourceInfix(ExprId, Kind),
    ResourceKey(ExprId),
    MethodName(u32, ExprId),
    MethodArgs(u32, ExprId, usize),
    MethodEnd(u32, ExprId, usize, u32),
    CallEnd(u32, ExprId, u32),
    Args,
    ArgsParen(u32),
    ArgsEnd(u32),
    ArgsTable,
    Table,
    TableNext([u32; 2], usize),
    TableAssign([u32; 2], usize, ExprId),
    TableKey([u32; 2], usize),
    TableValue([u32; 2], usize, Option<ExprId>),
    TableSeparator([u32; 2], usize),
    TableEnd([u32; 2], usize),
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Task>() <= 48);

/// Parser storage kept between compilations by one owner.
#[derive(Debug, Default)]
pub(crate) struct Spare {
    tasks: Vec<Task>,
    scratch: Scratch,
    bindings: Option<Bindings>,
    resources: Resources,
    parsed_leaves: crate::memory::AstBuffer<Option<recursive::ParsedLeaf>>,
    numeric_leaves: Vec<recursive::NumericLeaf>,
    closed_tokens: crate::lexer::ClosedTokens,
    ast: Ast,
}
impl Spare {
    /// Keep a finished syntax tree's storage for the next parse.
    pub(crate) fn keep_ast(&mut self, mut ast: Ast) {
        ast.clear();
        ast.detach_scoped_syntax();
        self.ast = ast;
    }
}

/// Open lists, innermost last. Each kind is a LIFO stack because grammar
/// lists of one kind finish before an enclosing list of that kind continues.
#[derive(Debug, Default)]
struct Scratch {
    ids: crate::memory::AstBuffer<usize>,
    names: crate::memory::AstBuffer<Lexeme>,
    fields: crate::memory::AstBuffer<TableField>,
    arms: crate::memory::AstBuffer<(ExprId, Block)>,
}
impl Scratch {
    fn heap_bytes(&self) -> usize {
        self.ids.allocated_capacity() * size_of::<usize>()
            + self.names.allocated_capacity() * size_of::<Lexeme>()
            + self.names.iter().map(|n| n.heap_bytes()).sum::<usize>()
            + self.fields.allocated_capacity() * size_of::<TableField>()
            + self.arms.allocated_capacity() * size_of::<(ExprId, Block)>()
    }
}

/// A parser that suspends at a lexical input request. AST edges and grammar
/// continuations are indices/flat vectors, with no recursive parser invocation.
#[derive(Debug)]
pub(crate) struct Parser {
    scanner: Scanner,
    token: Option<Token>,
    lookahead: Option<Token>,
    /// The recursive parser scans here, then swaps with the current token, so
    /// this holds the token most recently consumed.
    previous_line: u32,
    depth: u16,
    base_depth: u16,
    loops: u16,
    vararg: bool,
    locals: u16,
    function_line: u32,
    bindings: Bindings,
    parsed_leaves: crate::memory::AstBuffer<Option<recursive::ParsedLeaf>>,
    numeric_leaves: Vec<recursive::NumericLeaf>,
    resources: Resources,
    tasks: Vec<Task>,
    ast: Ast,
    scratch: Scratch,
    expr: ExprId,
    stmt: StmtId,
    list: Span,
    body: Block,
    finished: bool,
    native_events: Option<Vec<NativeRootEvent>>,
    /// Keep finished storage for `recycle` instead of releasing it.
    keep: bool,
    presized: bool,
    /// Set by the first `resume`; later calls continue the same parse.
    started: bool,
}

impl Parser {
    pub(crate) fn try_new() -> Result<Self, Error> {
        Ok(Self {
            scanner: Scanner::default(),
            token: None,
            lookahead: None,
            previous_line: 1,
            depth: 0,
            base_depth: 0,
            loops: 0,
            vararg: true,
            locals: 0,
            function_line: 0,
            bindings: Bindings::try_new()?,
            resources: Resources::default(),
            tasks: fallible::vec([Task::RootEnd, Task::Block])?,
            ast: Ast::default(),
            scratch: Scratch::default(),
            expr: 0,
            stmt: 0,
            list: Span::default(),
            body: Span::default(),
            finished: false,
            native_events: None,
            keep: false,
            presized: false,
            started: false,
            parsed_leaves: crate::memory::AstBuffer::default(),
            numeric_leaves: Vec::new(),
        })
    }
    /// A parser for complete source reusing `spare` storage.
    pub(crate) fn try_new_in(spare: &mut Spare, native_depth: usize) -> Result<Self, Error> {
        let mut ast = std::mem::take(&mut spare.ast);
        let mut tasks = std::mem::take(&mut spare.tasks);
        // Complete-source descent and statement visiting do not need the
        // resumable grammar stack. Keep an existing buffer if available.
        tasks.clear();
        let bindings = match spare.bindings.take() {
            Some(mut bindings) => {
                bindings.reset()?;
                bindings
            }
            None => Bindings::try_new()?,
        };
        let mut parsed_leaves = std::mem::take(&mut spare.parsed_leaves);
        parsed_leaves.clear();
        let mut numeric_leaves = std::mem::take(&mut spare.numeric_leaves);
        numeric_leaves.clear();
        let mut resources = std::mem::take(&mut spare.resources);
        resources.clear();
        resources.reuse_operands(&mut ast);
        let mut scratch = std::mem::take(&mut spare.scratch);
        scratch.ids.clear();
        scratch.names.clear();
        scratch.fields.clear();
        scratch.arms.clear();
        Ok(Self {
            scanner: Scanner::with_closed_tokens(std::mem::take(&mut spare.closed_tokens)),
            token: None,
            lookahead: None,
            previous_line: 1,
            depth: 0,
            base_depth: native_depth as u16,
            loops: 0,
            vararg: true,
            locals: 0,
            function_line: 0,
            bindings,
            resources,
            tasks,
            ast,
            scratch,
            expr: 0,
            stmt: 0,
            list: Span::default(),
            body: Span::default(),
            finished: false,
            native_events: None,
            keep: true,
            presized: false,
            started: false,
            parsed_leaves,
            numeric_leaves,
        })
    }
    /// Whether this parser was built from reusable storage.
    pub(crate) fn reusable(&self) -> bool {
        self.keep
    }

    pub(crate) fn initializer_numbers(&self, first: f64) -> Option<impl Iterator<Item = f64> + '_> {
        self.resources.initializer_numbers(first)
    }
    /// Return storage to `spare` for the next `try_new_in`. A parser that
    /// failed still holds its partial syntax tree, whose storage is kept too.
    pub(crate) fn recycle(self, spare: &mut Spare) {
        if !self.keep {
            return;
        }
        if !self.finished {
            spare.keep_ast(self.ast);
        }
        spare.tasks = self.tasks;
        spare.scratch = self.scratch;
        spare.bindings = Some(self.bindings);
        spare.resources = self.resources;
        spare.parsed_leaves = self.parsed_leaves;
        spare.numeric_leaves = self.numeric_leaves;
        spare.closed_tokens = self.scanner.into_closed_tokens();
    }
}

fn precedence(kind: Kind) -> Option<(u8, u8)> {
    Some(match kind {
        Kind::Or => (1, 1),
        Kind::And => (2, 2),
        Kind::Eq | Kind::Ne | Kind::Lt | Kind::Le | Kind::Gt | Kind::Ge => (3, 3),
        Kind::Concat => (5, 4),
        Kind::Plus | Kind::Minus => (6, 6),
        Kind::Star | Kind::Slash | Kind::Percent => (7, 7),
        Kind::Caret => (10, 9),
        _ => return None,
    })
}

// Retain storage for ordinary batches without holding on to large reads.
const MAX_SPARE_ROOT_EVENTS: usize = (64 * 1024) / size_of::<NativeRootEvent>();

impl Parser {
    pub(crate) fn enable_native_roots(&mut self) -> Result<(), Error> {
        self.native_events = Some(fallible::vec([NativeRootEvent::Open])?);
        Ok(())
    }
    pub(crate) fn disable_native_roots(&mut self) {
        debug_assert!(!self.started);
        self.native_events = None;
    }
    pub(crate) fn native_roots_enabled(&self) -> bool {
        self.native_events.is_some()
    }
    pub(crate) fn take_native_events(&mut self) -> Vec<NativeRootEvent> {
        self.native_events
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }
    pub(crate) fn recycle_native_events(&mut self, events: Vec<NativeRootEvent>) {
        debug_assert!(events.is_empty());
        if events.capacity() <= MAX_SPARE_ROOT_EVENTS {
            self.native_events = Some(events);
        }
    }
    pub(crate) fn with_native_depth(depth: usize) -> Result<Self, Error> {
        Ok(Self {
            base_depth: depth as u16,
            ..Self::try_new()?
        })
    }
    pub(crate) fn nesting(&self) -> usize {
        usize::from(self.depth)
    }
    pub(crate) fn shift_native_depth(&mut self, change: u16) {
        self.base_depth = self.base_depth.wrapping_add(change);
    }
    pub(crate) fn arena_bytes(&self) -> usize {
        self.tasks.capacity() * std::mem::size_of::<Task>()
            + self.ast.exprs.allocated_capacity() * std::mem::size_of::<(Expr, SourceSpan)>()
            + self.ast.stmts.allocated_capacity() * std::mem::size_of::<(Stmt, u32)>()
            + self.ast.list_bytes()
            + self.scratch.heap_bytes()
            + self.scanner.heap_bytes()
            + native_root_bytes(&self.native_events)
            + self.bindings.heap_bytes()
            + self.resources.heap_bytes()
            + self.parsed_leaves.allocated_capacity() * size_of::<Option<recursive::ParsedLeaf>>()
            + self.numeric_leaves.capacity() * size_of::<recursive::NumericLeaf>()
            + self.ast.functions.allocated_capacity() * size_of::<FunctionMetadata>()
            + self.ast.constant_operands.allocated_capacity()
                * size_of::<(ExprId, ConstantOperand)>()
    }
    pub(crate) fn heap_bytes(&self) -> usize {
        let mut bytes = self.arena_bytes()
            + self
                .ast
                .owned_expr_text
                .iter()
                .map(Text::heap_bytes)
                .sum::<usize>();
        bytes += self.token.as_ref().map_or(0, |t| t.text.heap_bytes())
            + self.lookahead.as_ref().map_or(0, |t| t.text.heap_bytes());
        for (stmt, _) in &self.ast.stmts {
            bytes += match stmt {
                Stmt::LocalFunction(n, _) => n.heap_bytes(),
                _ => 0,
            };
        }
        bytes
    }
    #[cold]
    #[inline(never)]
    fn presize_reader_suffix(&mut self, len: usize) -> Result<(), Error> {
        // The retained syntax and tasks cover the consumed reader chunks.
        // Only the unread suffix can introduce more of either arena.
        let remaining = len.saturating_sub(self.scanner.position());
        if remaining != 0 {
            self.presize(remaining, false)?;
        }
        if remaining >= 512 {
            fallible::reserve_exact(&mut self.tasks, 64)?;
        }
        Ok(())
    }
    /// Reserve node storage before parsing a complete source.
    fn presize(&mut self, source: usize, recycle_values: bool) -> Result<(), Error> {
        // Wide literal fields leave fewer expressions in the arena.
        let stride = if recycle_values && source > COMPACT_CONSTRUCTOR_SOURCE {
            32
        } else {
            8
        };
        let expressions = source / stride + 8;
        self.ast.exprs.try_reserve(expressions)?;
        // The complete parser reuses accounting slots between root statements
        // and wide table fields. Short inputs keep the original size estimate.
        self.resources
            .reserve_values(if recycle_values && source > 2048 {
                expressions.min(256)
            } else {
                expressions
            })?;
        // A wide constructor can account for most of a large chunk's bytes.
        // Its fields occupy a separate arena, so reserve statements and lists
        // at the usual rate only up to the source-reuse limit.
        let auxiliary_source = source.min(SOURCE_REUSE_LIMIT);
        self.ast.stmts.try_reserve(auxiliary_source / 32 + 4)?;
        self.ast.ids.try_reserve(auxiliary_source / 8 + 8)?;
        Ok(())
    }
    /// Publish a one-element identifier list directly; no list is being moved.
    fn one(&mut self, id: usize) -> Result<Span, Error> {
        let mark = self.scratch.ids.len();
        self.scratch.ids.try_push(id)?;
        publish_syntax(&mut self.ast.ids, &mut self.scratch.ids, mark)
    }
    fn publish_ids(&mut self, mark: usize) -> Result<Span, Error> {
        publish_syntax(&mut self.ast.ids, &mut self.scratch.ids, mark)
    }
    fn publish_names(&mut self, mark: usize) -> Result<Span, Error> {
        publish_syntax(&mut self.ast.names, &mut self.scratch.names, mark)
    }
    fn for_values(
        &mut self,
        start: ExprId,
        limit: ExprId,
        step: Option<ExprId>,
    ) -> Result<Span, Error> {
        let mark = self.scratch.ids.len();
        self.scratch
            .ids
            .try_reserve(2 + usize::from(step.is_some()))?;
        self.scratch.ids.push(start);
        self.scratch.ids.push(limit);
        if let Some(step) = step {
            self.scratch.ids.push(step);
        }
        self.publish_ids(mark)
    }
    /// The last field of an open constructor if it has an implicit index.
    fn last_list_field(&self, mark: usize) -> Option<ExprId> {
        let field = self.scratch.fields[mark..].last()?;
        if field.is_record() || field.is_packed_list() {
            return None;
        }
        Some(field.parts(&self.ast).1)
    }
    /// Declare published local names in order.
    fn declare_names(&mut self, input: &[u8], names: Span) -> Result<(), Error> {
        for name in self.ast.names(names) {
            self.bindings.declare(input, name)?;
        }
        Ok(())
    }
    fn current(&self) -> &Token {
        self.token
            .as_ref()
            .expect("grammar dispatch has a current token")
    }
    fn kind(&self) -> Kind {
        self.current().kind
    }
    fn line(&self) -> u32 {
        self.current().line
    }
    fn error(&self, text: &'static str) -> Error {
        let mut error = Error::new_static(ErrorKind::Syntax, self.scanner.line(), text);
        error.near = true;
        error
    }
    fn formatted_error(&self, arguments: std::fmt::Arguments<'_>) -> Error {
        let mut error = fallible::diagnostic(ErrorKind::Syntax, self.scanner.line(), arguments);
        error.near = error.kind() != ErrorKind::Memory;
        error
    }
    fn account<T>(
        &mut self,
        input: &[u8],
        action: impl FnOnce(&mut Resources, &Context<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.account_with::<true, T>(input, action)
    }
    fn account_with<const STREAMING: bool, T>(
        &mut self,
        input: &[u8],
        action: impl FnOnce(&mut Resources, &Context<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let cx = Context {
            ast: &self.ast,
            input,
            bindings: &self.bindings,
        };
        let before =
            (STREAMING && self.native_events.is_some()).then(|| self.resources.constant_count());
        let result = action(&mut self.resources, &cx);
        if let Some(before) = before
            && before != self.resources.constant_count()
            && let Some(events) = &mut self.native_events
        {
            self.resources
                .append_native_constants(before, &cx, events)?;
        }
        result.map_err(|error| {
            let mut error = error.at_line(self.scanner.line());
            error.near = STREAMING && error.kind() != ErrorKind::Memory;
            error
        })
    }
    fn enter(&mut self) -> Result<(), Error> {
        if self.base_depth.wrapping_add(self.depth).wrapping_add(1) > MAX_SYNTAX_DEPTH {
            return Err(Error::new_static(
                ErrorKind::Limit,
                self.scanner.line(),
                "chunk has too many syntax levels",
            ));
        }
        self.depth += 1;
        Ok(())
    }
    fn limit_error(&self, limit: impl std::fmt::Display, what: &str, line: u32) -> Error {
        if line == 0 {
            fallible::diagnostic(
                ErrorKind::Limit,
                self.scanner.line(),
                format_args!("main function has more than {limit} {what}"),
            )
        } else {
            fallible::diagnostic(
                ErrorKind::Limit,
                self.scanner.line(),
                format_args!("function at line {line} has more than {limit} {what}"),
            )
        }
    }
    fn check_local_count_at(&self, total: usize, line: u32) -> Result<(), Error> {
        if total > 200 {
            return Err(self.limit_error(200, "local variables", line));
        }
        Ok(())
    }
    fn check_local_count(&self, total: usize) -> Result<(), Error> {
        self.check_local_count_at(total, self.function_line)
    }
    fn take(&mut self) -> Token {
        let token = self
            .token
            .take()
            .expect("grammar consumes its current token");
        self.previous_line = token.end_line;
        self.token = self.lookahead.take();
        token
    }
    fn expect(&mut self, kind: Kind) -> Result<Token, Error> {
        if self.kind() != kind {
            let name = String::from_utf8(kind.try_label()?).expect("expected token is ASCII");
            return Err(self.formatted_error(format_args!("'{name}' expected")));
        }
        Ok(self.take())
    }
    fn close(&mut self, kind: Kind, opener: Kind, line: u32) -> Result<Token, Error> {
        if self.kind() != kind && self.scanner.line() != line {
            let kind = String::from_utf8(kind.try_label()?).expect("closing token");
            let opener = String::from_utf8(opener.try_label()?).expect("opening token");
            return Err(self.formatted_error(format_args!(
                "'{kind}' expected (to close '{opener}' at line {line})"
            )));
        }
        self.expect(kind)
    }
    fn end_block(&self) -> bool {
        matches!(
            self.kind(),
            Kind::Eof | Kind::End | Kind::Else | Kind::ElseIf | Kind::Until
        )
    }
    fn expression(&mut self, input: &[u8], expr: Expr, line: u32) -> Result<ExprId, Error> {
        self.expression_with::<true>(input, expr, line)
    }
    fn expression_with<const STREAMING: bool>(
        &mut self,
        input: &[u8],
        expr: Expr,
        line: u32,
    ) -> Result<ExprId, Error> {
        let id = self.ast.exprs.len();
        let scalar_cost = match &expr {
            Expr::Number(_) | Expr::Name(_) => 1,
            Expr::Paren(inner, ..) | Expr::Unary(_, inner, ..) => {
                let cost = self.ast.exprs[*inner].1.scalar_cost();
                if cost != 0 && cost < 32 { cost + 1 } else { 0 }
            }
            Expr::Binary(
                Kind::Plus | Kind::Minus | Kind::Star | Kind::Slash | Kind::Percent | Kind::Caret,
                left,
                right,
                _,
                ..,
            ) => {
                let a = self.ast.exprs[*left].1.scalar_cost();
                let b = self.ast.exprs[*right].1.scalar_cost();
                let cost = a + b + 1;
                if a != 0 && b != 0 && cost <= 32 {
                    cost
                } else {
                    0
                }
            }
            _ => 0,
        };
        self.ast.try_push_expr((
            expr,
            SourceSpan {
                start: line,
                end: self.previous_line,
                discharge: self.previous_line,
                scalar_cost,
                operand: 0,
                binding: NameBinding::default(),
            },
        ))?;
        if let Some(slot) =
            self.account_with::<STREAMING, _>(input, |r, cx| r.expression(id, cx))?
        {
            let Expr::String(spelling) = &mut self.ast.exprs[id].0 else {
                unreachable!("a string slot belongs to a string literal");
            };
            spelling.set_string_slot(slot);
        }
        if let Expr::Binary(op, left, right, ..) = self.ast.exprs[id].0
            && !matches!(op, Kind::And | Kind::Or)
            && let Some(number) = self.resources.numeric_result(id)
            && self.ast.literal_number(left).is_some()
            && self.ast.literal_number(right).is_some()
        {
            self.ast.record_folded_number(id, number)?;
        }
        if STREAMING {
            self.expr = id;
        }
        Ok(id)
    }
    fn statement(&mut self, stmt: Stmt, line: u32) -> Result<(), Error> {
        self.stmt = self.ast.stmts.len();
        self.ast.try_push_stmt((stmt, line))?;
        Ok(())
    }
    fn resolve_name(
        &mut self,
        input: &[u8],
        id: ExprId,
        reference: Reference,
    ) -> Result<(), Error> {
        self.ast.exprs[id].1.binding = reference.binding();
        if let Some(slot) = self.account(input, |r, cx| r.resolve(id, reference, cx))? {
            let Expr::Name(spelling) = &mut self.ast.exprs[id].0 else {
                unreachable!("a global slot belongs to a name expression");
            };
            spelling.set_string_slot(slot);
        }
        Ok(())
    }
    fn enter_child_function(&mut self, line: u32) {
        if self.function_line == 0 {
            self.ast.entry_code_adjustment += self.ast.node_count() as isize;
        }
        self.function_line = line;
    }

    fn leave_child_function(&mut self, parent_line: u32) {
        if parent_line == 0 {
            // The body and any descendants use their own emission buffers.
            self.ast.entry_code_adjustment -= self.ast.node_count() as isize;
        }
        self.function_line = parent_line;
    }

    fn start_function_body(
        &mut self,
        input: &[u8],
        line: u32,
        params: usize,
        vararg: bool,
        source: TemplateCandidate,
    ) -> Result<(), Error> {
        let count = self.scratch.names.len() - params + usize::from(vararg);
        self.check_local_count_at(count, line)?;
        self.expect(Kind::RParen)?;
        let params = self.publish_names(params)?;
        self.bindings
            .enter(input, line, self.ast.names(params), vararg)?;
        self.tasks.try_push(Task::FunctionEnd(
            line,
            params,
            vararg,
            self.loops,
            self.vararg,
            self.locals,
            self.function_line,
            source,
        ))?;
        self.enter_child_function(line);
        self.loops = 0;
        self.vararg = vararg;
        self.locals = count as u16;
        self.resources.enter(self.locals)?;
        self.tasks.try_push(Task::Block)?;
        Ok(())
    }
    // A suspended name occupies the same LIFO scratch stack as open name
    // lists. Nested lists publish only their own tail; the enclosing task
    // consumes its parked name when those lists have finished.
    fn park_task_name(&mut self, name: Lexeme) -> Result<usize, Error> {
        let index = self.scratch.names.len();
        self.scratch.names.try_push(name)?;
        Ok(index)
    }

    fn take_task_name(&mut self, index: usize) -> Lexeme {
        assert_eq!(
            index + 1,
            self.scratch.names.len(),
            "pending parser name order"
        );
        self.scratch.names.pop().unwrap()
    }

    fn for_body(
        &mut self,
        input: &[u8],
        line: u32,
        name: usize,
        start: ExprId,
        limit: ExprId,
        step: Option<ExprId>,
    ) -> Result<(), Error> {
        let do_line = self.expect(Kind::Do)?.end_line;
        self.loops += 1;
        self.locals += 4;
        self.resources.locals(self.locals);
        self.bindings.hidden(3)?;
        self.bindings.declare(input, &self.scratch.names[name])?;
        self.tasks
            .try_push(Task::ForEnd(line, name, start, limit, step, do_line))?;
        self.tasks.try_push(Task::Block)?;
        Ok(())
    }

    /// Try the complete grammar before a reader has published any parser state.
    /// A rejected attempt leaves the streaming parser at its initial position.
    pub(crate) fn try_complete_reader(&mut self, input: &[u8]) -> Result<Option<Ast>, Error> {
        debug_assert!(!self.started);
        let ast = self.try_recursive(input, true)?;
        self.started = ast.is_some();
        Ok(ast)
    }

    pub(crate) fn prepare_reader_input(&mut self, input: &[u8]) -> Result<bool, Error> {
        let Some(ast) = self.try_complete_reader(input)? else {
            return Ok(false);
        };
        self.ast = ast;
        Ok(true)
    }

    pub(crate) fn take_reader_input(&mut self) -> Ast {
        debug_assert!(self.finished);
        std::mem::take(&mut self.ast)
    }

    pub(crate) fn closed_code_workspace(
        &mut self,
        count: usize,
    ) -> Option<&mut [std::mem::MaybeUninit<u32>]> {
        use crate::memory::PackedCode;
        debug_assert!(self.finished && self.ast.exprs.is_empty());
        PackedCode::fits_ast_scratch(count, &self.ast.exprs)
            .then(|| PackedCode::ast_scratch_words(count, &mut self.ast.exprs))
    }

    pub(crate) fn discard_reader_input(&mut self) -> Result<(), Error> {
        self.started = false;
        self.finished = false;
        self.restart()
    }

    fn try_recursive(&mut self, input: &[u8], mut presize: bool) -> Result<Option<Ast>, Error> {
        if presize && input.len() <= 2048 {
            self.presized = true;
            self.presize(input.len(), true)?;
            presize = false;
        }
        match self.recursive(input, presize) {
            Ok(ast) => {
                self.finished = true;
                if !self.keep {
                    self.resources = Resources::default();
                }
                Ok(Some(ast))
            }
            Err(error) if error.kind() == ErrorKind::Memory => Err(error),
            Err(_) => {
                self.restart()?;
                self.resources.reserve_values(input.len() / 8 + 8)?;
                Ok(None)
            }
        }
    }

    /// Supply the entire retained prefix and whether the reader has reached EOF.
    /// `None` requests more source; `Some` contains the finished flat AST.
    pub(crate) fn resume(&mut self, input: &[u8], closed: bool) -> Result<Option<Ast>, Error> {
        let first = !self.started;
        self.started = true;
        let unbudgeted = !crate::memory::compilation::active();
        let recursive = first && closed && unbudgeted && self.native_events.is_none();
        let presize = closed && !self.presized && unbudgeted;
        if presize && !recursive {
            self.presized = true;
            if first {
                self.presize(input.len(), false)?;
                fallible::reserve(&mut self.tasks, 64)?;
            } else {
                self.presize_reader_suffix(input.len())?;
            }
        }
        // A failed complete parse restarts in the resumable grammar, which
        // reports the reference diagnostic.
        if recursive && let Some(ast) = self.try_recursive(input, presize)? {
            return Ok(Some(ast));
        }
        if self.tasks.is_empty() {
            debug_assert!(first && !self.finished);
            fallible::reserve(&mut self.tasks, if unbudgeted { 64 } else { 2 })?;
            self.tasks.extend([Task::RootEnd, Task::Block]);
        }
        self.resume_inner(input, closed).map_err(|mut error| {
            if !error.near {
                return error;
            }
            error.near = false;
            if self.kind() == Kind::Byte(0) {
                return error;
            }
            let build = || -> Result<Error, Error> {
                let kind = self.kind();
                let near = if matches!(kind, Kind::Name | Kind::String | Kind::Number) {
                    self.scanner.near_buffer(input)?
                } else {
                    kind.try_label()?
                };
                let mut bytes = error.message_bytes().try_to_vec()?;
                bytes.try_extend_from_slice(b" near '")?;
                bytes.try_extend_from_slice(
                    &near[..near.iter().position(|&b| b == 0).unwrap_or(near.len())],
                )?;
                bytes.try_push(b'\'')?;
                Ok(Error::try_from_bytes(error.kind(), error.line(), bytes))
            };
            build().unwrap_or_else(|error| error)
        })
    }
    fn scan(&mut self, input: &[u8], closed: bool) -> Result<Option<Token>, Error> {
        let mut token = self.scanner.next(input, closed)?;
        if let Some(token) = &token
            && let Some(events) = &mut self.native_events
        {
            let text = match token.kind {
                Kind::Name | Kind::String => Some(RootText::from_lexeme(&token.text)?),
                Kind::And
                | Kind::Break
                | Kind::Do
                | Kind::Else
                | Kind::ElseIf
                | Kind::End
                | Kind::False
                | Kind::For
                | Kind::Function
                | Kind::If
                | Kind::In
                | Kind::Local
                | Kind::Nil
                | Kind::Not
                | Kind::Or
                | Kind::Repeat
                | Kind::Return
                | Kind::Then
                | Kind::True
                | Kind::Until
                | Kind::While => Some(RootText::Static(
                    token.kind.static_label().expect("keyword label"),
                )),
                _ => None,
            };
            if let Some(text) = text {
                events.try_push(NativeRootEvent::Anchor(text))?;
            }
        }
        if let Some(token) = &mut token
            && token.kind == Kind::Name
        {
            let (start, end) = self.scanner.name_span();
            token.symbol = self.bindings.intern(input, start, end)?;
        }
        Ok(token)
    }
    fn resume_inner(&mut self, input: &[u8], closed: bool) -> Result<Option<Ast>, Error> {
        assert!(!self.finished, "a completed parser cannot be resumed");
        loop {
            if self.tasks.is_empty() {
                debug_assert!(self.scratch.names.is_empty());
                self.finished = true;
                self.resources.finish(&mut self.ast);
                if !self.keep {
                    self.resources = Resources::default();
                }
                return Ok(Some(std::mem::take(&mut self.ast)));
            }
            // Advance fetches the next token before continuing grammar work.
            // Additional lookahead is requested only for table record fields.
            if self.token.is_none() {
                self.token = self.scan(input, closed)?;
                if self.token.is_none() {
                    return Ok(None);
                }
            }
            if matches!(self.tasks.last(), Some(Task::TableNext(..))) && self.kind() != Kind::RBrace
            {
                self.account(input, |r, cx| r.prepare_field(cx))?;
            }
            if matches!(self.tasks.last(), Some(Task::TableNext(..)))
                && self.kind() == Kind::Name
                && self.lookahead.is_none()
            {
                self.lookahead = self.scan(input, closed)?;
                if self.lookahead.is_none() {
                    return Ok(None);
                }
            }
            let task = self.tasks.pop().expect("grammar continuation exists");
            match task {
                Task::RootEnd => {
                    self.ast.end_line = self.previous_line;
                    self.expect(Kind::Eof)?;
                    self.ast.body = std::mem::take(&mut self.body);
                    if let Some(events) = &mut self.native_events {
                        events.try_push(NativeRootEvent::Close)?;
                    }
                }
                Task::Expect(kind) => {
                    self.expect(kind)?;
                }
                Task::Block => {
                    self.enter()?;
                    self.tasks.try_push(Task::RestoreLocals(self.locals))?;
                    self.tasks
                        .try_push(Task::BlockNext(self.scratch.ids.len()))?;
                }
                Task::BlockKeepLocals => {
                    self.enter()?;
                    self.tasks
                        .try_push(Task::BlockNext(self.scratch.ids.len()))?;
                }
                Task::BlockNext(stmts) => {
                    if self.end_block() {
                        self.tasks.try_push(Task::BlockEnd(stmts))?;
                    } else {
                        let terminal = matches!(self.kind(), Kind::Break | Kind::Return);
                        self.tasks.try_push(Task::BlockAfter(stmts, terminal))?;
                        self.tasks.try_push(Task::Statement)?;
                    }
                }
                Task::BlockAfter(stmts, terminal) => {
                    self.resources.reset();
                    self.scratch.ids.try_push(self.stmt)?;
                    if self.kind() == Kind::Semi {
                        self.take();
                    }
                    self.tasks.try_push(if terminal {
                        Task::BlockEnd(stmts)
                    } else {
                        Task::BlockNext(stmts)
                    })?;
                }
                Task::BlockEnd(stmts) => {
                    self.depth -= 1;
                    self.body = self.publish_ids(stmts)?;
                }
                Task::RestoreLocals(count) => {
                    self.locals = count;
                    self.resources.locals(count);
                    self.bindings.truncate(count);
                }
                Task::Statement => {
                    let line = self.line();
                    match self.kind() {
                        Kind::Local => {
                            self.take();
                            self.tasks.try_push(Task::Local(line))?;
                        }
                        Kind::Function => {
                            self.take();
                            self.tasks.try_push(Task::FunctionName(line))?;
                        }
                        Kind::Return => {
                            self.take();
                            self.tasks.try_push(Task::Return(line))?;
                        }
                        Kind::Break => {
                            self.take();
                            self.tasks.try_push(Task::Break(line))?;
                        }
                        Kind::Do => {
                            self.take();
                            self.tasks.try_push(Task::DoEnd(line))?;
                            self.tasks.try_push(Task::Block)?;
                        }
                        Kind::While => {
                            self.take();
                            self.tasks.try_push(Task::WhileCond(line))?;
                            self.tasks.try_push(Task::Expr(0))?;
                        }
                        Kind::Repeat => {
                            self.take();
                            self.loops += 1;
                            self.tasks.try_push(Task::RestoreLocals(self.locals))?;
                            self.tasks.try_push(Task::RepeatBody(line))?;
                            self.tasks.try_push(Task::BlockKeepLocals)?;
                        }
                        Kind::If => {
                            self.take();
                            self.tasks
                                .try_push(Task::IfCond(line, self.scratch.arms.len()))?;
                            self.tasks.try_push(Task::Expr(0))?;
                        }
                        Kind::For => {
                            self.take();
                            self.tasks.try_push(Task::ForName(line))?;
                        }
                        _ => {
                            self.tasks.try_push(Task::ExpressionStatement(line))?;
                            self.tasks.try_push(Task::Prefix)?;
                        }
                    }
                }
                Task::Local(line) => {
                    if self.kind() == Kind::Function {
                        self.take();
                        self.tasks.try_push(Task::LocalFunctionName(line))?;
                    } else {
                        let name = self.expect(Kind::Name)?.text;
                        let names = self.scratch.names.len();
                        self.scratch.names.try_push(name)?;
                        self.tasks.try_push(Task::LocalNames(line, names))?;
                    }
                }
                Task::LocalName(line, names) => {
                    let name = self.expect(Kind::Name)?.text;
                    self.scratch.names.try_push(name)?;
                    self.tasks.try_push(Task::LocalNames(line, names))?;
                }
                Task::LocalNames(line, names) => {
                    let count = self.scratch.names.len() - names;
                    self.check_local_count(usize::from(self.locals) + count)?;
                    if self.kind() == Kind::Comma {
                        self.take();
                        self.tasks.try_push(Task::LocalName(line, names))?;
                    } else if self.kind() == Kind::Assign {
                        self.take();
                        self.tasks.try_push(Task::LocalEnd(line, names))?;
                        self.tasks.try_push(Task::List)?;
                    } else {
                        self.account(input, |r, cx| r.adjust(count, &[], cx))?;
                        self.locals += count as u16;
                        self.resources.locals(self.locals);
                        let names = self.publish_names(names)?;
                        self.declare_names(input, names)?;
                        self.statement(Stmt::Local(names, Span::default()), line)?;
                    }
                }
                Task::LocalEnd(line, names) => {
                    let values = std::mem::take(&mut self.list);
                    let count = self.scratch.names.len() - names;
                    self.account(input, |r, cx| r.adjust(count, cx.ast.ids(values), cx))?;
                    self.locals += count as u16;
                    self.resources.locals(self.locals);
                    let names = self.publish_names(names)?;
                    self.declare_names(input, names)?;
                    self.statement(Stmt::Local(names, values), line)?;
                }
                Task::LocalFunctionName(line) => {
                    let name = self.expect(Kind::Name)?.text;
                    let name = self.park_task_name(name)?;
                    self.tasks.try_push(Task::LocalFunctionBody(line, name))?;
                }
                Task::LocalFunctionBody(line, name) => {
                    self.check_local_count(usize::from(self.locals) + 1)?;
                    self.account(input, |r, _| r.reserve(1))?;
                    self.locals += 1;
                    self.resources.locals(self.locals);
                    self.bindings.declare(input, &self.scratch.names[name])?;
                    self.tasks.try_push(Task::LocalFunctionEnd(line, name))?;
                    self.tasks
                        .try_push(Task::Function(self.current().end_line, false))?;
                }
                Task::LocalFunctionEnd(line, name) => {
                    let name = self.take_task_name(name);
                    self.statement(Stmt::LocalFunction(name, self.expr), line)?
                }
                Task::FunctionName(line) => {
                    let token = self.expect(Kind::Name)?;
                    let spelling = self.ast.expr_text(token.text)?;
                    let id = self.expression(input, Expr::Name(spelling), line)?;
                    self.tasks.try_push(Task::FunctionTarget(line, id))?;
                    self.tasks.try_push(Task::ResolveName(id, token.symbol))?;
                }
                Task::FunctionTarget(line, id) => {
                    if matches!(self.kind(), Kind::Dot | Kind::Colon) {
                        self.account(input, |r, cx| r.any(id, cx))?;
                        let method = self.take().kind == Kind::Colon;
                        self.tasks.try_push(Task::FunctionField(line, id, method))?;
                    } else {
                        self.tasks.try_push(Task::FunctionAssign(line, id))?;
                        self.tasks.try_push(Task::Function(line, false))?;
                    }
                }
                Task::FunctionField(line, id, method) => {
                    let name = self.expect(Kind::Name)?.text;
                    let name = self.park_task_name(name)?;
                    self.tasks
                        .try_push(Task::FieldName(line, id, name, Some(method)))?;
                }
                Task::FunctionFieldEnd(line, id, key, method) => {
                    let target = self.expression(input, Expr::Index(id, key), line)?;
                    if method {
                        self.tasks.try_push(Task::FunctionAssign(line, target))?;
                        self.tasks.try_push(Task::Function(line, true))?;
                    } else {
                        self.tasks.try_push(Task::FunctionTarget(line, target))?;
                    }
                }
                Task::FunctionAssign(line, target) => {
                    let value = self.expr;
                    self.account(input, |r, cx| r.assignment(&[target], &[value], cx))?;
                    let targets = self.one(target)?;
                    let values = self.one(value)?;
                    self.statement(Stmt::FunctionDefinition(targets, values), line)?;
                }
                Task::Return(line) => {
                    if self.end_block() || self.kind() == Kind::Semi {
                        self.statement(Stmt::Return(Span::default(), self.previous_line), line)?;
                    } else {
                        self.tasks.try_push(Task::ReturnEnd(line))?;
                        self.tasks.try_push(Task::List)?;
                    }
                }
                Task::ReturnEnd(line) => {
                    let values = std::mem::take(&mut self.list);
                    self.account(input, |r, cx| r.return_values(cx.ast.ids(values), cx))?;
                    self.statement(Stmt::Return(values, self.previous_line), line)?;
                }
                Task::Break(line) => {
                    if self.loops == 0 {
                        return Err(self.error("no loop to break"));
                    }
                    self.statement(Stmt::Break, line)?;
                }
                Task::DoEnd(line) => {
                    self.close(Kind::End, Kind::Do, line)?;
                    let body = std::mem::take(&mut self.body);
                    self.statement(Stmt::Do(body), line)?;
                }
                Task::WhileCond(line) => {
                    let cond = self.expr;
                    self.account(input, |r, cx| r.condition(cond, cx))?;
                    self.expect(Kind::Do)?;
                    self.loops += 1;
                    self.tasks.try_push(Task::WhileEnd(line, cond))?;
                    self.tasks.try_push(Task::Block)?;
                }
                Task::WhileEnd(line, cond) => {
                    self.close(Kind::End, Kind::While, line)?;
                    self.loops -= 1;
                    let body = std::mem::take(&mut self.body);
                    self.statement(Stmt::While(cond, body), line)?;
                }
                Task::RepeatBody(line) => {
                    self.close(Kind::Until, Kind::Repeat, line)?;
                    let body = std::mem::take(&mut self.body);
                    self.tasks.try_push(Task::RepeatEnd(line, body))?;
                    self.tasks.try_push(Task::Expr(0))?;
                }
                Task::RepeatEnd(line, body) => {
                    let cond = self.expr;
                    self.account(input, |r, cx| r.condition(cond, cx))?;
                    self.loops -= 1;
                    self.statement(Stmt::Repeat(body, self.expr), line)?;
                }
                Task::IfCond(line, arms) => {
                    let cond = self.expr;
                    self.account(input, |r, cx| r.condition(cond, cx))?;
                    self.expect(Kind::Then)?;
                    self.tasks.try_push(Task::IfArm(line, arms, self.expr))?;
                    self.tasks.try_push(Task::Block)?;
                }
                Task::IfArm(line, arms, cond) => {
                    let body = std::mem::take(&mut self.body);
                    self.scratch.arms.try_push((cond, body))?;
                    if self.kind() == Kind::ElseIf {
                        self.take();
                        self.tasks.try_push(Task::IfCond(line, arms))?;
                        self.tasks.try_push(Task::Expr(0))?;
                    } else if self.kind() == Kind::Else {
                        self.take();
                        self.tasks.try_push(Task::IfElse(line, arms))?;
                        self.tasks.try_push(Task::Block)?;
                    } else {
                        self.close(Kind::End, Kind::If, line)?;
                        let arms =
                            publish_syntax(&mut self.ast.arms, &mut self.scratch.arms, arms)?;
                        self.statement(Stmt::If(arms, None), line)?;
                    }
                }
                Task::IfElse(line, arms) => {
                    self.close(Kind::End, Kind::If, line)?;
                    let body = std::mem::take(&mut self.body);
                    let arms = publish_syntax(&mut self.ast.arms, &mut self.scratch.arms, arms)?;
                    self.statement(Stmt::If(arms, Some(body)), line)?;
                }
                Task::ForName(line) => {
                    let name = self.expect(Kind::Name)?.text;
                    let name = self.park_task_name(name)?;
                    self.tasks.try_push(Task::ForChoice(line, name))?;
                }
                Task::ForChoice(line, name) => {
                    if self.kind() == Kind::Assign {
                        if let Some(events) = &mut self.native_events {
                            for name in [b"(for index)".as_slice(), b"(for limit)", b"(for step)"] {
                                events.try_push(NativeRootEvent::Anchor(RootText::Static(name)))?;
                            }
                        }
                        self.check_local_count(usize::from(self.locals) + 4)?;
                        self.take();
                        self.tasks.try_push(Task::ForStart(line, name))?;
                        self.tasks.try_push(Task::Expr(0))?;
                    } else if matches!(self.kind(), Kind::Comma | Kind::In) {
                        if let Some(events) = &mut self.native_events {
                            for name in [
                                b"(for generator)".as_slice(),
                                b"(for state)",
                                b"(for control)",
                            ] {
                                events.try_push(NativeRootEvent::Anchor(RootText::Static(name)))?;
                            }
                        }
                        debug_assert_eq!(name + 1, self.scratch.names.len());
                        self.tasks.try_push(Task::ForNames(line, name))?;
                    } else {
                        return Err(self.error("'=' or 'in' expected"));
                    }
                }
                Task::ForStart(line, name) => {
                    let start = self.expr;
                    self.account(input, |r, cx| r.next(start, cx))?;
                    self.expect(Kind::Comma)?;
                    self.tasks.try_push(Task::ForLimit(line, name, self.expr))?;
                    self.tasks.try_push(Task::Expr(0))?;
                }
                Task::ForLimit(line, name, start) => {
                    let limit = self.expr;
                    self.account(input, |r, cx| r.next(limit, cx))?;
                    if self.kind() == Kind::Comma {
                        self.take();
                        self.tasks
                            .try_push(Task::ForStep(line, name, start, limit))?;
                        self.tasks.try_push(Task::Expr(0))?;
                    } else {
                        self.account(input, |r, cx| r.default_step(cx))?;
                        self.for_body(input, line, name, start, limit, None)?;
                    }
                }
                Task::ForStep(line, name, start, limit) => {
                    let step = self.expr;
                    self.account(input, |r, cx| r.next(step, cx))?;
                    self.for_body(input, line, name, start, limit, Some(step))?
                }
                Task::ForEnd(line, name, start, limit, step, do_line) => {
                    self.close(Kind::End, Kind::For, line)?;
                    self.loops -= 1;
                    self.locals -= 4;
                    self.resources.locals(self.locals);
                    self.bindings.truncate(self.locals);
                    let body = std::mem::take(&mut self.body);
                    let pending_name = self.take_task_name(name);
                    let name = self.ast.add_name(pending_name)?;
                    let values = self.for_values(start, limit, step)?;
                    self.statement(
                        Stmt::For {
                            name,
                            values,
                            do_line,
                            body,
                        },
                        line,
                    )?;
                }
                Task::ForNames(line, names) => {
                    let count = self.scratch.names.len() - names;
                    self.check_local_count(usize::from(self.locals) + 3 + count)?;
                    if self.kind() == Kind::Comma {
                        self.take();
                        self.tasks.try_push(Task::ForMoreName(line, names))?;
                    } else {
                        self.expect(Kind::In)?;
                        self.tasks.try_push(Task::ForBegin(line, names))?;
                    }
                }
                Task::ForMoreName(line, names) => {
                    let name = self.expect(Kind::Name)?.text;
                    self.scratch.names.try_push(name)?;
                    self.tasks.try_push(Task::ForNames(line, names))?;
                }
                Task::ForBegin(line, names) => {
                    self.tasks
                        .try_push(Task::ForValues(line, names, self.current().end_line))?;
                    self.tasks.try_push(Task::List)?;
                }
                Task::ForValues(line, names, iter_line) => {
                    let values = std::mem::take(&mut self.list);
                    self.account(input, |r, cx| {
                        r.adjust(3, cx.ast.ids(values), cx)?;
                        r.check(3)
                    })?;
                    let do_line = self.expect(Kind::Do)?.end_line;
                    self.loops += 1;
                    let names = self.publish_names(names)?;
                    self.locals += names.len() as u16 + 3;
                    self.resources.locals(self.locals);
                    self.bindings.hidden(3)?;
                    self.declare_names(input, names)?;
                    self.tasks.try_push(Task::ForInEnd(
                        line,
                        names,
                        values,
                        [do_line, iter_line],
                    ))?;
                    self.tasks.try_push(Task::Block)?;
                }
                Task::ForInEnd(line, names, values, lines) => {
                    self.close(Kind::End, Kind::For, line)?;
                    self.loops -= 1;
                    self.locals -= names.len() as u16 + 3;
                    self.resources.locals(self.locals);
                    self.bindings.truncate(self.locals);
                    let body = std::mem::take(&mut self.body);
                    self.statement(Stmt::ForIn(names, values, body, lines), line)?;
                }
                Task::ExpressionStatement(line) => {
                    let first = self.expr;
                    if matches!(self.ast.exprs[first].0, Expr::Call(..) | Expr::Method(..)) {
                        self.statement(Stmt::Call(first), line)?;
                    } else {
                        let targets = self.scratch.ids.len();
                        self.scratch.ids.try_push(first)?;
                        self.tasks.try_push(Task::AssignTargets(line, targets))?;
                    }
                }
                Task::AssignTargets(line, targets) => {
                    let last = *self.scratch.ids[targets..]
                        .last()
                        .expect("assignment target");
                    if !matches!(self.ast.exprs[last].0, Expr::Name(_) | Expr::Index(..)) {
                        return Err(self.error("syntax error"));
                    }
                    if self.kind() == Kind::Comma {
                        self.take();
                        self.tasks.try_push(Task::AssignTarget(line, targets))?;
                        self.tasks.try_push(Task::Prefix)?;
                    } else {
                        if self.scratch.ids[targets..].iter().any(|&i| {
                            !matches!(self.ast.exprs[i].0, Expr::Name(_) | Expr::Index(..))
                        }) {
                            return Err(self.error("syntax error"));
                        }
                        self.expect(Kind::Assign)?;
                        self.tasks.try_push(Task::AssignEnd(line, targets))?;
                        self.tasks.try_push(Task::List)?;
                    }
                }
                Task::AssignTarget(line, targets) => {
                    let target = self.expr;
                    // Taking the scratch stack moves no elements and lets the
                    // accounting closure borrow the open target list.
                    let open = std::mem::take(&mut self.scratch.ids);
                    let conflict = self.account(input, |r, _| r.conflict(&open[targets..], target));
                    self.scratch.ids = open;
                    conflict?;
                    let limit = i32::from(MAX_SYNTAX_DEPTH)
                        - i32::from(self.base_depth.wrapping_add(self.depth));
                    if (self.scratch.ids.len() - targets) as i32 > limit {
                        return Err(self.limit_error(
                            limit,
                            "variables in assignment",
                            self.function_line,
                        ));
                    }
                    self.scratch.ids.try_push(self.expr)?;
                    self.tasks.try_push(Task::AssignTargets(line, targets))?;
                }
                Task::AssignEnd(line, targets) => {
                    let values = std::mem::take(&mut self.list);
                    let targets = self.publish_ids(targets)?;
                    self.account(input, |r, cx| {
                        r.assignment(cx.ast.ids(targets), cx.ast.ids(values), cx)
                    })?;
                    self.statement(Stmt::Assign(targets, values), line)?;
                }
                Task::List => {
                    self.tasks
                        .try_push(Task::ListAfter(self.scratch.ids.len()))?;
                    self.tasks.try_push(Task::Expr(0))?;
                }
                Task::ListAfter(values) => {
                    self.scratch.ids.try_push(self.expr)?;
                    if self.kind() == Kind::Comma {
                        let separator = self.take();
                        self.ast.exprs[self.expr].1.discharge = separator.end_line;
                        self.tasks.try_push(Task::ListAfter(values))?;
                        self.tasks.try_push(Task::Expr(0))?;
                        self.tasks.try_push(Task::ResourceNext(self.expr))?;
                    } else {
                        self.list = self.publish_ids(values)?;
                    }
                }
                Task::Function(line, method) => {
                    if let Some(events) = &mut self.native_events {
                        events.try_push(NativeRootEvent::Open)?;
                    }
                    let source = if self.keep
                        && self.native_events.is_none()
                        && !method
                        && self.lookahead.is_none()
                        && self.kind() == Kind::LParen
                        && self.line() == line
                        && let Ok(start) = u32::try_from(self.scanner.position())
                        && let Ok(children) = u32::try_from(self.ast.functions.len())
                    {
                        TemplateCandidate { start, children }
                    } else {
                        TemplateCandidate::default()
                    };
                    self.expect(Kind::LParen)?;
                    let params = self.scratch.names.len();
                    if method {
                        self.scratch
                            .names
                            .try_push(Lexeme::Owned(Text::new(b"self")?))?;
                    }
                    self.tasks
                        .try_push(Task::Params(line, params, true, source))?;
                }
                Task::Params(line, params, allow_end, source) => {
                    if allow_end
                        && self.scratch.names.len() > params
                        && let Some(events) = &mut self.native_events
                    {
                        events.try_push(NativeRootEvent::Anchor(RootText::Static(b"self")))?;
                    }
                    if self.kind() == Kind::Dots {
                        self.take();
                        self.tasks
                            .try_push(Task::ParamsEnd(line, params, true, source))?;
                    } else if self.kind() == Kind::RParen && allow_end {
                        self.start_function_body(input, line, params, false, source)?;
                    } else {
                        if self.kind() != Kind::Name {
                            return Err(self.error("<name> or '...' expected"));
                        }
                        let name = self.take().text;
                        self.scratch.names.try_push(name)?;
                        self.tasks
                            .try_push(Task::ParamAfter(line, params, source))?;
                    }
                }
                Task::ParamAfter(line, params, source) => {
                    self.check_local_count_at(self.scratch.names.len() - params, line)?;
                    if self.kind() == Kind::Comma {
                        self.take();
                        self.tasks
                            .try_push(Task::Params(line, params, false, source))?;
                    } else {
                        self.start_function_body(input, line, params, false, source)?;
                    }
                }
                Task::ParamsEnd(line, params, vararg, source) => {
                    if vararg && let Some(events) = &mut self.native_events {
                        events.try_push(NativeRootEvent::Anchor(RootText::Static(b"arg")))?;
                    }
                    self.start_function_body(input, line, params, vararg, source)?
                }
                Task::FunctionEnd(
                    line,
                    params,
                    vararg,
                    loops,
                    parent_vararg,
                    locals,
                    parent_line,
                    TemplateCandidate { start, children },
                ) => {
                    let template_source = if start != 0
                        && self.lookahead.is_none()
                        && self.ast.functions.len() == children as usize
                        && !self.bindings.has_captures()
                        && let Ok(end) = u32::try_from(self.scanner.position())
                        && end.saturating_sub(start) <= MAX_TEMPLATE_BODY
                    {
                        [start, end]
                    } else {
                        [0; 2]
                    };
                    let end_line = self.close(Kind::End, Kind::Function, line)?.end_line;
                    self.tasks.try_push(Task::FunctionAfterEnd(
                        line,
                        params,
                        vararg,
                        loops,
                        parent_vararg,
                        locals,
                        parent_line,
                        end_line,
                        template_source,
                    ))?;
                }
                Task::FunctionAfterEnd(
                    line,
                    params,
                    vararg,
                    loops,
                    parent_vararg,
                    locals,
                    parent_line,
                    end_line,
                    template_source,
                ) => {
                    if let Some(events) = &mut self.native_events {
                        events.try_push(NativeRootEvent::Close)?;
                        if let Some(token) = &self.token
                            && matches!(token.kind, Kind::Name | Kind::String)
                        {
                            events.try_push(NativeRootEvent::Anchor(RootText::from_lexeme(
                                &token.text,
                            )?))?;
                        }
                    }
                    self.loops = loops;
                    self.vararg = parent_vararg;
                    self.locals = locals;
                    self.leave_child_function(parent_line);
                    self.bindings.leave();
                    let (sign, stack) = self.resources.leave();
                    let metadata = self.ast.add_function(stack, sign, template_source, 0)?;
                    let body = std::mem::take(&mut self.body);
                    let expr = self
                        .ast
                        .function_expr(params, vararg, body, end_line, metadata);
                    self.expression(input, expr, line)?;
                }
                Task::Expr(min) => {
                    self.enter()?;
                    let line = self.line();
                    self.tasks.try_push(Task::ExprLoop(min, line))?;
                    match self.kind() {
                        Kind::Not | Kind::Minus | Kind::Hash => {
                            let op = self.take().kind;
                            self.tasks.try_push(Task::Unary(op, line))?;
                            self.tasks.try_push(Task::Expr(7))?;
                        }
                        Kind::Nil => {
                            self.take();
                            self.expression(input, Expr::Nil, line)?;
                        }
                        Kind::True | Kind::False => {
                            let b = self.take().kind == Kind::True;
                            self.expression(input, Expr::Boolean(b), line)?;
                        }
                        Kind::Number => {
                            let n = self.take().number;
                            self.expression(input, Expr::Number(n), line)?;
                        }
                        Kind::String => {
                            let s = self.take().text;
                            let spelling = self.ast.expr_text(s)?;
                            self.expression(input, Expr::String(spelling), line)?;
                        }
                        Kind::Dots => {
                            if !self.vararg {
                                return Err(
                                    self.error("cannot use '...' outside a vararg function")
                                );
                            }
                            self.take();
                            self.expression(input, Expr::Vararg, line)?;
                        }
                        Kind::Function => {
                            self.take();
                            self.tasks.try_push(Task::Function(line, false))?;
                        }
                        Kind::LBrace => self.tasks.try_push(Task::Table)?,
                        _ => self.tasks.try_push(Task::Prefix)?,
                    }
                }
                Task::ExprLoop(min, line) => {
                    if let Some((left, right)) = precedence(self.kind())
                        && left > min
                    {
                        let token = self.take();
                        self.tasks.try_push(Task::Binary(
                            min,
                            line,
                            self.expr,
                            token.kind,
                            token.end_line,
                        ))?;
                        self.tasks.try_push(Task::Expr(right))?;
                        self.tasks
                            .try_push(Task::ResourceInfix(self.expr, token.kind))?;
                    } else {
                        self.depth -= 1;
                    }
                }
                Task::Unary(op, line) => {
                    self.expression(input, self.ast.unary(op, self.expr), line)?;
                }
                Task::Binary(min, line, left, op, op_line) => {
                    self.expression(input, Expr::Binary(op, left, self.expr, op_line), line)?;
                    self.tasks.try_push(Task::ExprLoop(min, line))?;
                }
                Task::Prefix => {
                    let line = self.line();
                    if self.kind() == Kind::Name {
                        let token = self.take();
                        let spelling = self.ast.expr_text(token.text)?;
                        let id = self.expression(input, Expr::Name(spelling), line)?;
                        self.tasks.try_push(Task::Suffix(line, id))?;
                        self.tasks.try_push(Task::ResolveName(id, token.symbol))?;
                    } else if self.kind() == Kind::LParen {
                        self.take();
                        self.tasks.try_push(Task::Paren(line))?;
                        self.tasks.try_push(Task::Expr(0))?;
                    } else {
                        return Err(self.error("unexpected symbol"));
                    }
                }
                Task::ResolveName(id, symbol) => {
                    let reference = self.bindings.reference_symbol(symbol).map_err(|error| {
                        if error.kind() == ErrorKind::Memory {
                            error
                        } else {
                            self.limit_error(60, "upvalues", error.line())
                        }
                    })?;
                    self.resolve_name(input, id, reference)?;
                }
                Task::Paren(line) => {
                    self.close(Kind::RParen, Kind::LParen, line)?;
                    self.tasks.try_push(Task::ParenEnd(line))?;
                }
                Task::ParenEnd(line) => {
                    let id = self.expression(input, self.ast.parenthesized(self.expr), line)?;
                    self.tasks.try_push(Task::Suffix(line, id))?;
                }
                Task::Suffix(line, id) => match self.kind() {
                    Kind::Dot => {
                        self.account(input, |r, cx| r.any(id, cx))?;
                        self.take();
                        self.tasks.try_push(Task::Field(line, id))?;
                    }
                    Kind::LBracket => {
                        self.account(input, |r, cx| r.any(id, cx))?;
                        self.take();
                        self.tasks.try_push(Task::Index(line, id))?;
                        self.tasks.try_push(Task::Expr(0))?;
                    }
                    Kind::Colon => {
                        self.take();
                        self.tasks.try_push(Task::MethodName(line, id))?;
                    }
                    Kind::LParen | Kind::LBrace | Kind::String => {
                        self.account(input, |r, cx| r.next(id, cx))?;
                        self.tasks
                            .try_push(Task::CallEnd(line, id, self.current().end_line))?;
                        self.tasks.try_push(Task::Args)?;
                    }
                    _ => self.expr = id,
                },
                Task::Field(line, id) => {
                    let name = self.expect(Kind::Name)?.text;
                    let name = self.park_task_name(name)?;
                    self.tasks.try_push(Task::FieldName(line, id, name, None))?;
                }
                Task::FieldName(line, id, name, method) => {
                    let name = self.take_task_name(name);
                    let spelling = self.ast.expr_text(name)?;
                    let key = self.expression(input, Expr::String(spelling), line)?;
                    self.tasks.try_push(match method {
                        Some(method) => Task::FunctionFieldEnd(line, id, key, method),
                        None => Task::IndexEnd(line, id, key),
                    })?;
                }
                Task::Index(line, id) => {
                    let key = self.expr;
                    self.account(input, |r, cx| r.val(key, cx))?;
                    self.expect(Kind::RBracket)?;
                    self.tasks.try_push(Task::IndexEnd(line, id, key))?;
                }
                Task::IndexEnd(line, id, key) => {
                    let field = self.expression(input, Expr::Index(id, key), line)?;
                    self.tasks.try_push(Task::Suffix(line, field))?;
                }
                Task::MethodName(line, id) => {
                    let name = self.expect(Kind::Name)?.text;
                    let name = self.park_task_name(name)?;
                    self.tasks.try_push(Task::MethodArgs(line, id, name))?;
                }
                Task::MethodArgs(line, id, name) => {
                    let symbol = self
                        .bindings
                        .name(input, self.scratch.names[name].bytes(input));
                    let slot = self.account(input, |r, cx| r.method(id, symbol, cx))?;
                    self.scratch.names[name].set_string_slot(slot);
                    self.tasks.try_push(Task::MethodEnd(
                        line,
                        id,
                        name,
                        self.current().end_line,
                    ))?;
                    self.tasks.try_push(Task::Args)?;
                }
                Task::MethodEnd(line, id, name, call_line) => {
                    let args = std::mem::take(&mut self.list);
                    let pending_name = self.take_task_name(name);
                    let name = self.ast.add_name(pending_name)?;
                    let expr = self.ast.method(id, name, args, call_line)?;
                    let call = self.expression(input, expr, line)?;
                    self.tasks.try_push(Task::Suffix(line, call))?;
                }
                Task::CallEnd(line, id, call_line) => {
                    let args = std::mem::take(&mut self.list);
                    let call = self.expression(input, Expr::Call(id, args, call_line), line)?;
                    self.tasks.try_push(Task::Suffix(line, call))?;
                }
                Task::Args => match self.kind() {
                    Kind::LParen => {
                        if self.line() != self.previous_line {
                            return Err(
                                self.error("ambiguous syntax (function call x new statement)")
                            );
                        }
                        let line = self.take().end_line;
                        self.tasks.try_push(Task::ArgsParen(line))?;
                    }
                    Kind::LBrace => {
                        self.tasks.try_push(Task::ArgsTable)?;
                        self.tasks.try_push(Task::Table)?;
                    }
                    Kind::String => {
                        let token = self.take();
                        let spelling = self.ast.expr_text(token.text)?;
                        let id = self.expression(input, Expr::String(spelling), token.line)?;
                        self.list = self.one(id)?;
                    }
                    _ => return Err(self.error("function arguments expected")),
                },
                Task::ArgsParen(line) => {
                    if self.kind() == Kind::RParen {
                        self.take();
                        self.list = Span::default();
                    } else {
                        self.tasks.try_push(Task::ArgsEnd(line))?;
                        self.tasks.try_push(Task::List)?;
                    }
                }
                Task::ArgsEnd(line) => {
                    let values = self.list;
                    self.account(input, |r, cx| r.arguments(cx.ast.ids(values)))?;
                    self.close(Kind::RParen, Kind::LParen, line)?;
                    let last = *self.ast.ids(values).last().expect("nonempty argument list");
                    self.ast.exprs[last].1.discharge = self.previous_line;
                }
                Task::ArgsTable => self.list = self.one(self.expr)?,
                Task::Table => {
                    self.account(input, |r, _| r.begin_table())?;
                    let previous = self.previous_line;
                    let line = self.expect(Kind::LBrace)?.line;
                    self.tasks
                        .try_push(Task::TableNext([line, previous], self.scratch.fields.len()))?;
                }
                Task::TableNext(line, fields) => {
                    if self.kind() == Kind::RBrace {
                        if let Some(value) = self.last_list_field(fields) {
                            self.ast.exprs[value].1.discharge = self.current().end_line;
                        }
                        self.take();
                        self.tasks.try_push(Task::TableEnd(line, fields))?;
                    } else if self.kind() == Kind::Name
                        && self
                            .lookahead
                            .as_ref()
                            .is_some_and(|t| t.kind == Kind::Assign)
                    {
                        let token = self.take();
                        let spelling = self.ast.expr_text(token.text)?;
                        let key = self.expression(input, Expr::String(spelling), token.line)?;
                        self.tasks.try_push(Task::TableAssign(line, fields, key))?;
                    } else if self.kind() == Kind::LBracket {
                        self.take();
                        self.tasks.try_push(Task::TableKey(line, fields))?;
                        self.tasks.try_push(Task::Expr(0))?;
                    } else {
                        self.tasks.try_push(Task::TableValue(line, fields, None))?;
                        self.tasks.try_push(Task::Expr(0))?;
                    }
                }
                Task::TableKey(line, fields) => {
                    let key = self.expr;
                    self.account(input, |r, cx| r.val(key, cx))?;
                    self.tasks.try_push(Task::TableAssign(line, fields, key))?;
                    self.tasks.try_push(Task::Expect(Kind::RBracket))?;
                }
                Task::TableAssign(line, fields, key) => {
                    self.expect(Kind::Assign)?;
                    self.tasks
                        .try_push(Task::TableValue(line, fields, Some(key)))?;
                    self.tasks.try_push(Task::Expr(0))?;
                    self.tasks.try_push(Task::ResourceKey(key))?;
                }
                Task::TableValue(line, fields, key) => {
                    let value = self.expr;
                    self.account(input, |r, cx| r.field(key, value, cx))?;
                    let field = TableField::try_new(key, value, &mut self.ast)?;
                    self.scratch.fields.try_push(field)?;
                    self.tasks.try_push(Task::TableSeparator(line, fields))?;
                }
                Task::TableSeparator(line, fields) => {
                    if matches!(self.kind(), Kind::Comma | Kind::Semi) {
                        let separator = self.take();
                        if let Some(value) = self.last_list_field(fields) {
                            self.ast.exprs[value].1.discharge = separator.end_line;
                        }
                        self.tasks.try_push(Task::TableNext(line, fields))?;
                    } else {
                        if let Some(value) = self.last_list_field(fields) {
                            self.ast.exprs[value].1.discharge = self.current().end_line;
                        }
                        self.close(Kind::RBrace, Kind::LBrace, line[0])?;
                        self.tasks.try_push(Task::TableEnd(line, fields))?;
                    }
                }
                Task::TableEnd(line, fields) => {
                    let fields =
                        publish_syntax(&mut self.ast.fields, &mut self.scratch.fields, fields)?;
                    self.expression(input, Expr::Table(fields, line[1]), line[0])?;
                }
                Task::ResourceNext(id) => self.account(input, |r, cx| r.next(id, cx))?,
                Task::ResourceInfix(id, op) => self.account(input, |r, cx| r.infix(id, op, cx))?,
                Task::ResourceKey(id) => self.account(input, |r, cx| r.record_key(id, cx))?,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Outcome = Result<String, (ErrorKind, u32, String)>;
    fn streamed(source: &[u8], ends: impl IntoIterator<Item = usize>) -> Outcome {
        let mut parser = Parser::try_new().unwrap();
        for end in ends {
            match parser.resume(&source[..end], end == source.len()) {
                Ok(Some(ast)) => return Ok(format!("{ast:?}")),
                Ok(None) => {}
                Err(e) => return Err((e.kind(), e.line(), e.message().into())),
            }
        }
        panic!("input never closed")
    }
    #[test]
    fn reusable_complete_parsers_defer_the_continuation_stack() {
        let source = b"local a = 1; return a + 2";
        let mut spare = Spare::default();
        let mut parser = Parser::try_new_in(&mut spare, 0).unwrap();
        assert_eq!(parser.tasks.capacity(), 0);
        assert!(parser.resume(source, true).unwrap().is_some());
        assert_eq!(parser.tasks.capacity(), 0);
        parser.recycle(&mut spare);

        let mut parser = Parser::try_new_in(&mut spare, 0).unwrap();
        let expected = streamed(source, [source.len()]).unwrap();
        assert!(parser.resume(&source[..7], false).unwrap().is_none());
        assert!(parser.tasks.capacity() > 0);
        let ast = parser.resume(source, true).unwrap().unwrap();
        assert_eq!(format!("{ast:?}"), expected);

        let mut parser = Parser::try_new_in(&mut Spare::default(), 0).unwrap();
        let bad = b"local a = )";
        let expected = streamed(bad, [bad.len()]).unwrap_err();
        let error = parser.resume(bad, true).unwrap_err();
        assert_eq!(
            (error.kind(), error.line(), error.message().to_owned()),
            expected
        );
    }
    #[test]
    fn grammar_resumes_across_all_split_positions() {
        let corpus:&[&[u8]]=&[
            b"",b"-- eof",b"local a,b=1,2;a,b=b,a;do local x={} end;return a,b",
            b"local function f(a,...)local x={...};return function()return a,x end end;return f(1,2,3)",
            b"local a={b={}};function a.b:f(x,...) return self,x,... end;return a.b:f 'hello'",
            b"local s=0;for i=1,10,2 do if i<2 then s=s+i elseif i==3 then break else s=s-1 end end;while s<1 do s=s+1 end;repeat s=s-1 until s<0;return s",
            b"for a,b,c in pairs({x=1}),nil,nil do do local d=a..b end end;return {x=1,[2]=3,4;f(5),}",
            b"return -2^2+3*4,not false and 1 or 2,('abc'):sub(1,2),f{1,2}.x[g()].y:method(a,b)",
            b"return {a,b=2,c(),[f()]=g(),h:i(),[1]=5};",b"return function(a,...)return ... end",
            b"local 1",b"(a)=2",b"break",b"while true do local f=function()break end end",
            b"return function()return ... end",b"f\n()",b"return {x=}",b"local function f(a,)end",b"return (1+)",
        ];
        for &source in corpus {
            let expected = streamed(source, [source.len()]);
            for split in 0..=source.len() {
                assert_eq!(
                    streamed(source, [split, source.len()]),
                    expected,
                    "split={split}: {source:?}"
                );
            }
            assert_eq!(
                streamed(source, 0..=source.len()),
                expected,
                "one-byte delivery: {source:?}"
            );
        }
    }
    #[test]
    fn generated_bytes_and_large_lists_do_not_require_parser_replay() {
        let mut random = 0x19f1_53eau32;
        for case in 0..2000 {
            let mut source = Vec::new();
            for _ in 0..case % 65 {
                random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                source.push((random >> 24) as u8);
            }
            assert_eq!(
                streamed(&source, 0..=source.len()),
                streamed(&source, [source.len()])
            );
        }
        let source = format!("local t={{{}}};return #t", "1,".repeat(10_000));
        assert_eq!(
            streamed(source.as_bytes(), 0..=source.len()),
            streamed(source.as_bytes(), [source.len()])
        );
    }
    #[test]
    fn suspended_names_share_the_inner_list_stack() {
        let source = br#"
local function outer(n)
    local t = {m = function(self, x) return x end}
    local a,b = t:m((function(x)
        local function inner(y) return y end
        return inner(x)
    end)(n)), n
    for i=1,a do
        for k,v in pairs({a,b}) do
            local function nested(z) return t:m(z) end
            n = n + nested(v)
        end
    end
    return n
end
return outer(2)
"#;
        let expected = streamed(source, [source.len()]);
        assert!(expected.is_ok());
        for split in 0..=source.len() {
            assert_eq!(streamed(source, [split, source.len()]), expected);
        }
        assert_eq!(streamed(source, 0..=source.len()), expected);
    }

    #[test]
    fn reader_eof_keeps_existing_continuation_and_syntax_capacity() {
        let source = b"local function bump(x) return x + 1 end; return bump(41)  ";
        let mut parser = Parser::try_new().unwrap();
        for end in 1..=source.len() {
            assert!(parser.resume(&source[..end], false).unwrap().is_none());
        }
        let tasks = parser.tasks.capacity();
        let expressions = parser.ast.exprs.capacity();
        let statements = parser.ast.stmts.capacity();
        let ast = parser.resume(source, true).unwrap().unwrap();
        assert_eq!(parser.tasks.capacity(), tasks);
        assert_eq!(ast.exprs.capacity(), expressions);
        assert_eq!(ast.stmts.capacity(), statements);
        let program = crate::compiler::compile(ast, source, b"=reader EOF").unwrap();
        let mut vm = crate::Vm::new();
        assert_eq!(vm.execute(&program).unwrap(), &[crate::Value::Number(42.)]);
    }
    #[test]
    fn syntax_errors_stop_before_requesting_unused_input() {
        let mut vm = crate::Vm::new();
        let program = crate::compile(
            br#"
                local first=...;local n=0
                pcall(load,function()n=n+1;if n==1 then return first end;error('must not read')end)
                return n
            "#,
        )
        .unwrap();
        for source in [
            b") ".as_slice(),
            b"local 1 ",
            b"break; ",
            b"return function()return ... ",
        ] {
            let mut parser = Parser::try_new().unwrap();
            assert!(parser.resume(source, false).is_err(), "{source:?}");
            let first = vm.intern(source);
            let count = vm.execute_with_args(&program, &[first]).unwrap();
            assert_eq!(count, &[crate::Value::Number(1.)], "{source:?}");
        }
    }
}
