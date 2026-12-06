//! A bounded Pratt parser with flat expression, statement and list arenas.
use crate::memory::text::Text;

use crate::{
    Error, ErrorKind,
    lexer::{Kind, Lexeme, Token},
};

pub(crate) const MAX_SYNTAX_DEPTH: u16 = 200;
/// The complete grammar falls back to continuations above this nesting depth.
pub(crate) const MAX_RECURSIVE_DEPTH: u16 = 48;
pub(crate) const WIDE_CONSTRUCTOR_FIELDS: usize = 4096;
const COMPACT_CONSTRUCTOR_SOURCE: usize = 256 * 1024;

pub(crate) type ExprId = usize;
pub(crate) type StmtId = usize;
/// Statement identifiers stored in [`Ast::ids`].
pub(crate) type Block = Span;

/// A contiguous run of one of the AST's flat list pools.
///
/// Lists are completed in nesting order, so a node's list never moves after
/// it is published and every node shares the pool allocations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Span {
    start: u32,
    len: u32,
}
impl Span {
    pub(crate) fn len(self) -> usize {
        self.len as usize
    }
    fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.start as usize + self.len as usize
    }
}

/// Text waiting to be published at a reader boundary. The source prefix
/// remains available while the loader consumes the pending events.
#[derive(Debug)]
pub(crate) enum RootText {
    Source { start: u32, end: u32 },
    Static(&'static [u8]),
    Owned(Text),
}
impl RootText {
    fn from_lexeme(text: &Lexeme) -> Result<Self, Error> {
        Ok(match text {
            Lexeme::Source { start, end, .. } => Self::Source {
                start: *start,
                end: *end,
            },
            Lexeme::Owned(text) => Self::Owned(Text::new(text)?),
        })
    }
    pub(crate) fn bytes<'a>(&'a self, input: &'a [u8]) -> &'a [u8] {
        match self {
            Self::Source { start, end } => &input[*start as usize..*end as usize],
            Self::Static(bytes) => bytes,
            Self::Owned(text) => text,
        }
    }
}

/// Observable collector roots created by the incremental reference grammar.
/// Events are enabled only for native readers; ordinary compilation owns its AST.
#[derive(Debug)]
pub(crate) enum NativeRootEvent {
    Open,
    OpenWithoutTable,
    Close,
    Anchor(RootText),
    Constant(crate::bytecode::Constant),
    ConstantText(RootText),
    Source(Box<[u8]>),
    DebugString(Text),
}
pub(crate) fn native_root_bytes(events: &Option<Vec<NativeRootEvent>>) -> usize {
    events.as_ref().map_or(0, |events| {
        events.capacity() * size_of::<NativeRootEvent>()
            + events
                .iter()
                .map(|event| match event {
                    NativeRootEvent::Anchor(RootText::Owned(s))
                    | NativeRootEvent::ConstantText(RootText::Owned(s))
                    | NativeRootEvent::DebugString(s) => s.heap_bytes(),
                    NativeRootEvent::Source(s) => s.len(),
                    NativeRootEvent::Constant(value) => value.owned_bytes(),
                    _ => 0,
                })
                .sum::<usize>()
    })
}

#[derive(Debug)]
pub(crate) enum Expr {
    Nil,
    Boolean(bool),
    Number(f64),
    String(Lexeme),
    Name(Lexeme),
    Unary(Kind, ExprId, f64),
    /// The operator line and its pure numeric result, if one was folded.
    Binary(Kind, ExprId, ExprId, u32, f64),
    Paren(ExprId, f64),
    Index(ExprId, ExprId),
    /// Fields in [`Ast::fields`] and the constructor's load line.
    Table(Span, u32),
    /// Arguments in [`Ast::ids`].
    Call(ExprId, Span, u32),
    /// The method name is an index in [`Ast::names`].
    Method(ExprId, usize, Span, u32),
    Function {
        /// Parameter names in [`Ast::names`].
        params: Span,
        vararg: bool,
        body: Block,
        end_line: u32,
        /// Index in [`Ast::functions`].
        metadata: usize,
    },
    Vararg,
}

impl Expr {
    #[inline]
    fn owns_text(&self) -> bool {
        match self {
            Self::String(text) | Self::Name(text) => matches!(text, Lexeme::Owned(_)),
            Self::Nil
            | Self::Boolean(_)
            | Self::Number(_)
            | Self::Unary(..)
            | Self::Binary(..)
            | Self::Paren(..)
            | Self::Index(..)
            | Self::Table(..)
            | Self::Call(..)
            | Self::Method(..)
            | Self::Function { .. }
            | Self::Vararg => false,
        }
    }

