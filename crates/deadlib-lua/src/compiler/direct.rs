//! Direct bytecode emission for small closed source chunks.
use super::*;
use crate::lexer::{DirectScanner, DirectToken};

mod effects;
mod scalar;
mod tables;
pub(crate) use effects::ScalarEnvironment;

const MAX_DEPTH: u8 = 48;
const MAX_LOCAL_NAMES: usize = 8;
// Leave headroom below the Lua 5.1 logical register limit. The direct emitter
// reuses registers sooner than the full parser's resource model.
const MAX_DIRECT_REGISTERS: u16 = 96;
// Comparisons use literal operands without reproducing spills from large pools.
const MAX_DIRECT_CONSTANTS: usize = 256;
const MAX_GENERAL_SOURCE: usize = 2048;
// These two flags are private to emission and are cleared before publication.
const BOOLEAN_EDGE: u16 = 4;
pub(super) const HOOK_JUMP: u16 = 5;

/// Normalize a pending branch once, when its final target becomes known.
pub(super) fn resolve_edges(code: &mut [Emission], mut edges: boolean::List, target: usize) {
    while let Some(pc) = edges.take(code) {
        let jump = &mut code[pc];
        if jump.b == BOOLEAN_EDGE {
            jump.b = 0;
        }
        jump.c = target as u32;
    }
}

// The full parser supplies diagnostics when the direct path cannot compile
// a chunk. Only the fixed allocation error needs to escape this parser.
#[derive(Clone, Copy)]
enum DirectError {
    Memory,
    Fallback,
}

type ParseResult<T> = Result<T, DirectError>;

impl From<Error> for DirectError {
    #[cold]
    #[inline(never)]
    fn from(error: Error) -> Self {
        if error.kind() == ErrorKind::Memory {
            debug_assert_eq!(error, Error::memory());
            Self::Memory
        } else {
            Self::Fallback
        }
    }
}

/// Emit a closed chunk while parsing simple statements and precedence expressions.
/// The ordinary parser handles syntax and resource checks this path cannot model.
pub(crate) fn compile_direct(
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
) -> Result<Option<Program>, Error> {
    match compile_direct_mode::<false, false>(source, name, spare, false, 0, None)? {
        Some(DirectOutput::Program(program)) => Ok(Some(program)),
        None => Ok(None),
        Some(DirectOutput::Scalar(_)) => unreachable!("published direct chunk"),
    }
}

/// A fully parsed short source may be executed before publishing its code
/// when every operation is known to be a side-effect-free scalar operation.
/// Otherwise publish the emitted root as usual, without parsing twice.
pub(crate) fn evaluate_direct_scalar(
    source: &[u8],
    spare: &mut Spare,
    builtin_assert: bool,
    register_room: usize,
) -> Result<Option<DirectOutput>, Error> {
    compile_direct_mode::<true, false>(
        source,
        ChunkName::Bytes(source),
        spare,
        builtin_assert,
        register_room,
        None,
    )
}

pub(crate) fn evaluate_direct_effects(
    source: &[u8],
    spare: &mut Spare,
    env: &mut dyn ScalarEnvironment,
    room: usize,
) -> Result<Option<DirectOutput>, Error> {
    compile_direct_mode::<true, true>(
        source,
        ChunkName::Bytes(source),
        spare,
        false,
        room,
        Some(env),
    )
}

pub(crate) enum DirectOutput {
    Program(Program),
    Scalar(Option<crate::Value>),
}

