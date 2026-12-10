//! Register allocation and Lua 5.1 bytecode emission.

use crate::memory::{
    CompactMetadata, MetadataPool,
    fallible::{self, SliceExt, VecExt},
};
use crate::{
    Error, ErrorKind,
    bytecode::{
        BOOLEAN_SKIP, COMPARE_BRANCH, ChunkName, Constant, DebugCall, DebugInfo, DebugLocal,
        DebugName, DebugNames, Instruction, InstructionMetadata, NUMERIC_WHILE, NameKind, OPEN,
        OPEN_ARGS, Op, Program, Prototype, PrototypeBody, RK, RegisterMaps, Upvalue,
    },
    lexer::{Kind, Lexeme, LexemeView},
    parser::{
        Ast, Expr, ExprId, NameBinding, SOURCE_REUSE_LIMIT, StatementBatch, Stmt, StmtId,
        WIDE_CONSTRUCTOR_FIELDS,
    },
};

mod boolean;
mod buffers;
mod constants;
pub(crate) use constants::ConstantBinder;
mod direct;
mod direct_file;
pub(crate) use direct_file::{compile_direct_file, compile_direct_file_bound};
mod expressions;
mod numeric_templates;
mod register_map_index;
mod statements;
mod tasks;
mod templates;
pub(crate) use direct::{
    DirectOutput, ScalarEnvironment, compile_direct, evaluate_direct_effects,
    evaluate_direct_scalar,
};
mod literal;
pub(crate) use literal::{Literal, compile_literal_return, scan as scan_literal_return};
use tasks::Task;

/// Bytes of a local or upvalue name in the compiler's name pool.
#[derive(Clone, Copy)]
struct Name {
    start: u32,
    len: u32,
    /// The first eight bytes, zero padded: most lookups reject without the pool.
    head: u64,
}
fn name_head(name: &[u8]) -> u64 {
    let mut bytes = [0; 8];
    let len = name.len().min(8);
    bytes[..len].copy_from_slice(&name[..len]);
    u64::from_le_bytes(bytes)
}
impl Name {
    fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.start as usize + self.len as usize
    }
    /// Compare with `name`, whose `name_head` is `head`.
    fn equals(self, pool: &[u8], name: &[u8], head: u64) -> bool {
        self.head == head
            && self.len as usize == name.len()
            && (name.len() <= 8 || pool[self.range()] == *name)
    }
}
struct Local {
    name: Name,
    reg: u8,
    debug: usize,
    captured: bool,
}
const TAIL: u32 = OPEN - 1;
const RK_LOAD: u16 = 2;
pub(crate) const MIN_SHARED_TABLE_LITERALS: usize = 64;
#[derive(Clone, Copy)]
enum Target {
    Local(u8),
    Upvalue(u16),
    Global(u32),
    Index(u8, TargetKey),
}
#[derive(Clone, Copy)]
enum TargetKey {
    Register(u8),
    Constant(u32),
}

enum CallName<'a> {
    Stored(DebugName),
    Text(&'a [u8]),
}

#[derive(Clone, Copy)]
enum LineUse {
    Operand,
    Condition,
    Copy,
}

// Keep the instruction and its temporary metadata together during emission.
// Projecting the instruction lets lowering and jump patching share their fields.
#[derive(Clone, Copy)]
#[repr(C)]
struct Emission {
    instruction: Instruction,
    metadata: CompactMetadata,
}
const _: () = assert!(size_of::<Emission>() == 12);
impl std::ops::Deref for Emission {
    type Target = Instruction;
    fn deref(&self) -> &Instruction {
        &self.instruction
    }
}
impl std::ops::DerefMut for Emission {
    fn deref_mut(&mut self) -> &mut Instruction {
        &mut self.instruction
    }
}
struct PrefixSlots([u8; 65]);
impl Default for PrefixSlots {
    fn default() -> Self {
        Self([0; 65])
    }
}
#[derive(Default)]
struct Function {
    code: crate::memory::AstBuffer<Emission>,
    line_pairs: MetadataPool,
    file_code_estimate: u16,
    /// The direct parser can redirect these exits through a source jump.
    pending_jumps: boolean::List,
    // Empty dense tables keep the function in consecutive-prefix mode.
    gc_narrow: crate::memory::AstBuffer<u64>,
    gc_maps: crate::memory::AstBuffer<[u64; 4]>,
    gc_prefix_slots: PrefixSlots,
    gc_prefix_dirty: bool,
    gc_prefix_start: u8,
    gc_prefix_len: u8,
    gc_index: register_map_index::Index,
    gc_last: Option<u16>,
    live: [u64; 4],
    debug_hidden: [u64; 4],
    debug_named: [u64; 4],
    constants: constants::Constants,
    locals: crate::memory::AstBuffer<Local>,
    upvalues: Vec<(Name, Upvalue)>,
    loops: crate::memory::AstBuffer<(u16, boolean::List)>,
    next: u16,
    max: u16,
    params: u16,
    vararg: bool,
    compat_arg: bool,
    has_jump: bool,
    defined: [u32; 2],
    debug_upvalues: Vec<DebugName>,
    debug_locals: crate::memory::AstBuffer<DebugLocal>,
    debug_calls: crate::memory::AstBuffer<DebugCall>,
    debug_names: DebugNames,
    debug_temporaries: Vec<u8>,
    active_lines: Vec<u32>,
    hook_visible: usize,
    logical_tests: Vec<usize>,
    debug_stack: u16,
    zero_sign: Option<bool>,
}

impl Function {
    #[inline]
    fn set_after_map(&mut self, pc: usize, after: u16) -> Result<(), Error> {
        self.code[pc].metadata = self
            .line_pairs
            .replace_after(self.code[pc].metadata, after)?;
        Ok(())
    }
    fn set_code_line(&mut self, pc: usize, line: u32) -> Result<(), Error> {
        let old = self.code[pc].metadata;
        self.code[pc].metadata = self.line_pairs.replace_line(old, line)?;
        Ok(())
    }
    /// Restore the default state while keeping every buffer's capacity.
    #[inline(never)]
    fn reset(&mut self) {
        self.code.clear();
        self.line_pairs.clear();
        self.file_code_estimate = 0;
        self.pending_jumps = boolean::List::default();
        self.gc_narrow.clear();
        self.gc_maps.clear();
        if self.gc_prefix_dirty {
            self.gc_prefix_slots.0.fill(0);
            self.gc_prefix_dirty = false;
        }
        self.gc_prefix_start = 0;
        self.gc_prefix_len = 0;
        self.gc_index.clear();
        self.gc_last = None;
        self.live = [0; 4];
        self.debug_hidden = [0; 4];
        self.debug_named = [0; 4];
        self.constants.clear();
        self.locals.clear();
        self.upvalues.clear();
        self.loops.clear();
        self.next = 0;
        self.max = 0;
        self.params = 0;
        self.vararg = false;
        self.compat_arg = false;
        self.has_jump = false;
        self.defined = [0; 2];
        self.debug_upvalues.clear();
        self.debug_locals.clear();
        self.debug_calls.clear();
        self.debug_names.clear();
        self.debug_temporaries.clear();
        self.active_lines.clear();
        self.hook_visible = 0;
        self.logical_tests.clear();
        self.debug_stack = 0;
        self.zero_sign = None;
    }
}

struct Compiler<'a, 'b> {
    ast: &'a Ast,
    source: &'a [u8],
    // Move only a pointer when entering or leaving a nested function.
    function: Box<Function>,
    parents: Vec<Box<Function>>,
    /// Finished functions whose cleared buffers serve later nested functions.
    spare: Vec<Box<Function>>,
    /// Local and upvalue names of every function in this compilation.
    names: crate::memory::AstBuffer<u8>,
    prototypes: crate::memory::AstBuffer<Prototype>,
    templates: templates::Templates,
    numeric_templates: numeric_templates::NumericTemplates,
    template_locale: Option<u64>,
    tasks: crate::memory::AstBuffer<Task<'a>>,
    /// Assignment targets nest if a target or value contains a function.
    assignment_targets: crate::memory::AstBuffer<Target>,
    result: u8,
    boolean: boolean::Boolean,
    line: u32,
    binder: Option<&'a mut (dyn ConstantBinder + 'b)>,
}

/// Code generation storage kept between compilations by one owner.
#[derive(Default)]
pub(crate) struct Spare {
    functions: Vec<Box<Function>>,
    parents: Vec<Box<Function>>,
    names: crate::memory::AstBuffer<u8>,
    tasks: crate::memory::AstBuffer<Task<'static>>,
    assignment_targets: crate::memory::AstBuffer<Target>,
    templates: templates::Templates,
    numeric_templates: numeric_templates::NumericTemplates,
    code: buffers::Pool,
    // A cold owner can compile a handful of small chunks without reserving
    // permanent scratch. Repeated compilations amortize retained storage.
    short_workspace_attempts: u8,
}

impl Spare {
    pub(crate) fn recycle_code(&mut self, program: &mut crate::bytecode::ProgramOwner) {
        self.code.recycle(program);
    }
}

/// Reuse an empty continuation stack for a borrow of a different syntax tree.
#[allow(unsafe_code)]
fn recycle<'b>(
    mut tasks: crate::memory::AstBuffer<Task<'_>>,
) -> crate::memory::AstBuffer<Task<'b>> {
    tasks.clear();
    // SAFETY: the buffer contains no initialized Task and changing its
    // lifetime changes neither element layout nor ownership of the storage.
    // A borrowed workspace remains within the same synchronous compilation.
    unsafe { std::mem::transmute(tasks) }
}

