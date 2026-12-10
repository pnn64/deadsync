//! Direct emission for bounded, complete owned-file source chunks.
use super::*;
use crate::lexer::{DirectScanner, DirectToken};

mod tables;

const MAX_DEPTH: u8 = 48;
const MAX_LOCAL_NAMES: usize = 8;
// Leave headroom below the Lua 5.1 logical register limit. The direct emitter
// reuses registers sooner than the full parser's resource model.
const MAX_DIRECT_REGISTERS: u16 = 96;
// Comparisons use literal operands without reproducing spills from large pools.
const MAX_DIRECT_CONSTANTS: usize = 256;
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

// Direct condition emission deliberately does not fold constant predicates:
// the complete resource model owns those branch/debug decisions. Avoid a
// partial emission on an obvious unsupported loop spelling. The general
// parser remains the authority, including comments and string contents.
fn unsupported_constant_while(mut input: &[u8]) -> bool {
    while let Some(at) = crate::pattern::find_byte(input, b'w') {
        let boundary = at == 0 || !input[at - 1].is_ascii_alphanumeric() && input[at - 1] != b'_';
        let word = &input[at..];
        input = &word[1..];
        if !boundary {
            continue;
        }
        let Some(after) = word.strip_prefix(b"while") else {
            continue;
        };
        if !after.first().is_some_and(u8::is_ascii_whitespace) {
            continue;
        }
        let rest = after.trim_ascii_start();
        let literal = if let Some(tail) = rest
            .strip_prefix(b"true")
            .or_else(|| rest.strip_prefix(b"false"))
            .or_else(|| rest.strip_prefix(b"nil"))
        {
            tail
        } else {
            let n = rest.iter().take_while(|b| b.is_ascii_digit()).count();
            if n == 0 {
                continue;
            }
            &rest[n..]
        };
        if !literal.first().is_some_and(u8::is_ascii_whitespace) {
            continue;
        }
        let Some(tail) = literal.trim_ascii_start().strip_prefix(b"do") else {
            continue;
        };
        if tail
            .first()
            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
        {
            return true;
        }
    }
    false
}

/// Emit a complete bounded file without allocating an intermediate AST.
/// Unsupported grammar or resource shapes return to the ordinary parser,
/// which supplies all syntax diagnostics. The caller checks file ownership,
/// native-depth and locale; published storage never borrows this workspace.
pub(crate) fn compile_direct_file(
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
) -> Result<Option<Program>, Error> {
    compile_direct_file_bound(source, name, spare, None)
}

/// Emit a complete bounded file without allocating an intermediate AST,
/// optionally pre-binding constant values directly for the calling VM.
pub(crate) fn compile_direct_file_bound<'b>(
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    binder: Option<&mut (dyn ConstantBinder + 'b)>,
) -> Result<Option<Program>, Error> {
    if crate::memory::compilation::active() {
        return Ok(None);
    }
    if source.len() > 16 * 1024 || unsupported_constant_while(source) {
        return Ok(None);
    }
    if source.len() <= 4096 {
        emit_admitted_medium(source, name, spare, binder)
    } else {
        emit_admitted_large(source, name, spare, binder)
    }
}

static EMPTY_AST: Ast = Ast::EMPTY;

struct RootScratch<'a> {
    const_bound: &'a mut [std::mem::MaybeUninit<crate::Value>],
    const_strings: &'a mut [std::mem::MaybeUninit<u8>],
    const_slots: &'a mut [std::mem::MaybeUninit<u32>],
    narrow_map: &'a mut [std::mem::MaybeUninit<u64>],
    map_index: &'a mut [std::mem::MaybeUninit<u32>],
    names: &'a mut [std::mem::MaybeUninit<u8>],
    locals: &'a mut [std::mem::MaybeUninit<Local>],
    loops: &'a mut [std::mem::MaybeUninit<(u16, boolean::List)>],
    calls: &'a mut [std::mem::MaybeUninit<DebugCall>],
    debug_locals: &'a mut [std::mem::MaybeUninit<DebugLocal>],
    emission: &'a mut [std::mem::MaybeUninit<Emission>],
    prototypes: &'a mut [std::mem::MaybeUninit<Prototype>],
    child: Option<ChildScratch<'a>>,
}

// Admission must not reserve the large synchronous emitter stack frame.
// Two size-tiered wrappers keep chunks <= 4 KiB well inside L1d and avoid
// probing unnecessary OS stack pages while sharing one hot emitter body.
#[inline(never)]
fn emit_admitted_medium<'b>(
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    binder: Option<&mut (dyn ConstantBinder + 'b)>,
) -> Result<Option<Program>, Error> {
    let mut const_bound = [const { std::mem::MaybeUninit::<crate::Value>::uninit() }; 64];
    let mut const_strings = [const { std::mem::MaybeUninit::<u8>::uninit() }; 640];
    let mut const_slots = [const { std::mem::MaybeUninit::<u32>::uninit() }; 128];
    let mut narrow_map = [const { std::mem::MaybeUninit::<u64>::uninit() }; 48];
    let mut map_index = [const { std::mem::MaybeUninit::<u32>::uninit() }; 128];
    let mut names = [const { std::mem::MaybeUninit::<u8>::uninit() }; 320];
    let mut locals = [const { std::mem::MaybeUninit::<Local>::uninit() }; 48];
    let mut loops = [const { std::mem::MaybeUninit::<(u16, boolean::List)>::uninit() }; 8];
    let mut calls = [const { std::mem::MaybeUninit::<DebugCall>::uninit() }; 80];
    let mut debug_locals = [const { std::mem::MaybeUninit::<DebugLocal>::uninit() }; 48];
    let mut emission = [const { std::mem::MaybeUninit::<Emission>::uninit() }; 576];
    let mut prototypes = [const { std::mem::MaybeUninit::<Prototype>::uninit() }; 10];
    let mut child_storage = MediumChildWorkspace::default();
    let mut scratch = RootScratch {
        const_bound: &mut const_bound,
        const_strings: &mut const_strings,
        const_slots: &mut const_slots,
        narrow_map: &mut narrow_map,
        map_index: &mut map_index,
        names: &mut names,
        locals: &mut locals,
        loops: &mut loops,
        calls: &mut calls,
        debug_locals: &mut debug_locals,
        emission: &mut emission,
        prototypes: &mut prototypes,
        child: Some(child_storage.as_scratch()),
    };
    emit_admitted_with_scratch(source, name, spare, binder, &mut scratch)
}

#[inline(never)]
fn emit_admitted_large<'b>(
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    binder: Option<&mut (dyn ConstantBinder + 'b)>,
) -> Result<Option<Program>, Error> {
    let mut const_bound = [const { std::mem::MaybeUninit::<crate::Value>::uninit() }; 256];
    let mut const_strings = [const { std::mem::MaybeUninit::<u8>::uninit() }; 1024];
    let mut const_slots = [const { std::mem::MaybeUninit::<u32>::uninit() }; 256];
    let mut narrow_map = [const { std::mem::MaybeUninit::<u64>::uninit() }; 128];
    let mut map_index = [const { std::mem::MaybeUninit::<u32>::uninit() }; 256];
    let mut names = [const { std::mem::MaybeUninit::<u8>::uninit() }; 1024];
    let mut locals = [const { std::mem::MaybeUninit::<Local>::uninit() }; 48];
    let mut loops = [const { std::mem::MaybeUninit::<(u16, boolean::List)>::uninit() }; 16];
    let mut calls = [const { std::mem::MaybeUninit::<DebugCall>::uninit() }; 256];
    let mut debug_locals = [const { std::mem::MaybeUninit::<DebugLocal>::uninit() }; 64];
    let mut emission = [const { std::mem::MaybeUninit::<Emission>::uninit() }; 1536];
    let mut prototypes = [const { std::mem::MaybeUninit::<Prototype>::uninit() }; 16];
    let mut child_storage = LargeChildWorkspace::default();
    let mut scratch = RootScratch {
        const_bound: &mut const_bound,
        const_strings: &mut const_strings,
        const_slots: &mut const_slots,
        narrow_map: &mut narrow_map,
        map_index: &mut map_index,
        names: &mut names,
        locals: &mut locals,
        loops: &mut loops,
        calls: &mut calls,
        debug_locals: &mut debug_locals,
        emission: &mut emission,
        prototypes: &mut prototypes,
        child: Some(child_storage.as_scratch()),
    };
    emit_admitted_with_scratch(source, name, spare, binder, &mut scratch)
}

#[inline(never)]
#[allow(unsafe_code)]
fn emit_admitted_with_scratch<'b>(
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    mut binder: Option<&mut (dyn ConstantBinder + 'b)>,
    scratch: &mut RootScratch<'_>,
) -> Result<Option<Program>, Error> {
    let mut functions = std::mem::take(&mut spare.functions);
    let mut function = match functions.pop() {
        Some(function) => function,
        None => fallible::boxed(Function::default())?,
    };
    function.vararg = true;
    function.constants.retain_source(source, name);
    let mut names = std::mem::take(&mut spare.names);
    names.clear();
    let mut parser = Frontend {
        compiler: Compiler {
            ast: &EMPTY_AST,
            source,
            function,
            parents: std::mem::take(&mut spare.parents),
            spare: functions,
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
            binder: binder.as_deref_mut(),
        },
        scanner: DirectScanner::default(),
        token: DirectToken::default(),
        condition_mode: false,
        reserved_control: None,
        negating_logical: false,
        debug_stack: 0,
        debug_extra: 0,
        previous_line: 1,
        last_label: None,
        nil_run: None,
        has_table: false,
        global_names: [ShortGlobal::default(); 16],
        child_workspace: scratch.child.as_mut(),
    };
    // SAFETY: the synchronous caller owns every slice in `scratch` and keeps
    // them live even if the parser falls back in a nested function. Only the
    // root (and one active child) attaches to caller scratch; finished children
    // publish owned storage and detach before returning.
    unsafe {
        fn attach<T>(
            buffer: &mut crate::memory::AstBuffer<T>,
            storage: &mut [std::mem::MaybeUninit<T>],
        ) {
            if buffer.capacity() == 0 {
                // SAFETY: the enclosing synchronous compilation owns storage.
                unsafe {
                    let len = storage.len();
                    buffer.attach(std::ptr::NonNull::from(storage).cast(), len);
                }
            }
        }
        let c = &mut parser.compiler;
        c.function.constants.attach_direct_workspace(
            scratch.const_bound,
            scratch.const_strings,
            scratch.const_slots,
        );
        attach(&mut c.function.gc_narrow, scratch.narrow_map);
        c.function.gc_index.attach_empty(scratch.map_index);
        attach(&mut c.names, scratch.names);
        attach(&mut c.function.locals, scratch.locals);
        attach(&mut c.function.loops, scratch.loops);
        attach(&mut c.function.debug_calls, scratch.calls);
        attach(&mut c.function.debug_locals, scratch.debug_locals);
        attach(&mut c.function.code, scratch.emission);
        attach(&mut c.prototypes, scratch.prototypes);
    }
    let outcome: Result<Option<(u32, Box<[u8]>)>, Error> = match parser.emit_root() {
        Ok(()) => match parser.publish(&mut spare.code) {
            Ok(entry) => Ok(Some(entry)),
            Err(DirectError::Memory) => Err(Error::memory()),
            Err(DirectError::Fallback) => Ok(None),
        },
        Err(DirectError::Memory) => Err(Error::memory()),
        Err(DirectError::Fallback) => {
            #[cfg(test)]
            eprintln!(
                "direct file fallback: token={:?}, line={}, pos={}, next={:?}",
                parser.token.kind,
                parser.token.line,
                parser.scanner.position(),
                String::from_utf8_lossy(
                    &source[parser.scanner.position().min(source.len())..][..source
                        .len()
                        .saturating_sub(parser.scanner.position())
                        .min(48)]
                )
            );
            Ok(None)
        }
    };
    let compiler = parser.compiler;
    drop(parser.scanner);
    finish_direct_file(compiler, spare, outcome, name)
}

#[inline(never)]
fn finish_direct_file(
    mut compiler: Compiler<'_, '_>,
    spare: &mut Spare,
    outcome: Result<Option<(u32, Box<[u8]>)>, Error>,
    name: ChunkName<'_>,
) -> Result<Option<Program>, Error> {
    if !matches!(outcome, Ok(Some(_))) {
        recover_failed_compiler(&mut compiler);
    }
    compiler.function.code.detach();
    compiler.function.constants.detach_workspace();
    compiler.function.locals.detach();
    compiler.function.loops.detach();
    compiler.function.gc_narrow.detach();
    compiler.function.gc_maps.detach();
    compiler.function.gc_index.detach();
    compiler.function.debug_calls.detach();
    compiler.function.debug_locals.detach();
    compiler.names.detach();
    // Reuse the original sibling pool, rather than appending a new
    // collection of child buffers on every complete file load.
    let pushed = compiler.spare.try_push(compiler.function);
    spare.functions = compiler.spare;
    debug_assert!(compiler.parents.is_empty());
    spare.parents = compiler.parents;
    spare.names = compiler.names;
    pushed?;
    let Some((entry, name_storage)) = outcome? else {
        return Ok(None);
    };
    let program = Program::try_new_reusing_name(
        std::mem::take(&mut compiler.prototypes).try_into_owned()?,
        entry,
        name,
        name_storage,
    )?;
    debug_assert!(
        program.verify().is_ok(),
        "direct file verification rejected: {:?}",
        program.verify()
    );
    Ok(Some(program))
}

#[cold]
#[inline(never)]
fn recover_failed_compiler(compiler: &mut Compiler<'_, '_>) {
    if !compiler.parents.is_empty() {
        // A failed parse may still be in a child. The parked root is
        // the only function with borrowed storage, and is the one
        // returned as the next compiler's root after clearing it.
        compiler.function = compiler.parents.remove(0);
        compiler.parents.clear();
    }
    compiler.function.reset();
}