fn compile_direct_mode<const EVALUATE: bool, const EFFECTS: bool>(
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    builtin_assert: bool,
    register_room: usize,
    effects: Option<&mut dyn ScalarEnvironment>,
) -> Result<Option<DirectOutput>, Error> {
    let effect_locale = if EFFECTS {
        Some(crate::locale::revision())
    } else {
        None
    };
    if source.len() > u32::MAX as usize {
        return Ok(None);
    }
    let short_arithmetic = source.len() < 256 && {
        let start = source.trim_ascii_start();
        let begins = |keyword| {
            start
                .strip_prefix(keyword)
                .and_then(|tail| tail.first())
                .is_some_and(u8::is_ascii_whitespace)
        };
        (begins(b"local".as_slice())
            && (source.len() < 128
                || source
                    .iter()
                    .any(|&byte| matches!(byte, b'+' | b'-' | b'*' | b'/' | b'%' | b'^'))))
            || (source.len() < 128 && begins(b"return".as_slice()))
    };
    let small_table = source.len() < 128 && !short_arithmetic;
    if small_table && !source.contains(&b'{') {
        return Ok(None);
    }
    let mut scanner = DirectScanner::default();
    let mut token = DirectToken::default();
    match scanner.next(source, &mut token) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::Memory => return Err(error),
        Err(_) => return Ok(None),
    }
    // A long first name adds one token, regardless of its byte length.
    // Bound the general direct grammar by the unread source after that name.
    let remaining = source.len().saturating_sub(scanner.position());
    let large_numeric_table = source.len() > MAX_GENERAL_SOURCE
        && (token.kind != Kind::Name || remaining > MAX_GENERAL_SOURCE);
    if large_numeric_table
        && (token.kind != Kind::Name
            || !source[scanner.position()..]
                .trim_ascii_start()
                .strip_prefix(b"=")
                .is_some_and(|tail| tail.trim_ascii_start().starts_with(b"{")))
    {
        return Ok(None);
    }
    if !matches!(
        token.kind,
        Kind::Local | Kind::Name | Kind::If | Kind::While | Kind::Repeat | Kind::Do | Kind::Eof
    ) && !(token.kind == Kind::Return && (short_arithmetic || source.contains(&b'{')))
    {
        return Ok(None);
    }
    // The general compiler can share bytecode across large literal tables.
    // Each numeric literal in those tables has its own field delimiter.
    if token.kind == Kind::Return
        && source.len() >= 2 * MIN_SHARED_TABLE_LITERALS
        && source
            .iter()
            .filter(|&&byte| matches!(byte, b',' | b';' | b']' | b'}'))
            .nth(MIN_SHARED_TABLE_LITERALS - 1)
            .is_some()
    {
        return Ok(None);
    }
    let ast = Ast::default();
    let mut function = match spare.functions.pop() {
        Some(function) => function,
        None => fallible::boxed(Function::default())?,
    };
    function.vararg = true;
    function.constants.retain_source(source, name);
    let mut names = std::mem::take(&mut spare.names);
    names.clear();
    let mut parser = Frontend {
        compiler: Compiler {
            ast: &ast,
            source,
            function,
            parents: Vec::new(),
            spare: Vec::new(),
            names,
            prototypes: crate::memory::AstBuffer::default(),
            templates: templates::Templates::default(),
            numeric_templates: numeric_templates::NumericTemplates::default(),
            template_locale: None,
            tasks: crate::memory::AstBuffer::default(),
            assignment_targets: crate::memory::AstBuffer::default(),
            result: 0,
            boolean: boolean::Boolean::default(),
            line: 1,
            binder: None,
        },
        scanner,
        token,
        short_arithmetic,
        debug_stack: 0,
        previous_line: 1,
        last_label: None,
        nil_run: None,
        has_table: false,
        needs_table: small_table,
        global_names: [ShortGlobal::default(); 8],
    };
    let mut emitted = match parser.emit_root(large_numeric_table) {
        Ok(()) => true,
        Err(DirectError::Memory) => return Err(Error::memory()),
        Err(DirectError::Fallback) => false,
    };
    let executed = if EVALUATE && emitted {
        if EFFECTS {
            let value = effects::evaluate(
                &parser.compiler.function,
                effects.expect("transaction environment"),
                register_room,
            );
            if effect_locale == Some(crate::locale::revision()) {
                value
            } else {
                emitted = false;
                None
            }
        } else if short_arithmetic {
            scalar::evaluate(&parser.compiler.function, builtin_assert, register_room)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(value) = executed {
        let mut compiler = parser.compiler;
        compiler.function.reset();
        spare.functions.try_push(compiler.function)?;
        spare.names = compiler.names;
        return Ok(Some(DirectOutput::Scalar(value)));
    }
    if EFFECTS && effect_locale != Some(crate::locale::revision()) {
        emitted = false;
    }
    let entry = if emitted {
        match parser.publish(&mut spare.code, large_numeric_table) {
            Ok(entry) => Some(entry),
            Err(DirectError::Memory) => return Err(Error::memory()),
            Err(DirectError::Fallback) => None,
        }
    } else {
        None
    };
    let mut compiler = parser.compiler;
    if entry.is_none() {
        compiler.function.reset();
    }
    spare.functions.try_push(compiler.function)?;
    spare.names = compiler.names;
    let Some((entry, name_storage)) = entry else {
        return Ok(None);
    };
    let program = Program::try_new_reusing_name(
        compiler.prototypes.try_into_owned()?,
        entry,
        name,
        name_storage,
    )?;
    debug_assert!(
        program.verify().is_ok(),
        "direct verification rejected: {:?}",
        program.verify()
    );
    Ok(Some(DirectOutput::Program(program)))
}

#[derive(Clone, Copy)]
enum Value {
    Nil(u32),
    Constant(u32, bool),
    Number(f64),
    Binary(Op, u16, u16, u32),
    Local(u8),
    Global(u32),
    Register(u8),
    Call(u8, usize),
    Comparison(u8, bool),
    Not(u8, u32),
}

#[derive(Clone, Copy)]
struct Expression {
    value: Value,
    yes: boolean::List,
    no: boolean::List,
}

impl From<Value> for Expression {
    fn from(value: Value) -> Self {
        Self {
            value,
            yes: boolean::List::default(),
            no: boolean::List::default(),
        }
    }
}

/// A small direct-mapped spelling cache. Eight bytes and their exact length
/// identify a short name without hashing or visiting the constant pool again.
#[derive(Clone, Copy, Default)]
struct ShortGlobal {
    head: u64,
    length: u32,
    one_based: u32,
}

struct Frontend<'a> {
    compiler: Compiler<'a, 'a>,
    scanner: DirectScanner,
    token: DirectToken,
    short_arithmetic: bool,
    debug_stack: u16,
    previous_line: u32,
    last_label: Option<usize>,
    nil_run: Option<(usize, u8, u8)>,
    has_table: bool,
    needs_table: bool,
    global_names: [ShortGlobal; 8],
}