fn copy_boxed<T: Copy>(values: &[T], old: Option<Box<[T]>>) -> Result<Box<[T]>, Error> {
    if let Some(mut buffer) = old.filter(|buffer| buffer.len() == values.len()) {
        buffer.copy_from_slice(values);
        Ok(buffer)
    } else {
        values.try_boxed()
    }
}

pub(crate) fn compile(ast: Ast, source: &[u8], name: &[u8]) -> Result<Program, Error> {
    compile_named(ast, source, ChunkName::Bytes(name))
}

pub(crate) fn compile_named(
    mut ast: Ast,
    source: &[u8],
    name: ChunkName<'_>,
) -> Result<Program, Error> {
    compile_with_templates(&mut ast, source, name, &mut Spare::default(), None)
}

/// Compile with storage from `spare`, which keeps it again after success.
pub(crate) fn compile_in(
    ast: &mut Ast,
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    parse_locale: u64,
) -> Result<Program, Error> {
    let same_locale = parse_locale == crate::locale::revision();
    if !same_locale {
        // Two identical source fragments may have been tokenized under
        // different rules if the locale changed during this parse.
        for metadata in &mut ast.functions {
            metadata.template_source = [0; 2];
        }
    }
    let template_locale =
        (same_locale && !crate::memory::compilation::active()).then_some(parse_locale);
    compile_with_templates(ast, source, name, spare, template_locale)
}

fn compile_with_templates(
    ast: &mut Ast,
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    template_locale: Option<u64>,
) -> Result<Program, Error> {
    if source.len() < 4096
        && !crate::memory::compilation::active()
        && spare.short_workspace_attempts < 4
    {
        spare.short_workspace_attempts += 1;
        compile_with_template_storage::<true>(ast, source, name, spare, template_locale)
    } else {
        compile_with_template_storage::<false>(ast, source, name, spare, template_locale)
    }
}