    fn binary(op: Kind, left: ExprId, right: ExprId, line: u32) -> Self {
        Self::Binary(op, left, right, line, f64::NAN)
    }
}

/// List-valued fields are [`Span`]s: names select [`Ast::names`], arms select
/// [`Ast::arms`], and expression lists select [`Ast::ids`].
#[derive(Debug)]
pub(crate) enum Stmt {
    Local(Span, Span),
    LocalFunction(Lexeme, ExprId),
    Assign(Span, Span),
    FunctionDefinition(Span, Span),
    Call(ExprId),
    Return(Span, u32),
    Break,
    Do(Block),
    While(ExprId, Block),
    Repeat(Block, ExprId),
    If(Span, Option<Block>),
    For {
        name: usize,
        /// Start, limit and the optional step in [`Ast::ids`].
        values: Span,
        do_line: u32,
        body: Block,
    },
    ForIn(Span, Span, Block, [u32; 2]),
}

impl Stmt {
    #[inline]
    fn owns_text(&self) -> bool {
        match self {
            Self::LocalFunction(text, _) => matches!(text, Lexeme::Owned(_)),
            Self::Local(..)
            | Self::Assign(..)
            | Self::FunctionDefinition(..)
            | Self::Call(..)
            | Self::Return(..)
            | Self::Break
            | Self::Do(..)
            | Self::While(..)
            | Self::Repeat(..)
            | Self::If(..)
            | Self::For { .. }
            | Self::ForIn(..) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NameBinding(u8);

impl NameBinding {
    pub(crate) const UPVALUE: Self = Self(254);
    pub(crate) const GLOBAL: Self = Self(255);

    fn local(index: u8) -> Self {
        debug_assert!(index < 200);
        Self(index)
    }

    pub(crate) fn local_index(self) -> Option<usize> {
        (self.0 < Self::UPVALUE.0).then_some(usize::from(self.0))
    }
}

impl Default for NameBinding {
    fn default() -> Self {
        Self::GLOBAL
    }
}

#[derive(Debug, Default)]
pub(crate) struct SourceSpan {
    pub start: u32,
    pub end: u32,
    pub discharge: u32,
    /// Conservative scalar-tree size, 1..=32; zero excludes eager grouping.
    pub scalar_cost: u8,
    /// One-based index into the resolved constant operands. Zero is absent.
    pub operand: u16,
    pub binding: NameBinding,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<SourceSpan>() == 16);
    assert!(size_of::<(Expr, SourceSpan)>() == 48);
    assert!(size_of::<(Stmt, u32)>() == 48);
};

/// A constructor field in the AST. Large expression indices use the same
/// arena through a side entry, keeping ordinary fields at eight bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TableField {
    key: u32,
    value: u32,
}

pub(crate) enum ListLiteral {
    Number(f64),
    String(Lexeme),
}

/// A same-line literal record whose name and number need no parser operand slot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NumberRecord {
    name_start: u32,
    // Store the byte length above the line; longer names use ordinary fields.
    line_and_length: u32,
    number_bits: [u32; 2],
}

const _: () = assert!(size_of::<NumberRecord>() == 16);

impl NumberRecord {
    const LINE_MASK: u32 = (1 << 24) - 1;

    fn try_new(start: u32, end: u32, line: u32, number: f64) -> Option<Self> {
        let length = u8::try_from(end - start).ok()?;
        let bits = number.to_bits();
        (line <= Self::LINE_MASK).then_some(Self {
            name_start: start,
            line_and_length: line | (u32::from(length) << 24),
            number_bits: [bits as u32, (bits >> 32) as u32],
        })
    }

    pub(crate) fn line(self) -> u32 {
        self.line_and_length & Self::LINE_MASK
    }