impl Frontend<'_> {
    fn emit_root(&mut self, large_numeric_table: bool) -> ParseResult<()> {
        if large_numeric_table {
            self.numeric_table_assignment()?;
        } else {
            self.block(0)?;
        }
        let function = &self.compiler.function;
        if self.token.kind != Kind::Eof
            || function.max > MAX_DIRECT_REGISTERS
            || (!large_numeric_table && function.constants.len() > MAX_DIRECT_CONSTANTS)
            || (self.needs_table && !self.has_table)
        {
            return Err(DirectError::Fallback);
        }
        self.compiler.line = self.previous_line;
        self.compiler.function.debug_stack = if self.has_table {
            self.debug_stack.max(2)
        } else {
            self.debug_stack
        };
        self.compiler.emit_direct(Op::Return, 0, 0, 0)?;
        Ok(())
    }

    fn publish(
        &mut self,
        pool: &mut buffers::Pool,
        large_numeric_table: bool,
    ) -> ParseResult<(u32, Box<[u8]>)> {
        if large_numeric_table && self.compiler.function.code.len() >= 1024 {
            return self.finish_numeric_table(pool);
        }
        Ok(self.compiler.finish_with_buffers(Some(pool))?)
    }

    #[cold]
    #[inline(never)]
    fn finish_numeric_table(&mut self, pool: &mut buffers::Pool) -> ParseResult<(u32, Box<[u8]>)> {
        let count = self.compiler.function.code.len();
        let words = count * (size_of::<Instruction>() / size_of::<u32>());
        let mut slots = self.compiler.function.constants.take_lookup_slots();
        // Constant lookup is finished. Use its index to stage the code
        // column while the emission allocation becomes the output block.
        let result = if fallible::reserve_exact(&mut slots, words).is_ok() {
            let scratch = crate::memory::PackedCode::scratch_words(count, &mut slots);
            self.compiler
                .finish_with_storage::<true, true>(Some(pool), scratch)
        } else {
            self.compiler.finish_with_buffers(Some(pool))
        };
        self.compiler.function.constants.restore_lookup_slots(slots);
        Ok(result?)
    }

    fn alloc(&mut self) -> ParseResult<u8> {
        let register = self.compiler.alloc(1)?;
        self.debug_stack = self.debug_stack.max(self.compiler.function.next);
        Ok(register)
    }

    fn advance(&mut self) -> ParseResult<()> {
        self.previous_line = self.token.end_line;
        Ok(self.scanner.next(self.compiler.source, &mut self.token)?)
    }

    fn take(&mut self, kind: Kind) -> ParseResult<bool> {
        if self.token.kind != kind {
            return Ok(false);
        }
        self.advance()?;
        Ok(true)
    }

    fn expect(&mut self, kind: Kind) -> ParseResult<()> {
        if !self.take(kind)? {
            return Err(DirectError::Fallback);
        }
        Ok(())
    }

    fn name(&mut self) -> ParseResult<Lexeme> {
        if self.token.kind != Kind::Name {
            return Err(DirectError::Fallback);
        }
        let name = self.scanner.take_text(self.token);
        self.advance()?;
        Ok(name)
    }

    fn lookup(&mut self, spelling: &Lexeme) -> ParseResult<Value> {
        let c = &mut self.compiler;
        let name = spelling.bytes(c.source);
        let head = name_head(name);
        if let Some(local) = c
            .function
            .locals
            .iter()
            .rev()
            .find(|local| local.name.equals(&c.names, name, head))
        {
            return Ok(Value::Local(local.reg));
        }
        if name.len() <= 8 {
            let slot = (head.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 61) as usize;
            let cached = self.global_names[slot];
            if cached.one_based != 0 && cached.head == head && cached.length as usize == name.len()
            {
                return Ok(Value::Global(cached.one_based - 1));
            }
            let index = c.string_constant(spelling)?;
            if let Some(one_based) = index.checked_add(1) {
                self.global_names[slot] = ShortGlobal {
                    head,
                    length: name.len() as u32,
                    one_based,
                };
            }
            return Ok(Value::Global(index));
        }
        Ok(Value::Global(c.string_constant(spelling)?))
    }

    fn write_value(&mut self, value: Value, dst: u8) -> ParseResult<()> {
        if let Value::Number(number) = value {
            let index = self.number_constant(number)?;
            self.compiler.emit_direct(Op::Load, dst, 0, index)?;
            return Ok(());
        }
        let c = &mut self.compiler;
        match value {
            Value::Nil(_) => self.load_nil(dst)?,
            Value::Binary(op, left, right, line) => {
                let discharge = c.line;
                c.line = line;
                if comparison(op) {
                    // The predicate is outside the Lua-visible stack. A count
                    // hook between the comparison and materialization must
                    // still observe the previous value of the destination.
                    let saved = c.function.next;
                    let predicate = c.alloc(1)?;
                    c.emit_direct(op, predicate, left, u32::from(right))?;
                    c.reset(saved);
                    c.line = discharge;
                    c.emit_direct(Op::Bool, dst, u16::from(predicate), 0)?;
                } else {
                    c.emit_direct(op, dst, left, u32::from(right))?;
                }
            }
            Value::Constant(index, _) => {
                c.emit_direct(Op::Load, dst, 0, index)?;
            }
            Value::Global(index) => {
                c.emit_direct(Op::GetGlobal, dst, 0, index)?;
            }
            Value::Comparison(reg, negate) => {
                c.line = self.previous_line;
                c.emit_direct(Op::Bool, dst, u16::from(reg), u32::from(negate))?;
            }
            Value::Not(reg, line) => {
                c.line = line;
                c.emit_direct(Op::Not, dst, u16::from(reg), 0)?;
            }
            Value::Local(reg) | Value::Register(reg) | Value::Call(reg, _) if reg != dst => {
                c.emit_direct(Op::Move, dst, u16::from(reg), 0)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn number_constant(&mut self, number: f64) -> ParseResult<u32> {
        let c = &mut self.compiler;
        if number == 0.0 && c.function.zero_sign.is_none() {
            c.function.zero_sign = Some(number.is_sign_negative());
        }
        Ok(c.constant(Constant::Number(number))?)
    }

    fn load_nil(&mut self, dst: u8) -> ParseResult<()> {
        let c = &mut self.compiler;
        let pc = c.function.code.len();
        // Lua merges neighboring LOADNIL ranges when there is no branch
        // entry between them. Keep the extra physical write invisible.
        let previous = self.nil_run.filter(|&(end, first, last)| {
            end == pc
                && self.last_label != Some(pc)
                && first <= dst
                && dst <= last.saturating_add(1)
        });
        if self.last_label == Some(pc) {
            let id = c.constant(Constant::Nil)?;
            c.emit_direct(Op::Load, dst, 0, id)?;
        } else {
            c.load(dst, Constant::Nil)?;
        }
        if let Some((_, first, last)) = previous {
            c.debug_line(0)?;
            self.nil_run = Some((pc + 1, first, last.max(dst)));
        } else if c.function.line_pairs.hook(c.function.code[pc].metadata) != 0 {
            self.nil_run = Some((pc + 1, dst, dst));
        } else {
            self.nil_run = None;
        }
        Ok(())
    }

    fn operand(&mut self, expression: Expression, dst: u8) -> ParseResult<u16> {
        if !expression.yes.is_empty() || !expression.no.is_empty() {
            self.write(expression, dst)?;
            return Ok(u16::from(dst));
        }
        Ok(match expression.value {
            Value::Nil(index) | Value::Constant(index, _) => (RK + index) as u16,
            Value::Number(number) => (RK + self.number_constant(number)?) as u16,
            Value::Binary(..) => return Err(DirectError::Fallback),
            Value::Local(reg) | Value::Register(reg) | Value::Call(reg, _) => u16::from(reg),
            Value::Global(_) | Value::Comparison(..) | Value::Not(..) => {
                self.write_value(expression.value, dst)?;
                u16::from(dst)
            }
        })
    }

    /// Selects one arm while letting the opposite arm fall through.
    fn branch(
        &mut self,
        mut expression: Expression,
        work: u8,
        taken_when: bool,
        line: u32,
    ) -> ParseResult<boolean::List> {
        let (reg, invert, flags) = match expression.value {
            Value::Comparison(reg, invert) => (reg, invert, COMPARE_BRANCH),
            Value::Not(reg, _) => (reg, true, BOOLEAN_EDGE),
            Value::Local(reg) | Value::Register(reg) | Value::Call(reg, _) => (reg, false, 0),
            Value::Nil(_) | Value::Constant(_, false) if taken_when => {
                let (taken, fallthrough) = edges(expression, taken_when);
                self.patch_edges(fallthrough, self.compiler.function.code.len());
                return Ok(taken);
            }
            Value::Constant(_, true) if !taken_when => {
                let (taken, fallthrough) = edges(expression, taken_when);
                self.patch_edges(fallthrough, self.compiler.function.code.len());
                return Ok(taken);
            }
            value => {
                self.compiler.line = line;
                self.write_value(value, work)?;
                (work, false, 0)
            }
        };
        let op = if taken_when ^ invert {
            Op::JumpTrue
        } else {
            Op::JumpFalse
        };
        let c = &mut self.compiler;
        c.line = line;
        let pc = c.emit_direct(op, reg, flags, 0)?;
        if flags == COMPARE_BRANCH {
            c.debug_line(0)?;
        }
        c.list_push(
            if taken_when {
                &mut expression.yes
            } else {
                &mut expression.no
            },
            pc,
        );
        let (taken, fallthrough) = edges(expression, taken_when);
        self.patch_edges(fallthrough, self.compiler.function.code.len());
        Ok(taken)
    }

    fn patch_edges(&mut self, list: boolean::List, target: usize) {
        self.last_label = self.last_label.max(Some(target));
        let f = &mut *self.compiler.function;
        if target == f.code.len() {
            f.pending_jumps.join(&mut f.code, list);
        } else {
            resolve_edges(&mut f.code, list, target);
        }
    }

    fn source_jump(&mut self) -> ParseResult<boolean::List> {
        let c = &mut self.compiler;
        let mut exits = std::mem::take(&mut c.function.pending_jumps);
        let pc = c.emit_direct(Op::Jump, 0, HOOK_JUMP, 0)?;
        c.list_push(&mut exits, pc);
        Ok(exits)
    }

    fn finish_loop(&mut self) {
        let f = &mut *self.compiler.function;
        let (_, exits) = f.loops.pop().expect("a direct loop is open");
        self.patch_edges(exits, self.compiler.function.code.len());
    }

    fn require_edge_values(&self, mut list: boolean::List, dst: u8) -> (bool, bool) {
        let code = &self.compiler.function.code;
        let (mut boolean, mut copy) = (false, false);
        while let Some(pc) = list.take(code) {
            if code[pc].b != 0 {
                boolean = true;
            } else if code[pc].a != dst {
                copy = true;
            }
        }
        (boolean, copy)
    }

    fn write(&mut self, mut expression: Expression, dst: u8) -> ParseResult<()> {
        if expression.yes.is_empty() && expression.no.is_empty() {
            return self.write_value(expression.value, dst);
        }
        let comparison = matches!(expression.value, Value::Comparison(..));
        self.compiler.line = self.previous_line;
        if let Value::Comparison(reg, invert) = expression.value {
            let op = if invert { Op::JumpFalse } else { Op::JumpTrue };
            let c = &mut self.compiler;
            let pc = c.emit_direct(op, reg, COMPARE_BRANCH, 0)?;
            c.debug_line(0)?;
            c.list_push(&mut expression.yes, pc);
        } else {
            self.write_value(expression.value, dst)?;
        }
        let (bool_no, copy_no) = self.require_edge_values(expression.no, dst);
        let (bool_yes, copy_yes) = self.require_edge_values(expression.yes, dst);
        let materialize = bool_no || bool_yes || comparison;
        let copy = copy_no || copy_yes;
        let skip = if !comparison && materialize {
            self.source_jump()?
        } else if !comparison && copy {
            let mut skip = boolean::List::default();
            let pc = self.compiler.emit_direct(Op::Jump, 0, 0, 0)?;
            self.compiler.debug_line(0)?;
            self.compiler.list_push(&mut skip, pc);
            skip
        } else {
            boolean::List::default()
        };
        let mut exits = boolean::List::default();
        let (no, yes) = if materialize {
            let no = self.compiler.function.code.len();
            self.compiler.load(dst, Constant::Boolean(false))?;
            let over_true = self.compiler.emit_direct(Op::Jump, 0, BOOLEAN_SKIP, 0)?;
            self.compiler.debug_line(0)?;
            let yes = self.compiler.function.code.len();
            self.compiler.load(dst, Constant::Boolean(true))?;
            self.compiler.patch(over_true);
            if copy {
                let pc = self.compiler.emit_direct(Op::Jump, 0, 0, 0)?;
                self.compiler.debug_line(0)?;
                self.compiler.list_push(&mut exits, pc);
            }
            (no, yes)
        } else {
            (0, 0)
        };
        for (mut list, label) in [(expression.no, no), (expression.yes, yes)] {
            while let Some(pc) = list.take(&self.compiler.function.code) {
                let i = self.compiler.function.code[pc].instruction;
                if i.b != 0 {
                    let jump = &mut self.compiler.function.code[pc];
                    if jump.b == BOOLEAN_EDGE {
                        jump.b = 0;
                    }
                    jump.c = label as u32;
                } else if i.a == dst {
                    self.compiler.list_push(&mut exits, pc);
                } else {
                    self.compiler.patch(pc);
                    self.compiler
                        .emit_direct(Op::Move, dst, u16::from(i.a), 0)?;
                    self.compiler.debug_line(0)?;
                    let exit = self.compiler.emit_direct(Op::Jump, 0, 0, 0)?;
                    self.compiler.debug_line(0)?;
                    self.compiler.list_push(&mut exits, exit);
                }
            }
        }
        let end = self.compiler.function.code.len();
        self.compiler.list_join(&mut exits, skip);
        self.patch_edges(exits, end);
        Ok(())
    }

    fn call(
        &mut self,
        name: &Lexeme,
        value: Value,
        dst: u8,
        wanted: u32,
        depth: u8,
        method: bool,
    ) -> ParseResult<Value> {
        let call_line = self.token.line;
        if self.token.kind == Kind::LParen && call_line != self.previous_line {
            return Err(DirectError::Fallback);
        }
        let saved = self.compiler.function.next;
        self.write_value(value, dst)?;
        if method {
            let receiver = self.alloc()?;
            self.compiler
                .emit_direct(Op::Move, receiver, u16::from(dst), 0)?;
            let key = self.compiler.alloc(1)?;
            self.compiler.load_string(key, name)?;
            self.compiler.function.debug_hidden[usize::from(key) / 64] |= 1u64 << (key % 64);
            self.compiler
                .emit_direct(Op::GetTable, dst, u16::from(receiver), u32::from(key))?;
            self.compiler.reset(u16::from(key));
        }
        let mut argc = 0;
        if self.token.kind == Kind::LBrace {
            let arg = self.alloc()?;
            self.table(arg, depth + 1)?;
            argc = 1;
        } else {
            self.expect(Kind::LParen)?;
        }
        if argc == 0 && !self.take(Kind::RParen)? {
            loop {
                let arg = self.alloc()?;
                let value = self.expression(arg, 0, depth + 1)?;
                argc += 1;
                if self.take(Kind::Comma)? {
                    self.compiler.line = self.previous_line;
                    self.write(value, arg)?;
                    continue;
                }
                self.expect(Kind::RParen)?;
                if let Value::Call(_, pc) = value.value {
                    self.compiler.function.code[pc].c = OPEN;
                    argc = OPEN_ARGS;
                } else {
                    self.compiler.line = self.previous_line;
                    self.write(value, arg)?;
                }
                break;
            }
        }
        let c = &mut self.compiler;
        c.line = call_line;
        let (name, kind) = if method {
            if argc != OPEN_ARGS {
                argc += 1;
            }
            (CallName::Text(name.bytes(c.source)), NameKind::Method)
        } else {
            match value {
                Value::Global(index) => (
                    CallName::Stored(DebugName::constant(index)),
                    NameKind::Global,
                ),
                Value::Local(_) => (CallName::Text(name.bytes(c.source)), NameKind::Local),
                Value::Register(_) => (CallName::Text(name.bytes(c.source)), NameKind::Field),
                _ => unreachable!("direct call name"),
            }
        };
        c.record_call_site(name, kind, dst)?;
        let pc = c.emit_direct(Op::Call, dst, argc, wanted)?;
        c.reset(saved);
        Ok(Value::Call(dst, pc))
    }

    fn name_expression(
        &mut self,
        mut name: Lexeme,
        dst: u8,
        line: u32,
        depth: u8,
    ) -> ParseResult<Value> {
        let mut value = self.lookup(&name)?;
        self.compiler.line = line;
        while self.take(Kind::Dot)? {
            self.needs_table = true;
            let table = match value {
                Value::Local(reg) => reg,
                _ => {
                    self.write_value(value, dst)?;
                    dst
                }
            };
            name = self.name()?;
            let key = self.compiler.string_constant(&name)?;
            self.compiler.line = self.previous_line;
            self.compiler
                .emit_direct(Op::GetTable, dst, u16::from(table), RK + key)?;
            value = Value::Register(dst);
        }
        if self.take(Kind::Colon)? {
            self.needs_table = true;
            let method = self.name()?;
            return self.call(&method, value, dst, 1, depth, true);
        }
        if matches!(self.token.kind, Kind::LParen | Kind::LBrace) {
            return self.call(&name, value, dst, 1, depth, false);
        }
        Ok(value)
    }

    fn primary_into(&mut self, dst: u8, depth: u8, result: &mut Expression) -> ParseResult<()> {
        let line = self.token.line;
        let value = match self.token.kind {
            Kind::Name => {
                let name = self.name()?;
                *result = self.name_expression(name, dst, line, depth)?.into();
                return Ok(());
            }
            Kind::LBrace => {
                *result = self.table(dst, depth)?.into();
                return Ok(());
            }
            Kind::LParen => {
                self.advance()?;
                self.expression_into(dst, 0, depth + 1, result)?;
                let expression = &mut *result;
                self.expect(Kind::RParen)?;
                if matches!(expression.value, Value::Binary(op, ..) if comparison(op)) {
                    // Parentheses give the inner comparison its own debug
                    // line, even when an outer consumer changes that line.
                    return Err(DirectError::Fallback);
                }
                if let Value::Call(reg, _) = expression.value {
                    expression.value = Value::Register(reg);
                }
                return Ok(());
            }
            Kind::Not => {
                self.advance()?;
                self.expression_into(dst, 7, depth + 1, result)?;
                let expression = &mut *result;
                expression.value = match expression.value {
                    Value::Comparison(reg, negate) => Value::Comparison(reg, !negate),
                    Value::Binary(..) => return Err(DirectError::Fallback),
                    Value::Nil(_) | Value::Constant(_, false) => {
                        let id = self.compiler.constant(Constant::Boolean(true))?;
                        Value::Constant(id, true)
                    }
                    Value::Constant(_, true) | Value::Number(_) => {
                        let id = self.compiler.constant(Constant::Boolean(false))?;
                        Value::Constant(id, false)
                    }
                    Value::Local(reg) | Value::Call(reg, _) | Value::Register(reg) => {
                        Value::Not(reg, self.previous_line)
                    }
                    value => {
                        self.write_value(value, dst)?;
                        Value::Not(dst, self.previous_line)
                    }
                };
                let code = &mut self.compiler.function.code;
                for mut list in [expression.no, expression.yes] {
                    while let Some(pc) = list.take(code) {
                        if code[pc].b == 0 {
                            code[pc].b = BOOLEAN_EDGE;
                        }
                    }
                }
                std::mem::swap(&mut expression.no, &mut expression.yes);
                return Ok(());
            }
            Kind::Minus if self.short_arithmetic => {
                self.advance()?;
                self.expression_into(dst, 7, depth + 1, result)?;
                let value = *result;
                return match value.value {
                    Value::Number(number) => {
                        *result = Value::Number(-number).into();
                        Ok(())
                    }
                    _ => Err(DirectError::Fallback),
                };
            }
            Kind::Number if self.short_arithmetic => {
                let number = self.token.number();
                if number.is_nan() {
                    return Err(DirectError::Fallback);
                }
                self.advance()?;
                self.compiler.line = self.previous_line;
                *result = Value::Number(number).into();
                return Ok(());
            }
            Kind::Nil => self.compiler.constant(Constant::Nil)?,
            Kind::True => self.compiler.constant(Constant::Boolean(true))?,
            Kind::False => self.compiler.constant(Constant::Boolean(false))?,
            Kind::Number => {
                let number = self.token.number();
                self.needs_table |= number == 0.0;
                self.number_constant(number)?
            }
            Kind::String => {
                let text = self.scanner.take_text(self.token);
                self.compiler.string_constant(&text)?
            }
            _ => return Err(DirectError::Fallback),
        };
        let literal = match self.token.kind {
            Kind::Nil => Value::Nil(value),
            Kind::False => Value::Constant(value, false),
            _ => Value::Constant(value, true),
        };
        self.advance()?;
        self.compiler.line = self.previous_line;
        *result = literal.into();
        Ok(())
    }

    fn expression(&mut self, dst: u8, limit: u8, depth: u8) -> ParseResult<Expression> {
        let mut result = Value::Register(dst).into();
        self.expression_into(dst, limit, depth, &mut result)?;
        Ok(result)
    }

    fn expression_into(
        &mut self,
        dst: u8,
        limit: u8,
        depth: u8,
        result: &mut Expression,
    ) -> ParseResult<Option<(u8, u8, Op)>> {
        if depth >= MAX_DEPTH {
            return Err(DirectError::Fallback);
        }
        self.primary_into(dst, depth, result)?;
        self.expression_tail_into(result, dst, limit, depth)
    }

    fn expression_tail(
        &mut self,
        mut left: Expression,
        dst: u8,
        limit: u8,
        depth: u8,
    ) -> ParseResult<Expression> {
        self.expression_tail_into(&mut left, dst, limit, depth)?;
        Ok(left)
    }

    fn expression_tail_into(
        &mut self,
        left: &mut Expression,
        dst: u8,
        limit: u8,
        depth: u8,
    ) -> ParseResult<Option<(u8, u8, Op)>> {
        let mut operator = binary(self.token.kind);
        while let Some((precedence, right_power, op)) = operator {
            if precedence <= limit {
                break;
            }
            let kind = self.token.kind;
            self.advance()?;
            if matches!(
                op,
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow
            ) {
                if !self.short_arithmetic {
                    return Err(DirectError::Fallback);
                }
                let mut right = Value::Register(dst).into();
                operator = self.expression_into(dst, right_power, depth + 1, &mut right)?;
                if let (Value::Number(x), Value::Number(y)) = (left.value, right.value) {
                    let number = crate::optimizer::fold_arithmetic(kind, x, y)
                        .ok_or_else(|| DirectError::Fallback)?;
                    *left = Value::Number(number).into();
                } else {
                    let right = self.arithmetic_operand(right)?;
                    let lhs = self.arithmetic_operand(*left)?;
                    *left = Value::Binary(op, lhs, right, self.previous_line).into();
                }
            } else if matches!(op, Op::JumpFalse | Op::JumpTrue) {
                if self.short_arithmetic {
                    return Err(DirectError::Fallback);
                }
                let taken_when = op == Op::JumpTrue;
                let pending = self.branch(*left, dst, taken_when, self.previous_line)?;
                operator = self.expression_into(dst, right_power, depth + 1, left)?;
                self.compiler.list_join(
                    if taken_when {
                        &mut left.yes
                    } else {
                        &mut left.no
                    },
                    pending,
                );
                if let Value::Call(reg, _) = left.value {
                    left.value = Value::Register(reg);
                }
            } else if self.short_arithmetic {
                let lhs = self.arithmetic_operand(*left)?;
                operator = self.expression_into(dst, right_power, depth + 1, left)?;
                let rhs = self.arithmetic_operand(*left)?;
                self.compiler.line = self.previous_line;
                *left = Value::Binary(op, lhs, rhs, self.previous_line).into();
            } else {
                let lhs = self.operand(*left, dst)?;
                let saved = self.compiler.function.next;
                let temp = if lhs == u16::from(dst) {
                    self.alloc()?
                } else {
                    dst
                };
                operator = self.expression_into(temp, right_power, depth + 1, left)?;
                let rhs = self.operand(*left, temp)?;
                let c = &mut self.compiler;
                c.line = self.previous_line;
                c.emit_direct(op, dst, lhs, u32::from(rhs))?;
                c.reset(saved);
                *left = Value::Comparison(dst, false).into();
            }
        }
        Ok(operator)
    }

    fn arithmetic_operand(&mut self, expression: Expression) -> ParseResult<u16> {
        match expression.value {
            Value::Local(register) => Ok(u16::from(register)),
            Value::Number(number) => Ok((RK + self.number_constant(number)?) as u16),
            _ => Err(DirectError::Fallback),
        }
    }

    fn block(&mut self, depth: u8) -> ParseResult<()> {
        if depth >= MAX_DEPTH {
            return Err(DirectError::Fallback);
        }
        while !matches!(
            self.token.kind,
            Kind::Eof | Kind::End | Kind::Else | Kind::ElseIf | Kind::Until
        ) {
            self.compiler.line = self.token.line;
            if self.short_arithmetic
                && !matches!(self.token.kind, Kind::Local | Kind::Name | Kind::Return)
            {
                return Err(DirectError::Fallback);
            }
            let terminal = match self.token.kind {
                Kind::Local => {
                    self.local(depth)?;
                    false
                }
                Kind::Name => {
                    self.assignment_or_call(depth)?;
                    false
                }
                Kind::If => {
                    self.if_statement(depth)?;
                    false
                }
                Kind::While => {
                    self.while_statement(depth)?;
                    false
                }
                Kind::Repeat => {
                    self.repeat_statement(depth)?;
                    false
                }
                Kind::Do => {
                    self.advance()?;
                    self.scoped_block(depth)?;
                    self.expect(Kind::End)?;
                    false
                }
                Kind::Return => {
                    self.needs_table |= !self.short_arithmetic;
                    self.fixed_return(depth)?;
                    true
                }
                Kind::Break => {
                    if self.compiler.function.loops.is_empty() {
                        return Err(DirectError::Fallback);
                    }
                    self.advance()?;
                    self.compiler.line = self.previous_line;
                    let exits = self.source_jump()?;
                    let f = &mut *self.compiler.function;
                    f.loops.last_mut().unwrap().1.join(&mut f.code, exits);
                    true
                }
                _ => return Err(DirectError::Fallback),
            };
            self.take(Kind::Semi)?;
            if terminal {
                break;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn fixed_return(&mut self, depth: u8) -> ParseResult<()> {
        self.advance()?;
        if matches!(self.token.kind, Kind::Semi | Kind::Eof) {
            self.compiler.line = self.previous_line;
            self.compiler.emit_direct(Op::Return, 0, 0, 0)?;
            return Ok(());
        }
        let saved = self.compiler.function.next;
        let max = self.compiler.function.max;
        let stack = self.debug_stack;
        let base = self.alloc()?;
        let first = self.expression(base, 0, depth)?;
        if self.has_table
            && self.token.kind != Kind::Comma
            && let Value::Call(_, pc) = first.value
        {
            let call = &mut self.compiler.function.code[pc];
            call.op = Op::TailCall;
            call.c = 0;
            self.compiler.line = self.compiler.function.line_pairs.line(call.metadata);
            let ret = self.compiler.emit_direct(Op::Return, base, 0, OPEN)?;
            self.compiler
                .function
                .set_code_line(ret, self.previous_line)?;
            self.compiler.reset(saved);
            return Ok(());
        }
        if self.token.kind != Kind::Comma
            && let Value::Local(register) = first.value
        {
            // A single local result reads its existing slot. The expression
            // parser reserved a destination before it knew the result form.
            self.compiler.reset(saved);
            self.compiler.function.max = max;
            self.debug_stack = stack;
            self.compiler.line = self.previous_line;
            self.compiler.emit_direct(Op::Return, register, 0, 1)?;
            return Ok(());
        }

        let (mut value, mut destination, mut count) = (first, base, 1);
        loop {
            if matches!(value.value, Value::Call(..)) {
                return Err(DirectError::Fallback);
            }
            let line = self.previous_line;
            self.compiler.line = if self.token.kind == Kind::Comma {
                self.token.end_line
            } else {
                line
            };
            self.write(value, destination)?;
            if !self.take(Kind::Comma)? {
                self.compiler.line = line;
                break;
            }
            destination = self.alloc()?;
            value = self.expression(destination, 0, depth)?;
            count += 1;
        }
        self.compiler.emit_direct(Op::Return, base, 0, count)?;
        self.compiler.reset(saved);
        Ok(())
    }

    fn local(&mut self, depth: u8) -> ParseResult<()> {
        self.advance()?;
        let name = self.name()?;
        if self.short_arithmetic && self.token.kind == Kind::Comma {
            return self.local_list(name, depth);
        }
        let dst = self.alloc()?;
        if self.take(Kind::Assign)? {
            let value = self.expression(dst, 0, depth)?;
            self.write(value, dst)?;
        } else {
            self.load_nil(dst)?;
        }
        Ok(self.compiler.bind(name.bytes(self.compiler.source), dst)?)
    }

    fn local_list(&mut self, first: Lexeme, depth: u8) -> ParseResult<()> {
        let mut names = [const { None }; MAX_LOCAL_NAMES];
        names[0] = Some(first);
        let mut count = 1;
        while self.take(Kind::Comma)? {
            let slot = names.get_mut(count).ok_or_else(|| DirectError::Fallback)?;
            *slot = Some(self.name()?);
            count += 1;
        }
        self.expect(Kind::Assign)?;
        let base = self.compiler.function.next;
        for index in 0..count {
            if index != 0 {
                self.expect(Kind::Comma)?;
            }
            let dst = self.alloc()?;
            let value = self.expression(dst, 0, depth)?;
            self.write(value, dst)?;
        }
        for (index, name) in names[..count].iter().enumerate() {
            let name = name.as_ref().expect("all local names were read");
            self.compiler
                .bind(name.bytes(self.compiler.source), base as u8 + index as u8)?;
        }
        Ok(())
    }

    fn assignment_or_call(&mut self, depth: u8) -> ParseResult<()> {
        let name = self.name()?;
        let target = self.lookup(&name)?;
        let saved = self.compiler.function.next;
        let temp = self.alloc()?;
        if self.take(Kind::Assign)? {
            let value = self.expression(temp, 0, depth)?;
            if let Value::Local(dst) = target {
                self.write(value, dst)?;
            } else if let Value::Global(index) = target {
                let src = if let Value::Local(reg) = value.value
                    && value.yes.is_empty()
                    && value.no.is_empty()
                {
                    reg
                } else {
                    self.write(value, temp)?;
                    temp
                };
                self.compiler.emit_direct(Op::SetGlobal, src, 0, index)?;
            }
        } else if matches!(self.token.kind, Kind::LParen | Kind::LBrace) {
            self.call(&name, target, temp, 0, depth, false)?;
        } else {
            return Err(DirectError::Fallback);
        }
        self.compiler.reset(saved);
        Ok(())
    }

    fn scoped_block(&mut self, depth: u8) -> ParseResult<()> {
        let saved = self.compiler.function.next;
        let locals = self.compiler.function.locals.len();
        self.block(depth + 1)?;
        self.compiler.end_locals(locals);
        self.compiler.reset(saved);
        Ok(())
    }

    fn condition(&mut self, depth: u8) -> ParseResult<boolean::List> {
        let saved = self.compiler.function.next;
        let temp = self.alloc()?;
        let mut value = self.expression(temp, 0, depth)?;
        if matches!(value.value, Value::Nil(_)) {
            let id = self.compiler.constant(Constant::Boolean(false))?;
            value.value = Value::Constant(id, false);
        }
        let pc = self.branch(value, temp, false, self.previous_line)?;
        self.compiler.reset(saved);
        Ok(pc)
    }

    fn if_statement(&mut self, depth: u8) -> ParseResult<()> {
        self.advance()?;
        let mut exits = boolean::List::default();
        loop {
            let no = self.condition(depth)?;
            self.expect(Kind::Then)?;
            self.scoped_block(depth)?;
            if !matches!(self.token.kind, Kind::Else | Kind::ElseIf) {
                self.patch_edges(no, self.compiler.function.code.len());
                break;
            }
            self.compiler.line = self.previous_line;
            let exit = self.source_jump()?;
            self.compiler.list_join(&mut exits, exit);
            self.patch_edges(no, self.compiler.function.code.len());
            if self.take(Kind::Else)? {
                self.scoped_block(depth)?;
                break;
            }
            self.expect(Kind::ElseIf)?;
        }
        self.expect(Kind::End)?;
        let pc = self.compiler.function.code.len();
        self.patch_edges(exits, pc);
        Ok(())
    }

    fn while_statement(&mut self, depth: u8) -> ParseResult<()> {
        self.advance()?;
        let head = self.compiler.function.code.len() as u32;
        self.last_label = Some(head as usize);
        let no = self.condition(depth)?;
        self.expect(Kind::Do)?;
        let f = &mut *self.compiler.function;
        f.loops.try_push((f.next, boolean::List::default()))?;
        self.scoped_block(depth)?;
        self.compiler.line = self.previous_line;
        let again = self.source_jump()?;
        self.patch_edges(again, head as usize);
        self.expect(Kind::End)?;
        self.patch_edges(no, self.compiler.function.code.len());
        self.finish_loop();
        Ok(())
    }

    fn repeat_statement(&mut self, depth: u8) -> ParseResult<()> {
        self.advance()?;
        let f = &mut *self.compiler.function;
        let head = f.code.len() as u32;
        self.last_label = Some(head as usize);
        let saved = f.next;
        let locals = f.locals.len();
        f.loops.try_push((saved, boolean::List::default()))?;
        self.block(depth + 1)?;
        self.expect(Kind::Until)?;
        let no = self.condition(depth)?;
        self.patch_edges(no, head as usize);
        self.compiler.end_locals(locals);
        self.compiler.reset(saved);
        self.finish_loop();
        Ok(())
    }
}

fn edges(expression: Expression, truth: bool) -> (boolean::List, boolean::List) {
    if truth {
        (expression.yes, expression.no)
    } else {
        (expression.no, expression.yes)
    }
}

fn comparison(op: Op) -> bool {
    matches!(op, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge)
}

fn binary(kind: Kind) -> Option<(u8, u8, Op)> {
    Some(match kind {
        Kind::Or => (1, 1, Op::JumpTrue),
        Kind::And => (2, 2, Op::JumpFalse),
        Kind::Eq => (3, 3, Op::Eq),
        Kind::Ne => (3, 3, Op::Ne),
        Kind::Lt => (3, 3, Op::Lt),
        Kind::Le => (3, 3, Op::Le),
        Kind::Gt => (3, 3, Op::Gt),
        Kind::Ge => (3, 3, Op::Ge),
        Kind::Plus => (5, 5, Op::Add),
        Kind::Minus => (5, 5, Op::Sub),
        Kind::Star => (6, 6, Op::Mul),
        Kind::Slash => (6, 6, Op::Div),
        Kind::Percent => (6, 6, Op::Mod),
        Kind::Caret => (9, 8, Op::Pow),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_arithmetic_matches_the_general_compiler() {
        let inputs: &[&[u8]] = &[
            b"local x=1;x=x+\n 3;\nf(x==2^2)",
            b"local x=1+2; f(\n x==\n 3\n )",
            b"local x=-1; x=x-3; f(x==-2^2)",
            b"local x,y=0,-1; x=y-3; f(x==-2^2)",
            b"local x,y=-0,0; x=y+0; f(x)",
            b"local x,y=4,2; x=y%4; f(x==2)",
            b"local x=3^-1; f(x==1/3)",
            b"local x=(2+1)^3^2; f(x==19683)",
            b"local x=1; f(x+2, x-1, (x*2), -40)",
            b"local x=1; x=3*x; f(x)",
            b"local x=1; x=x/0; f(x)",
        ];
        let name = b"=arithmetic";
        let mut spare = Spare::default();
        for &source in inputs {
            let general = crate::compile_named(source, name).unwrap();
            let direct = compile_direct(source, ChunkName::Bytes(name), &mut spare)
                .unwrap()
                .unwrap();
            let dump = |program: &Program| {
                crate::chunk51::dump(&program.data, program.data.entry as usize).unwrap()
            };
            assert_eq!(dump(&direct), dump(&general), "{source:?}");
            let direct = &direct.data.prototypes[0];
            let general = &general.data.prototypes[0];
            assert_eq!(direct.debug.stack, general.debug.stack, "{source:?}");
            assert!(
                direct
                    .code()
                    .iter()
                    .filter(|i| i.op == Op::Bool)
                    .all(|i| { i.b >= direct.debug.stack }),
                "comparison predicates must be outside the Lua-visible stack"
            );
        }
    }

    #[test]
    fn direct_fixed_returns_match_the_general_compiler() {
        let inputs: &[&[u8]] = &[
            b"local n = 12; return n",
            b"local s = [=[short]=]\nreturn (s)\n;",
            b"local n = -0; return n, n, 2.5",
            b"local n, m = 5, 2; return n-m, m, false",
            b"local v = true\nreturn v, nil, 'done'",
            b"local n = 2\nreturn;",
            b"return 0, false, 'text'",
            b"return 2^4",
        ];
        let mut spare = Spare::default();
        let name = b"=fixed-return";
        for &source in inputs {
            let general = crate::compile_named(source, name).unwrap();
            let direct = compile_direct(source, ChunkName::Bytes(name), &mut spare)
                .unwrap()
                .unwrap();
            let dump = |program: &Program| {
                crate::chunk51::dump(&program.data, program.data.entry as usize).unwrap()
            };
            assert_eq!(dump(&direct), dump(&general), "{source:?}");
        }
    }

    #[test]
    fn direct_assignment_of_a_long_global_matches_native_bytecode() {
        let mut source = vec![b'a'; 16 * 1024];
        source.extend_from_slice(b" = 5");
        let name = b"=long-name";
        let direct = compile_direct(&source, ChunkName::Bytes(name), &mut Spare::default())
            .unwrap()
            .unwrap();
        let general = crate::compile_named(&source, name).unwrap();
        let dump = |program: &Program| {
            crate::chunk51::dump(&program.data, program.data.entry as usize).unwrap()
        };
        assert!(dump(&direct) == dump(&general));
    }

    #[test]
    fn direct_large_numeric_tables_preserve_native_bytecode() {
        use std::fmt::Write;

        let mut source = String::from("data = {\n");
        for row in 1..=310 {
            writeln!(&mut source, " {{{row}, -0, -{row}.125}},").unwrap();
        }
        source.push_str("};\n");
        assert!(source.len() > MAX_GENERAL_SOURCE);
        let source = source.as_bytes();
        let name = b"=numeric-table";
        let mut spare = Spare::default();
        let direct = compile_direct(source, ChunkName::Bytes(name), &mut spare)
            .unwrap()
            .unwrap();
        let general = crate::compile_named(source, name).unwrap();
        let dump = |program: &Program| {
            crate::chunk51::dump(&program.data, program.data.entry as usize).unwrap()
        };
        assert!(dump(&direct) == dump(&general));

        let mut extra_statement = source.to_vec();
        extra_statement.extend_from_slice(b"data[1][1] = -1");
        assert!(
            compile_direct(&extra_statement, ChunkName::Bytes(name), &mut spare)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn direct_constructors_match_the_general_compiler() {
        let batch = format!("return {{{} f(),}}", "123,".repeat(53));
        let inputs: &[&[u8]] = &[
            b"return {}",
            b"return {10, 20; 30}",
            b"return {x = 'first', [2] = true, nested = {1, nil}, 4}",
            b"local x = 2; return {[x] = x; x}",
            b"local t = Def.Model {Mesh = 'body.obj'; Smooth = true}; return t",
            b"local t = Def\n .Model { Mesh = 'body.obj' };\nreturn t",
            b"local t = {f(), x = g(), h()}; return t",
            b"return { f(), (g()), h(),\n}",
            b"return {\n x = 17\n ,\n 31\n ;\n 43\n ,\n}",
            b"local v = 1; return {[probe(v)] = value(v), copy = shape.depth}",
            b"local t = {a = 0}; t = {t, 1}; return t",
            b"report {version = {major = 0, minor = 1}}",
            b"return Factory.Build {entry = Model:Read('body')} ",
            b"return Factory.Build {\n entry = Model:Read('body'),\n}\n",
            b"return factory:build{meta = {enabled = true}}",
            b"local n = 2; return {[model:read(n)] = store:track(n, f())}",
            b"return Def.Sprite{Texture=NOTESKIN:GetPath('_up','tap'); Frames=Sprite.LinearFrames(8,1);};",
            batch.as_bytes(),
        ];
        let mut spare = Spare::default();
        let mut failed = false;
        for &source in inputs {
            let name = b"=constructor";
            let general = crate::compile_named(source, name).unwrap();
            let Some(direct) = compile_direct(source, ChunkName::Bytes(name), &mut spare).unwrap()
            else {
                eprintln!("direct fallback for {:?}", String::from_utf8_lossy(source));
                failed = true;
                continue;
            };
            let dump = |program: &Program| {
                crate::chunk51::dump(&program.data, program.data.entry as usize).unwrap()
            };
            let fast = &direct.data.prototypes[0];
            let full = &general.data.prototypes[0];
            let hook_lines = |proto: &Prototype| -> Vec<_> {
                (0..proto.code().len())
                    .map(|pc| proto.hook_line(pc))
                    .collect()
            };
            if dump(&direct) != dump(&general)
                || fast.debug.stack != full.debug.stack
                || hook_lines(fast) != hook_lines(full)
            {
                eprintln!(
                    "{}\ndirect stack {} lines {:?}: {:?}\ngeneral stack {} lines {:?}: {:?}",
                    String::from_utf8_lossy(source),
                    fast.debug.stack,
                    hook_lines(fast),
                    fast.code(),
                    full.debug.stack,
                    hook_lines(full),
                    full.code()
                );
                failed = true;
            }
        }
        assert!(!failed);
    }

    #[test]
    fn direct_arithmetic_falls_back_for_unmodeled_lowering() {
        for source in [
            b"local x=0/0; f(x)".as_slice(),
            b"local x=2%0; f(x)",
            b"local x=(-2)^0.5; f(x)",
            b"local x=1+2; f(\n(x==3\n)\n)",
        ] {
            assert!(
                compile_direct(
                    source,
                    ChunkName::Bytes(b"=unfolded"),
                    &mut Spare::default()
                )
                .unwrap()
                .is_none()
            );
        }
    }
}