#[derive(Clone, Copy)]
enum Value {
    Nil(u32),
    Constant(u32, bool),
    Number(f64),
    Binary(Op, u16, u16, u32),
    Local(u8),
    Upvalue(u16),
    Global(u32),
    Register(u8),
    // The emitter bounds each instruction index below u32::MAX. Compact
    // the frequently copied expression descriptor instead of storing a
    // native-width index for a bounded file.
    Call(u8, u32),
    Vararg(u8, u32),
    Comparison(u8, bool),
    Not(u8, u32),
}

#[derive(Clone, Copy)]
struct Expression {
    value: Value,
    yes: boolean::List,
    no: boolean::List,
    concat: bool,
    direct_assignment: bool,
}

impl From<Value> for Expression {
    fn from(value: Value) -> Self {
        Self {
            value,
            yes: boolean::List::default(),
            no: boolean::List::default(),
            concat: false,
            direct_assignment: false,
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

struct Frontend<'a, 'b, 'c> {
    compiler: Compiler<'a, 'b>,
    scanner: DirectScanner,
    token: DirectToken,
    condition_mode: bool,
    reserved_control: Option<u8>,
    negating_logical: bool,
    debug_stack: u16,
    debug_extra: u16,
    previous_line: u32,
    last_label: Option<usize>,
    nil_run: Option<(usize, u8, u8)>,
    has_table: bool,
    global_names: [ShortGlobal; 16],
    child_workspace: Option<&'a mut ChildScratch<'c>>,
}

// The complete-file caller lends this workspace to one active child, then
// detaches it after publication. Nested functions use their ordinary owned
// buffers. The caller's arrays outlive every parked compiler function.
struct ChildScratch<'a> {
    const_bound: &'a mut [std::mem::MaybeUninit<crate::Value>],
    const_strings: &'a mut [std::mem::MaybeUninit<u8>],
    const_slots: &'a mut [std::mem::MaybeUninit<u32>],
    maps: &'a mut [std::mem::MaybeUninit<u64>],
    index: &'a mut [std::mem::MaybeUninit<u32>],
    locals: &'a mut [std::mem::MaybeUninit<Local>],
    loops: &'a mut [std::mem::MaybeUninit<(u16, boolean::List)>],
    calls: &'a mut [std::mem::MaybeUninit<DebugCall>],
    debug_locals: &'a mut [std::mem::MaybeUninit<DebugLocal>],
    code: &'a mut [std::mem::MaybeUninit<Emission>],
}

struct MediumChildWorkspace {
    const_bound: [std::mem::MaybeUninit<crate::Value>; 16],
    const_strings: [std::mem::MaybeUninit<u8>; 128],
    const_slots: [std::mem::MaybeUninit<u32>; 32],
    maps: [std::mem::MaybeUninit<u64>; 16],
    index: [std::mem::MaybeUninit<u32>; 32],
    locals: [std::mem::MaybeUninit<Local>; 20],
    loops: [std::mem::MaybeUninit<(u16, boolean::List)>; 4],
    calls: [std::mem::MaybeUninit<DebugCall>; 12],
    debug_locals: [std::mem::MaybeUninit<DebugLocal>; 20],
    code: [std::mem::MaybeUninit<Emission>; 64],
}
impl Default for MediumChildWorkspace {
    fn default() -> Self {
        Self {
            const_bound: [const { std::mem::MaybeUninit::uninit() }; 16],
            const_strings: [const { std::mem::MaybeUninit::uninit() }; 128],
            const_slots: [const { std::mem::MaybeUninit::uninit() }; 32],
            maps: [const { std::mem::MaybeUninit::uninit() }; 16],
            index: [const { std::mem::MaybeUninit::uninit() }; 32],
            locals: [const { std::mem::MaybeUninit::uninit() }; 20],
            loops: [const { std::mem::MaybeUninit::uninit() }; 4],
            calls: [const { std::mem::MaybeUninit::uninit() }; 12],
            debug_locals: [const { std::mem::MaybeUninit::uninit() }; 20],
            code: [const { std::mem::MaybeUninit::uninit() }; 64],
        }
    }
}
impl MediumChildWorkspace {
    fn as_scratch(&mut self) -> ChildScratch<'_> {
        ChildScratch {
            const_bound: &mut self.const_bound,
            const_strings: &mut self.const_strings,
            const_slots: &mut self.const_slots,
            maps: &mut self.maps,
            index: &mut self.index,
            locals: &mut self.locals,
            loops: &mut self.loops,
            calls: &mut self.calls,
            debug_locals: &mut self.debug_locals,
            code: &mut self.code,
        }
    }
}

struct LargeChildWorkspace {
    const_bound: [std::mem::MaybeUninit<crate::Value>; 256],
    const_strings: [std::mem::MaybeUninit<u8>; 1024],
    const_slots: [std::mem::MaybeUninit<u32>; 256],
    maps: [std::mem::MaybeUninit<u64>; 32],
    index: [std::mem::MaybeUninit<u32>; 64],
    locals: [std::mem::MaybeUninit<Local>; 24],
    loops: [std::mem::MaybeUninit<(u16, boolean::List)>; 8],
    calls: [std::mem::MaybeUninit<DebugCall>; 48],
    debug_locals: [std::mem::MaybeUninit<DebugLocal>; 32],
    code: [std::mem::MaybeUninit<Emission>; 192],
}
impl Default for LargeChildWorkspace {
    fn default() -> Self {
        Self {
            const_bound: [const { std::mem::MaybeUninit::uninit() }; 256],
            const_strings: [const { std::mem::MaybeUninit::uninit() }; 1024],
            const_slots: [const { std::mem::MaybeUninit::uninit() }; 256],
            maps: [const { std::mem::MaybeUninit::uninit() }; 32],
            index: [const { std::mem::MaybeUninit::uninit() }; 64],
            locals: [const { std::mem::MaybeUninit::uninit() }; 24],
            loops: [const { std::mem::MaybeUninit::uninit() }; 8],
            calls: [const { std::mem::MaybeUninit::uninit() }; 48],
            debug_locals: [const { std::mem::MaybeUninit::uninit() }; 32],
            code: [const { std::mem::MaybeUninit::uninit() }; 192],
        }
    }
}
impl LargeChildWorkspace {
    fn as_scratch(&mut self) -> ChildScratch<'_> {
        ChildScratch {
            const_bound: &mut self.const_bound,
            const_strings: &mut self.const_strings,
            const_slots: &mut self.const_slots,
            maps: &mut self.maps,
            index: &mut self.index,
            locals: &mut self.locals,
            loops: &mut self.loops,
            calls: &mut self.calls,
            debug_locals: &mut self.debug_locals,
            code: &mut self.code,
        }
    }
}

impl ChildScratch<'_> {
    /// The caller must keep this workspace live and unreleased until the
    /// function is reset/detached or dropped, including fallback/unwinding.
    #[allow(unsafe_code)]
    unsafe fn attach(&mut self, f: &mut Function) {
        unsafe fn attach<T>(
            buffer: &mut crate::memory::AstBuffer<T>,
            storage: &mut [std::mem::MaybeUninit<T>],
        ) {
            if buffer.capacity() == 0 {
                // SAFETY: the synchronous caller owns the workspace.
                unsafe {
                    let len = storage.len();
                    buffer.attach(std::ptr::NonNull::from(storage).cast(), len);
                }
            }
        }
        // SAFETY: all buffers use disjoint arrays held by the caller.
        unsafe {
            f.constants.attach_direct_workspace(
                self.const_bound,
                self.const_strings,
                self.const_slots,
            );
            attach(&mut f.gc_narrow, self.maps);
            f.gc_index.attach_empty(self.index);
            attach(&mut f.locals, self.locals);
            attach(&mut f.loops, self.loops);
            attach(&mut f.debug_calls, self.calls);
            attach(&mut f.debug_locals, self.debug_locals);
            attach(&mut f.code, self.code);
        }
    }
    fn detach(f: &mut Function) {
        f.code.detach();
        f.constants.detach_workspace();
        f.locals.detach();
        f.loops.detach();
        f.gc_narrow.detach();
        f.gc_maps.detach();
        f.gc_index.detach();
        f.debug_calls.detach();
        f.debug_locals.detach();
    }
}