    pub(crate) fn number(self) -> f64 {
        let [low, high] = self.number_bits;
        f64::from_bits(u64::from(low) | (u64::from(high) << 32))
    }

    pub(crate) fn name(self) -> Lexeme {
        Lexeme::Source {
            start: self.name_start,
            end: self.name_start + (self.line_and_length >> 24),
            string_id: 0,
        }
    }
}

impl TableField {
    const LIST: u32 = u32::MAX;
    const WIDE_RECORD: u32 = u32::MAX - 1;
    const WIDE_LIST: u32 = u32::MAX - 2;
    const NUMBER_RECORD: u32 = u32::MAX - 3;
    const LIST_NUMBER: u32 = 1 << 31;
    const LIST_STRING: u32 = 3 << 30;
    const LIST_LINE: u32 = (1 << 30) - 1;

    fn try_new(key: Option<ExprId>, value: ExprId, ast: &mut Ast) -> Result<Self, Error> {
        use crate::memory::fallible::VecExt;

        if value <= u32::MAX as usize && key.is_none_or(|key| key < Self::LIST_NUMBER as usize) {
            return Ok(Self {
                key: key.map_or(Self::LIST, |key| key as u32),
                value: value as u32,
            });
        }
        let index = u32::try_from(ast.overflow_fields.len()).map_err(|_| Error::memory())?;
        ast.overflow_fields.try_push((key, value))?;
        Ok(Self {
            key: if key.is_some() {
                Self::WIDE_RECORD
            } else {
                Self::WIDE_LIST
            },
            value: index,
        })
    }

    fn try_number(record: NumberRecord, ast: &mut Ast) -> Result<Self, Error> {
        use crate::memory::fallible::VecExt;

        let count = ast.number_records.len();
        let index = u32::try_from(count).map_err(|_| Error::memory())?;
        if count >= 8192 && count == ast.number_records.capacity() {
            // The arena holds wide tables. Grow it by half to limit unused slots.
            crate::memory::fallible::reserve_exact(&mut ast.number_records, count + count / 2)?;
        }
        ast.number_records.try_push(record)?;
        Ok(Self {
            key: Self::NUMBER_RECORD,
            value: index,
        })
    }

    #[inline]
    pub(crate) fn number_record(self, ast: &Ast) -> Option<NumberRecord> {
        (self.key == Self::NUMBER_RECORD).then(|| ast.number_records[self.value as usize])
    }

    fn pack_list_number(number: f64, line: u32) -> Option<Self> {
        let narrow = number as f32;
        if f64::from(narrow).to_bits() == number.to_bits() {
            Self::pack_list_bits(Self::LIST_NUMBER, narrow.to_bits(), line)
        } else {
            None
        }
    }

    fn pack_list_string(text: &Lexeme, line: u32) -> Option<Self> {
        let Lexeme::Source {
            start,
            end,
            string_id: 0,
        } = *text
        else {
            return None;
        };
        let length = end - start;
        if start < 1 << 24 && length <= u32::from(u8::MAX) {
            Self::pack_list_bits(Self::LIST_STRING, start << 8 | length, line)
        } else {
            None
        }
    }

    fn pack_list_bits(tag: u32, value: u32, line: u32) -> Option<Self> {
        // The last four encodings also identify ordinary fields and side entries.
        (line < Self::LIST_LINE - 3).then_some(Self {
            key: tag | line,
            value,
        })
    }

    fn set_list_line(&mut self, line: u32) {
        debug_assert!(self.is_packed_list() && line < Self::LIST_LINE - 3);
        self.key = self.key & !Self::LIST_LINE | line;
    }

    #[inline]
    pub(crate) fn is_packed_list(self) -> bool {
        self.key >= Self::LIST_NUMBER && self.key < Self::NUMBER_RECORD
    }

    pub(crate) fn list_literal(self) -> Option<(u32, ListLiteral)> {
        if !self.is_packed_list() {
            return None;
        }
        let value = if self.key < Self::LIST_STRING {
            ListLiteral::Number(f64::from(f32::from_bits(self.value)))
        } else {
            let start = self.value >> 8;
            ListLiteral::String(Lexeme::Source {
                start,
                end: start + (self.value & 255),
                string_id: 0,
            })
        };
        Some((self.key & Self::LIST_LINE, value))
    }