#[allow(unsafe_code)]
#[inline(never)]
fn compile_with_template_storage<const SCOPED: bool>(
    ast: &mut Ast,
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    template_locale: Option<u64>,
) -> Result<Program, Error> {
    // Like closed-file emission, a short already-parsed chunk can keep its
    // temporary continuation stack and root indexes in synchronous storage.
    // The published bytecode and constants never borrow this workspace.
    let mut task_workspace = [const { std::mem::MaybeUninit::<Task<'static>>::uninit() }; 64];
    let mut constants_workspace = constants::Workspace::default();
    let mut narrow_map_workspace = [const { std::mem::MaybeUninit::<u64>::uninit() }; 128];
    let mut map_workspace = [const { std::mem::MaybeUninit::<[u64; 4]>::uninit() }; 128];
    let mut index_workspace = [const { std::mem::MaybeUninit::<u32>::uninit() }; 256];
    let mut call_workspace = [const { std::mem::MaybeUninit::<DebugCall>::uninit() }; 64];
    let mut debug_workspace = [const { std::mem::MaybeUninit::<DebugLocal>::uninit() }; 32];
    let mut names_workspace = [const { std::mem::MaybeUninit::<u8>::uninit() }; 256];
    let mut locals_workspace = [const { std::mem::MaybeUninit::<Local>::uninit() }; 32];
    let mut targets_workspace = [const { std::mem::MaybeUninit::<Target>::uninit() }; 16];
    let mut loops_workspace =
        [const { std::mem::MaybeUninit::<(u16, boolean::List)>::uninit() }; 8];
    let mut c = Compiler::begin(ast, source, spare, template_locale)?;
    if SCOPED {
        // SAFETY: these buffers live until the compiler is dropped. The
        // root may be parked behind nested functions, but finish_root
        // detaches every attachment before transferring storage to Spare.
        unsafe {
            fn attach<T>(
                buffer: &mut crate::memory::AstBuffer<T>,
                storage: &mut [std::mem::MaybeUninit<T>],
            ) {
                if buffer.capacity() == 0 {
                    // SAFETY: only the enclosing synchronous compiler has
                    // access until its explicit detach or destruction.
                    unsafe {
                        buffer.attach(
                            std::ptr::NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                            storage.len(),
                        );
                    }
                }
            }
            if c.tasks.capacity() == 0 {
                c.tasks.attach(
                    std::ptr::NonNull::new(task_workspace.as_mut_ptr().cast()).unwrap(),
                    task_workspace.len(),
                );
            }
            c.function
                .constants
                .attach_workspace(&mut constants_workspace);
            attach(&mut c.function.gc_narrow, &mut narrow_map_workspace);
            attach(&mut c.function.gc_maps, &mut map_workspace);
            c.function.gc_index.attach_empty(&mut index_workspace);
            attach(&mut c.function.debug_calls, &mut call_workspace);
            attach(&mut c.function.debug_locals, &mut debug_workspace);
            attach(&mut c.names, &mut names_workspace);
            attach(&mut c.function.locals, &mut locals_workspace);
            attach(&mut c.assignment_targets, &mut targets_workspace);
            attach(&mut c.function.loops, &mut loops_workspace);
        }
    }
    let recycle_root = template_locale.is_some() && ast.functions.is_empty();
    if !crate::memory::compilation::active() {
        let estimate = ast
            .node_count()
            .saturating_add_signed(ast.entry_code_adjustment)
            + 8;
        c.function.code.try_reserve(estimate)?;
        c.tasks.try_reserve(64)?;
        // The parser records one stack size for each nested function.
        if !recycle_root {
            c.prototypes.try_reserve_exact(ast.functions.len() + 1)?;
        }
    }
    c.tasks.try_push(Task::Block(ast.ids(ast.body)))?;
    c.run()?;
    c.line = ast.end_line;
    c.emit(Op::Return, 0, 0, 0)?;
    let count = c.function.code.len();
    if source.len() > SOURCE_REUSE_LIMIT
        && count > SOURCE_REUSE_LIMIT / size_of::<Emission>()
        && c.function.code.capacity() - count <= count / 8
        && !crate::memory::compilation::active()
        && crate::memory::PackedCode::fits_ast_scratch(count, &ast.exprs)
    {
        let empty_ast = Ast::default();
        let c = c.with_ast(&empty_ast, source);
        let scratch = crate::memory::PackedCode::ast_scratch_words(count, &mut ast.exprs);
        let result = c.finish_root::<true>(spare, recycle_root, name, scratch);
        ast.clear();
        return result;
    }
    c.finish_root::<false>(spare, recycle_root, name, &mut [])
}

#[allow(unsafe_code)]
pub(crate) fn compile_closed_statements(
    parser: &mut crate::parser::Parser,
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    locale: u64,
) -> Result<Program, Error> {
    // SAFETY: the inner compiler borrows each published statement batch and
    // may use the cleared expression arena as code scratch. Neither the AST
    // nor its attached storage leaves the parser during this synchronous call.
    unsafe {
        parser.with_closed_scratch(source.len(), |parser| {
            compile_closed_statements_inner(parser, source, name, spare, locale)
        })
    }
}

#[allow(unsafe_code)]
fn compile_closed_statements_inner(
    parser: &mut crate::parser::Parser,
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
    locale: u64,
) -> Result<Program, Error> {
    let empty = Ast::default();
    // Declared before the compiler so unwinding or returning drops the
    // attachment before this uninitialized workspace goes out of scope.
    let mut task_workspace = [const { std::mem::MaybeUninit::<Task<'static>>::uninit() }; 64];
    let mut constant_workspace = constants::Workspace::default();
    let mut narrow_map_workspace = [const { std::mem::MaybeUninit::<u64>::uninit() }; 128];
    let mut register_map_workspace = [const { std::mem::MaybeUninit::<[u64; 4]>::uninit() }; 128];
    let mut register_index_workspace = [const { std::mem::MaybeUninit::<u32>::uninit() }; 256];
    let map_slots = if source.len() < 4096 { 128 } else { 64 };
    let mut name_workspace = [const { std::mem::MaybeUninit::<u8>::uninit() }; 1024];
    let mut local_workspace = [const { std::mem::MaybeUninit::<Local>::uninit() }; 48];
    let mut loop_workspace =
        [const { std::mem::MaybeUninit::<(u16, boolean::List)>::uninit() }; 16];
    let mut target_workspace = [const { std::mem::MaybeUninit::<Target>::uninit() }; 32];
    let mut scope_workspace = [const { std::mem::MaybeUninit::<(usize, u16)>::uninit() }; 16];
    let mut call_workspace = [const { std::mem::MaybeUninit::<DebugCall>::uninit() }; 256];
    let mut debug_local_workspace = [const { std::mem::MaybeUninit::<DebugLocal>::uninit() }; 64];
    let mut emission_workspace = [const { std::mem::MaybeUninit::<Emission>::uninit() }; 768];
    let mut prototype_workspace = [const { std::mem::MaybeUninit::<Prototype>::uninit() }; 16];
    let mut pending: Option<Compiler<'_, '_>> = None;
    let mut scopes = crate::memory::AstBuffer::default();
    if !crate::memory::compilation::active() {
        // SAFETY: the scope stack is destroyed before its backing array.
        unsafe {
            scopes.attach(
                std::ptr::NonNull::new(scope_workspace.as_mut_ptr().cast()).unwrap(),
                scope_workspace.len(),
            );
        }
    }
    let (end_line, stack) = parser.visit_statement_batches(source, |batch| {
        let ast = match batch {
            StatementBatch::Statements(ast) => ast,
            _ => &empty,
        };
        let mut running = match pending.take() {
            Some(compiler) => compiler.with_ast(ast, source),
            None => {
                let mut compiler = Compiler::begin(ast, source, spare, Some(locale))?;
                if compiler.tasks.capacity() == 0 && !crate::memory::compilation::active() {
                    // SAFETY: only this compiler can access the workspace.
                    // The Task lifetime is erased only while it is empty;
                    // finish_root detaches before returning storage to Spare.
                    unsafe {
                        compiler.tasks.attach(
                            std::ptr::NonNull::new(task_workspace.as_mut_ptr().cast()).unwrap(),
                            task_workspace.len(),
                        );
                    }
                }
                if !crate::memory::compilation::active() {
                    // SAFETY: this workspace outlives the synchronous root
                    // compiler, and finish_root detaches before Spare reuse.
                    unsafe {
                        compiler
                            .function
                            .constants
                            .attach_workspace(&mut constant_workspace);
                    }
                }
                if !crate::memory::compilation::active() {
                    // SAFETY: both workspaces outlive the synchronous root
                    // compiler. Published maps copy their records, and both
                    // temporary buffers detach before transfer to Spare.
                    unsafe {
                        if compiler.function.gc_narrow.capacity() == 0 {
                            compiler.function.gc_narrow.attach(
                                std::ptr::NonNull::new(narrow_map_workspace.as_mut_ptr().cast())
                                    .unwrap(),
                                map_slots,
                            );
                        }
                        if compiler.function.gc_maps.capacity() == 0 {
                            compiler.function.gc_maps.attach(
                                std::ptr::NonNull::new(register_map_workspace.as_mut_ptr().cast())
                                    .unwrap(),
                                map_slots,
                            );
                        }
                        compiler
                            .function
                            .gc_index
                            .attach_empty(&mut register_index_workspace[..map_slots * 2]);
                    }
                }
                if !crate::memory::compilation::active() {
                    // SAFETY: root storage remains in this synchronous call,
                    // including while the root is parked in a parent stack.
                    // finish_root detaches it before returning to Spare.
                    unsafe {
                        if compiler.function.debug_calls.capacity() == 0 {
                            compiler.function.debug_calls.attach(
                                std::ptr::NonNull::new(call_workspace.as_mut_ptr().cast()).unwrap(),
                                call_workspace.len(),
                            );
                        }
                        if compiler.function.debug_locals.capacity() == 0 {
                            compiler.function.debug_locals.attach(
                                std::ptr::NonNull::new(debug_local_workspace.as_mut_ptr().cast())
                                    .unwrap(),
                                debug_local_workspace.len(),
                            );
                        }
                    }
                }
                compiler.tasks.try_reserve(64)?;
                if !crate::memory::compilation::active() {
                    // SAFETY: these arrays outlive the synchronous compiler,
                    // including a root parked behind nested functions. None
                    // of the attached allocations may be returned to Spare.
                    unsafe {
                        if compiler.names.capacity() == 0 {
                            compiler.names.attach(
                                std::ptr::NonNull::new(name_workspace.as_mut_ptr().cast()).unwrap(),
                                name_workspace.len(),
                            );
                        }
                        if compiler.assignment_targets.capacity() == 0 {
                            compiler.assignment_targets.attach(
                                std::ptr::NonNull::new(target_workspace.as_mut_ptr().cast())
                                    .unwrap(),
                                target_workspace.len(),
                            );
                        }
                        if compiler.function.locals.capacity() == 0 {
                            compiler.function.locals.attach(
                                std::ptr::NonNull::new(local_workspace.as_mut_ptr().cast())
                                    .unwrap(),
                                local_workspace.len(),
                            );
                        }
                        if compiler.function.loops.capacity() == 0 {
                            compiler.function.loops.attach(
                                std::ptr::NonNull::new(loop_workspace.as_mut_ptr().cast()).unwrap(),
                                loop_workspace.len(),
                            );
                        }
                    }
                }
                if source.len() < 4096 && !crate::memory::compilation::active() {
                    // SAFETY: both arrays outlive the compiler, including a
                    // root parked behind nested functions. Root completion
                    // detaches code and publishes prototypes into owned storage.
                    unsafe {
                        if compiler.function.code.capacity() == 0 {
                            compiler.function.code.attach(
                                std::ptr::NonNull::new(emission_workspace.as_mut_ptr().cast())
                                    .unwrap(),
                                emission_workspace.len(),
                            );
                        }
                        compiler.prototypes.attach(
                            std::ptr::NonNull::new(prototype_workspace.as_mut_ptr().cast())
                                .unwrap(),
                            prototype_workspace.len(),
                        );
                    }
                }
                compiler.function.code.try_reserve(source.len() / 8 + 8)?;
                let capacity = compiler.function.code.allocated_capacity();
                if (512..4096).contains(&capacity) {
                    compiler.function.file_code_estimate = capacity as u16;
                }
                compiler
            }
        };
        match batch {
            StatementBatch::Statements(ast) => {
                if running.function.zero_sign.is_none()
                    && let Some(negative) = ast.root_zero_sign
                {
                    running.function.constants.set_zero_sign(negative);
                }
                running.function.zero_sign = ast.root_zero_sign;
                running.tasks.try_push(Task::Block(ast.ids(ast.body)))?;
                running.run()?;
            }
            StatementBatch::EnterScope(line) => {
                running.line = line;
                scopes.try_push((running.function.locals.len(), running.function.next))?;
            }
            StatementBatch::LeaveScope => {
                let (locals, next) = scopes.pop().expect("compiler scope");
                running.tasks.try_push(Task::ScopeEnd(locals, next))?;
                running.run()?;
            }
        }
        pending = Some(running.with_ast(&empty, source));
        Ok(())
    })?;
    debug_assert!(scopes.is_empty());
    if locale != crate::locale::revision() {
        return Err(Error::new_static(
            ErrorKind::Unsupported,
            0,
            "locale changed during parsing",
        ));
    }
    let mut c = pending.expect("root compiler");
    c.line = end_line;
    c.function.debug_stack = stack;
    c.emit(Op::Return, 0, 0, 0)?;
    let recycle_root = c.prototypes.is_empty();
    let count = c.function.code.len();
    // Publish roots with children from their emission block when the
    // allocation is close to the size of the finished code.
    if !recycle_root
        && c.function.code.allocated_capacity() != 0
        && count >= if source.len() < 4096 { 384 } else { 1024 }
        && c.function.code.capacity() - count <= count * 2 / 3
        && let Some(scratch) = parser.closed_code_workspace(count)
        && let Some(child) = c.spare.iter_mut().max_by_key(|child| child.code.capacity())
    {
        // The root emitter becomes the published code. Keep a finished
        // child's cleared emitter for the next chunk's root.
        let next = std::mem::take(&mut child.code);
        let program = c.finish_root::<true>(spare, false, name, scratch)?;
        let (root, children) = spare.functions.split_last_mut().expect("root emitter");
        root.code = next;
        if root.debug_calls.capacity() == 0
            && let Some(child) = children
                .iter_mut()
                .max_by_key(|child| child.debug_calls.capacity())
        {
            std::mem::swap(&mut root.debug_calls, &mut child.debug_calls);
        }
        if root.constants.values_capacity() == 0
            && let Some(child) = children
                .iter_mut()
                .max_by_key(|child| child.constants.values_capacity())
        {
            root.constants.reuse_empty_values(&mut child.constants);
        }
        return Ok(program);
    }
    c.finish_root::<false>(spare, recycle_root, name, &mut [])
}

impl<'a, 'b> Compiler<'a, 'b> {
    fn begin(
        ast: &'a Ast,
        source: &'a [u8],
        spare: &mut Spare,
        template_locale: Option<u64>,
    ) -> Result<Self, Error> {
        let mut templates = std::mem::take(&mut spare.templates);
        templates.begin(template_locale);
        let mut numeric_templates = std::mem::take(&mut spare.numeric_templates);
        numeric_templates.begin(template_locale);
        let mut functions = std::mem::take(&mut spare.functions);
        let mut function = match functions.pop() {
            Some(function) => function,
            None => fallible::boxed(Function::default())?,
        };
        function.vararg = true;
        function.zero_sign = ast.root_zero_sign;
        function.debug_stack = ast.root_stack;
        let mut names = std::mem::take(&mut spare.names);
        names.clear();
        Ok(Self {
            ast,
            source,
            function,
            parents: std::mem::take(&mut spare.parents),
            spare: functions,
            names,
            prototypes: crate::memory::AstBuffer::default(),
            templates,
            numeric_templates,
            template_locale,
            tasks: recycle(std::mem::take(&mut spare.tasks)),
            assignment_targets: std::mem::take(&mut spare.assignment_targets),
            result: 0,
            boolean: boolean::Boolean::default(),
            line: 1,
            binder: None,
        })
    }

    fn with_ast<'c>(self, ast: &'c Ast, source: &'c [u8]) -> Compiler<'c, 'c> {
        Compiler {
            ast,
            source,
            tasks: recycle(self.tasks),
            binder: None,
            ..self
        }
    }

    fn finish_root<const REUSE: bool>(
        mut self,
        spare: &mut Spare,
        recycle_root: bool,
        name: ChunkName<'_>,
        scratch: &mut [std::mem::MaybeUninit<u32>],
    ) -> Result<Program, Error> {
        let pool = recycle_root.then_some(&mut spare.code);
        let (entry, name_storage) = self.finish_with_storage::<REUSE, false>(pool, scratch)?;
        self.function.code.detach();
        self.function.constants.detach_workspace();
        self.function.locals.detach();
        self.function.loops.detach();
        self.names.detach();
        self.assignment_targets.detach();
        self.function.gc_narrow.detach();
        self.function.gc_maps.detach();
        self.function.gc_index.detach();
        self.function.debug_calls.detach();
        self.function.debug_locals.detach();
        self.spare.try_push(self.function)?;
        spare.functions = self.spare;
        debug_assert!(self.parents.is_empty());
        spare.parents = self.parents;
        spare.names = self.names;
        self.tasks.detach();
        spare.tasks = recycle(self.tasks);
        debug_assert!(self.assignment_targets.is_empty());
        spare.assignment_targets = self.assignment_targets;
        let p = Program::try_new_reusing_name(
            self.prototypes.try_into_owned()?,
            entry,
            name,
            name_storage,
        )?;
        debug_assert!(p.verify().is_ok());
        spare.templates = self.templates;
        spare.numeric_templates = self.numeric_templates;
        Ok(p)
    }

    /// A cleared function, reusing the buffers of a finished one when possible.
    fn fresh_function(&mut self) -> Result<Box<Function>, Error> {
        match self.spare.pop() {
            Some(function) => Ok(function),
            None => fallible::boxed(Function::default()),
        }
    }
    fn finish(&mut self) -> Result<u32, Error> {
        self.finish_with_buffers(None).map(|(entry, _)| entry)
    }
    fn finish_with_buffers(
        &mut self,
        pool: Option<&mut buffers::Pool>,
    ) -> Result<(u32, Box<[u8]>), Error> {
        self.finish_with_storage::<false, false>(pool, &mut [])
    }

    #[cold]
    #[inline(never)]
    fn finish_upvalues(
        names: &[u8],
        f: &mut Function,
    ) -> Result<Box<[Upvalue]>, Error> {
        fallible::reserve(&mut f.debug_upvalues, f.upvalues.len())?;
        let mut upvalues = fallible::with_capacity(f.upvalues.len())?;
        for &(name, value) in &f.upvalues {
            f.debug_upvalues.push(DebugName::store(
                &mut f.debug_names,
                &names[name.range()],
            )?);
            upvalues.push(value);
        }
        upvalues.try_into_boxed_slice()
    }

    #[cold]
    #[inline(never)]
    fn take_pooled_body(
        prototypes: &mut crate::memory::AstBuffer<Prototype>,
        pool: &mut buffers::Pool,
        code_len: usize,
    ) -> Result<
        (
            crate::memory::PackedCode,
            DebugInfo,
            crate::memory::PackedConstants,
            RegisterMaps,
            Box<[u8]>,
        ),
        Error,
    > {
        if let Some(saved) = pool.take(code_len) {
            let (slot, mut body, name) = saved.into_parts();
            *prototypes = crate::memory::AstBuffer::from_vec(slot);
            let instructions = std::mem::take(&mut body.instructions);
            let debug = std::mem::take(&mut body.debug);
            let constants = std::mem::take(&mut body.constant_pool);
            let gc_maps = std::mem::take(&mut body.gc_maps);
            Ok((instructions, debug, constants, gc_maps, name))
        } else {
            prototypes.clear();
            prototypes.try_reserve_exact(1)?;
            Ok((
                crate::memory::PackedCode::default(),
                DebugInfo::default(),
                crate::memory::PackedConstants::default(),
                RegisterMaps::default(),
                Box::default(),
            ))
        }
    }

    #[cold]
    #[inline(never)]
    fn patch_logical_tests(f: &mut Function) {
        for &pc in &f.logical_tests {
            let i = f.code[pc];
            if i.c as usize > pc
                && f.code.get(i.c as usize).is_some_and(|next| {
                    matches!(next.op, Op::JumpFalse | Op::JumpTrue)
                        && next.op != i.op
                        && next.a == i.a
                })
            {
                // Value-producing logical chains share the outer test.
                // Statement predicates retain their own callback boundary.
                f.code[pc].c += 1;
            }
        }
    }

    #[inline(never)]
    fn finish_narrow_gc_maps(
        f: &Function,
        old_maps: RegisterMaps,
    ) -> Result<RegisterMaps, Error> {
        let old_narrow = match old_maps {
            RegisterMaps::Narrow(maps) => Some(maps),
            _ => None,
        };
        Ok(RegisterMaps::Narrow(copy_boxed(&f.gc_narrow, old_narrow)?))
    }

    #[cold]
    #[inline(never)]
    fn is_numeric_while_jump(code: &[Emission], start: usize, pc: usize) -> bool {
        let Some([compare, branch, update, body @ ..]) = code.get(start..pc) else {
            return false;
        };
        matches!(compare.op, Op::Lt | Op::Le | Op::Gt | Op::Ge)
            && branch.op == Op::JumpFalse
            && branch.b == COMPARE_BRANCH
            && branch.c as usize == pc + 1
            && matches!(update.op, Op::Add | Op::Sub)
            && body.len() <= 32
            && body
                .iter()
                .all(|i| matches!(i.op, Op::Add | Op::Call | Op::Close | Op::Load | Op::Move))
            && body.iter().any(|i| i.op == Op::Call && i.b == 2 && i.c == 1)
    }

    #[cold]
    #[inline(never)]
    fn push_overflow_active_line(
        active_lines: &mut Vec<u32>,
        original_hook: u32,
        overflow_error: &mut Option<Error>,
    ) {
        if active_lines.last().copied() != Some(original_hook)
            && overflow_error.is_none()
            && let Err(err) = active_lines.try_push(original_hook)
        {
            *overflow_error = Some(err);
        }
    }

    fn finish_with_storage<const REUSE: bool, const NUMERIC_TABLE: bool>(
        &mut self,
        pool: Option<&mut buffers::Pool>,
        scratch: &mut [std::mem::MaybeUninit<u32>],
    ) -> Result<(u32, Box<[u8]>), Error> {
        let f = &mut *self.function;
        if f.has_jump {
            boolean::thread_jumps(&mut f.code);
        }
        if !f.logical_tests.is_empty() {
            Self::patch_logical_tests(f);
        }
        for local in &mut f.debug_locals {
            if local.end == u32::MAX {
                local.end = f.code.len() as u32;
            }
        }
        let upvalues = if f.upvalues.is_empty() {
            Box::default()
        } else {
            Self::finish_upvalues(&self.names, f)?
        };
        let (mut instructions, mut debug, old_constants, old_gc_maps, name_storage) =
            if let Some(pool) = pool {
                Self::take_pooled_body(&mut self.prototypes, pool, f.code.len())?
            } else {
                (
                    crate::memory::PackedCode::default(),
                    DebugInfo::default(),
                    crate::memory::PackedConstants::default(),
                    RegisterMaps::default(),
                    Box::default(),
                )
            };
        let id = self.prototypes.len() as u32;
        let instruction_count = f.code.len();
        let mut previous: Option<Instruction> = None;
        let first_line = f.defined[0].clamp(1, u32::MAX - 255);
        let mut nearby_lines = [0u64; 4];
        if !REUSE && f.line_pairs.is_compact() {
            let code: &[Emission] = &f.code;
            let active_lines = &mut f.active_lines;
            let mut overflow_error: Option<Error> = None;
            instructions.try_write_compact_infallible(instruction_count, |pc| {
                let emitted = code[pc];
                let original_hook = emitted.metadata.hook_compact();
                let mut instruction = emitted.instruction;
                if original_hook != 0 {
                    let offset = original_hook.wrapping_sub(first_line);
                    if offset < 256 {
                        nearby_lines[(offset >> 6) as usize] |= 1u64 << (offset & 63);
                    } else {
                        Self::push_overflow_active_line(
                            active_lines,
                            original_hook,
                            &mut overflow_error,
                        );
                    }
                }
                let mut metadata = emitted.metadata;
                match instruction.op {
                    Op::JumpFalse | Op::JumpTrue => {
                        if previous.is_some_and(|p| {
                            matches!(
                                p.op,
                                Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Bool
                            ) && p.a == instruction.a
                        }) {
                            metadata = metadata.without_hook_compact();
                        }
                        previous = Some(instruction);
                    }
                    Op::Bool => {
                        if code[pc + 1..]
                            .iter()
                            .find(|next| next.op != Op::Close)
                            .is_some_and(|next| {
                                matches!(next.op, Op::JumpFalse | Op::JumpTrue)
                                    && next.a == instruction.a
                            })
                        {
                            metadata = metadata.without_hook_compact();
                        }
                        previous = Some(instruction);
                    }
                    Op::Load => {
                        instruction.b &= 1;
                        previous = Some(instruction);
                    }
                    Op::Jump => {
                        if instruction.b == 0
                            && (instruction.c as usize) < pc
                            && Self::is_numeric_while_jump(code, instruction.c as usize, pc)
                        {
                            instruction.b = NUMERIC_WHILE;
                        }
                        previous = Some(instruction);
                        if instruction.b == direct::HOOK_JUMP {
                            instruction.b = 0;
                        }
                    }
                    Op::Close => {}
                    _ => {
                        previous = Some(instruction);
                    }
                }
                (instruction, metadata)
            })?;
            if let Some(err) = overflow_error {
                return Err(err);
            }
        } else {
            Self::write_instructions_slow::<REUSE>(
                f,
                &mut instructions,
                instruction_count,
                first_line,
                &mut nearby_lines,
                scratch,
            )?;
        }
        let active_lines = if f.active_lines.is_empty() {
            crate::memory::ActiveLines::Mask256 {
                first: first_line,
                bits: nearby_lines,
            }
        } else {
            Self::finish_active_lines_slow::<REUSE>(&mut f.active_lines, first_line, nearby_lines, scratch)?;
            crate::memory::ActiveLines::Slice(&f.active_lines)
        };
        debug.stack = f.debug_stack;
        debug.storage.try_replace_with_lines_reusing_calls(
            &mut f.debug_upvalues,
            &mut f.debug_locals,
            &mut f.debug_calls,
            active_lines,
            &f.debug_names,
            &f.debug_temporaries,
            REUSE && f.file_code_estimate != 0 && !self.prototypes.is_empty(),
        )?;
        if let Some(binder) = self.binder.as_deref_mut() {
            debug_assert_eq!(f.constants.bound_values().len(), f.constants.len());
            binder.commit_prototype(f.constants.bound_values())?;
        }
        // The large entry function has no later siblings that can use its
        // constant workspace. Keep reusable buffers for small source loads.
        let constants = if NUMERIC_TABLE
            || (REUSE && f.file_code_estimate != 0 && !self.prototypes.is_empty())
        {
            f.constants.finish_transferring::<true>(old_constants)?
        } else if self.source.len() > SOURCE_REUSE_LIMIT && self.parents.is_empty() {
            f.constants.finish_transferring::<false>(old_constants)?
        } else {
            f.constants.finish_reusing(old_constants)?
        };
        let gc_maps = if f.gc_maps.is_empty() && f.gc_narrow.is_empty() {
            RegisterMaps::Prefix {
                start: f.gc_prefix_start,
                len: f.gc_prefix_len,
            }
        } else if f.gc_maps.is_empty() {
            Self::finish_narrow_gc_maps(f, old_gc_maps)?
        } else {
            Self::finish_wide_gc_maps(f, old_gc_maps)?
        };
        Self::push_prototype(
            &mut self.prototypes,
            Prototype::new(
                PrototypeBody {
                    instructions,
                    gc_maps,
                    constant_pool: constants,
                    registers: f.max.max(f.debug_stack).max(2),
                    params: f.params,
                    vararg: f.vararg,
                    compat_arg: f.compat_arg,
                    upvalues,
                    bindings: Box::default(),
                    debug,
                    ..PrototypeBody::default()
                },
                f.defined,
            ),
        )?;
        f.reset();
        Ok((id, name_storage))
    }

    #[cold]
    #[inline(never)]
    fn write_instructions_slow<const REUSE: bool>(
        f: &mut Function,
        instructions: &mut crate::memory::PackedCode,
        instruction_count: usize,
        first_line: u32,
        nearby_lines: &mut [u64; 4],
        scratch: &mut [std::mem::MaybeUninit<u32>],
    ) -> Result<(), Error> {
        let mut previous: Option<Instruction> = None;
        let mut lower =
            |code: &[Emission], pc: usize, lines: &mut MetadataPool| -> Result<_, Error> {
                let emitted = &code[pc];
                let original_hook = lines.hook(emitted.metadata);
                let mut instruction = emitted.instruction;
                if original_hook != 0 {
                    let offset = original_hook.wrapping_sub(first_line);
                    if offset < 256 {
                        nearby_lines[(offset >> 6) as usize] |= 1u64 << (offset & 63);
                    } else if f.active_lines.last().copied() != Some(original_hook) {
                        f.active_lines.try_push(original_hook)?;
                    }
                }
                let hook = match instruction.op {
                    Op::JumpFalse | Op::JumpTrue
                        if previous.is_some_and(|p| {
                            matches!(
                                p.op,
                                Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Bool
                            ) && p.a == instruction.a
                        }) =>
                    {
                        0
                    }
                    Op::Bool
                        if code[pc + 1..]
                            .iter()
                            .find(|next| next.op != Op::Close)
                            .is_some_and(|next| {
                                matches!(next.op, Op::JumpFalse | Op::JumpTrue)
                                    && next.a == instruction.a
                            }) =>
                    {
                        0
                    }
                    _ => original_hook,
                };
                if instruction.op == Op::Load {
                    instruction.b &= 1;
                }
                if instruction.op == Op::Jump
                    && instruction.b == 0
                    && (instruction.c as usize) < pc
                    && let Some([compare, branch, update, body @ ..]) =
                        code.get(instruction.c as usize..pc)
                    && matches!(compare.op, Op::Lt | Op::Le | Op::Gt | Op::Ge)
                    && branch.op == Op::JumpFalse
                    && branch.b == COMPARE_BRANCH
                    && branch.c as usize == pc + 1
                    && matches!(update.op, Op::Add | Op::Sub)
                    && body.len() <= 32
                    && body.iter().all(|i| {
                        matches!(i.op, Op::Add | Op::Call | Op::Close | Op::Load | Op::Move)
                    })
                    && body
                        .iter()
                        .any(|i| i.op == Op::Call && i.b == 2 && i.c == 1)
                {
                    instruction.b = NUMERIC_WHILE;
                }
                if instruction.op != Op::Close {
                    previous = Some(instruction);
                }
                if instruction.op == Op::Jump && instruction.b == direct::HOOK_JUMP {
                    instruction.b = 0;
                }
                let encoded = if hook == original_hook {
                    emitted.metadata
                } else {
                    debug_assert_eq!(hook, 0);
                    lines.without_hook(emitted.metadata)?
                };
                Ok((instruction, encoded))
            };
        if REUSE {
            let mut records = std::mem::take(&mut f.code).into_vec();
            instructions.try_write_reusing(
                &mut records,
                scratch,
                &mut f.line_pairs,
                lower,
                |emitted, metadata| emitted.metadata = metadata,
                |emitted| emitted.metadata,
            )?;
            f.code = crate::memory::AstBuffer::from_vec(records);
        } else {
            instructions.try_write_compact(instruction_count, &mut f.line_pairs, |pc, lines| {
                lower(&f.code, pc, lines)
            })?;
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn finish_active_lines_slow<const REUSE: bool>(
        active_lines: &mut Vec<u32>,
        first_line: u32,
        nearby_lines: [u64; 4],
        scratch: &mut [std::mem::MaybeUninit<u32>],
    ) -> Result<(), Error> {
        let extra_bits = (nearby_lines[0].count_ones()
            + nearby_lines[1].count_ones()
            + nearby_lines[2].count_ones()
            + nearby_lines[3].count_ones()) as usize;
        fallible::reserve(active_lines, extra_bits)?;
        for (word, mut bits) in nearby_lines.into_iter().enumerate() {
            let base = first_line.wrapping_add((word as u32) * 64);
            while bits != 0 {
                active_lines.push(base + bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
        if !REUSE || !crate::memory::PackedDebug::sort_dense_lines(active_lines, scratch) {
            active_lines.sort_unstable();
            active_lines.dedup();
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn finish_wide_gc_maps(
        f: &Function,
        old_maps: RegisterMaps,
    ) -> Result<RegisterMaps, Error> {
        if f.max <= 64 {
            let maps = match old_maps {
                RegisterMaps::Narrow(mut maps) if maps.len() == f.gc_maps.len() => {
                    for (target, source) in maps.iter_mut().zip(&f.gc_maps) {
                        *target = source[0];
                    }
                    maps
                }
                _ => {
                    let mut maps = fallible::with_capacity(f.gc_maps.len())?;
                    maps.extend(f.gc_maps.iter().map(|mask| mask[0]));
                    maps.try_into_boxed_slice()?
                }
            };
            Ok(RegisterMaps::Narrow(maps))
        } else {
            let old_maps = match old_maps {
                RegisterMaps::Owned(maps) => Some(maps),
                _ => None,
            };
            Ok(RegisterMaps::Owned(copy_boxed(&f.gc_maps, old_maps)?))
        }
    }
    #[inline]
    fn push_prototype(
        prototypes: &mut crate::memory::AstBuffer<Prototype>,
        prototype: Prototype,
    ) -> Result<(), Error> {
        if prototypes.len() == prototypes.capacity() {
            Self::reserve_prototype(prototypes)?;
        }
        prototypes.push(prototype);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn reserve_prototype(
        prototypes: &mut crate::memory::AstBuffer<Prototype>,
    ) -> Result<(), Error> {
        let capacity = prototypes.capacity();
        // Prototype records are relatively large. Use intermediate size
        // classes for medium collections without inspecting source text.
        // Bounded compiler arenas retain their original growth accounting.
        if (16..128).contains(&capacity) && !crate::memory::compilation::active() {
            let next = if capacity.is_power_of_two() {
                // The first medium class leaves more room for a collection
                // of relatively large prototype headers. Later classes keep
                // the ordinary 1.5x intermediary.
                capacity
                    + if capacity == 16 {
                        capacity * 3 / 4
                    } else {
                        capacity / 2
                    }
            } else {
                capacity.next_power_of_two()
            };
            prototypes.try_reserve_exact(next)
        } else {
            prototypes.try_reserve(1)
        }
    }

    fn intern_name(&mut self, name: &[u8]) -> Result<Name, Error> {
        let start = u32::try_from(self.names.len()).map_err(|_| Error::memory())?;
        let len = u32::try_from(name.len()).map_err(|_| Error::memory())?;
        self.names.try_extend_from_slice(name)?;
        Ok(Name {
            start,
            len,
            head: name_head(name),
        })
    }
    fn upvalue(&mut self, name: &[u8]) -> Result<Option<u16>, Error> {
        let names = &self.names;
        let head = name_head(name);
        if let Some(index) = self
            .function
            .upvalues
            .iter()
            .position(|(n, _)| n.equals(names, name, head))
        {
            return Ok(Some(index as u16));
        }
        let mut owner = None;
        for (index, parent) in self.parents.iter_mut().enumerate().rev() {
            if let Some(local) = parent
                .locals
                .iter_mut()
                .rev()
                .find(|l| l.name.equals(names, name, head))
            {
                local.captured = true;
                owner = Some((index, Upvalue::Local(local.reg)));
                break;
            }
            if let Some(up) = parent
                .upvalues
                .iter()
                .position(|(n, _)| n.equals(names, name, head))
            {
                owner = Some((index, Upvalue::Outer(up as u16)));
                break;
            }
        }
        let Some((owner, mut up)) = owner else {
            return Ok(None);
        };
        let name = self.intern_name(name)?;
        for index in owner + 1..self.parents.len() {
            if self.parents[index].upvalues.len() >= 60 {
                return Err(self.error(ErrorKind::Limit, "too many upvalues"));
            }
            let parent = &mut self.parents[index];
            let slot = parent.upvalues.len() as u16;
            parent.upvalues.try_push((name, up))?;
            up = Upvalue::Outer(slot);
        }
        if self.function.upvalues.len() >= 60 {
            return Err(self.error(ErrorKind::Limit, "too many upvalues"));
        }
        let index = self.function.upvalues.len() as u16;
        self.function.upvalues.try_push((name, up))?;
        Ok(Some(index))
    }
    fn close(&mut self, base: u16) -> Result<(), Error> {
        if base < self.function.max {
            self.emit_direct(Op::Close, base as u8, 0, 0)?;
        }
        Ok(())
    }
    fn error(&self, kind: ErrorKind, message: &'static str) -> Error {
        Error::new_static(kind, self.line, message)
    }
    fn alloc(&mut self, count: u16) -> Result<u8, Error> {
        let start = self.function.next;
        self.function.next = self
            .function
            .next
            .checked_add(count)
            .filter(|n| *n <= 256)
            .ok_or_else(|| self.error(ErrorKind::Limit, "function needs too many registers"))?;
        self.function.max = self.function.max.max(self.function.next);
        u8::try_from(start)
            .map_err(|_| self.error(ErrorKind::Limit, "function needs too many registers"))
    }
    fn reset(&mut self, next: u16) {
        let f = &mut self.function;
        f.next = next;
        // The largest allocation tells us whether the upper register words
        // have ever been used by this function.
        if f.max <= 64 {
            debug_assert_eq!(f.live[1..], [0; 3]);
            debug_assert_eq!(f.debug_hidden[1..], [0; 3]);
            if next < 64 {
                let mask = (1u64 << next) - 1;
                let live = f.live[0] & mask;
                if live != f.live[0] {
                    f.live[0] = live;
                    // Truncating a known prefix stays in the same index range
                    // unless it moves below the first recorded prefix.
                    f.gc_last =
                        if f.gc_last.is_some() && f.gc_narrow.is_empty() && f.gc_maps.is_empty() {
                            next.checked_sub(u16::from(f.gc_prefix_start))
                        } else {
                            None
                        };
                }
                f.debug_hidden[0] &= mask;
            }
            return;
        }
        let word = usize::from(next) / 64;
        let bit = next % 64;
        if word < 4 {
            let before = f.live;
            f.live[word] &= (1u64 << bit) - 1;
            f.live[word + 1..].fill(0);
            if f.live != before {
                f.gc_last = None;
            }
            f.debug_hidden[word] &= (1u64 << bit) - 1;
            f.debug_hidden[word + 1..].fill(0);
        }
    }
    #[inline]
    fn live_register(&mut self, register: u16) -> bool {
        if register < 256 {
            let f = &mut self.function;
            let word = usize::from(register) / 64;
            let bit = 1u64 << (register % 64);
            let changed = f.live[word] & bit == 0;
            if changed {
                f.live[word] |= bit;
                f.gc_last = match f.gc_last {
                    Some(index)
                        if word == 0
                            && f.gc_narrow.is_empty()
                            && f.gc_maps.is_empty()
                            && register == u16::from(f.gc_prefix_start) + index =>
                    {
                        let next = index + 1;
                        debug_assert!(next <= u16::from(f.gc_prefix_len));
                        if next == u16::from(f.gc_prefix_len) {
                            f.gc_prefix_len += 1;
                        }
                        Some(next)
                    }
                    _ => None,
                };
            }
            f.debug_hidden[word] &= !bit;
            changed
        } else {
            false
        }
    }
    #[inline]
    fn live_map(&mut self) -> Result<u16, Error> {
        // Register changes invalidate the current map at the point of mutation.
        if let Some(index) = self.function.gc_last {
            return Ok(index);
        }
        self.find_live_map()
    }

    #[inline(never)]
    fn find_live_map(&mut self) -> Result<u16, Error> {
        if self.function.max <= 64 && self.function.gc_maps.is_empty() {
            self.find_live_map_narrow()
        } else {
            self.find_live_map_wide()
        }
    }
    fn find_live_map_narrow(&mut self) -> Result<u16, Error> {
        let low = self.function.live[0];
        let is_prefix = low & low.wrapping_add(1) == 0;
        if self.function.gc_narrow.is_empty() {
            if is_prefix {
                let count = low.trailing_ones() as u8;
                let f = &mut self.function;
                if f.gc_prefix_len == 0 {
                    f.gc_prefix_start = count;
                }
                if let Some(index) = count.checked_sub(f.gc_prefix_start)
                    && index <= f.gc_prefix_len
                {
                    if index == f.gc_prefix_len {
                        f.gc_prefix_len += 1;
                    }
                    f.gc_last = Some(u16::from(index));
                    return Ok(u16::from(index));
                }
            }
            self.promote_gc_maps_narrow()?;
        }
        let f = &mut self.function;
        if is_prefix {
            let count = low.trailing_ones() as usize;
            let slot = f.gc_prefix_slots.0[count];
            if slot != 0 {
                let index = u16::from(slot - 1);
                f.gc_last = Some(index);
                return Ok(index);
            }
            let index = u16::try_from(f.gc_narrow.len())
                .map_err(|_| self.error(ErrorKind::Limit, "too many GC register maps"))?;
            let next_count = usize::from(index) + 1;
            let f = &mut self.function;
            f.gc_index.reserve_narrow(&f.gc_narrow, next_count)?;
            f.gc_narrow.try_push(low)?;
            if next_count > register_map_index::Index::LINEAR_LIMIT {
                f.gc_index.insert_narrow(low, index);
            }
            if index < 255 {
                f.gc_prefix_slots.0[count] = (index + 1) as u8;
            }
            f.gc_last = Some(index);
            return Ok(index);
        }
        let maps = &f.gc_narrow;
        let present = if maps.len() > register_map_index::Index::LINEAR_LIMIT {
            f.gc_index.get_narrow_u64(maps, low)
        } else {
            maps.iter().position(|&m| m == low).map(|i| i as u16)
        };
        if let Some(index) = present {
            f.gc_last = Some(index);
            return Ok(index);
        }
        let index = u16::try_from(maps.len())
            .map_err(|_| self.error(ErrorKind::Limit, "too many GC register maps"))?;
        let next_count = usize::from(index) + 1;
        let f = &mut self.function;
        f.gc_index.reserve_narrow(&f.gc_narrow, next_count)?;
        f.gc_narrow.try_push(low)?;
        if next_count > register_map_index::Index::LINEAR_LIMIT {
            f.gc_index.insert_narrow(low, index);
        }
        f.gc_last = Some(index);
        Ok(index)
    }
    #[cold]
    #[inline(never)]
    fn promote_gc_maps_narrow(&mut self) -> Result<(), Error> {
        let f = &mut self.function;
        let start = f.gc_prefix_start;
        let len = f.gc_prefix_len;
        f.gc_narrow.try_reserve(usize::from(len) + 1)?;
        for i in 0..len {
            let k = usize::from(start + i);
            let mask = if k == 64 { u64::MAX } else { (1u64 << k) - 1 };
            f.gc_narrow.push(mask);
            f.gc_prefix_slots.0[k] = i + 1;
        }
        f.gc_prefix_dirty = true;
        f.gc_prefix_len = 0;
        f.gc_index.reserve_narrow(&f.gc_narrow, f.gc_narrow.len())
    }
    #[cold]
    #[inline(never)]
    fn promote_narrow_to_wide(&mut self) -> Result<(), Error> {
        let f = &mut self.function;
        f.gc_maps.try_reserve(f.gc_narrow.len() + 1)?;
        for &low in &f.gc_narrow {
            f.gc_maps.push([low, 0, 0, 0]);
        }
        f.gc_narrow.clear();
        if f.gc_prefix_dirty {
            f.gc_prefix_slots.0.fill(0);
            f.gc_prefix_dirty = false;
        }
        Ok(())
    }
    #[cold]
    #[inline(never)]
    fn find_live_map_wide(&mut self) -> Result<u16, Error> {
        if !self.function.gc_narrow.is_empty() {
            self.promote_narrow_to_wide()?;
        }
        let mask = self.function.live;
        if self.function.gc_maps.is_empty() {
            let low = mask[0];
            if low & low.wrapping_add(1) == 0 && mask[1..] == [0; 3] {
                let count = low.trailing_ones() as u8;
                let f = &mut self.function;
                if f.gc_prefix_len == 0 {
                    f.gc_prefix_start = count;
                }
                if let Some(index) = count.checked_sub(f.gc_prefix_start)
                    && index <= f.gc_prefix_len
                {
                    if index == f.gc_prefix_len {
                        f.gc_prefix_len += 1;
                    }
                    f.gc_last = Some(u16::from(index));
                    return Ok(u16::from(index));
                }
            }
            self.promote_gc_maps()?;
        }
        let maps = &self.function.gc_maps;
        let present = if maps.len() > register_map_index::Index::LINEAR_LIMIT {
            self.function.gc_index.get(maps, &mask)
        } else {
            maps.iter().position(|m| *m == mask).map(|i| i as u16)
        };
        if let Some(index) = present {
            self.function.gc_last = Some(index);
            return Ok(index);
        }
        let index = u16::try_from(maps.len())
            .map_err(|_| self.error(ErrorKind::Limit, "too many GC register maps"))?;
        let count = usize::from(index) + 1;
        let f = &mut self.function;
        f.gc_index.reserve(&f.gc_maps, count)?;
        f.gc_maps.try_push(mask)?;
        if count > register_map_index::Index::LINEAR_LIMIT {
            f.gc_index.insert(&mask, index);
        }
        f.gc_last = Some(index);
        Ok(index)
    }
    #[cold]
    #[inline(never)]
    fn promote_gc_maps(&mut self) -> Result<(), Error> {
        let f = &mut self.function;
        let maps = RegisterMaps::prefix(f.gc_prefix_start, f.gc_prefix_len);
        f.gc_maps.try_extend_from_slice(maps)?;
        f.gc_prefix_len = 0;
        f.gc_index.reserve(maps, maps.len())
    }
    #[inline]
    fn emit(&mut self, op: Op, a: u8, b: u16, c: u32) -> Result<usize, Error> {
        self.emit_with_operands::<true>(op, a, b, c)
    }
    #[inline]
    fn emit_direct(&mut self, op: Op, a: u8, b: u16, c: u32) -> Result<usize, Error> {
        // The direct parser emits RK operands as it parses them.
        debug_assert!(op != Op::Load || b & RK_LOAD == 0);
        self.emit_with_operands::<false>(op, a, b, c)
    }
    fn emit_with_operands<const FOLD_RK: bool>(
        &mut self,
        op: Op,
        a: u8,
        mut b: u16,
        mut c: u32,
    ) -> Result<usize, Error> {
        if FOLD_RK && op.rk_c() {
            while let Some(load) = self.function.code.last().copied().filter(|load| {
                load.op == Op::Load
                    && load.b & RK_LOAD != 0
                    && ((op.rk_b() && b == u16::from(load.a)) || c == u32::from(load.a))
            }) {
                let value = RK + load.c;
                if op.rk_b() && b == u16::from(load.a) {
                    b = value as u16;
                }
                if c == u32::from(load.a) {
                    c = value;
                }
                let removed = self.function.code.pop().unwrap();
                let before = self.function.line_pairs.live(removed.metadata) as u16 as usize;
                let f = &mut self.function;
                f.live = if !f.gc_maps.is_empty() {
                    f.gc_maps[before]
                } else if !f.gc_narrow.is_empty() {
                    [f.gc_narrow[before], 0, 0, 0]
                } else {
                    RegisterMaps::prefix(f.gc_prefix_start, f.gc_prefix_len)[before]
                };
                f.gc_last = Some(before as u16);
                assert_eq!(f.line_pairs.hook(removed.metadata), 0);
            }
        }
        let pc = self.function.code.len();
        if !self.function.pending_jumps.is_empty() {
            let pending = std::mem::take(&mut self.function.pending_jumps);
            direct::resolve_edges(&mut self.function.code, pending, pc);
        }
        if pc >= u32::MAX as usize {
            return Err(self.error(ErrorKind::Limit, "function has too many instructions"));
        }
        if op == Op::Jump {
            self.function.has_jump = true;
        }
        let before = self.live_map()?;
        // A destination already live retains the previous map index.
        let changes_map = match op {
            Op::Load
            | Op::Move
            | Op::Bool
            | Op::GetGlobal
            | Op::NewTable
            | Op::Closure
            | Op::GetUpvalue
            | Op::GetTable
            | Op::Add
            | Op::Sub
            | Op::Mul
            | Op::Div
            | Op::Mod
            | Op::Pow
            | Op::Neg
            | Op::Not
            | Op::Len
            | Op::Concat
            | Op::ConcatRange
            | Op::Eq
            | Op::Ne
            | Op::Lt
            | Op::Le
            | Op::Gt
            | Op::Ge => self.live_register(u16::from(a)),
            Op::Call | Op::CallIter | Op::TailCall | Op::Vararg => {
                let saved = self.function.next;
                self.reset(u16::from(a));
                self.function.next = saved;
                let count = if c == OPEN || op == Op::TailCall {
                    1
                } else {
                    c as u16
                };
                for r in u16::from(a)..u16::from(a) + count {
                    self.live_register(r);
                }
                true
            }
            Op::ForLoop => self.live_register(u16::from(a) + 3),
            _ => false,
        };
        let after = if changes_map {
            self.live_map()?
        } else {
            before
        };
        let code = &mut self.function.code;
        if code.len() == code.capacity() {
            self.reserve_emission()?;
        }
        let hidden_move = op == Op::Move
            && (c == OPEN
                || u16::from(a) == b
                || (self.function.debug_named[usize::from(a) / 64] & (1u64 << (a % 64)) == 0
                    && self.function.debug_named[usize::from(b) / 64] & (1u64 << (b % 64)) == 0));
        let hook = op != Op::Close && !hidden_move;
        let metadata = self
            .function
            .line_pairs
            .initial(self.line, hook, before, after)?;
        self.function.code.push(Emission {
            instruction: Instruction { op, a, b, c },
            metadata,
        });
        self.function.hook_visible += usize::from(hook && self.line != 0);
        Ok(pc)
    }

    #[cold]
    #[inline(never)]
    fn reserve_emission(&mut self) -> Result<(), Error> {
        let function = &mut self.function;
        let code = &mut function.code;
        let estimate = usize::from(function.file_code_estimate);
        // A medium closed file can publish this allocation as its code
        // block. Intermediate size classes keep unused slots bounded while
        // retaining geometric growth for code that outgrows the estimate.
        let current = code.capacity();
        if current < 2 * estimate {
            let first = estimate + 3 * estimate / 8;
            let half = estimate + estimate / 2;
            let three_quarters = estimate + 3 * estimate / 4;
            let capacity = if current < first {
                first
            } else if current < half {
                half
            } else if current < three_quarters {
                three_quarters
            } else {
                2 * estimate
            };
            code.try_reserve_exact(capacity)
        } else {
            code.try_reserve(1)
        }
    }
    fn patch(&mut self, pc: usize) {
        self.function.code[pc].c = self.function.code.len() as u32;
    }
    fn debug_line(&mut self, line: u32) -> Result<(), Error> {
        let f = &mut self.function;
        let emitted = f.code.last_mut().expect("emitted hook line");
        let (lines, previous) = f.line_pairs.replace_hook(emitted.metadata, line)?;
        emitted.metadata = lines;
        f.hook_visible = f.hook_visible + usize::from(line != 0) - usize::from(previous);
        Ok(())
    }
    fn normalized_number(&self, number: f64) -> f64 {
        if number == 0.0
            && let Some(negative) = self.function.zero_sign
        {
            if negative { -0.0 } else { 0.0 }
        } else {
            number
        }
    }
    #[cold]
    #[inline(never)]
    fn too_many_constants(&self) -> Error {
        self.error(ErrorKind::Limit, "too many constants")
    }
    #[inline(never)]
    fn constant(&mut self, mut k: Constant) -> Result<u32, Error> {
        if let Constant::Number(number) = &mut k {
            *number = self.normalized_number(*number);
        }
        self.function
            .constants
            .intern_with_binder(k, self.binder.as_deref_mut())?
            .ok_or_else(|| self.too_many_constants())
    }
    fn string_constant<'c>(&mut self, spelling: impl Into<LexemeView<'c>>) -> Result<u32, Error> {
        self.function
            .constants
            .source_string_with_binder(spelling.into(), self.source, self.binder.as_deref_mut())?
            .ok_or_else(|| self.too_many_constants())
    }
    #[inline]
    fn direct_string_constant<'c>(
        &mut self,
        spelling: impl Into<LexemeView<'c>>,
    ) -> Result<u32, Error> {
        let view = spelling.into();
        debug_assert!(view.string_slot().is_none());
        self.function
            .constants
            .string_with_binder(view.bytes(self.source), self.binder.as_deref_mut())?
            .ok_or_else(|| self.too_many_constants())
    }
    #[inline]
    fn load_direct_string<'c>(
        &mut self,
        dst: u8,
        spelling: impl Into<LexemeView<'c>>,
    ) -> Result<(), Error> {
        let id = self.direct_string_constant(spelling)?;
        self.emit_direct(Op::Load, dst, 0, id)?;
        Ok(())
    }
    fn load_string<'c>(
        &mut self,
        dst: u8,
        spelling: impl Into<LexemeView<'c>>,
    ) -> Result<(), Error> {
        let id = self.string_constant(spelling)?;
        self.emit_direct(Op::Load, dst, 0, id)?;
        Ok(())
    }
    fn load(&mut self, dst: u8, k: Constant) -> Result<(), Error> {
        let initial_nil = matches!(k, Constant::Nil)
            && self.function.hook_visible == 0
            && self.function.loops.is_empty()
            && self.function.debug_named[usize::from(dst) / 64] & (1u64 << (dst % 64)) == 0;
        let id = self.constant(k)?;
        self.emit_direct(Op::Load, dst, u16::from(initial_nil), id)?;
        if initial_nil {
            self.debug_line(0)?;
        }
        Ok(())
    }
    fn local_register(&self, id: ExprId) -> Option<u8> {
        let (expr, span) = &self.ast.exprs[id];
        let slot = span.binding.local_index()?;
        let local = &self.function.locals[slot];
        debug_assert!(matches!(expr, Expr::Name(name) if {
            let name = name.view(self.ast).bytes(self.source);
            local.name.equals(&self.names, name, name_head(name))
        }));
        Some(local.reg)
    }
    fn resolve_name(&mut self, id: ExprId) -> Result<Target, Error> {
        if let Some(reg) = self.local_register(id) {
            return Ok(Target::Local(reg));
        }
        let (Expr::Name(name), span) = &self.ast.exprs[id] else {
            unreachable!("name binding requires a name expression");
        };
        if span.binding == NameBinding::UPVALUE {
            let up = self
                .upvalue(name.view(self.ast).bytes(self.source))?
                .expect("parsed upvalue has a binding");
            return Ok(Target::Upvalue(up));
        }
        self.string_constant(name.view(self.ast))
            .map(Target::Global)
    }
    fn bind(&mut self, name: &[u8], reg: u8) -> Result<(), Error> {
        if self.function.locals.len() >= 200 {
            return Err(self.error(ErrorKind::Limit, "too many local variables"));
        }
        let debug = self.debug_local(name, reg)?;
        let name = self.intern_name(name)?;
        self.function.locals.try_push(Local {
            name,
            reg,
            debug,
            captured: false,
        })?;
        self.live_register(u16::from(reg));
        Ok(())
    }
    fn debug_local(&mut self, name: &[u8], reg: u8) -> Result<usize, Error> {
        self.function.debug_named[usize::from(reg) / 64] |= 1u64 << (reg % 64);
        let index = self.function.debug_locals.len();
        self.function.debug_locals.try_push(DebugLocal {
            name: DebugName::store(&mut self.function.debug_names, name)?,
            start: self.function.code.len() as u32,
            end: u32::MAX,
            register: u16::from(reg),
        })?;
        Ok(index)
    }
    fn end_locals(&mut self, retained: usize) {
        let end = self.function.code.len() as u32;
        for local in &self.function.locals[retained..] {
            self.function.debug_locals[local.debug].end = end;
            self.function.debug_named[usize::from(local.reg) / 64] &= !(1u64 << (local.reg % 64));
        }
        self.function.locals.truncate(retained);
    }
    fn finish_loop(&mut self) {
        let (_, exits) = self
            .function
            .loops
            .pop()
            .expect("compiler loop stack must be balanced");
        self.list_patch(exits, self.function.code.len());
    }
    fn multiple(&self, id: ExprId) -> bool {
        matches!(
            self.ast.exprs[id].0,
            Expr::Call(..) | Expr::Method(..) | Expr::Vararg
        )
    }

    fn record_call(
        &mut self,
        mut function: ExprId,
        method: Option<&[u8]>,
        base: u8,
    ) -> Result<(), Error> {
        let mut constant = None;
        let (name, kind) = if let Some(name) = method {
            (name, NameKind::Method)
        } else {
            loop {
                match self.ast.exprs[function].0 {
                    Expr::Paren(inner, ..) => function = inner,
                    Expr::Binary(Kind::Or, left, right, ..)
                        if matches!(self.ast.exprs[left].0, Expr::Binary(Kind::And, ..)) =>
                    {
                        function = right
                    }
                    _ => break,
                }
            }
            match &self.ast.exprs[function].0 {
                Expr::Name(spelling) => {
                    if let Some(slot) = self.ast.exprs[function].1.binding.local_index() {
                        let local = &self.function.locals[slot];
                        let name = self.function.debug_locals[local.debug].name;
                        return self.record_call_site(
                            CallName::Stored(name),
                            NameKind::Local,
                            base,
                        );
                    }
                    let spelling = spelling.view(self.ast);
                    let name = spelling.bytes(self.source);
                    let kind = if self
                        .function
                        .upvalues
                        .iter()
                        .any(|(n, _)| n.equals(&self.names, name, name_head(name)))
                    {
                        NameKind::Upvalue
                    } else {
                        constant = self.function.constants.emitted_string(spelling);
                        NameKind::Global
                    };
                    (name, kind)
                }
                Expr::Index(_, key) => {
                    let name = if let Expr::String(name) = &self.ast.exprs[*key].0 {
                        let name = name.view(self.ast);
                        constant = self.function.constants.emitted_string(name);
                        name.bytes(self.source)
                    } else {
                        b"?"
                    };
                    (name, NameKind::Field)
                }
                _ => (b"".as_slice(), NameKind::Unknown),
            }
        };
        let name = constant.map_or(CallName::Text(name), |id| {
            CallName::Stored(DebugName::constant(id))
        });
        self.record_call_site(name, kind, base)
    }

    fn record_call_site(
        &mut self,
        name: CallName<'_>,
        kind: NameKind,
        base: u8,
    ) -> Result<(), Error> {
        let start = u32::try_from(self.function.debug_temporaries.len())
            .map_err(|_| self.error(ErrorKind::Limit, "too many debug temporaries"))?;
        let base = u32::from(base);
        for word in 0..base.div_ceil(64) {
            let first = word * 64;
            let below_base = u64::MAX >> (64 - (base - first).min(64));
            let word = word as usize;
            let mut visible = self.function.live[word]
                & !self.function.debug_hidden[word]
                & !self.function.debug_named[word]
                & below_base;
            while visible != 0 {
                self.function
                    .debug_temporaries
                    .try_push((first + visible.trailing_zeros()) as u8)?;
                visible &= visible - 1;
            }
        }
        let end = u32::try_from(self.function.debug_temporaries.len())
            .map_err(|_| self.error(ErrorKind::Limit, "too many debug temporaries"))?;
        let name = match name {
            CallName::Stored(name) => name,
            CallName::Text(text) => DebugName::store(&mut self.function.debug_names, text)?,
        };
        self.function.debug_calls.try_push(
            DebugCall::new(self.function.code.len() as u32, name, kind, start..end)
                .ok_or_else(Error::memory)?,
        )?;
        Ok(())
    }

    fn discharge_line(&mut self, mut id: ExprId, line: u32, usage: LineUse) -> Result<(), Error> {
        loop {
            match &self.ast.exprs[id].0 {
                Expr::Paren(inner, ..) | Expr::Binary(Kind::And | Kind::Or, _, inner, _, ..) => {
                    id = *inner
                }
                Expr::Name(_) => {
                    let local = self.local_register(id).is_some();
                    if matches!(usage, LineUse::Condition) && local {
                        self.debug_line(0)?;
                    } else if matches!(usage, LineUse::Copy) || !local {
                        self.debug_line(line)?;
                    }
                    return Ok(());
                }
                Expr::Nil | Expr::Boolean(_) | Expr::Number(_) | Expr::String(_) => {
                    if !matches!(usage, LineUse::Operand) {
                        self.debug_line(line)?;
                    }
                    return Ok(());
                }
                Expr::Index(..) => {
                    self.debug_line(line)?;
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
    }
}

#[cfg(test)]
#[test]
fn closed_statement_batches_preserve_literals_and_captures() {
    let mut source = br#"
local count = 0
local text = "\110ame"
local function tally(value) return count + value, text end
local object = {name = 'old'}
"#
    .to_vec();
    source.extend(std::iter::repeat_n(b"count = count + 1\n".as_slice(), 140).flatten());
    source.extend_from_slice(
        br#"
name = 'new'
object["n\097me"] = name
local result, key = tally(2)
assert(object[key] == "new" and 1/count > 0)
return result, key
"#,
    );
    let name = b"=statement batches";
    let whole = crate::compile_named(&source, name).unwrap();
    let mut parser =
        crate::parser::Parser::try_new_in(&mut crate::parser::Spare::default(), 0).unwrap();
    let mut spare = Spare::default();
    let batched = compile_closed_statements(
        &mut parser,
        &source,
        ChunkName::Bytes(name),
        &mut spare,
        crate::locale::revision(),
    )
    .unwrap();
    let dump = |program: &Program| {
        crate::chunk51::dump(&program.data, program.data.entry as usize).unwrap()
    };
    assert_eq!(dump(&batched), dump(&whole));
    // Spare must never retain the scoped stack allocation.
    assert_eq!(spare.tasks.capacity(), spare.tasks.allocated_capacity());
    assert_eq!(spare.names.capacity(), spare.names.allocated_capacity());
    assert_eq!(
        spare.assignment_targets.capacity(),
        spare.assignment_targets.allocated_capacity()
    );
    for function in &spare.functions {
        assert_eq!(
            function.locals.capacity(),
            function.locals.allocated_capacity()
        );
        assert_eq!(
            function.loops.capacity(),
            function.loops.allocated_capacity()
        );
    }
    for function in &spare.functions {
        assert_eq!(
            function.debug_calls.capacity(),
            function.debug_calls.allocated_capacity()
        );
        assert_eq!(
            function.debug_locals.capacity(),
            function.debug_locals.allocated_capacity()
        );
        assert_eq!(
            function.gc_maps.capacity(),
            function.gc_maps.allocated_capacity()
        );
        assert!(function.gc_index.is_owned());
    }
    assert!(
        spare
            .functions
            .iter()
            .all(|function| function.constants.workspace_owned())
    );
}

#[cfg(test)]
#[test]
fn call_names_reuse_the_active_local_and_global_spelling() {
    let source = br#"
local function original() return debug.getinfo(1, 'n').name end
local first = original
local actual = first()
do
    local shadow = original
    assert(shadow() == 'shadow')
end
local shadow = original
local observed = shadow()
global_alias = original
assert(global_alias() == 'global_alias')
assert(actual == 'first' and observed == 'shadow')
return 42
"#;
    let mut vm = crate::Vm::new();
    let program = crate::compile(source).unwrap();
    assert_eq!(vm.execute(&program).unwrap(), &[crate::Value::Number(42.0)]);
}