impl Frontend<'_, '_, '_> {
    fn emit_root(&mut self) -> ParseResult<()> {
        self.advance()?;
        if !matches!(
            self.token.kind,
            Kind::Local
                | Kind::Name
                | Kind::If
                | Kind::While
                | Kind::Repeat
                | Kind::For
                | Kind::Do
                | Kind::Eof
                | Kind::Return
                | Kind::Function
                | Kind::LParen
        ) {
            return Err(DirectError::Fallback);
        }
        // The general compiler can share bytecode across large literal tables.
        // Each numeric literal in those tables has its own field delimiter.
        let source = self.compiler.source;
        if self.token.kind == Kind::Return
            && source.len() >= 2 * MIN_SHARED_TABLE_LITERALS
            && source
                .iter()
                .filter(|&&byte| matches!(byte, b',' | b';' | b']' | b'}'))
                .nth(MIN_SHARED_TABLE_LITERALS - 1)
                .is_some()
        {
            return Err(DirectError::Fallback);
        }
        self.block(0)?;
        let function = &self.compiler.function;
        if self.token.kind != Kind::Eof
            || function.max > MAX_DIRECT_REGISTERS
            || function.constants.len() > MAX_DIRECT_CONSTANTS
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

    fn publish(&mut self, pool: &mut buffers::Pool) -> ParseResult<(u32, Box<[u8]>)> {
        let reuse = self.compiler.prototypes.is_empty().then_some(pool);
        Ok(self.compiler.finish_with_buffers(reuse)?)
    }

    fn alloc(&mut self) -> ParseResult<u8> {
        let register = self.compiler.alloc(1)?;
        self.debug_stack = self
            .debug_stack
            .max(self.compiler.function.next - self.debug_extra);
        Ok(register)
    }

    #[inline(never)]
    fn advance(&mut self) -> ParseResult<()> {
        self.previous_line = self.token.end_line;
        Ok(self
            .scanner
            .next_file_inline(self.compiler.source, &mut self.token)?)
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
        // Ancestor scopes are suspended for this function's whole body.
        // A previous exact global resolution cannot become a capture,
        // although newly declared locals can shadow it (checked above).
        let cache_slot =
            (name.len() <= 8).then(|| (head.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 60) as usize);
        if let Some(slot) = cache_slot {
            let cached = self.global_names[slot];
            if cached.one_based != 0 && cached.head == head && cached.length as usize == name.len()
            {
                return Ok(Value::Global(cached.one_based - 1));
            }
        }
        // On a cache miss, the shared compiler resolves and propagates
        // capture identities through every lexical parent.
        if !c.parents.is_empty()
            && let Some(up) = c.upvalue(name)?
        {
            return Ok(Value::Upvalue(up));
        }
        let index = c.direct_string_constant(spelling)?;
        if let Some(slot) = cache_slot
            && let Some(one_based) = index.checked_add(1)
        {
            self.global_names[slot] = ShortGlobal {
                head,
                length: name.len() as u32,
                one_based,
            };
        }
        Ok(Value::Global(index))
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
            Value::Constant(index, truth) => {
                let index = if index == u32::MAX {
                    c.constant(Constant::Boolean(truth))?
                } else {
                    index
                };
                c.emit_direct(Op::Load, dst, 0, index)?;
            }
            Value::Global(index) => {
                c.emit_direct(Op::GetGlobal, dst, 0, index)?;
            }
            Value::Upvalue(index) => {
                c.emit_direct(Op::GetUpvalue, dst, 0, u32::from(index))?;
            }
            Value::Comparison(reg, negate) => {
                c.emit_direct(Op::Bool, dst, u16::from(reg), u32::from(negate))?;
            }
            Value::Not(reg, line) => {
                c.line = line;
                c.emit_direct(Op::Not, dst, u16::from(reg), 0)?;
            }
            Value::Local(reg)
            | Value::Register(reg)
            | Value::Call(reg, _)
            | Value::Vararg(reg, _)
                if reg != dst =>
            {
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
            Value::Nil(u32::MAX) => (RK + self.compiler.constant(Constant::Nil)?) as u16,
            Value::Constant(u32::MAX, truth) => {
                (RK + self.compiler.constant(Constant::Boolean(truth))?) as u16
            }
            Value::Nil(index) | Value::Constant(index, _) => (RK + index) as u16,
            Value::Number(number) => (RK + self.number_constant(number)?) as u16,
            Value::Binary(..) => {
                self.write_value(expression.value, dst)?;
                u16::from(dst)
            }
            Value::Local(reg)
            | Value::Register(reg)
            | Value::Call(reg, _)
            | Value::Vararg(reg, _) => u16::from(reg),
            Value::Global(_) | Value::Upvalue(_) | Value::Comparison(..) | Value::Not(..) => {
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
        if self.condition_mode
            && !self.negating_logical
            && matches!(
                expression.value,
                Value::Nil(_) | Value::Constant(..) | Value::Number(_)
            )
        {
            // Constant conditions can discard their literal entirely in
            // the general resource model; direct interning is eager.
            return Err(DirectError::Fallback);
        }
        let (reg, invert, flags) = match expression.value {
            Value::Comparison(reg, invert) => (reg, invert, COMPARE_BRANCH),
            Value::Not(reg, _) => (reg, true, BOOLEAN_EDGE),
            Value::Local(reg)
            | Value::Register(reg)
            | Value::Call(reg, _)
            | Value::Vararg(reg, _) => (reg, false, 0),
            Value::Nil(_) | Value::Constant(_, false) if taken_when => {
                let (taken, fallthrough) = edges(expression, taken_when);
                self.patch_edges(fallthrough, self.compiler.function.code.len());
                return Ok(taken);
            }
            Value::Constant(_, true) | Value::Number(_) if !taken_when => {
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
        self.call_with_hint(Some(name), value, dst, wanted, depth, method)
    }

    fn call_with_hint(
        &mut self,
        name: Option<&Lexeme>,
        value: Value,
        dst: u8,
        wanted: u32,
        depth: u8,
        method: bool,
    ) -> ParseResult<Value> {
        // A numeric-for control consumes exactly one result, including when
        // its callee is below the reserved four-register control window.
        // Mirror the full compiler's separate working call base and move.
        let result = dst;
        let outer_next = self.compiler.function.next;
        let dst = if self.compiler.top_temporary(dst) {
            dst
        } else if self.reserved_control == Some(dst)
            && wanted == 1
            && !method
            && name.is_some()
            && matches!(
                value,
                Value::Global(_) | Value::Local(_) | Value::Upvalue(_)
            )
        {
            self.alloc()?
        } else {
            return Err(DirectError::Fallback);
        };
        let call_line = self.token.end_line;
        if self.token.kind == Kind::LParen && self.token.line != self.previous_line {
            return Err(DirectError::Fallback);
        }
        let saved = self.compiler.function.next;
        self.write_value(value, dst)?;
        if method {
            let receiver = self.alloc()?;
            self.compiler
                .emit_direct(Op::Move, receiver, u16::from(dst), 0)?;
            let key = self.compiler.alloc(1)?;
            self.compiler
                .load_direct_string(key, name.expect("method name"))?;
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
        } else if self.token.kind == Kind::String {
            let arg = self.alloc()?;
            let text = self.scanner.take_text(self.token);
            self.advance()?;
            self.compiler.line = self.previous_line;
            self.compiler.load_direct_string(arg, &text)?;
            argc = 1;
        } else {
            self.expect(Kind::LParen)?;
        }
        if argc == 0 && !self.take(Kind::RParen)? {
            loop {
                let arg = self.alloc()?;
                let value = self.value_expression(arg, 0, depth + 1)?;
                argc += 1;
                if self.take(Kind::Comma)? {
                    self.compiler.line = self.previous_line;
                    self.write(value, arg)?;
                    continue;
                }
                self.expect(Kind::RParen)?;
                if let Value::Call(_, pc) | Value::Vararg(_, pc) = value.value {
                    self.compiler.function.code[pc as usize].c = OPEN;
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
            (
                CallName::Text(name.expect("method name").bytes(c.source)),
                NameKind::Method,
            )
        } else {
            match value {
                Value::Global(index) => (
                    CallName::Stored(DebugName::constant(index)),
                    NameKind::Global,
                ),
                Value::Local(reg) => {
                    if let Some(name) = name {
                        (CallName::Text(name.bytes(c.source)), NameKind::Local)
                    } else {
                        let local = c
                            .function
                            .locals
                            .iter()
                            .rev()
                            .find(|local| local.reg == reg)
                            .ok_or(DirectError::Fallback)?;
                        (
                            CallName::Stored(c.function.debug_locals[local.debug].name),
                            NameKind::Local,
                        )
                    }
                }
                Value::Upvalue(_) => (
                    CallName::Text(name.ok_or(DirectError::Fallback)?.bytes(c.source)),
                    NameKind::Upvalue,
                ),
                Value::Register(_) if name.is_some() => (
                    CallName::Text(name.unwrap().bytes(c.source)),
                    NameKind::Field,
                ),
                _ => (CallName::Text(b""), NameKind::Unknown),
            }
        };
        c.record_call_site(name, kind, dst)?;
        let pc = c.emit_direct(Op::Call, dst, argc, wanted)?;
        if result != dst {
            c.emit_direct(Op::Move, result, u16::from(dst), 0)?;
            c.reset(outer_next);
            // Only a complete scalar control operand uses this relocation.
            // A suffix or another operator requires the ordinary compiler's
            // more general work-register/evaluation-order rules.
            if !matches!(self.token.kind, Kind::Comma | Kind::Do) {
                return Err(DirectError::Fallback);
            }
            Ok(Value::Register(result))
        } else {
            c.reset(saved);
            Ok(Value::Call(dst, pc as u32))
        }
    }

    fn bracket_expression(&mut self, dst: u8, depth: u8) -> ParseResult<u16> {
        self.expect(Kind::LBracket)?;
        let value = self.value_expression(dst, 0, depth + 1)?;
        self.compiler.line = self.previous_line;
        let operand = self.operand(value, dst)?;
        self.expect(Kind::RBracket)?;
        Ok(operand)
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
        let mut unnamed_index = false;
        let mut indexed = false;
        while matches!(self.token.kind, Kind::Dot | Kind::LBracket) {
            let table = match value {
                Value::Local(reg) => reg,
                _ => {
                    self.write_value(value, dst)?;
                    dst
                }
            };
            let saved = self.compiler.function.next;
            let operand = if self.take(Kind::Dot)? {
                name = self.name()?;
                unnamed_index = false;
                RK + self.compiler.direct_string_constant(&name)?
            } else {
                unnamed_index = true;
                let temp = if table == dst { self.alloc()? } else { dst };
                u32::from(self.bracket_expression(temp, depth)?)
            };
            self.compiler.line = self.previous_line;
            self.compiler
                .emit_direct(Op::GetTable, dst, u16::from(table), operand)?;
            self.compiler.reset(saved);
            value = Value::Register(dst);
            indexed = true;
        }
        if self.take(Kind::Colon)? {
            let method = self.name()?;
            let value = self.call(&method, value, dst, 1, depth, true)?;
            return self.file_suffix(value, dst, depth);
        }
        if matches!(self.token.kind, Kind::LParen | Kind::LBrace)
            || (self.token.kind == Kind::String)
        {
            if unnamed_index {
                return Err(DirectError::Fallback);
            }
            let value = self.call(&name, value, dst, 1, depth, false)?;
            return self.file_suffix(value, dst, depth);
        }
        if indexed
            && self.token.end_line != self.previous_line
            && (matches!(
                self.token.kind,
                Kind::Comma | Kind::Semi | Kind::RParen | Kind::RBrace
            ) || binary(self.token.kind).is_some())
        {
            return Err(DirectError::Fallback);
        }
        Ok(value)
    }

    fn has_file_suffix(&self) -> bool {
        matches!(
            self.token.kind,
            Kind::Dot | Kind::LBracket | Kind::Colon | Kind::LParen | Kind::LBrace | Kind::String
        )
    }

    // A parenthesized value or the result of a call is a new prefix value.
    // Keep the call name unknown except for any subsequent named field.
    #[inline(never)]
    fn file_suffix(&mut self, mut value: Value, dst: u8, depth: u8) -> ParseResult<Value> {
        let mut field = None;
        let mut unnamed_index = false;
        let mut ended_indexed = false;
        while self.has_file_suffix() {
            if self.take(Kind::Colon)? {
                let method = self.name()?;
                value = self.call(&method, value, dst, 1, depth, true)?;
                field = None;
                unnamed_index = false;
                ended_indexed = false;
            } else if matches!(self.token.kind, Kind::Dot | Kind::LBracket) {
                let table = match value {
                    Value::Local(reg) => reg,
                    _ => {
                        self.write_value(value, dst)?;
                        dst
                    }
                };
                let saved = self.compiler.function.next;
                let operand = if self.take(Kind::Dot)? {
                    let name = self.name()?;
                    let operand = RK + self.compiler.direct_string_constant(&name)?;
                    field = Some(name);
                    unnamed_index = false;
                    operand
                } else {
                    field = None;
                    unnamed_index = true;
                    let temp = if table == dst { self.alloc()? } else { dst };
                    u32::from(self.bracket_expression(temp, depth)?)
                };
                self.compiler.line = self.previous_line;
                self.compiler
                    .emit_direct(Op::GetTable, dst, u16::from(table), operand)?;
                self.compiler.reset(saved);
                value = Value::Register(dst);
                ended_indexed = true;
            } else {
                if unnamed_index {
                    return Err(DirectError::Fallback);
                }
                value = self.call_with_hint(field.as_ref(), value, dst, 1, depth, false)?;
                field = None;
                ended_indexed = false;
            }
        }
        if ended_indexed
            && self.token.end_line != self.previous_line
            && (matches!(
                self.token.kind,
                Kind::Comma | Kind::Semi | Kind::RParen | Kind::RBrace
            ) || binary(self.token.kind).is_some())
        {
            return Err(DirectError::Fallback);
        }
        Ok(value)
    }

    #[cold]
    #[inline(never)]
    fn parenthesized_fallthrough_literal(&self) -> ParseResult<bool> {
        let source = &self.compiler.source[self.scanner.position()..];
        let mut scanner = DirectScanner::default();
        let mut token = DirectToken::default();
        scanner.next_file(source, &mut token)?;
        let truth = match token.kind {
            Kind::Number | Kind::True => true,
            Kind::Nil | Kind::False => false,
            _ => return Ok(false),
        };
        scanner.next_file(source, &mut token)?;
        if !matches!((truth, token.kind), (true, Kind::And) | (false, Kind::Or)) {
            return Ok(false);
        }
        scanner.next_file(source, &mut token)?;
        if !matches!(
            token.kind,
            Kind::Number | Kind::Nil | Kind::True | Kind::False | Kind::String
        ) {
            return Ok(false);
        }
        scanner.next_file(source, &mut token)?;
        if token.kind != Kind::RParen {
            return Ok(false);
        }
        scanner.next_file(source, &mut token)?;
        Ok(matches!(
            token.kind,
            Kind::Eq | Kind::Ne | Kind::Lt | Kind::Le | Kind::Gt | Kind::Ge
        ))
    }

    #[cold]
    #[inline(never)]
    fn negated_logical_root(&self) -> ParseResult<bool> {
        let source = &self.compiler.source[self.scanner.position()..];
        let mut scanner = DirectScanner::default();
        let mut token = DirectToken::default();
        scanner.next_file(source, &mut token)?;
        while token.kind == Kind::Not {
            scanner.next_file(source, &mut token)?;
        }
        if token.kind != Kind::LParen {
            return Ok(false);
        }
        let mut tokens = [Kind::Eof; 256];
        let mut n = 0;
        let mut nesting = 0usize;
        loop {
            if n == tokens.len() {
                return Err(DirectError::Fallback);
            }
            tokens[n] = token.kind;
            n += 1;
            match token.kind {
                Kind::LParen | Kind::LBracket | Kind::LBrace => nesting += 1,
                Kind::RParen | Kind::RBracket | Kind::RBrace => {
                    nesting = nesting.checked_sub(1).ok_or(DirectError::Fallback)?;
                    if nesting == 0 {
                        break;
                    }
                }
                Kind::Function | Kind::Eof => return Err(DirectError::Fallback),
                _ => {}
            }
            scanner.next_file(source, &mut token)?;
        }
        let mut expr = &tokens[..n];
        loop {
            while expr.first() == Some(&Kind::Not) {
                expr = &expr[1..];
            }
            if expr.first() != Some(&Kind::LParen) {
                break;
            }
            let mut nesting = 0usize;
            let end = expr.iter().position(|kind| {
                match kind {
                    Kind::LParen | Kind::LBracket | Kind::LBrace => nesting += 1,
                    Kind::RParen | Kind::RBracket | Kind::RBrace => nesting -= 1,
                    _ => {}
                }
                nesting == 0
            });
            if end != Some(expr.len() - 1) {
                break;
            }
            expr = &expr[1..expr.len() - 1];
        }
        let mut nesting = 0usize;
        for kind in expr {
            match kind {
                Kind::LParen | Kind::LBracket | Kind::LBrace => nesting += 1,
                Kind::RParen | Kind::RBracket | Kind::RBrace => {
                    nesting = nesting.checked_sub(1).ok_or(DirectError::Fallback)?
                }
                Kind::And | Kind::Or if nesting == 0 => return Ok(true),
                _ => {}
            }
        }
        Ok(false)
    }

    fn primary_into(&mut self, dst: u8, depth: u8, result: &mut Expression) -> ParseResult<()> {
        let line = self.token.line;
        let value = match self.token.kind {
            Kind::Name => {
                let name = self.name()?;
                let before = self.compiler.function.code.len();
                let value = self.name_expression(name, dst, line, depth)?;
                *result = value.into();
                // Only a plain prefix expression can discharge its final
                // GETTABLE into a named target. Logical/arithmetic results
                // clear this provenance even if their last opcode matches.
                result.direct_assignment = matches!(value,Value::Register(reg) if reg==dst)
                    && self.compiler.function.code.len() > before
                    && self
                        .compiler
                        .function
                        .code
                        .last()
                        .is_some_and(|i| i.op == Op::GetTable && i.a == dst);
                return Ok(());
            }
            Kind::LBrace => {
                *result = self.table(dst, depth)?.into();
                return Ok(());
            }
            Kind::Function => {
                self.advance()?;
                self.function_body(dst, depth, line, false)?;
                *result = Value::Register(dst).into();
                result.direct_assignment = true;
                return Ok(());
            }
            Kind::Dots => {
                if !self.compiler.function.vararg {
                    return Err(DirectError::Fallback);
                }
                self.advance()?;
                self.compiler.line = self.previous_line;
                self.compiler.function.compat_arg = false;
                let pc = self.compiler.emit_direct(Op::Vararg, dst, 0, 1)?;
                *result = Value::Vararg(dst, pc as u32).into();
                return Ok(());
            }
            Kind::LParen => {
                let rest = self.compiler.source[self.scanner.position()..].trim_ascii_start();
                if !self.condition_mode
                    && (rest.first().is_some_and(u8::is_ascii_digit)
                        || rest.starts_with(b"nil")
                        || rest.starts_with(b"false")
                        || rest.starts_with(b"true"))
                    && self.parenthesized_fallthrough_literal()?
                {
                    // The normal resource frontend exposes the right literal
                    // as an RK operand when the constant left falls through.
                    self.advance()?;
                    self.advance()?;
                    self.advance()?;
                    self.primary_into(dst, depth + 1, result)?;
                    self.expect(Kind::RParen)?;
                    return Ok(());
                }
                self.advance()?;
                self.expression_into(dst, 0, depth + 1, result)?;
                let expression = &mut *result;
                self.expect(Kind::RParen)?;
                if matches!(expression.value, Value::Binary(op, ..) if comparison(op)) {
                    // Parentheses give the inner comparison its own debug
                    // line, even when an outer consumer changes that line.
                    return Err(DirectError::Fallback);
                }
                if let Value::Call(reg, _) | Value::Vararg(reg, _) = expression.value {
                    expression.value = Value::Register(reg);
                }
                if self.has_file_suffix() {
                    let value = if !expression.no.is_empty() || !expression.yes.is_empty() {
                        self.write(*expression, dst)?;
                        Value::Register(dst)
                    } else {
                        expression.value
                    };
                    *result = self.file_suffix(value, dst, depth)?.into();
                }
                return Ok(());
            }
            Kind::Not => {
                let rest = self.compiler.source[self.scanner.position()..].trim_ascii_start();
                let logical = self.condition_mode && self.negating_logical
                    || (!self.condition_mode
                        && (rest.starts_with(b"(") || rest.starts_with(b"not"))
                        && self.negated_logical_root()?);
                self.advance()?;
                let old_condition = self.condition_mode;
                let old_negating = self.negating_logical;
                if logical {
                    self.condition_mode = true;
                    self.negating_logical = true;
                }
                let parsed = self.expression_into(dst, 7, depth + 1, result);
                self.condition_mode = old_condition;
                self.negating_logical = old_negating;
                parsed?;
                let expression = &mut *result;
                expression.value = match expression.value {
                    Value::Comparison(reg, negate) => Value::Comparison(reg, !negate),
                    Value::Binary(..) => return Err(DirectError::Fallback),
                    Value::Nil(_) | Value::Constant(_, false) => {
                        let id = if logical {
                            u32::MAX
                        } else {
                            self.compiler.constant(Constant::Boolean(true))?
                        };
                        Value::Constant(id, true)
                    }
                    Value::Constant(_, true) | Value::Number(_) => {
                        let id = if logical {
                            u32::MAX
                        } else {
                            self.compiler.constant(Constant::Boolean(false))?
                        };
                        Value::Constant(id, false)
                    }
                    Value::Local(reg)
                    | Value::Call(reg, _)
                    | Value::Vararg(reg, _)
                    | Value::Register(reg) => Value::Not(reg, self.previous_line),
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
                expression.concat = false;
                expression.direct_assignment = false;
                return Ok(());
            }
            Kind::Minus => {
                self.advance()?;
                self.expression_into(dst, 7, depth + 1, result)?;
                let value = *result;
                return match value.value {
                    Value::Number(number) => {
                        *result = Value::Number(-number).into();
                        Ok(())
                    }
                    _ => {
                        let source = if let Value::Local(register) = value.value {
                            register
                        } else {
                            self.write(value, dst)?;
                            dst
                        };
                        self.compiler.line = self.previous_line;
                        self.compiler
                            .emit_direct(Op::Neg, dst, u16::from(source), 0)?;
                        *result = Value::Register(dst).into();
                        Ok(())
                    }
                };
            }
            Kind::Hash => {
                self.advance()?;
                let value = self.expression(dst, 7, depth + 1)?;
                let source = if let Value::Local(register) = value.value {
                    register
                } else {
                    self.write(value, dst)?;
                    dst
                };
                self.compiler.line = self.previous_line;
                self.compiler
                    .emit_direct(Op::Len, dst, u16::from(source), 0)?;
                *result = Value::Register(dst).into();
                return Ok(());
            }
            Kind::Number => {
                let number = self.token.number();
                if number.is_nan() {
                    return Err(DirectError::Fallback);
                }
                self.advance()?;
                self.compiler.line = self.previous_line;
                *result = Value::Number(number).into();
                return Ok(());
            }
            Kind::Nil => {
                if self.condition_mode && self.negating_logical {
                    u32::MAX
                } else {
                    self.compiler.constant(Constant::Nil)?
                }
            }
            Kind::True => {
                if self.condition_mode && self.negating_logical {
                    u32::MAX
                } else {
                    self.compiler.constant(Constant::Boolean(true))?
                }
            }
            Kind::False => {
                if self.condition_mode && self.negating_logical {
                    u32::MAX
                } else {
                    self.compiler.constant(Constant::Boolean(false))?
                }
            }
            Kind::String => {
                if self.condition_mode && self.negating_logical {
                    return Err(DirectError::Fallback);
                }
                let text = self.scanner.take_text(self.token);
                self.compiler.direct_string_constant(&text)?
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

    fn value_expression(&mut self, dst: u8, limit: u8, depth: u8) -> ParseResult<Expression> {
        let old = std::mem::replace(&mut self.condition_mode, false);
        let result = self.expression(dst, limit, depth);
        self.condition_mode = old;
        result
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

    #[cold]
    #[inline(never)]
    fn concat_tail(
        &mut self,
        left: &mut Expression,
        dst: u8,
        right_power: u8,
        depth: u8,
        op_line: u32,
    ) -> ParseResult<Option<(u8, u8, Op)>> {
        // Both operands are copied into consecutive temporaries.
        // This is not an RK arithmetic instruction: metamethods
        // can observe every operand's evaluation order.
        self.compiler.line = op_line;
        self.write(*left, dst)?;
        let saved = self.compiler.function.next;
        let right = self.alloc()?;
        let operator = self.expression_into(right, right_power, depth + 1, left)?;
        let chain = left.concat && left.yes.is_empty() && left.no.is_empty();
        self.compiler.line = self.previous_line;
        self.write(*left, right)?;
        let c = &mut self.compiler;
        if chain
            && let Some(tail) = c.function.code.last().copied()
            && (tail.op == Op::ConcatRange
                || (tail.op == Op::Concat && tail.c == u32::from(tail.b) + 1))
            && tail.a == right
            && tail.b == u16::from(dst) + 1
        {
            let pc = c.function.code.len() - 1;
            c.function.code[pc].instruction = Instruction {
                op: Op::ConcatRange,
                a: dst,
                b: u16::from(dst),
                c: tail.c,
            };
            c.live_register(u16::from(dst));
            let after = c.live_map()?;
            c.function.set_after_map(pc, after)?;
            c.function.set_code_line(pc, c.line)?;
            c.debug_line(c.line)?;
        } else {
            c.emit_direct(Op::Concat, dst, u16::from(dst), u32::from(right))?;
        }
        c.reset(saved);
        *left = Value::Register(dst).into();
        left.concat = true;
        Ok(operator)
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
            let op_line = self.token.line;
            let prev_line = self.previous_line;
            if kind == Kind::Concat && (op_line != prev_line) {
                return Err(DirectError::Fallback);
            }
            self.advance()?;
            if op == Op::Concat {
                operator = self.concat_tail(left, dst, right_power, depth, op_line)?;
                continue;
            }
            if matches!(
                op,
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow
            ) {
                let lhs_value = *left;
                // Numeric literal pairs may fold without publishing
                // either constant. Otherwise the full compiler interns a
                // numeric left operand before emitting the right one.
                // An ambiguous numeric/parenthesized right expression
                // that turns out dynamic stays with the full frontend.
                let lhs = if matches!(lhs_value.value, Value::Number(_))
                    && matches!(self.token.kind, Kind::Number | Kind::Minus | Kind::LParen)
                {
                    None
                } else {
                    Some(self.operand(lhs_value, dst)?)
                };
                let saved = self.compiler.function.next;
                let temp = if lhs == Some(u16::from(dst)) {
                    self.alloc()?
                } else {
                    dst
                };
                let mut right = Value::Register(temp).into();
                operator = self.expression_into(temp, right_power, depth + 1, &mut right)?;
                if let (Value::Number(x), Value::Number(y)) = (lhs_value.value, right.value) {
                    let number = crate::optimizer::fold_arithmetic(kind, x, y)
                        .ok_or(DirectError::Fallback)?;
                    *left = Value::Number(number).into();
                } else {
                    // Like the normal resource model, resolve a deferred
                    // numeric left only after the right arithmetic operand.
                    let rhs = self.operand(right, temp)?;
                    let lhs = lhs.ok_or(DirectError::Fallback)?;
                    if matches!(lhs_value.value, Value::Local(_) | Value::Number(_))
                        && matches!(right.value, Value::Local(_) | Value::Number(_))
                    {
                        *left = Value::Binary(op, lhs, rhs, self.previous_line).into();
                    } else {
                        self.compiler.line = self.previous_line;
                        self.compiler.emit_direct(op, dst, lhs, u32::from(rhs))?;
                        self.compiler.reset(saved);
                        *left = Value::Register(dst).into();
                    }
                }
                continue;
            } else if matches!(op, Op::JumpFalse | Op::JumpTrue) {
                if !self.condition_mode {
                    if op_line != prev_line {
                        return Err(DirectError::Fallback);
                    }
                    // Logical expressions used as values preserve the
                    // materialized left value. Statement conditions use
                    // the direct predicate edge path below instead.
                    let comparison = matches!(left.value, Value::Comparison(..))
                        || matches!(left.value,Value::Binary(op,..) if comparison(op));
                    let truth = match left.value {
                        Value::Nil(_) | Value::Constant(_, false) => Some(false),
                        Value::Number(_) | Value::Constant(_, true) => Some(true),
                        _ => None,
                    };
                    self.compiler.line = op_line;
                    self.write(*left, dst)?;
                    self.compiler.line = op_line;
                    let omitted = truth == Some(op == Op::JumpFalse);
                    if omitted {
                        self.compiler.debug_line(0)?;
                    }
                    let done = self.compiler.emit_direct(op, dst, 0, 0)?;
                    self.compiler.function.logical_tests.try_push(done)?;
                    if omitted || comparison {
                        self.compiler.debug_line(0)?;
                    }
                    self.compiler.function.debug_hidden[usize::from(dst) / 64] |=
                        1u64 << (dst % 64);
                    operator = self.expression_into(dst, right_power, depth + 1, left)?;
                    if self.token.end_line != self.previous_line
                        && matches!(
                            self.token.kind,
                            Kind::Comma | Kind::Semi | Kind::RParen | Kind::RBrace
                        )
                    {
                        return Err(DirectError::Fallback);
                    }
                    self.compiler.line = self.previous_line;
                    self.write(*left, dst)?;
                    self.compiler.patch(done);
                    *left = Value::Register(dst).into();
                    continue;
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
                if let Value::Call(reg, _) | Value::Vararg(reg, _) = left.value {
                    left.value = Value::Register(reg);
                }
                left.concat = false;
                left.direct_assignment = false;
            } else {
                let lhs = self.operand(*left, dst)?;
                let saved = self.compiler.function.next;
                let temp = if lhs == u16::from(dst) {
                    self.compiler.alloc(1)?
                } else {
                    dst
                };
                operator = self.expression_into(temp, right_power, depth + 1, left)?;
                let rhs = self.operand(*left, temp)?;
                if temp != dst {
                    if matches!(left.value, Value::Local(_))
                        && left.no.is_empty()
                        && left.yes.is_empty()
                    {
                        // A local right operand never consumes its temporary.
                        // Reclaim the speculative register before the hidden predicate.
                        self.compiler.reset(saved);
                    } else if rhs == u16::from(temp) {
                        self.debug_stack =
                            self.debug_stack.max(u16::from(temp) + 1 - self.debug_extra);
                    }
                }
                let c = &mut self.compiler;
                c.line = self.previous_line;
                let result = c.alloc(1)?;
                c.emit_direct(op, result, lhs, u32::from(rhs))?;
                c.reset(saved);
                *left = Value::Comparison(result, false).into();
            }
        }
        Ok(operator)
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
            let terminal = match self.token.kind {
                Kind::Local => {
                    self.local(depth)?;
                    false
                }
                Kind::Name => {
                    self.assignment_or_call(depth)?;
                    false
                }
                Kind::LParen => {
                    self.lparen_statement(depth)?;
                    false
                }
                Kind::Function => {
                    self.global_function(depth)?;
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
                Kind::For => {
                    self.numeric_for_statement(depth)?;
                    false
                }
                Kind::Do => {
                    self.do_statement(depth)?;
                    false
                }
                Kind::Return => {
                    self.fixed_return(depth)?;
                    true
                }
                Kind::Break => {
                    self.break_statement()?;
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
        if matches!(
            self.token.kind,
            Kind::Semi | Kind::Eof | Kind::End | Kind::Else | Kind::ElseIf | Kind::Until
        ) {
            self.compiler.line = self.previous_line;
            self.compiler.emit_direct(Op::Return, 0, 0, 0)?;
            return Ok(());
        }
        let saved = self.compiler.function.next;
        let max = self.compiler.function.max;
        let stack = self.debug_stack;
        let base = self.alloc()?;
        let first = self.expression(base, 0, depth)?;
        if self.token.kind != Kind::Comma
            && let Value::Call(_, pc) = first.value
        {
            let call = &mut self.compiler.function.code[pc as usize];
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
            if let Value::Call(_, pc) | Value::Vararg(_, pc) = value.value {
                // Only the last unparenthesized result producer opens the
                // return range; earlier call/vararg expressions keep one.
                if self.token.kind != Kind::Comma {
                    self.compiler.function.code[pc as usize].c = OPEN;
                    self.compiler.line = self.previous_line;
                    self.compiler.emit_direct(Op::Return, base, 0, OPEN)?;
                    self.compiler.reset(saved);
                    return Ok(());
                }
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

    #[cold]
    #[inline(never)]
    fn lparen_statement(&mut self, depth: u8) -> ParseResult<()> {
        let saved = self.compiler.function.next;
        let dst = self.alloc()?;
        let mut value = Value::Register(dst).into();
        self.primary_into(dst, depth, &mut value)?;
        if !value.yes.is_empty() || !value.no.is_empty() {
            return Err(DirectError::Fallback);
        }
        self.discard_call_result(value.value, saved)
    }

    #[cold]
    #[inline(never)]
    fn do_statement(&mut self, depth: u8) -> ParseResult<()> {
        self.advance()?;
        self.scoped_block(depth)?;
        self.expect(Kind::End)
    }

    #[cold]
    #[inline(never)]
    fn break_statement(&mut self) -> ParseResult<()> {
        if self.compiler.function.loops.is_empty() {
            return Err(DirectError::Fallback);
        }
        self.advance()?;
        self.compiler.line = self.previous_line;
        let saved = self.compiler.function.loops.last().unwrap().0;
        if self
            .compiler
            .function
            .locals
            .iter()
            .any(|l| u16::from(l.reg) >= saved && l.captured)
        {
            self.compiler.close(saved)?;
            self.compiler.debug_line(self.compiler.line)?;
        }
        let exits = self.source_jump()?;
        let f = &mut *self.compiler.function;
        f.loops.last_mut().unwrap().1.join(&mut f.code, exits);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn local_function_statement(&mut self, depth: u8) -> ParseResult<()> {
        let name = self.name()?;
        let line = self.token.end_line;
        let register = self.alloc()?;
        self.compiler
            .bind(name.bytes(self.compiler.source), register)?;
        self.function_body(register, depth, line, false)?;
        let function = &mut *self.compiler.function;
        let debug = function.locals.last().expect("bound local function").debug;
        function.debug_locals[debug].start = function.code.len() as u32;
        Ok(())
    }

    fn local(&mut self, depth: u8) -> ParseResult<()> {
        self.advance()?;
        if self.take(Kind::Function)? {
            return self.local_function_statement(depth);
        }
        let name = self.name()?;
        if self.token.kind == Kind::Comma {
            return self.local_list(name, depth);
        }
        let dst = self.alloc()?;
        if self.take(Kind::Assign)? {
            let value = self.expression(dst, 0, depth)?;
            self.write(value, dst)?;
            if self.take(Kind::Comma)? {
                self.result_list(0, depth)?;
                self.compiler.reset(u16::from(dst) + 1);
            }
        } else {
            self.load_nil(dst)?;
        }
        Ok(self.compiler.bind(name.bytes(self.compiler.source), dst)?)
    }

    #[inline(never)]
    fn global_function(&mut self, depth: u8) -> ParseResult<()> {
        let line = self.token.line;
        self.advance()?;
        let name = self.name()?;
        let target = self.lookup(&name)?;
        let saved = self.compiler.function.next;
        if matches!(self.token.kind, Kind::Dot | Kind::Colon) {
            let table = if let Value::Local(register) = target {
                register
            } else {
                let register = self.alloc()?;
                self.write_value(target, register)?;
                register
            };
            let method = self.take(Kind::Colon)?;
            if !method {
                self.expect(Kind::Dot)?;
            }
            let name = self.name()?;
            let key = (RK + self.compiler.direct_string_constant(&name)?) as u16;
            let register = self.alloc()?;
            self.function_body(register, depth, line, method)?;
            self.compiler.line = line;
            let hidden = self.compiler.alloc(1)?;
            self.compiler.function.debug_hidden[usize::from(hidden) / 64] |= 1u64 << (hidden % 64);
            self.compiler
                .emit_direct(Op::SetTable, table, key, u32::from(register))?;
        } else {
            let register = self.alloc()?;
            if let Value::Local(target) = target {
                self.function_body(target, depth, line, false)?;
                self.compiler.reset(saved);
                return Ok(());
            }
            self.function_body(register, depth, line, false)?;
            self.compiler.line = line;
            match target {
                Value::Global(target) => {
                    self.compiler
                        .emit_direct(Op::SetGlobal, register, 0, target)?;
                }
                Value::Upvalue(target) => {
                    self.compiler
                        .emit_direct(Op::SetUpvalue, register, 0, u32::from(target))?;
                }
                _ => return Err(DirectError::Fallback),
            }
        }
        self.compiler.reset(saved);
        Ok(())
    }

    #[allow(unsafe_code)]
    fn function_body(
        &mut self,
        dst: u8,
        depth: u8,
        line: u32,
        implicit_self: bool,
    ) -> ParseResult<()> {
        if depth >= MAX_DEPTH {
            return Err(DirectError::Fallback);
        }
        self.expect(Kind::LParen)?;
        let mut child = self.compiler.fresh_function()?;
        let mut workspace = self.child_workspace.take();
        if let Some(scratch) = workspace.as_deref_mut() {
            // SAFETY: the caller-owned arrays are live until all compiler
            // functions drop. Taking the reference prevents nested reuse.
            unsafe { scratch.attach(&mut child) };
        }
        let parent = std::mem::replace(&mut self.compiler.function, child);
        self.compiler.parents.try_push(parent)?;
        let stack = std::mem::take(&mut self.debug_stack);
        let extra = std::mem::take(&mut self.debug_extra);
        let condition = std::mem::take(&mut self.condition_mode);
        let reserved_control = self.reserved_control.take();
        let negating = std::mem::take(&mut self.negating_logical);
        let last_label = self.last_label.take();
        let nil_run = self.nil_run.take();
        let has_table = std::mem::take(&mut self.has_table);
        let globals = std::mem::take(&mut self.global_names);
        if implicit_self {
            let register = self.alloc()?;
            self.compiler.bind(b"self", register)?;
            self.compiler.function.params = 1;
        }
        if !self.take(Kind::RParen)? {
            loop {
                if self.take(Kind::Dots)? {
                    self.expect(Kind::RParen)?;
                    self.compiler.function.vararg = true;
                    self.compiler.function.compat_arg = true;
                    // Lua 5.1 reserves this lexical local even if a later
                    // ellipsis disables construction of the legacy table.
                    let register = self.alloc()?;
                    self.compiler.bind(b"arg", register)?;
                    break;
                }
                let name = self.name()?;
                let reg = self.alloc()?;
                self.compiler.bind(name.bytes(self.compiler.source), reg)?;
                self.compiler.function.params += 1;
                if self.take(Kind::RParen)? {
                    break;
                }
                self.expect(Kind::Comma)?;
            }
        }
        self.block(depth + 1)?;
        self.expect(Kind::End)?;
        let end = self.previous_line;
        let function = &mut *self.compiler.function;
        if function.max > MAX_DIRECT_REGISTERS || function.constants.len() > MAX_DIRECT_CONSTANTS {
            return Err(DirectError::Fallback);
        }
        function.defined = [line, end];
        function.debug_stack = self.debug_stack.max(2);
        self.compiler.line = end;
        self.compiler.emit_direct(Op::Return, 0, 0, 0)?;
        let child = self.compiler.finish()?;
        if workspace.is_some() {
            ChildScratch::detach(&mut self.compiler.function);
            self.child_workspace = workspace;
        }
        let parent = self.compiler.parents.pop().expect("direct function parent");
        self.compiler
            .spare
            .try_push(std::mem::replace(&mut self.compiler.function, parent))?;
        self.debug_stack = stack;
        self.debug_extra = extra;
        self.condition_mode = condition;
        self.reserved_control = reserved_control;
        self.negating_logical = negating;
        self.last_label = last_label;
        self.nil_run = nil_run;
        self.has_table = has_table;
        self.global_names = globals;
        self.compiler.line = end;
        self.compiler.emit_direct(Op::Closure, dst, 0, child)?;
        Ok(())
    }

    #[inline(never)]
    fn local_list(&mut self, first: Lexeme, depth: u8) -> ParseResult<()> {
        let mut names = [const { None }; MAX_LOCAL_NAMES];
        names[0] = Some(first);
        let mut count = 1;
        while self.take(Kind::Comma)? {
            let slot = names.get_mut(count).ok_or_else(|| DirectError::Fallback)?;
            *slot = Some(self.name()?);
            count += 1;
        }
        let base = self.compiler.function.next;
        if self.take(Kind::Assign)? {
            self.result_list(count, depth)?;
        } else {
            for _ in 0..count {
                let target = self.alloc()?;
                self.load_nil(target)?;
            }
        }
        self.compiler.reset(base + count as u16);
        for (index, name) in names[..count].iter().enumerate() {
            let name = name.as_ref().expect("all local names were read");
            self.compiler
                .bind(name.bytes(self.compiler.source), base as u8 + index as u8)?;
        }
        Ok(())
    }

    fn index_target(&mut self, target: Value, depth: u8) -> ParseResult<(u8, u16, Option<Lexeme>)> {
        let saved = self.compiler.function.next;
        let mut table = match target {
            Value::Local(reg) => reg,
            Value::Register(reg) | Value::Call(reg, _) => reg,
            _ => {
                let reg = self.alloc()?;
                self.write_value(target, reg)?;
                reg
            }
        };
        loop {
            let (key, field) = self.index_key(depth)?;
            if !matches!(self.token.kind, Kind::Dot | Kind::LBracket) {
                return Ok((table, key, field));
            }
            let dst = if u16::from(table) == saved {
                table
            } else if key == saved && self.compiler.function.next == saved + 1 {
                // The key temporary can become the result of the lookup.
                key as u8
            } else {
                self.alloc()?
            };
            self.compiler.line = self.previous_line;
            self.compiler
                .emit_direct(Op::GetTable, dst, u16::from(table), u32::from(key))?;
            self.compiler.reset(u16::from(dst) + 1);
            table = dst;
        }
    }

    fn index_key(&mut self, depth: u8) -> ParseResult<(u16, Option<Lexeme>)> {
        let mut field = None;
        let key = if self.take(Kind::Dot)? {
            let name = self.name()?;
            let key = (RK + self.compiler.direct_string_constant(&name)?) as u16;
            field = Some(name);
            key
        } else {
            let before = self.compiler.function.next;
            let temp = self.compiler.alloc(1)?;
            let key = self.bracket_expression(temp, depth)?;
            if key == u16::from(temp) {
                self.debug_stack = self.debug_stack.max(before + 1 - self.debug_extra);
                self.compiler.reset(before + 1);
            } else {
                self.compiler.reset(before);
            }
            key
        };
        Ok((key, field))
    }

    #[inline(never)]
    fn indexed_assignment(&mut self, target: Value, depth: u8) -> ParseResult<()> {
        let saved = self.compiler.function.next;
        let (table, key, field) = self.index_target(target, depth)?;
        if self.token.kind == Kind::Comma {
            return self.assign_targets(Self::indexed_target(table, key)?, saved, depth);
        }
        if matches!(self.token.kind, Kind::LParen | Kind::LBrace | Kind::String) {
            // A computed key has Lua's ordinary unknown field name. A
            // literal bracket string still needs its precise debug spelling
            // and remains on the general path.
            let unknown;
            let field = if let Some(field) = field.as_ref() {
                field
            } else if u32::from(key) < RK {
                unknown = Lexeme::Owned(crate::memory::text::Text::new(b"?")?);
                &unknown
            } else {
                return Err(DirectError::Fallback);
            };
            let dst = if u16::from(table) == saved {
                table
            } else if key == saved && self.compiler.function.next == saved + 1 {
                key as u8
            } else {
                self.alloc()?
            };
            self.compiler.line = self.previous_line;
            self.compiler
                .emit_direct(Op::GetTable, dst, u16::from(table), u32::from(key))?;
            self.compiler.reset(u16::from(dst) + 1);
            self.call(field, Value::Register(dst), dst, 0, depth, false)?;
            self.compiler.reset(saved);
            return Ok(());
        }
        self.expect(Kind::Assign)?;
        let temp = self.alloc()?;
        let value = self.expression(temp, 0, depth)?;
        self.compiler.line = self.previous_line;
        let source = if let Value::Local(reg) = value.value
            && value.yes.is_empty()
            && value.no.is_empty()
        {
            reg
        } else {
            self.write(value, temp)?;
            temp
        };
        if u32::from(key) >= RK {
            let hidden = self.compiler.alloc(1)?;
            self.compiler.function.debug_hidden[usize::from(hidden) / 64] |= 1u64 << (hidden % 64);
        }
        self.compiler
            .emit_direct(Op::SetTable, table, key, u32::from(source))?;
        self.compiler.reset(saved);
        Ok(())
    }

    // Collect fixed-width results directly into consecutive temporaries.
    // A terminal call/vararg originally emitted one result; extend its
    // immutable instruction and outgoing live-map together before emission.
    fn result_list(&mut self, wanted: usize, depth: u8) -> ParseResult<()> {
        let mut seen = 0;
        loop {
            let dst = self.alloc()?;
            let value = self.expression(dst, 0, depth)?;
            seen += 1;
            if self.take(Kind::Comma)? {
                self.compiler.line = self.previous_line;
                self.write(value, dst)?;
                continue;
            }
            self.compiler.line = self.previous_line;
            let remaining = wanted.saturating_sub(seen);
            if seen > wanted {
                // Additional expressions are evaluated in source order. A
                // final excess call has no results, while other expressions
                // are still materialized as in the complete compiler.
                if matches!(value.value, Value::Call(..))
                    && value.yes.is_empty()
                    && value.no.is_empty()
                {
                    self.discard_call_result(value.value, self.compiler.function.next)?;
                } else if matches!(value.value, Value::Vararg(..)) {
                    return Err(DirectError::Fallback);
                } else {
                    self.write(value, dst)?;
                }
                return Ok(());
            }
            if remaining != 0
                && value.yes.is_empty()
                && value.no.is_empty()
                && let Value::Call(reg, pc) | Value::Vararg(reg, pc) = value.value
            {
                let pc = pc as usize;
                let c = &mut self.compiler;
                if reg != dst || pc + 1 != c.function.code.len() {
                    return Err(DirectError::Fallback);
                }
                c.alloc(remaining as u16)?;
                self.debug_stack = self.debug_stack.max(c.function.next - self.debug_extra);
                let old = c.function.code[pc].metadata;
                let line = c.function.line_pairs.line(old);
                let hook = c.function.line_pairs.hook(old);
                let before = c.function.line_pairs.live(old) & 0xffff;
                for register in u16::from(dst) + 1..u16::from(dst) + 1 + remaining as u16 {
                    c.live_register(register);
                }
                let after = c.live_map()?;
                let metadata =
                    c.function
                        .line_pairs
                        .encode(line, hook, before | (u32::from(after) << 16))?;
                c.function.code[pc].c = 1 + remaining as u32;
                c.function.code[pc].metadata = metadata;
            } else {
                self.write(value, dst)?;
                // General fixed-result lowering fills the remainder when
                // discharging a scalar and again at list completion. Keep
                // its observable hook/line sequence for native dumps.
                let start = self.compiler.function.next;
                for _ in 0..remaining {
                    self.alloc()?;
                }
                for _ in 0..2 {
                    for target in start..start + remaining as u16 {
                        self.compiler.load(target as u8, Constant::Nil)?;
                    }
                }
            }
            return Ok(());
        }
    }

    fn indexed_target(table: u8, key: u16) -> ParseResult<Target> {
        let key = if u32::from(key) >= RK {
            TargetKey::Constant(u32::from(key) - RK)
        } else {
            TargetKey::Register(u8::try_from(key).map_err(|_| DirectError::Fallback)?)
        };
        Ok(Target::Index(table, key))
    }

    fn name_target(value: Value) -> ParseResult<Target> {
        Ok(match value {
            Value::Local(reg) => Target::Local(reg),
            Value::Global(k) => Target::Global(k),
            Value::Upvalue(k) => Target::Upvalue(k),
            _ => return Err(DirectError::Fallback),
        })
    }

    fn assign_names(&mut self, first: Value, depth: u8) -> ParseResult<()> {
        self.assign_targets(
            Self::name_target(first)?,
            self.compiler.function.next,
            depth,
        )
    }

    #[inline(never)]
    fn assign_targets(&mut self, first: Target, saved: u16, depth: u8) -> ParseResult<()> {
        let mut targets = [Target::Local(0); MAX_LOCAL_NAMES];
        targets[0] = first;
        let mut count = 1;
        while self.take(Kind::Comma)? {
            if count == targets.len() {
                return Err(DirectError::Fallback);
            }
            let name = self.name()?;
            let mut value = self.lookup(&name)?;
            if matches!(self.token.kind, Kind::LParen | Kind::LBrace | Kind::String) {
                let dst = self.alloc()?;
                value = self.call(&name, value, dst, 1, depth, false)?;
                if !matches!(self.token.kind, Kind::Dot | Kind::LBracket) {
                    return Err(DirectError::Fallback);
                }
            }
            let target = if matches!(self.token.kind, Kind::Dot | Kind::LBracket) {
                let (table, key, _) = self.index_target(value, depth)?;
                Self::indexed_target(table, key)?
            } else {
                Self::name_target(value)?
            };
            // Assignments run right to left. If a later local target is also
            // a prior indexed target's owner/key, save its original value now.
            if let Target::Local(reg) = target
                && targets[..count].iter().any(|t| matches!(t,Target::Index(table,key) if *table==reg || matches!(key,TargetKey::Register(k) if *k==reg)))
            {
                let copy = self.alloc()?;
                self.compiler.emit_direct(Op::Move, copy, u16::from(reg),0)?;
                for t in &mut targets[..count] {
                    if let Target::Index(table,key) = t {
                        if *table==reg { *table=copy; }
                        if matches!(key,TargetKey::Register(k) if *k==reg) { *key=TargetKey::Register(copy); }
                    }
                }
            }
            targets[count] = target;
            count += 1;
        }
        self.expect(Kind::Assign)?;
        let values = self.compiler.function.next;
        self.result_list(count, depth)?;
        self.compiler.line = self.previous_line;
        for index in (0..count).rev() {
            let source = values as u8 + index as u8;
            match targets[index] {
                Target::Local(dst) => {
                    self.compiler
                        .emit_direct(Op::Move, dst, u16::from(source), 0)?
                }
                Target::Global(key) => self.compiler.emit_direct(Op::SetGlobal, source, 0, key)?,
                Target::Upvalue(key) => {
                    self.compiler
                        .emit_direct(Op::SetUpvalue, source, 0, u32::from(key))?
                }
                Target::Index(table, key) => {
                    let before = self.compiler.function.next;
                    let key = match key {
                        TargetKey::Register(reg) => u16::from(reg),
                        TargetKey::Constant(k) => {
                            let hidden = self.compiler.alloc(1)?;
                            self.compiler.function.debug_hidden[usize::from(hidden) / 64] |=
                                1u64 << (hidden % 64);
                            (RK + k) as u16
                        }
                    };
                    let pc =
                        self.compiler
                            .emit_direct(Op::SetTable, table, key, u32::from(source))?;
                    self.compiler.reset(before);
                    pc
                }
            };
        }
        self.compiler.reset(saved);
        Ok(())
    }

    // Prefix parsing emitted a single-result call before learning whether
    // it has another suffix. A terminal statement discards that result,
    // including its outgoing GC map, exactly as a zero-result call.
    fn discard_call_result(&mut self, value: Value, saved: u16) -> ParseResult<()> {
        let Value::Call(reg, pc) = value else {
            return Err(DirectError::Fallback);
        };
        let pc = pc as usize;
        let c = &mut self.compiler;
        if pc + 1 != c.function.code.len()
            || c.function.code[pc].op != Op::Call
            || c.function.code[pc].c != 1
        {
            return Err(DirectError::Fallback);
        }
        let old = c.function.code[pc].metadata;
        let line = c.function.line_pairs.line(old);
        let hook = c.function.line_pairs.hook(old);
        let before = c.function.line_pairs.live(old) & 0xffff;
        c.reset(u16::from(reg));
        let after = c.live_map()?;
        c.function.code[pc].metadata =
            c.function
                .line_pairs
                .encode(line, hook, before | (u32::from(after) << 16))?;
        c.function.code[pc].c = 0;
        c.reset(saved);
        Ok(())
    }

    fn assignment_or_call(&mut self, depth: u8) -> ParseResult<()> {
        let name = self.name()?;
        let target = self.lookup(&name)?;
        if matches!(self.token.kind, Kind::LBracket | Kind::Dot) {
            return self.indexed_assignment(target, depth);
        }
        if self.token.kind == Kind::Comma {
            return self.assign_names(target, depth);
        }
        let saved = self.compiler.function.next;
        let temp = self.alloc()?;
        if self.take(Kind::Colon)? {
            let method = self.name()?;
            self.call(&method, target, temp, 0, depth, true)?;
            self.compiler.reset(saved);
            return Ok(());
        }
        if self.take(Kind::Assign)? {
            let value = self.expression(temp, 0, depth)?;
            if let Value::Local(dst) = target {
                // A final closure, concatenation or stable indexed access
                // may write a named local directly. Concatenation already has
                // all of its operands live; the named result is live too.
                let direct = (value.direct_assignment || value.concat)
                    && value.yes.is_empty()
                    && value.no.is_empty()
                    && matches!(value.value,Value::Register(reg) if reg==temp)
                    && self.compiler.function.code.last().is_some_and(|i| {
                        i.a == temp
                            && (i.op == Op::Closure
                                || (value.concat && matches!(i.op, Op::Concat | Op::ConcatRange))
                                || (i.op == Op::GetTable
                                    && i.b < saved
                                    && (i.c >= RK || i.c < u32::from(saved))))
                    });
                if direct {
                    let c = &mut self.compiler;
                    let pc = c.function.code.len() - 1;
                    let before = c.function.line_pairs.live(c.function.code[pc].metadata) as u16;
                    c.function.code[pc].a = dst;
                    c.function.set_after_map(pc, before)?;
                } else {
                    self.write(value, dst)?;
                }
            } else if let Some((op, index)) = match target {
                Value::Global(index) => Some((Op::SetGlobal, index)),
                Value::Upvalue(index) => Some((Op::SetUpvalue, u32::from(index))),
                _ => None,
            } {
                let src = if let Value::Local(reg) = value.value
                    && value.yes.is_empty()
                    && value.no.is_empty()
                {
                    reg
                } else {
                    self.write(value, temp)?;
                    temp
                };
                self.compiler.emit_direct(op, src, 0, index)?;
            }
        } else if matches!(self.token.kind, Kind::LParen | Kind::LBrace)
            || (self.token.kind == Kind::String)
        {
            let value = self.call(&name, target, temp, 1, depth, false)?;
            if matches!(self.token.kind, Kind::Dot | Kind::LBracket) {
                self.indexed_assignment(value, depth)?;
            } else {
                let value = self.file_suffix(value, temp, depth)?;
                self.discard_call_result(value, saved)?;
                return Ok(());
            }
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
        let captured = self.compiler.function.locals[locals..]
            .iter()
            .any(|l| l.captured);
        self.compiler.end_locals(locals);
        if captured {
            self.compiler.close(saved)?;
            self.compiler.debug_line(self.compiler.line)?;
        }
        self.compiler.reset(saved);
        Ok(())
    }

    fn condition(&mut self, depth: u8) -> ParseResult<boolean::List> {
        let saved = self.compiler.function.next;
        let temp = self.alloc()?;
        let old = std::mem::replace(&mut self.condition_mode, true);
        let result = self.expression(temp, 0, depth);
        self.condition_mode = old;
        let value = result?;
        if matches!(
            value.value,
            Value::Nil(_) | Value::Constant(..) | Value::Number(_)
        ) {
            return Err(DirectError::Fallback);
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

    #[inline(never)]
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

    // A numeric loop has three control slots and one ordinary local.  The
    // controls have the same debug intervals as the complete frontend.
    // Generic iteration and unmodeled expression forms keep its fallback.
    fn numeric_for_value(&mut self, dst: u8, depth: u8) -> ParseResult<Expression> {
        if self.take(Kind::Minus)? {
            if self.token.kind != Kind::Number {
                return Err(DirectError::Fallback);
            }
            let number = -self.token.number();
            self.advance()?;
            if !matches!(self.token.kind, Kind::Comma | Kind::Do) || number.is_nan() {
                return Err(DirectError::Fallback);
            }
            return Ok(Value::Number(number).into());
        }
        let previous = self.reserved_control.replace(dst);
        let value = self.expression(dst, 0, depth);
        self.reserved_control = previous;
        value
    }

    #[inline(never)]
    fn numeric_for_statement(&mut self, depth: u8) -> ParseResult<()> {
        let line = self.token.line;
        self.advance()?;
        let name = self.name()?;
        if matches!(self.token.kind, Kind::Comma | Kind::In) {
            return self.generic_for_statement(name, depth);
        }
        self.expect(Kind::Assign)?;
        let saved = self.compiler.function.next;
        let base = self.compiler.alloc(4)?;
        self.debug_stack = self
            .debug_stack
            .max(self.compiler.function.next - self.debug_extra);
        for offset in 0..2u8 {
            if offset != 0 {
                self.expect(Kind::Comma)?;
            }
            let value = self.numeric_for_value(base + offset, depth)?;
            self.compiler.line = self.previous_line;
            self.write(value, base + offset)?;
            self.compiler.reset(saved + 4);
        }
        if self.take(Kind::Comma)? {
            let step = self.numeric_for_value(base + 2, depth)?;
            self.compiler.line = self.previous_line;
            self.write(step, base + 2)?;
            self.compiler.reset(saved + 4);
        } else {
            self.compiler.load(base + 2, Constant::Number(1.0))?;
        }
        self.expect(Kind::Do)?;
        let controls = self.compiler.function.debug_locals.len();
        for (offset, name) in [b"(for index)".as_slice(), b"(for limit)", b"(for step)"]
            .into_iter()
            .enumerate()
        {
            self.compiler.debug_local(name, base + offset as u8)?;
        }
        self.compiler.line = self.previous_line;
        let prep = self.compiler.emit_direct(Op::ForPrep, base, 0, 0)?;
        let head = self.compiler.function.code.len();
        self.last_label = Some(head);
        let locals = self.compiler.function.locals.len();
        self.compiler
            .bind(name.bytes(self.compiler.source), base + 3)?;
        self.compiler
            .function
            .loops
            .try_push((saved, boolean::List::default()))?;
        self.scoped_block(depth)?;
        self.expect(Kind::End)?;
        self.compiler.end_locals(locals);
        self.compiler.close(u16::from(base) + 3)?;
        self.compiler.patch(prep);
        self.compiler.line = line;
        self.compiler
            .emit_direct(Op::ForLoop, base, 0, head as u32)?;
        self.compiler.end_controls(controls);
        self.finish_loop();
        self.compiler.reset(saved);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn generic_for_statement(&mut self, first: Lexeme, depth: u8) -> ParseResult<()> {
        let mut names = [const { None }; MAX_LOCAL_NAMES];
        names[0] = Some(first);
        let mut count = 1;
        while self.take(Kind::Comma)? {
            let slot = names.get_mut(count).ok_or(DirectError::Fallback)?;
            *slot = Some(self.name()?);
            count += 1;
        }
        self.expect(Kind::In)?;
        let iter_line = self.token.end_line;
        let saved = self.compiler.function.next;
        self.result_list(3, depth)?;
        self.expect(Kind::Do)?;
        let do_line = self.previous_line;
        let c = &mut self.compiler;
        let base = saved as u8;
        c.reset(saved + 3);
        let controls = c.function.debug_locals.len();
        for (i, name) in [
            b"(for generator)".as_slice(),
            b"(for state)",
            b"(for control)",
        ]
        .into_iter()
        .enumerate()
        {
            c.debug_local(name, base + i as u8)?;
        }
        let results = c.alloc(count.max(3) as u16)?;
        let test = c.alloc(1)?;
        // The logical Lua stack reserves three iterator slots and the
        // declared locals, but not the physical test or spare result slots.
        let extra = (count.max(3) + 1 - count) as u16;
        self.debug_stack = self
            .debug_stack
            .max(saved + 3 + count.max(3) as u16 - self.debug_extra);
        self.debug_extra += extra;
        c.function.active_lines.try_push(do_line)?;
        c.line = iter_line;
        let head = c.function.code.len();
        self.last_label = Some(head);
        for i in 0..3 {
            c.emit_direct(Op::Move, results + i, u16::from(base + i), 0)?;
        }
        c.function.debug_calls.try_push(
            DebugCall::new(
                c.function.code.len() as u32,
                DebugName::store(&mut c.function.debug_names, b"(for generator)")?,
                NameKind::Local,
                0..0,
            )
            .expect("empty iterator temporary range"),
        )?;
        c.emit_direct(Op::CallIter, results, 2, count as u32)?;
        c.load(test, Constant::Nil)?;
        c.emit_direct(Op::Eq, test, u16::from(results), u32::from(test))?;
        c.function.debug_hidden[usize::from(test) / 64] |= 1u64 << (test % 64);
        let done = c.emit_direct(Op::JumpTrue, test, 0, 0)?;
        c.emit_direct(Op::Move, base + 2, u16::from(results), 0)?;
        let locals = c.function.locals.len();
        for (i, name) in names[..count].iter().enumerate() {
            c.bind(name.as_ref().unwrap().bytes(c.source), results + i as u8)?;
        }
        c.function
            .loops
            .try_push((saved, boolean::List::default()))?;
        self.scoped_block(depth)?;
        self.expect(Kind::End)?;
        let c = &mut self.compiler;
        c.close(u16::from(results))?;
        c.end_locals(locals);
        c.emit_direct(Op::Jump, 0, 0, head as u32)?;
        c.patch(done);
        c.end_controls(controls);
        self.finish_loop();
        self.compiler.reset(saved);
        self.debug_extra -= extra;
        Ok(())
    }

    #[cold]
    #[inline(never)]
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
        if self.compiler.function.locals[locals..]
            .iter()
            .any(|l| l.captured)
        {
            // A captured repeat local requires two scope-closing paths.
            return Err(DirectError::Fallback);
        }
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
        Kind::Concat => (4, 3, Op::Concat),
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
#[test]
fn direct_file_frontend_probe() {
    let name = b"=direct-file-probe";
    let mut spare = Spare::default();
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/lua5.1-tests");
    let inputs: &[&[u8]] = &[
        b"print('starting'); function f(a,b) return a+b end; print(f(1,2))",
        b"function f(...) return arg end; local a=f(1); print(a[1])",
        b"function f(n) local sum=0; for i=1,n do sum=sum+i end; return sum end",
        b"function f(a) assert(type(a)=='table'); return a[1] end",
        b"function f(a,b) if a==b and a~=nil then return true end; return false end",
        b"function f(a,b) return a[b[1]]+global-1 end",
        b"local t={1,2}; function t:f(...) return self[arg[1]]+arg.n end",
        b"local f=loadstring 'return 1'; print(f())",
        b"function f(x) return -x, #x end",
        b"function f(a,...) return a, g(...) end",
        b"function f(a,...) return g(), a, ... end",
        b"function f(a,b,c) assert(a==1 and b==2 and c==3) end",
        b"function f(t) local x=(t.a==1 and t.b==2); return x end",
        b"function f(a,b) if g(a==b and b~=nil) then return true end end",
        b"function f(a,b,i) assert(a[i]==b and f(i)==a) end",
        b"local i=1; while i<=lim do i=i+1 end",
        b"function f(a,b) if a[b] == b then return 1 end end",
        b"f=loadstring[[\nreturn 1\n]]; print(f())",
        b"function probe(a) assert(1 + f(a)) end",
        b"function probe(a) return 0 ^ g end",
        b"function probe(a) assert(0 * nil) end",
        b"function f(x) return assert(loadstring(x))() end",
        br#"print(("123"):sub(2))"#,
        b"local x=f().field; print(x)",
        b"local x=f()[1]; print(x)",
        b"function f(a,b,c) return a..b..c end",
        br#"assert('a' .. 'b' .. 'c' == 'abc')"#,
        br#"assert(010 .. 020 .. -030 == "1020-30")"#,
        b"local a,b,c='x','y','z'; return a..(b..c)",
        b"for k,v in pairs(t) do print(k,v) end",
        b"local s=0; for k,v in ipairs{1,2} do s=s+v end; return s",
        b"function f(t) for v in t do if v then break end end end",
        b"for k,v in pairs(t) do\n local x=v\n print(x)\nend",
        b"local x=1; function f() return x end",
        b"local x=1; function f() x=x+1; return x end",
        b"local function rec(n) if n==0 then return 0 end; return rec(n-1) end",
        b"do local x=1; f=function() return x end end",
        b"local x=0; function f() return function() return x end end",
        b"function f(c) coroutine.yield(c) end",
        b"local t={}; t.insert(t,1)",
        b"local t={}; t:insert(1)",
        br#"(g or print)("x")"#,
        b"f()()",
        b"local t={}; getmetatable(t).x=1",
        b"function f(t,k) g(t)[k]=1 end",
        b"local a={}; a=a.x; return a",
        b"function f(a,b) a=b.x; b=b[1]; return a,b end",
        b"local x=1; function f() assert(g); do local g=2; assert(g) end; return g,x end",
        b"function f() assert(g); local function h() return g end; local g=1; return g,h() end",
        b"local f; f=function() return 1 end; return f()",
        b"local s='x'; s=s..'y'; return s",
        b"local s='x'; for j=1,10 do s=s..'a'..j..', ' end; return s",
        b"local s='x'; s=(s..'y'); s=s or 'a'..'b'; return s",
        b"local s='x'; s=s..('a'..'b'); return s",
        b"local f; function f() return f end; return f()",
        b"function f(a,b) a=a and b.x; return a end",
        b"local t={x=f(1,\n{y=g(2,\n{})})}; return t",
    ];
    for &source in inputs {
        let result = compile_direct_file(source, ChunkName::Bytes(name), &mut spare).unwrap();
        let general = crate::compile_named(source, name).unwrap();
        if let Some(program) = result {
            let dump = |p: &Program| crate::chunk51::dump(&p.data, p.data.entry as usize).unwrap();
            assert_eq!(
                dump(&program),
                dump(&general),
                "{:?}",
                String::from_utf8_lossy(source)
            );
        } else {
            eprintln!(
                "direct file probe: fallback {:?}",
                String::from_utf8_lossy(source)
            );
        }
    }
    for file in ["vararg.lua", "strings.lua", "events.lua", "literals.lua"] {
        let source = std::fs::read(fixtures.join(file)).unwrap();
        eprintln!("direct file probe: {file}");
        let result = compile_direct_file(&source, ChunkName::Bytes(name), &mut spare).unwrap();
        eprintln!("direct file probe: {file} emitted={}", result.is_some());
        assert!(result.is_some(), "complete grammar expected for {file}");
        if let Some(actual) = result {
            let expected = crate::compile_named(&source, name).unwrap();
            let dump = |p: &Program, i: usize| crate::chunk51::dump(&p.data, i).unwrap();
            let a = dump(&actual, actual.data.entry as usize);
            let e = dump(&expected, expected.data.entry as usize);
            eprintln!(
                "direct file probe: {file} native_equal={} bytes {}/{} prototypes {}/{}",
                a == e,
                a.len(),
                e.len(),
                actual.data.prototypes.len(),
                expected.data.prototypes.len()
            );
            if a != e {
                let first = a.iter().zip(&e).position(|(a, b)| a != b);
                eprintln!("native first mismatch {first:?}");
                for (i, (a, e)) in actual
                    .data
                    .prototypes
                    .iter()
                    .zip(expected.data.prototypes.iter())
                    .enumerate()
                {
                    if dump(&actual, i) == dump(&expected, i) {
                        continue;
                    }
                    eprintln!(
                        "prototype {i} defined {:?}/{:?}, code {}/{}, stack {}/{}, constants {}/{}",
                        a.defined,
                        e.defined,
                        a.code().len(),
                        e.code().len(),
                        a.debug.stack,
                        e.debug.stack,
                        a.constants().len(),
                        e.constants().len()
                    );
                    for (pc, (x, y)) in a
                        .code()
                        .iter()
                        .zip(e.code())
                        .enumerate()
                        .filter(|(_, (x, y))| (x.op, x.a, x.b, x.c) != (y.op, y.a, y.b, y.c))
                        .take(40)
                    {
                        eprintln!("  pc {pc}: {x:?} vs {y:?}");
                    }
                    for pc in 0..a.code().len().min(e.code().len()) {
                        let x = a.instruction_line(pc);
                        let y = e.instruction_line(pc);
                        if x != y {
                            eprintln!(
                                "  source line pc{pc} {x}/{y} instruction {:?}/{:?}",
                                a.code()[pc],
                                e.code()[pc]
                            );
                        }
                    }
                    let al = a.debug.locals();
                    let el = e.debug.locals();
                    for (j, (x, y)) in al.iter().zip(el).enumerate() {
                        if format!("{x:?}") != format!("{y:?}") {
                            eprintln!("  local {j}: {x:?}/{y:?}");
                        }
                    }
                    eprintln!(
                        "  local count {}/{} active lines {}/{}",
                        al.len(),
                        el.len(),
                        a.debug.active_lines().len(),
                        e.debug.active_lines().len()
                    );
                }
            }
            assert!(a == e, "unchanged {file} native bytecode differs");
            // Execute both independently with the same benchmark bootstrap
            // and compare the Lua-visible result and output.
            let execute = |program: &Program| {
                let mut vm = crate::Vm::new();
                vm.set_output_capture(true);
                vm.set_instruction_limit(Some(100_000_000));
                vm.execute(&crate::compile(b"_U=true; T=nil; function Message(s) print(s) end; math.randomseed(0); assert(os.setlocale('C'))").unwrap()).unwrap();
                let result = vm.execute(program);
                assert!(result.is_ok(), "{file} execution: {result:?}");
                vm.output().unwrap_or_default().to_vec()
            };
            assert_eq!(execute(&actual), execute(&expected), "{file} output");
        }
    }
}

// Diagnostic differential sampling: no fixture-specific source admission.
#[cfg(test)]
#[test]
fn direct_file_frontend_probe_differential() {
    let name = b"=direct-file-differential";
    let atoms = [
        "a", "b", "g", "1", "0", "'x'", "nil", "true", "t[1]", "t[a]", "f()", "f(a)", "(a)", "-a",
        "#t", "...", "not a",
    ];
    let operators = [
        "==", "~=", "<", "<=", ">", ">=", "+", "-", "*", "/", "%", "^", "and", "or",
    ];
    let mut state = 12345678u32;
    let mut sample = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize
    };
    let mut accepted = 0;
    let mut mismatches = 0;
    let mut invalid = 0;
    let mut fallback = 0;
    let mut raw_mismatches = 0;
    let mut spare = Spare::default();
    for _ in 0..2000 {
        let x = atoms[sample() % atoms.len()];
        let y = atoms[sample() % atoms.len()];
        let op = operators[sample() % operators.len()];
        let expr = format!("{x} {op} {y}");
        let body = match sample() % 5 {
            0 => format!("return {expr}"),
            1 => format!("local z={expr}; return z"),
            2 => format!("assert({expr})"),
            3 => format!("if {expr} then return true end"),
            _ => format!("return {{ {expr} }}"),
        };
        let src = format!("function probe(a,b,t,...) {body} end");
        let src = src.as_bytes();
        let expected = match crate::compile_named(src, name) {
            Ok(p) => p,
            Err(_) => {
                invalid += 1;
                continue;
            }
        };
        let actual = match compile_direct_file(src, ChunkName::Bytes(name), &mut spare).unwrap() {
            Some(p) => p,
            _ => {
                fallback += 1;
                continue;
            }
        };
        accepted += 1;
        let dump = |p: &Program| crate::chunk51::dump(&p.data, p.data.entry as usize).unwrap();
        let a = dump(&actual);
        let e = dump(&expected);
        if a != e {
            mismatches += 1;
            if mismatches <= 100 {
                eprintln!(
                    "direct differential mismatch {:?}, native bytes {}/{}, first {:?}",
                    String::from_utf8_lossy(src),
                    a.len(),
                    e.len(),
                    a.iter().zip(&e).position(|(x, y)| x != y)
                );
            }
        }
        let eq = actual
            .data
            .prototypes
            .iter()
            .zip(expected.data.prototypes.iter())
            .all(|(a, b)| {
                a.code().len() == b.code().len()
                    && a.code()
                        .iter()
                        .zip(b.code())
                        .all(|(x, y)| (x.op, x.a, x.b, x.c) == (y.op, y.a, y.b, y.c))
            });
        if !eq {
            raw_mismatches += 1;
        }
    }
    eprintln!(
        "direct differential: accepted {accepted}, fallback {fallback}, invalid {invalid}, native mismatches {mismatches}, raw mismatches {raw_mismatches}"
    );
    assert!(accepted >= 1900);
    assert_eq!(mismatches, 0);
    assert_eq!(raw_mismatches, 0);
}

#[cfg(test)]
#[test]
fn direct_file_frontend_probe_structural() {
    let name = b"=file-combinations";
    let heads = [
        "local a,b,t=1,2,{};",
        "local a,b,t=0,3,{x=1};",
        "local a,b,t=3,4,{1,2,3};",
    ];
    let bodies = [
        "a=b; b=a; t[1]=a; return t[1]",
        "a,b=b,a; return a,b",
        "local x,y,z=f(); return x,y,z",
        "local x,y,z=1,f(); return x,y,z",
        "t.x=a+b; t[b]=a; return t",
        "if a==b then a=1 else a=2 end; return a",
        "if a>0 and b<5 then a=b end; return a",
        "while a<b do a=a+1 end; return a",
        "for i=1,b do t[i]=i end; return t",
        "repeat a=a+1 until a>=b; return a",
        "for i=3,1,-1 do if i==2 then break end end; return a",
        "do local a=b; t[1]=a end; return t",
        "return {a,b,n=3,[1]=2}",
        "return {1,f(a)}",
        "return {f(a),1}",
        "local x={a,b}; return #x,x[1]",
        "local f=function(x,...) return arg end; return f(a,b)",
        "local f=function(x,...) return x,... end; return f(a,b)",
        "function g(a,b) local x=a+b; return x,b end; return g(a,b)",
        "function g(a,b) if a~=b then return a else return b end end; return g(a,b)",
        "local t={1,2}; function t:m(x) return self[x] end; return t:m(1)",
        "local f=function(a,...) return a,g(...) end; return f(a,b)",
        "local f=function(a,...) return g(),a,... end; return f(a,b)",
        "local f=function(x) return x*x end; return f(a)",
    ];
    let mut spare = Spare::default();
    let mut accepted = 0;
    let mut mismatches = 0;
    for prefix in heads {
        for body in bodies {
            let src = format!("{prefix} {body}");
            let src = src.as_bytes();
            let expected = crate::compile_named(src, name).unwrap();
            if let Some(actual) =
                compile_direct_file(src, ChunkName::Bytes(name), &mut spare).unwrap()
            {
                accepted += 1;
                let dump =
                    |p: &Program| crate::chunk51::dump(&p.data, p.data.entry as usize).unwrap();
                if dump(&actual) != dump(&expected) {
                    mismatches += 1;
                    eprintln!("structural mismatch {:?}", String::from_utf8_lossy(src));
                }
            }
            assert_eq!(spare.names.capacity(), spare.names.allocated_capacity());
            for f in &spare.functions {
                assert_eq!(f.code.capacity(), f.code.allocated_capacity());
                assert_eq!(f.locals.capacity(), f.locals.allocated_capacity());
                assert_eq!(f.loops.capacity(), f.loops.allocated_capacity());
                assert_eq!(f.gc_maps.capacity(), f.gc_maps.allocated_capacity());
                assert_eq!(f.debug_calls.capacity(), f.debug_calls.allocated_capacity());
                assert_eq!(
                    f.debug_locals.capacity(),
                    f.debug_locals.allocated_capacity()
                );
                assert!(f.constants.workspace_owned());
            }
        }
    }
    eprintln!("structural accepted {accepted}/72; mismatches {mismatches}");
    for s in [
        b"function f(a) return 1".as_slice(),
        b"local a =",
        b"return 1; local a=2",
        b"break",
        b"local x={1,",
        b"function f() return ... end",
        b"for i=1,3 do",
    ] {
        assert!(crate::compile_named(s, name).is_err());
        assert!(
            compile_direct_file(s, ChunkName::Bytes(name), &mut spare)
                .unwrap()
                .is_none(),
            "accepted invalid {:?}",
            String::from_utf8_lossy(s)
        );
    }
    assert_eq!(mismatches, 0);
    let source = b"for i=f(1),10 do print(i) end";
    let expected = crate::compile_named(source, name).unwrap();
    let actual = compile_direct_file(source, ChunkName::Bytes(name), &mut spare)
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::chunk51::dump(&actual.data, actual.data.entry as usize).unwrap(),
        crate::chunk51::dump(&expected.data, expected.data.entry as usize).unwrap()
    );
    // A nonterminal relocated call still uses the complete compiler.
    let source = b"for i=f(1)+1,10 do print(i) end";
    assert!(crate::compile_named(source, name).is_ok());
    assert!(
        compile_direct_file(source, ChunkName::Bytes(name), &mut spare)
            .unwrap()
            .is_none()
    );
}

#[cfg(test)]
#[test]
fn direct_file_frontend_probe_other_official_sources() {
    // The file compiler is not selected by fixture name. Independently
    // check every small official source it happens to accept.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/lua5.1-tests");
    let mut accepted = 0;
    let mut mismatches = 0;
    let mut spare = Spare::default();
    let mut paths: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|x| x.unwrap().path())
        .filter(|x| x.extension().is_some_and(|e| e == "lua"))
        .collect();
    paths.sort();
    for path in paths {
        let source = std::fs::read(&path).unwrap();
        if !(512..=16 * 1024).contains(&source.len()) {
            continue;
        }
        let name = b"=official-file-differential";
        let Ok(expected) = crate::compile_named(&source, name) else {
            continue;
        };
        if let Some(actual) =
            compile_direct_file(&source, ChunkName::Bytes(name), &mut spare).unwrap()
        {
            accepted += 1;
            let dump = |p: &Program| crate::chunk51::dump(&p.data, p.data.entry as usize).unwrap();
            let equal = dump(&actual) == dump(&expected);
            eprintln!(
                "other official direct {} native equal={equal}",
                path.file_name().unwrap().to_string_lossy()
            );
            if !equal {
                mismatches += 1;
            }
        }
    }
    eprintln!("other official accepted {accepted}, mismatches {mismatches}");
    assert_eq!(mismatches, 0);
}

#[cfg(test)]
#[test]
fn direct_file_frontend_probe_reserved_control_calls() {
    let name = b"=control-calls";
    let mut spare = Spare::default();
    let sources: &[&[u8]] = &[
        b"local sum=0; for i=1,tonumber('3') do sum=sum+i end; return sum",
        b"local sum=0; for i=tonumber('1'),3,tonumber('1') do sum=sum+i end; return sum",
        b"local bound=tonumber; local sum=0; for i=1,bound('3') do sum=sum+i end; return sum",
        b"local values={...}; for i=1,select('#',...) do assert(values[i]==select(i,...)) end; return values[1]",
        b"local v={...}; for i=1,select('#',...) do assert(v[i]==select(i,...)) end; assert(v[select('#',...)+1]==nil); return true",
        b"local function f() local function g() for i=f(1),10 do end end end",
    ];
    let dump = |program: &Program| {
        crate::chunk51::dump(&program.data, program.data.entry as usize).unwrap()
    };
    for &source in sources {
        let general = crate::compile_named(source, name).unwrap();
        let actual = compile_direct_file(source, ChunkName::Bytes(name), &mut spare)
            .unwrap()
            .unwrap_or_else(|| panic!("unexpected fallback: {}", String::from_utf8_lossy(source)));
        assert_eq!(
            dump(&actual),
            dump(&general),
            "{}",
            String::from_utf8_lossy(source)
        );
    }
}

#[cfg(test)]
#[test]
fn relocated_control_calls_do_not_escape_their_expression_or_function() {
    let name = b"=control-boundaries";
    let mut spare = Spare::default();
    let dump = |program: &Program| {
        crate::chunk51::dump(&program.data, program.data.entry as usize).unwrap()
    };
    for source in [
        b"for j=1,tonumber('2')+1 do end".as_slice(),
        b"for j=1,(tonumber('2')) do end",
        b"for j=1,g().limit do end",
        b"for j=1,g(function() local a,b,c,d = 0; return h(a,b,c,d) end) do end",
        b"for j=g(function() for k=1,h() do end; return 1 end),2 do end",
    ] {
        let expected = crate::compile_named(source, name).unwrap();
        if let Some(actual) =
            compile_direct_file(source, ChunkName::Bytes(name), &mut spare).unwrap()
        {
            assert_eq!(
                dump(&actual),
                dump(&expected),
                "{}",
                String::from_utf8_lossy(source)
            );
        }
    }
}

#[cfg(test)]
#[test]
fn direct_file_frontend_probe_recycles_function_pool() {
    assert!(size_of::<Value>() <= 16);
    assert!(size_of::<Expression>() <= 40);
    let mut spare = Spare::default();
    let name = b"=file-reuse";
    let source = b"local function f(x) local function g(y) return x+y end; return g end; local function h(a) return f(a) end; return h(2)(3)";
    let expected = crate::compile_named(source, name).unwrap();
    let dump = |p: &Program| crate::chunk51::dump(&p.data, p.data.entry as usize).unwrap();
    let expected = dump(&expected);
    for _ in 0..32 {
        let actual = compile_direct_file(source, ChunkName::Bytes(name), &mut spare)
            .unwrap()
            .unwrap();
        assert_eq!(dump(&actual), expected);
        assert_eq!(spare.functions.len(), 3);
        assert!(spare.parents.is_empty());
        for function in &spare.functions {
            assert!(function.constants.workspace_owned());
            assert_eq!(function.code.capacity(), function.code.allocated_capacity());
            assert_eq!(
                function.gc_maps.capacity(),
                function.gc_maps.allocated_capacity()
            );
            assert_eq!(
                function.locals.capacity(),
                function.locals.allocated_capacity()
            );
            assert_eq!(
                function.debug_calls.capacity(),
                function.debug_calls.allocated_capacity()
            );
        }
        assert!(
            compile_direct_file(
                b"local function f() local function g() for i=f(1)+1,10 do end end end",
                ChunkName::Bytes(name),
                &mut spare
            )
            .unwrap()
            .is_none()
        );
        assert!(spare.parents.is_empty());
    }
}

#[cfg(test)]
#[test]
fn direct_file_frontend_probe_indexed_writes_and_logical_operands() {
    let name = b"=file";
    let mut spare = Spare::default();
    for input in [
        b"a.b.c=1".as_slice(),
        b"local x=1; a . b . c = x",
        b"a.b.c.d=1",
        b"local a={}; a.b.c=g()",
        b"function f(a) a.b.c.d=1 end",
        b"a.b.c = function(...) return ... end",
        b"a.b\n.c=1",
        b"a.b.c()",
        b"a.x,b,a[1]=1,2,f()",
        b"a[f()],b,a[f()+3]=f(),a,'x'",
        b"local a,b,c={}; a.x,b,a[1]=1,2,f()",
        b"local a,b,c={}; b,a.x,c=1,2,3",
        b"local a={}; local k=2; a[k],k,a.x=1,3,4",
        b"local a={}; a.x,a={1},{}",
        b"local a={}; a.b.c,a={1},{}",
        b"a,b=f(),1,2,3,f()",
        b"a,b=f(),1,2,3,g",
        b"a,b=f(),1,2,3,(f())",
        b"local a,b=f(),1,2,3,f()",
        b"a[1].alo(a[2])",
        b"local a={}; a[1].alo(a[2])",
        b"a[print](1)",
        b"local a={}; a[print](1)",
        b"a[1], f(a)[2], b, c = {},10,a[1],a[f],6,10,23,f(a),2",
        b"local a={}; a[f()].x=1",
        b"a[f()][g()]=1",
        b"local a={}; a[f()][g()]=1",
        b"local a,i,j,b; i,a[i],a,j,a[j],a[i+j]=j,i,i,b,j,i",
        b"assert((10 and 2)==2)",
        b"assert((nil or 'x')=='x')",
        b"assert((false or 10)==10)",
        b"assert(not (nil and f(nil)))",
        b"assert(not not (6 or nil))",
        b"assert(not not (nil and 56)==false)",
        b"assert(not not (nil and true)==false)",
        b"assert(not ((a and b)))",
        b"local a,b=f(),1,2,3,f(); local c=4; return a,b,c",
        b"local a=1,2,3; local b=4; return a,b",
        b"assert((true and false)==false)",
        b"assert((false or nil)==nil)",
        b"assert(not (a and b or c))",
        b"assert(not (1 and 2))",
        b"assert(not ((nil or 3) and a))",
        b"assert(not (f(a and b)))",
    ] {
        let ordinary = crate::compile_named(input, name).unwrap();
        let direct = compile_direct_file(input, ChunkName::Bytes(name), &mut spare)
            .unwrap()
            .expect("named chain supported");
        let dump = |p: &Program| crate::chunk51::dump(&p.data, p.data.entry as usize).unwrap();
        assert_eq!(
            dump(&ordinary),
            dump(&direct),
            "{}",
            String::from_utf8_lossy(input)
        );
    }
}

#[cfg(test)]
#[test]
fn direct_file_frontend_probe_constant_loop_admission() {
    for source in [
        b"while true do break end".as_slice(),
        b"while 1 do break end",
        b"while nil do end",
        b"while false do end",
    ] {
        assert!(unsupported_constant_while(source));
        assert!(crate::compile_named(source, b"=loop").is_ok());
        assert!(
            compile_direct_file(source, ChunkName::Bytes(b"=loop"), &mut Spare::default())
                .unwrap()
                .is_none()
        );
    }
    for source in [
        b"while a do break end".as_slice(),
        b"while 1==a do end",
        b"while true and f() do end",
        b"while falsehood do end",
    ] {
        assert!(!unsupported_constant_while(source));
    }
}

#[cfg(test)]
#[test]
fn direct_file_frontend_probe_closed_text() {
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/lua5.1-tests/literals.lua");
    let bytes = std::fs::read(fixtures).unwrap();
    let opening = b"prog = [=[";
    let start = bytes
        .windows(opening.len())
        .position(|s| s == opening)
        .unwrap()
        + opening.len();
    let tail = &bytes[start..];
    let end = tail.windows(3).position(|s| s == b"]=]").unwrap();
    let source = tail[..end].strip_prefix(b"\n").unwrap_or(&tail[..end]);
    assert!(source.len() >= 512);
    let name = source;
    let expected = crate::compile_named(source, name).unwrap();
    let direct =
        compile_direct_file(source, ChunkName::Bytes(name), &mut Spare::default()).unwrap();
    eprintln!(
        "nested complete text len={} direct={}",
        source.len(),
        direct.is_some()
    );
    let direct = direct.expect("complete medium source");
    let dump = |p: &Program| crate::chunk51::dump(&p.data, p.data.entry as usize).unwrap();
    assert_eq!(dump(&direct), dump(&expected));
    // Reuse the production VM's bounded complete-source path, not only the
    // internal emitter, and ensure it publishes the same native program.
    let mut vm = crate::Vm::new();
    let actual = vm.compile_source(source, name).unwrap();
    assert_eq!(dump(&actual), dump(&expected));
}