    #[inline]
    pub(crate) fn is_record(self) -> bool {
        self.key < Self::LIST_NUMBER || matches!(self.key, Self::NUMBER_RECORD | Self::WIDE_RECORD)
    }

    #[inline]
    pub(crate) fn parts(self, ast: &Ast) -> (Option<ExprId>, ExprId) {
        debug_assert!(!self.is_packed_list());
        let value = self.value as usize;
        match self.key {
            Self::LIST => (None, value),
            Self::WIDE_RECORD | Self::WIDE_LIST => ast.overflow_fields[value],
            Self::NUMBER_RECORD => unreachable!("literal record has no expression IDs"),
            key => (Some(key as usize), value),
        }
    }
}

#[cfg(test)]
#[test]
fn packed_constructor_list_preserves_numbers_and_source_ranges() {
    let mut field = TableField::pack_list_number(-0.0, 77).unwrap();
    field.set_list_line(78);
    let Some((78, ListLiteral::Number(number))) = field.list_literal() else {
        panic!("expected packed number")
    };
    assert_eq!(number.to_bits(), (-0.0f64).to_bits());
    assert!(TableField::pack_list_number(1.0 / 3.0, 77).is_none());
    assert!(!field.is_record());
    let text = Lexeme::Source {
        start: 5,
        end: 9,
        string_id: 0,
    };
    let field = TableField::pack_list_string(&text, 77).unwrap();
    let Some((77, ListLiteral::String(text))) = field.list_literal() else {
        panic!("expected packed string")
    };
    assert_eq!(text.bytes(b"abcdeword"), b"word");
    assert!(!field.is_record());
}

#[cfg(test)]
#[test]
fn packed_last_field_uses_the_closing_brace_line() {
    use std::fmt::Write;

    let mut source = String::from("local t = {\n");
    for number in 1..=WIDE_CONSTRUCTOR_FIELDS {
        write!(&mut source, "{number},").unwrap();
    }
    source.push_str("9,\n}\n--");
    source.extend(std::iter::repeat_n(' ', COMPACT_CONSTRUCTOR_SOURCE));
    let ast = Parser::with_native_depth(0)
        .unwrap()
        .resume(source.as_bytes(), true)
        .unwrap()
        .unwrap();
    let &[statement] = ast.ids(ast.body) else {
        panic!("expected one statement")
    };
    let Stmt::Local(_, values) = ast.stmts[statement].0 else {
        panic!("expected local declaration")
    };
    let &[table] = ast.ids(values) else {
        panic!("expected one value")
    };
    let Expr::Table(fields, _) = ast.exprs[table].0 else {
        panic!("expected constructor")
    };
    let field = ast.fields(fields).last().unwrap();
    assert!(matches!(
        field.list_literal(),
        Some((3, ListLiteral::Number(9.0)))
    ));
}

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn constructor_fields_keep_full_expression_indices() {
    let mut ast = Ast::default();
    for (key, value) in [
        (None, 42),
        (Some(0), 43),
        (Some(u32::MAX as usize), 44),
        (None, u32::MAX as usize + 1),
        (Some(u32::MAX as usize + 1), u32::MAX as usize + 2),
    ] {
        let field = TableField::try_new(key, value, &mut ast).unwrap();
        assert_eq!(field.is_record(), key.is_some());
        assert_eq!(field.parts(&ast), (key, value));
    }
    assert_eq!(ast.overflow_fields.len(), 3);
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FunctionMetadata {
    pub(crate) template_source: [u32; 2],
    /// Starting line of a reused body, or zero when parsed here.
    pub(crate) template_line: u32,
    pub(crate) stack: u16,
    pub(crate) zero_sign: Option<bool>,
}

const _: () = assert!(size_of::<FunctionMetadata>() == 16);

#[derive(Debug, Default)]
pub(crate) struct Ast {
    pub exprs: crate::memory::AstBuffer<(Expr, SourceSpan)>,
    pub stmts: crate::memory::AstBuffer<(Stmt, u32)>,
    // True if an inserted node may own text. Truncation or moving text
    // into the retained name pool can leave these conservatively set.
    owned_text: u8,
    /// Statement and expression identifier lists.
    pub ids: crate::memory::AstBuffer<usize>,
    pub names: crate::memory::AstBuffer<Lexeme>,
    pub fields: Vec<TableField>,
    overflow_fields: Vec<(Option<ExprId>, ExprId)>,
    number_records: Vec<NumberRecord>,
    pub arms: Vec<(ExprId, Block)>,
    pub body: Block,
    pub end_line: u32,
    /// Extra stores for wide constructors minus nodes owned by child functions.
    pub entry_code_adjustment: isize,
    pub constant_operands: Vec<(ExprId, ConstantOperand)>,
    pub root_zero_sign: Option<bool>,
    pub functions: Vec<FunctionMetadata>,
    pub root_stack: u16,
}

impl Ast {
    #[inline]
    fn try_push_expr(&mut self, value: (Expr, SourceSpan)) -> Result<(), Error> {
        if value.0.owns_text() {
            self.owned_text |= 1;
        }
        self.exprs.try_push(value)
    }

    #[inline]
    fn push_expr(&mut self, value: (Expr, SourceSpan)) {
        if value.0.owns_text() {
            self.owned_text |= 1;
        }
        self.exprs.push(value);
    }

    #[inline]
    fn try_push_stmt(&mut self, value: (Stmt, u32)) -> Result<(), Error> {
        if value.0.owns_text() {
            self.owned_text |= 2;
        }
        self.stmts.try_push(value)
    }

    pub(crate) fn node_count(&self) -> usize {
        self.exprs.len() + self.stmts.len() + 2 * self.number_records.len()
    }

    /// Remove every node, keeping storage for another parse.
    pub(crate) fn clear(&mut self) {
        self.clear_statement();
        self.names.clear();
    }

    /// Recycle a root batch while keeping names used by its function's constant pool.
    fn clear_statement(&mut self) {
        // Source spans and scalar nodes have no owned payload. A typical
        // closed statement batch can retire its arenas without scanning
        // every discriminant. Owned text still follows ordinary Rust drop.
        if self.owned_text & 1 != 0 {
            self.exprs.clear();
        } else {
            debug_assert!(self.exprs.iter().all(|(expr, _)| !expr.owns_text()));
            self.exprs.forget_all();
        }
        if self.owned_text & 2 != 0 {
            self.stmts.clear();
        } else {
            debug_assert!(self.stmts.iter().all(|(stmt, _)| !stmt.owns_text()));
            self.stmts.forget_all();
        }
        self.owned_text = 0;
        self.ids.clear();
        self.fields.clear();
        self.overflow_fields.clear();
        self.number_records.clear();
        self.arms.clear();
        self.body = Span::default();
        self.end_line = 0;
        self.entry_code_adjustment = 0;
        self.constant_operands.clear();
        self.root_zero_sign = None;
        self.functions.clear();
        self.root_stack = 0;
    }
    /// The numeric value of an arithmetic expression without side effects.
    #[inline]
    pub(crate) fn literal_number(&self, id: ExprId) -> Option<f64> {
        let number = match self.exprs[id].0 {
            Expr::Number(value)
            | Expr::Paren(_, value)
            | Expr::Unary(_, _, value)
            | Expr::Binary(_, _, _, _, value) => value,
            _ => return None,
        };
        (!number.is_nan()).then_some(number)
    }

    fn parenthesized(&self, inner: ExprId) -> Expr {
        Expr::Paren(inner, self.literal_number(inner).unwrap_or(f64::NAN))
    }

    fn unary(&self, op: Kind, inner: ExprId) -> Expr {
        let number = if op == Kind::Minus {
            -self.literal_number(inner).unwrap_or(f64::NAN)
        } else {
            f64::NAN
        };
        Expr::Unary(op, inner, number)
    }

    pub(crate) fn ids(&self, span: Span) -> &[usize] {
        &self.ids[span.range()]
    }
    fn add_function(
        &mut self,
        stack: u16,
        zero_sign: Option<bool>,
        template_source: [u32; 2],
        template_line: u32,
    ) -> Result<usize, Error> {
        use crate::memory::fallible::VecExt;

        let index = self.functions.len();
        self.functions.try_push(FunctionMetadata {
            template_source,
            template_line,
            stack,
            zero_sign,
        })?;
        Ok(index)
    }

    fn add_name(&mut self, name: Lexeme) -> Result<usize, Error> {
        let index = self.names.len();
        self.names.try_push(name)?;
        Ok(index)
    }

    pub(crate) fn names(&self, span: Span) -> &[Lexeme] {
        &self.names[span.range()]
    }
    pub(crate) fn fields(&self, span: Span) -> &[TableField] {
        &self.fields[span.range()]
    }
    pub(crate) fn arms(&self, span: Span) -> &[(ExprId, Block)] {
        &self.arms[span.range()]
    }
    pub(crate) fn constant_operand(&self, id: ExprId) -> Option<ConstantOperand> {
        let index = match self.exprs[id].1.operand {
            0 => return None,
            u16::MAX => self
                .constant_operands
                .binary_search_by_key(&id, |&(id, _)| id)
                .ok()?,
            index => usize::from(index - 1),
        };
        Some(self.constant_operands[index].1)
    }
    /// Pool storage, including owned names.
    pub(crate) fn list_bytes(&self) -> usize {
        self.ids.allocated_capacity() * size_of::<usize>()
            + self.names.allocated_capacity() * size_of::<Lexeme>()
            + self.names.iter().map(|n| n.heap_bytes()).sum::<usize>()
            + self.fields.capacity() * size_of::<TableField>()
            + self.overflow_fields.capacity() * size_of::<(Option<ExprId>, ExprId)>()
            + self.number_records.capacity() * size_of::<NumberRecord>()
            + self.arms.capacity() * size_of::<(ExprId, Block)>()
    }
}

/// Move `scratch[mark..]` to the end of `pool`, returning its published span.
/// Lists nest, so the scratch tail always belongs to the innermost open list.
pub(crate) fn publish<T>(
    pool: &mut Vec<T>,
    scratch: &mut Vec<T>,
    mark: usize,
) -> Result<Span, Error> {
    let len = scratch.len() - mark;
    let start = u32::try_from(pool.len()).map_err(|_| Error::memory())?;
    let end = pool.len().checked_add(len).ok_or_else(Error::memory)?;
    u32::try_from(end).map_err(|_| Error::memory())?;
    crate::memory::fallible::reserve(pool, len)?;
    pool.extend(scratch.drain(mark..));
    Ok(Span {
        start,
        len: len as u32,
    })
}

/// Publish a completed list into the optionally scoped syntax arena.
fn publish_syntax<T>(
    pool: &mut crate::memory::AstBuffer<T>,
    scratch: &mut Vec<T>,
    mark: usize,
) -> Result<Span, Error> {
    let len = scratch.len() - mark;
    let start = u32::try_from(pool.len()).map_err(|_| Error::memory())?;
    let end = pool.len().checked_add(len).ok_or_else(Error::memory)?;
    u32::try_from(end).map_err(|_| Error::memory())?;
    pool.move_tail_from(scratch, mark)?;
    Ok(Span {
        start,
        len: len as u32,
    })
}

/// Reference constant operands for deferred loads. String indices borrow
/// existing AST literals, including folded logical expressions.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ConstantOperand {
    Nil,
    Boolean(bool),
    /// The slot records an RK operand. A folded left value can also be known
    /// when the reference must materialize it in a register.
    Number(f64, Option<u8>),
    String(ExprId),
    /// A spelling retained in the name arena after its expression was released.
    RetainedString(usize),
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<ConstantOperand>() == 16);

mod bindings;
mod resources;
mod resume;
/// Chunks up to this size can reuse a parsed numeric source template.
pub(crate) const SOURCE_REUSE_LIMIT: usize = 64 * 1024;

pub(crate) use resume::{Parser, Spare};

pub(crate) enum StatementBatch<'a> {
    Statements(&'a Ast),
    EnterScope(u32),
    LeaveScope,
}

use crate::hash::hash_bytes as hash;

pub(crate) fn parse(source: &[u8]) -> Result<Ast, Error> {
    Parser::try_new()?
        .resume(source, true)
        .map(|ast| ast.expect("closed source cannot request additional input"))
}

#[cfg(test)]
mod allocation_tests;
