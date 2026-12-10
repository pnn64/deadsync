//! Resumable source/binary validation through protected loading frames.
use super::*;
use crate::memory::bytes::ByteOutput;
use crate::memory::compilation::Workspace;
use crate::memory::fallible::{self, SliceExt, VecExt};

mod bindings;
pub(super) use bindings::BindingPool;
mod constructor_templates;
mod eof;
mod literal_function;
mod literal_tables;
mod reader;
pub(super) mod reader_intervals;
mod source_templates;

/// A genuine, non-callable collector object for an unfinished/retained prototype.
#[derive(Debug)]
pub(super) struct ParserPrototype {
    pub(super) source: StringId,
    // Counts ordinals in the reader's table. Only string constants contribute
    // an edge to the prototype's collector roots.
    pub(super) constant_count: usize,
    pub(super) constant_strings: Buffer<StringId>,
    pub(super) children: Buffer<ParserPrototypeId>,
    pub(super) debug_strings: Buffer<StringId>,
}
impl ParserPrototype {
    pub(super) fn heap_bytes(&self) -> usize {
        (self.constant_strings.capacity() + self.debug_strings.capacity()) * size_of::<StringId>()
            + self.children.capacity() * size_of::<ParserPrototypeId>()
    }
    pub(super) fn roots(&self) -> impl Iterator<Item = Value> + '_ {
        std::iter::once(Value::String(self.source))
            .chain(self.constant_strings.iter().copied().map(Value::String))
            .chain(self.children.iter().copied().map(Value::ParserPrototype))
            .chain(self.debug_strings.iter().copied().map(Value::String))
    }
}
#[derive(Debug)]
pub(super) struct NativeRoots {
    pub active: Buffer<(Option<TableId>, ParserPrototypeId)>,
    pub started: bool,
    pub prototypes: Buffer<ParserPrototypeId>,
}
impl NativeRoots {
    fn new_in(memory: Memory) -> Self {
        Self {
            active: Buffer::new_in(memory.clone()),
            started: false,
            prototypes: Buffer::new_in(memory),
        }
    }
    pub(super) fn storage_bytes(&self) -> usize {
        self.active.capacity() * size_of::<(Option<TableId>, ParserPrototypeId)>()
            + self.prototypes.capacity() * size_of::<ParserPrototypeId>()
    }
}

/// Reusable compiler storage and lookup hints for loading programs.
/// Budgeted compilations charge and release fresh parser and compiler storage.
#[derive(Default)]
pub(super) struct Spare {
    parser: crate::parser::Spare,
    compiler: crate::compiler::Spare,
    source_templates: source_templates::Templates,
    literal_function: literal_function::Template,
    reader_intervals: reader_intervals::Cache,
    constructors: constructor_templates::Templates,
    literal_tables: literal_tables::Templates,
    recent_sources: [Option<(SourceKey, u64)>; 8],
    next_source: usize,
    constant_strings: [Option<(ShortConstant, StringId)>; 32],
    pub(super) bindings: BindingPool,
    // After several small full-parser misses, retaining the parser's
    // arenas amortizes their allocation and avoids repeated attachments.
    short_workspace_attempts: u8,
}

impl Spare {
    pub(super) fn evaluate_direct_scalar(
        &mut self,
        bytes: &[u8],
        builtin_assert: bool,
        room: usize,
    ) -> Result<Option<crate::compiler::DirectOutput>, Error> {
        crate::compiler::evaluate_direct_scalar(bytes, &mut self.compiler, builtin_assert, room)
    }

    pub(super) fn evaluate_direct_effects(
        &mut self,
        bytes: &[u8],
        env: &mut dyn crate::compiler::ScalarEnvironment,
        room: usize,
    ) -> Result<Option<crate::compiler::DirectOutput>, Error> {
        crate::compiler::evaluate_direct_effects(bytes, &mut self.compiler, env, room)
    }

    pub(super) fn has_recent_source(
        &self,
        source: StringId,
        depth: usize,
        programs: &Arena<LoadedProgram>,
    ) -> bool {
        let key = SourceKey {
            source,
            name: source,
            depth,
            locale: crate::locale::revision(),
        };
        self.recent_sources
            .iter()
            .flatten()
            .any(|&(cached, program)| cached == key && programs.contains(program))
    }

    pub(super) fn recycle_program(&mut self, program: &mut LoadedProgram) {
        self.bindings.recycle(program);
        self.compiler.recycle_code(&mut program.data);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SourceKey {
    source: StringId,
    name: StringId,
    depth: usize,
    locale: u64,
}

/// Fixed-width contents of a short string. The two words cover every byte,
/// including embedded zeros, without loading the interned string's buffer.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ShortConstant {
    first: u64,
    last: u64,
    len: u8,
}

impl ShortConstant {
    fn new(bytes: &[u8]) -> Option<Self> {
        let len = bytes.len();
        let (first, last) = match len {
            0 => (0, 0),
            1..=3 => (
                u64::from(bytes[0]) | (u64::from(bytes[len / 2]) << 8),
                u64::from(bytes[len - 1]),
            ),
            4..=7 => (
                u64::from(u32::from_le_bytes(*bytes.first_chunk().unwrap())),
                u64::from(u32::from_le_bytes(*bytes.last_chunk().unwrap())),
            ),
            8..=16 => (
                u64::from_le_bytes(*bytes.first_chunk().unwrap()),
                u64::from_le_bytes(*bytes.last_chunk().unwrap()),
            ),
            _ => return None,
        };
        Some(Self {
            first,
            last,
            len: len as u8,
        })
    }

    fn slot(self) -> usize {
        ((self.first ^ self.last.rotate_left(19) ^ u64::from(self.len))
            .wrapping_mul(0x9e3779b185ebca87)
            >> 59) as usize
    }
}
impl std::fmt::Debug for Spare {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Spare").finish_non_exhaustive()
    }
}
impl Spare {
    fn find_text(
        &mut self,
        source: &[u8],
        name: ChunkName<'_>,
        depth: usize,
        locale: u64,
        preamble: Option<&source_templates::Preamble>,
    ) -> Option<Result<Program, Error>> {
        self.literal_function
            .find(source, name, depth, locale)
            .or_else(|| {
                let name = name.bytes();
                preamble
                    .and_then(|preamble| {
                        self.source_templates
                            .find(source, name, depth, locale, preamble)
                    })
                    .map(|variant| variant.publish())
                    .or_else(|| self.literal_tables.find(source, name, depth, locale))
                    .or_else(|| self.constructors.find(source, name, depth, locale))
            })
    }

    fn finish_text(
        &mut self,
        mut ast: crate::parser::Ast,
        source: &[u8],
        name: ChunkName<'_>,
        depth: usize,
        locale: u64,
        candidate: Option<source_templates::Candidate>,
    ) -> Result<Program, Error> {
        let result =
            crate::compiler::compile_in(&mut ast, source, name, &mut self.compiler, locale);
        if let (Some(candidate), Ok(program)) = (candidate, &result) {
            self.source_templates
                .remember(source, depth, locale, candidate, program, &ast);
        }
        if let Ok(program) = &result {
            self.literal_function
                .remember(source, depth, locale, program);
            self.literal_tables
                .remember(source, depth, locale, program, &ast);
            self.constructors
                .remember(source, depth, locale, program, &ast);
        }
        self.parser.keep_ast(ast);
        result
    }
}
/// Sources above this size release their storage instead of retaining it.
const SPARE_SOURCE_LIMIT: usize = crate::parser::SOURCE_REUSE_LIMIT;

struct VmConstantBinder<'a> {
    strings: &'a mut Strings,
    cache: &'a mut [Option<(ShortConstant, StringId)>; 32],
    values: &'a mut crate::memory::AstBuffer<Value>,
}

impl crate::compiler::ConstantBinder for VmConstantBinder<'_> {
    fn intern_string(&mut self, bytes: &[u8]) -> Result<Value, Error> {
        let Some(key) = ShortConstant::new(bytes) else {
            return self.strings.try_intern(bytes).map(Value::String);
        };
        let slot = key.slot();
        if let Some((cached, id)) = self.cache[slot]
            && cached == key
            && self.strings.bytes.contains(id.0)
        {
            self.strings.bytes.preserve_new_reference(id.0);
            return Ok(Value::String(id));
        }
        let id = self.strings.try_intern(bytes)?;
        self.cache[slot] = Some((key, id));
        Ok(Value::String(id))
    }

    fn commit_prototype(&mut self, values: &[Value]) -> Result<(), Error> {
        self.values.try_extend_from_slice(values)
    }
}

impl Vm {
    /// Compile source or a native Lua chunk using this VM's compiler workspace.
    ///
    /// The returned program is verified and independent of the VM. Subsequent
    /// calls can reuse temporary parser and emitter buffers for small sources.
    ///
    /// # Errors
    /// Returns a syntax, bytecode, compilation-limit or memory error.
    pub fn compile_source(&mut self, source: &[u8], name: &[u8]) -> Result<Program, Error> {
        Workspace::new(self.registers.memory())?
            .run(|| compile(source, name, 0, &mut self.compile_spare))
    }

    pub(super) fn bind_constant_string(&mut self, bytes: &[u8]) -> Result<Value, Error> {
        let Some(key) = ShortConstant::new(bytes) else {
            return self.try_intern(bytes);
        };
        let slot = key.slot();
        if let Some((cached, id)) = self.compile_spare.constant_strings[slot]
            && cached == key
            && self.strings.bytes.contains(id.0)
        {
            // The hint owns no string. A hit inherits the usual protection for
            // a reference created during an incremental collection.
            self.strings.bytes.preserve_new_reference(id.0);
            return Ok(Value::String(id));
        }
        let value = self.try_intern(bytes)?;
        let Value::String(id) = value else {
            unreachable!("interned string")
        };
        self.compile_spare.constant_strings[slot] = Some((key, id));
        Ok(value)
    }

    pub(super) fn load_string_program(
        &mut self,
        source: StringId,
        name: StringId,
        depth: usize,
        binary: bool,
    ) -> Result<FunctionId, Error> {
        let bytes = &self.strings.bytes[slot_index(source.0)];
        let memory = self.registers.memory();
        let key = (!binary && bytes.len() <= SPARE_SOURCE_LIMIT && memory.budget_usage().is_none())
            .then(|| SourceKey {
                source,
                name,
                depth,
                locale: crate::locale::revision(),
            });
        if self.can_reuse_loaded_program()
            && let Some(key) = key
            && let Some(program) =
                self.compile_spare
                    .recent_sources
                    .iter()
                    .flatten()
                    .find_map(|&(cached, program)| {
                        (cached == key && self.programs.contains(program)).then_some(program)
                    })
        {
            // A hint owns neither the source nor the program. Only reuse a
            // binding between collections, when its constant strings are live.
            // A new entry closure still gets this thread's environment.
            let program = slot_index(program);
            let prototype = self.programs[program].data.entry as usize;
            self.functions
                .try_reserve_medium(1)
                .map_err(|_| self.memory_failure())?;
            self.reserve_gc_new_value()?;
            let function = self.insert_closure(Closure {
                program,
                prototype,
                upvalues: Captures::empty(),
                env: self.globals,
            });
            self.gc_new_value(Value::Function(function));
            return Ok(function);
        }

        let name_index = slot_index(name.0);
        if !binary && self.strings.bytes[name_index].len() > 512 && memory.uses_global_allocator() {
            self.strings.bytes[name_index].share_chunk_name()?;
        }
        let source_bytes = &self.strings.bytes[slot_index(source.0)];
        let function = if !binary
            && depth <= 96
            && memory.uses_global_allocator()
            && memory.budget_usage().is_none()
            && !crate::memory::compilation::active()
            && ((128..=2048).contains(&source_bytes.len())
                || (!source_bytes.is_empty()
                    && source_bytes.len() < 128
                    && !source_bytes.contains(&b'\n')
                    && !source_bytes.contains(&b'\r')))
            && source == name
            && contains_ellipsis(source_bytes)
            && source_templates::Preamble::scan(source_bytes).is_none()
        {
            let mut source_copy = [std::mem::MaybeUninit::<u8>::uninit(); 2048];
            let len = self.strings.bytes[slot_index(source.0)].len();
            // SAFETY: `len <= 2048` and both regions are disjoint.
            #[allow(unsafe_code)]
            let copied: &[u8] = unsafe {
                std::ptr::copy_nonoverlapping(
                    self.strings.bytes[slot_index(source.0)].as_ptr(),
                    source_copy.as_mut_ptr().cast::<u8>(),
                    len,
                );
                std::slice::from_raw_parts(source_copy.as_ptr().cast::<u8>(), len)
            };
            let mut bound_storage = [const { std::mem::MaybeUninit::<Value>::uninit() }; 256];
            let mut bound = crate::memory::AstBuffer::default();
            struct BoundGuard<'a>(&'a mut crate::memory::AstBuffer<Value>);
            impl Drop for BoundGuard<'_> {
                fn drop(&mut self) {
                    self.0.clear();
                    self.0.detach();
                }
            }
            let bound = BoundGuard(&mut bound);
            // SAFETY: BoundGuard clears and detaches before bound_storage drops.
            #[allow(unsafe_code)]
            unsafe {
                bound.0.attach(
                    std::ptr::NonNull::new(bound_storage.as_mut_ptr().cast()).unwrap(),
                    bound_storage.len(),
                );
            }
            let parse_locale = crate::locale::revision();
            let direct = Workspace::new(memory)?.run(|| {
                let mut binder = VmConstantBinder {
                    strings: &mut self.strings,
                    cache: &mut self.compile_spare.constant_strings,
                    values: bound.0,
                };
                crate::compiler::compile_direct_file_bound(
                    copied,
                    ChunkName::Bytes(copied),
                    &mut self.compile_spare.compiler,
                    Some(&mut binder),
                )
            })?;
            if let Some(program) = direct
                && parse_locale == crate::locale::revision()
            {
                self.load_fresh_prebuilt(&program, bound.0)?
            } else {
                drop(bound);
                let bytes = &self.strings.bytes[slot_index(source.0)];
                let name = self.strings.bytes[name_index].chunk_name();
                let program = Workspace::new(memory)?
                    .run(|| compile_named(bytes, name, depth, &mut self.compile_spare))?;
                self.load_fresh(&program)?
            }
        } else {
            let bytes = &self.strings.bytes[slot_index(source.0)];
            let name = self.strings.bytes[name_index].chunk_name();
            let program = Workspace::new(memory)?
                .run(|| compile_named(bytes, name, depth, &mut self.compile_spare))?;
            self.load_fresh(&program)?
        };
        if let Some(key) = key
            && key.locale == crate::locale::revision()
        {
            let index = self.functions[slot_index(function.0)].program;
            let owner = self
                .programs
                .key(index)
                .expect("loaded program has an identity");
            let spare = &mut self.compile_spare;
            spare.recent_sources[spare.next_source] = Some((key, owner));
            spare.next_source = (spare.next_source + 1) % spare.recent_sources.len();
        }
        Ok(function)
    }

    /// Bind a direct parse that could not be evaluated or continue with the
    /// ordinary parser. The caller has ruled out a recent source hit and
    /// supplies the original short text as both source and chunk name.
    #[cold]
    #[inline(never)]
    pub(super) fn load_prepared_scalar_source(
        &mut self,
        source: StringId,
        depth: usize,
        prepared: Result<Option<Program>, Error>,
    ) -> Result<(Value, Option<Value>), Error> {
        let result = self.bind_prepared_scalar_source(source, depth, prepared);
        match result {
            Ok(function) => Ok((Value::Function(function), None)),
            Err(error) => {
                let value = if error.kind() == ErrorKind::Memory {
                    Value::String(self.memory_error)
                } else {
                    let message =
                        message(&self.strings.bytes[slot_index(source.0)], &error, false)?;
                    self.try_intern(&message)?
                };
                Ok((Value::Nil, Some(value)))
            }
        }
    }

    fn bind_prepared_scalar_source(
        &mut self,
        source: StringId,
        depth: usize,
        prepared: Result<Option<Program>, Error>,
    ) -> Result<FunctionId, Error> {
        let bytes = &self.strings.bytes[slot_index(source.0)];
        let name = bytes.chunk_name();
        let locale = crate::locale::revision();
        let key = SourceKey {
            source,
            name: source,
            depth,
            locale,
        };
        let program = Workspace::new(self.registers.memory())?.run(|| {
            let spare = &mut self.compile_spare;
            let preamble = source_templates::Preamble::scan(bytes);
            if let Some(program) = spare.find_text(bytes, name, depth, locale, preamble.as_ref()) {
                return program;
            }
            if let Some(program) = prepared? {
                return Ok(program);
            }
            let mut parser = crate::parser::Parser::try_new_in(&mut spare.parser, depth)?;
            let parsed = parser.resume(bytes, true);
            let candidate = if parsed.is_ok() {
                preamble.and_then(|preamble| preamble.check_resources(&parser))
            } else {
                None
            };
            parser.recycle(&mut spare.parser);
            let ast = parsed?.expect("closed source");
            spare.finish_text(ast, bytes, name, depth, locale, candidate)
        })?;
        let function = self.load_fresh(&program)?;
        if key.locale == crate::locale::revision() {
            let index = self.functions[slot_index(function.0)].program;
            let owner = self
                .programs
                .key(index)
                .expect("loaded program has an identity");
            let spare = &mut self.compile_spare;
            spare.recent_sources[spare.next_source] = Some((key, owner));
            spare.next_source = (spare.next_source + 1) % spare.recent_sources.len();
        }
        Ok(function)
    }

    pub(super) fn load_string_result(
        &mut self,
        source: StringId,
        name: StringId,
        depth: usize,
        binary: bool,
    ) -> Result<(Value, Option<Value>), Error> {
        match self.load_string_program(source, name, depth, binary) {
            Ok(function) => Ok((Value::Function(function), None)),
            Err(error) => {
                let value = if error.kind() == ErrorKind::Memory {
                    Value::String(self.memory_error)
                } else {
                    let message = message(&self.strings.bytes[slot_index(name.0)], &error, binary)?;
                    self.try_intern(&message)?
                };
                Ok((Value::Nil, Some(value)))
            }
        }
    }
}

pub(super) fn compile(
    source: &[u8],
    name: &[u8],
    depth: usize,
    spare: &mut Spare,
) -> Result<Program, Error> {
    compile_named(source, ChunkName::Bytes(name), depth, spare)
}

#[inline]
fn contains_ellipsis(mut bytes: &[u8]) -> bool {
    while let Some(dot) = crate::pattern::find_byte(bytes, b'.') {
        let tail = &bytes[dot + 1..];
        if tail.starts_with(b"..") {
            return true;
        }
        bytes = tail;
    }
    false
}

fn compile_named(
    source: &[u8],
    name: ChunkName<'_>,
    depth: usize,
    spare: &mut Spare,
) -> Result<Program, Error> {
    if source.first() == Some(&27) {
        return crate::chunk51::compile(source, name.bytes(), depth);
    }
    if crate::memory::compilation::active() || source.len() > SPARE_SOURCE_LIMIT {
        return crate::parser::Parser::with_native_depth(depth)?
            .resume(source, true)
            .and_then(|ast| {
                crate::compiler::compile_named(ast.expect("closed source"), source, name)
            });
    }
    if source.len() < 128
        && depth <= 96
        && source
            .iter()
            .position(|&byte| !crate::locale::ascii_space(byte))
            .is_some_and(|start| source[start..].starts_with(b"return"))
        && let Some(program) =
            crate::compiler::compile_literal_return(source, name, &mut spare.compiler)?
    {
        return Ok(program);
    }
    let parse_locale = crate::locale::revision();
    let preamble = source_templates::Preamble::scan(source);
    if let Some(program) = spare.find_text(source, name, depth, parse_locale, preamble.as_ref()) {
        return program;
    }
    let file_direct =
        (128..=16 * 1024).contains(&source.len()) && depth <= 96 && preamble.is_none();
    // The tiny closed-chunk emitter does not parse open varargs. A medium
    // source containing their spelling can try the complete emitter first;
    // quoted/comment occurrences remain harmless because either path can
    // decline, and both preserve the ordinary parser as final authority.
    let prefer_file = file_direct && source.len() <= 2048 && contains_ellipsis(source);
    if prefer_file
        && let Some(program) =
            crate::compiler::compile_direct_file(source, name, &mut spare.compiler)?
        && parse_locale == crate::locale::revision()
    {
        return Ok(program);
    }
    // Large sources qualify only for direct numeric table emission.
    if depth <= 96
        && let Some(program) = crate::compiler::compile_direct(source, name, &mut spare.compiler)?
    {
        return Ok(program);
    }
    // A complete in-memory source, like an owned closed file, has no
    // reader callback that can observe incremental parser state. Keep the
    // short dynamic emitter and existing reusable source templates first.
    if file_direct
        && !prefer_file
        && let Some(program) =
            crate::compiler::compile_direct_file(source, name, &mut spare.compiler)?
        && parse_locale == crate::locale::revision()
    {
        return Ok(program);
    }
    let mut parser = crate::parser::Parser::try_new_in(&mut spare.parser, depth)?;
    if source.len() <= 2048
        && spare.short_workspace_attempts < 4
        && !crate::memory::compilation::active()
    {
        spare.short_workspace_attempts += 1;
        // SAFETY: this path compiles the completed AST synchronously, and
        // finish_text's keep_ast clears and detaches every borrowed arena
        // before storing the empty AST. On unwind the local AST is dropped
        // before the parser's workspace guard and its backing arrays.
        #[allow(unsafe_code)]
        let result = unsafe {
            parser.with_small_complete_scratch(|parser| {
                let parsed = parser.resume(source, true);
                let candidate = if parsed.is_ok() {
                    preamble.and_then(|preamble| preamble.check_resources(parser))
                } else {
                    None
                };
                let ast = parsed?.expect("closed source");
                spare.finish_text(ast, source, name, depth, parse_locale, candidate)
            })
        };
        parser.recycle(&mut spare.parser);
        return result;
    }
    let parsed = parser.resume(source, true);
    let candidate = if parsed.is_ok() {
        preamble.and_then(|preamble| preamble.check_resources(&parser))
    } else {
        None
    };
    parser.recycle(&mut spare.parser);
    let ast = parsed?.expect("closed source");
    spare.finish_text(ast, source, name, depth, parse_locale, candidate)
}

pub(super) fn protected(function: FrameKind) -> bool {
    matches!(
        function,
        FrameKind::Native(LOAD_READER | LOAD_FILE | DO_FILE | CONT_FILE | CONT_HOST_LOAD)
    )
}

#[derive(Clone, Copy, Debug)]
pub(super) struct FileReader {
    pub key: u64,
    owned: bool,
    phase: u8,
}
impl FileReader {
    pub(super) fn borrowed(self) -> Self {
        Self {
            owned: false,
            ..self
        }
    }
    /// Advance the executable-header/binary-reopen prelude. False requests
    /// another prelude step; prefix contains the optional synthetic newline.
    pub(super) fn prepare(
        &mut self,
        stream: &mut io::Stream,
        name: &[u8],
        prefix: &mut impl ByteOutput,
        binary: &mut bool,
    ) -> Result<bool, (i32, bool)> {
        if self.phase == 0 {
            self.phase = if stream.peek().map_err(|e| (e, false))? == Some(b'#') {
                1
            } else {
                2
            };
        }
        if self.phase == 1 {
            if stream
                .skip_until(b'\n', io::LINE_BUFFER, true)
                .map_err(|e| (e, false))?
            {
                self.phase = 2;
                prefix.extend_bytes(b"\n").map_err(|_| (12, false))?;
            }
            return Ok(false);
        }
        if self.phase == 2 {
            *binary = stream.peek().map_err(|e| (e, false))? == Some(27);
            if self.owned && *binary {
                // Reopen raw bytes before locating a signature behind a header.
                let _ = stream.close();
                *stream = io::open_input(&name[1..], true)
                    .map_err(|_| (12, true))?
                    .map_err(|e| (e, true))?;
                prefix.clear_bytes();
                self.phase = 3;
            } else {
                self.phase = 4;
            }
        }
        if self.phase == 3 {
            if !stream
                .skip_until(27, io::LINE_BUFFER, false)
                .map_err(|e| (e, false))?
            {
                return Ok(false);
            }
            self.phase = 4;
        }
        Ok(true)
    }
}

#[derive(Debug)]
struct CapturedInput {
    source: StringId,
    read: usize,
    variant: Option<source_templates::Variant>,
}

const INLINE_LOAD_NAME: usize = 23;

#[derive(Debug)]
pub(super) enum LoadingName {
    Inline {
        bytes: [u8; INLINE_LOAD_NAME],
        len: u8,
    },
    Heap(Box<[u8]>),
}

impl LoadingName {
    fn file(prefix: &[u8], path: &[u8]) -> Result<Self, Error> {
        let len = prefix.len() + path.len();
        if len <= INLINE_LOAD_NAME && !crate::memory::compilation::active() {
            let mut bytes = [0; INLINE_LOAD_NAME];
            bytes[..prefix.len()].copy_from_slice(prefix);
            bytes[prefix.len()..len].copy_from_slice(path);
            return Ok(Self::Inline {
                bytes,
                len: len as u8,
            });
        }
        let mut bytes = fallible::with_capacity(len)?;
        bytes.try_extend_from_slice(prefix)?;
        bytes.try_extend_from_slice(path)?;
        Ok(Self::Heap(bytes.try_into_boxed_slice()?))
    }

    fn heap_bytes(&self) -> usize {
        match self {
            Self::Inline { .. } => 0,
            Self::Heap(bytes) => bytes.len(),
        }
    }
}

impl std::ops::Deref for LoadingName {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Inline { bytes, len } => &bytes[..usize::from(*len)],
            Self::Heap(bytes) => bytes,
        }
    }
}

#[cfg(not(windows))]
enum LocalFileProgress {
    Pending(Loading, bool),
    Complete(Option<usize>),
}

#[cfg(unix)]
#[derive(Clone, Copy)]
struct DirectFileRequest {
    id: u64,
    call: usize,
    count: usize,
    wanted: u32,
    tail: bool,
    depth: usize,
    next_barriers: u16,
}

/// Owned scoped files may emit directly before creating any syntax arena.
/// Native/reader jobs always have a ready parser; a deferred file has no
/// published parser state or native roots and reports nesting zero.
#[derive(Debug)]
pub(super) enum ParserSlot {
    Ready(crate::parser::Parser),
    Deferred,
}
impl std::ops::Deref for ParserSlot {
    type Target = crate::parser::Parser;
    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Ready(parser) => parser,
            Self::Deferred => unreachable!("deferred file parser"),
        }
    }
}
impl std::ops::DerefMut for ParserSlot {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Ready(parser) => parser,
            Self::Deferred => unreachable!("deferred file parser"),
        }
    }
}
impl ParserSlot {
    #[inline]
    fn ensure_ready(
        &mut self,
        spare: &mut crate::parser::Spare,
        depth: usize,
    ) -> Result<(), Error> {
        if matches!(self, Self::Deferred) {
            *self = Self::Ready(crate::parser::Parser::try_new_in(spare, depth)?);
        }
        Ok(())
    }
    fn recycle(self, spare: &mut crate::parser::Spare) {
        if let Self::Ready(parser) = self {
            parser.recycle(spare);
        }
    }
    fn heap_bytes(&self) -> usize {
        match self {
            Self::Ready(p) => p.heap_bytes(),
            Self::Deferred => 0,
        }
    }
    fn arena_bytes(&self) -> usize {
        match self {
            Self::Ready(p) => p.arena_bytes(),
            Self::Deferred => 0,
        }
    }
    fn nesting(&self) -> usize {
        match self {
            Self::Ready(p) => p.nesting(),
            Self::Deferred => 0,
        }
    }
    fn shift_native_depth(&mut self, change: u16) {
        if let Self::Ready(p) = self {
            p.shift_native_depth(change);
        }
    }
    fn can_visit_statements(&self) -> bool {
        match self {
            Self::Ready(p) => p.can_visit_statements(),
            Self::Deferred => true,
        }
    }
}

#[derive(Debug)]
pub(super) struct Loading {
    pub owner: usize,
    workspace: Workspace,
    pub(super) parser: ParserSlot,
    pub(super) decoder: Option<Box<crate::chunk51::Decoder>>,
    native_depth: usize,
    parse_locale: u64,
    pub(super) binary_mode: bool,
    source: Buffer<u8, true>,
    captured: Option<CapturedInput>,
    trace: reader_intervals::Trace,
    pub(super) name: LoadingName,
    awaiting: bool,
    closed: bool,
    probed: bool,
    pub native: Option<NativeRoots>,
    pub file: Option<FileReader>,
}
pub(super) fn storage_bytes(jobs: &Buffer<Loading>) -> usize {
    jobs.capacity() * std::mem::size_of::<Loading>()
        + jobs
            .iter()
            .map(|j| {
                j.source.allocated_capacity()
                    + j.name.heap_bytes()
                    + j.parser.heap_bytes()
                    + j.trace.storage_bytes()
                    + j.native.as_ref().map_or(0, |r| {
                        r.active.capacity() * size_of::<(Option<TableId>, ParserPrototypeId)>()
                            + r.prototypes.capacity() * size_of::<ParserPrototypeId>()
                    })
                    + j.decoder
                        .as_ref()
                        .map_or(0, |d| std::mem::size_of_val(d.as_ref()) + d.heap_bytes())
            })
            .sum::<usize>()
}

pub(super) fn message(name: &[u8], error: &Error, binary: bool) -> Result<Vec<u8>, Error> {
    if error.kind() == ErrorKind::Memory {
        return Err(Error::memory());
    }
    if binary {
        return error.message_bytes().try_to_vec();
    }
    let mut chunk = [0; 80];
    let used = crate::bytecode::chunk_id_into(name, &mut chunk);
    let mut message = chunk[..used].try_to_vec()?;
    message
        .try_extend_from_slice(fallible::format(format_args!(":{}: ", error.line()))?.as_bytes())?;
    message.try_extend_from_slice(error.message_bytes())?;
    Ok(message)
}
impl Loading {
    pub(super) fn source(&self) -> &[u8] {
        &self.source
    }
    pub(super) fn root_storage_bytes(&self) -> usize {
        self.native.as_ref().unwrap().storage_bytes() + self.trace.storage_bytes()
    }
    pub(super) fn replayed_interval(
        &self,
    ) -> Option<(crate::memory::Shared<reader_intervals::Plan>, usize, f64)> {
        self.trace.replayed_interval()
    }
    pub(super) fn record_interval(&mut self, events: &[crate::parser::NativeRootEvent]) {
        self.trace.record(
            &self.source,
            self.native_depth,
            self.parser.nesting(),
            self.closed,
            events,
        );
    }
    pub(super) fn shift_native_depth(&mut self, change: u16) {
        self.native_depth = (self.native_depth as u16).wrapping_add(change) as usize;
        self.parser.shift_native_depth(change);
        if let Some(decoder) = &mut self.decoder {
            decoder.shift_native_depth(change);
        }
    }
    pub(super) fn roots(&self) -> impl Iterator<Item = Value> + '_ {
        self.native
            .iter()
            .flat_map(|r| &r.active)
            .flat_map(|&(table, prototype)| {
                table
                    .map(Value::Table)
                    .into_iter()
                    .chain(std::iter::once(Value::ParserPrototype(prototype)))
            })
            .chain(
                self.captured
                    .iter()
                    .map(|input| Value::String(input.source)),
            )
    }
    fn arena_bytes(&self) -> usize {
        self.parser.arena_bytes()
            + self
                .decoder
                .as_ref()
                .map_or(0, |d| std::mem::size_of_val(d.as_ref()) + d.heap_bytes())
    }
    fn resume(&mut self, spare: &mut Spare) -> Result<Option<Program>, Error> {
        self.workspace.clone().run(|| self.resume_inner(spare))
    }
    fn resume_inner(&mut self, spare: &mut Spare) -> Result<Option<Program>, Error> {
        if self.binary_mode {
            let native = self.native.is_some();
            if self.decoder.is_none() {
                let mut decoder = crate::chunk51::Decoder::try_new(self.native_depth)?;
                if native {
                    decoder.enable_native_roots();
                }
                self.decoder = Some(crate::memory::fallible::boxed(decoder)?);
            }
            let decoder = self.decoder.as_mut().unwrap();
            return match decoder.resume(&self.source, self.closed) {
                Ok(false) => Ok(None),
                Ok(true) => decoder.program(&self.name).map(Some),
                Err(error) => Err(crate::chunk51::named_error(&self.name, error)),
            };
        }
        // An empty initial lookahead makes luaX_setinput request another block
        // before open_func has installed the first text prototype's roots.
        if self.source.is_empty() && !self.closed {
            return Ok(None);
        }
        if let Some(roots) = &mut self.native {
            roots.started = true;
        }
        let first = matches!(self.trace, reader_intervals::Trace::Waiting);
        if first {
            self.trace = if !self.closed
                && self.parser.reusable()
                && self.parser.native_roots_enabled()
                && !crate::memory::compilation::active()
                && self.parse_locale == crate::locale::revision()
            {
                spare
                    .reader_intervals
                    .begin(&self.source, &self.name, self.native_depth)
            } else {
                reader_intervals::Trace::None
            };
            if matches!(self.trace, reader_intervals::Trace::Replay(_)) {
                return Ok(None);
            }
        }
        if let reader_intervals::Trace::Replay(playback) = &mut self.trace {
            if playback.step(&self.source, self.closed, self.native_depth) {
                return if self.closed {
                    playback.publish().map(Some)
                } else {
                    Ok(None)
                };
            }
            let reader_intervals::Trace::Replay(playback) = std::mem::take(&mut self.trace) else {
                unreachable!("active reader playback");
            };
            playback.reconstruct(&mut self.parser, &self.source, self.native_depth)?;
        }
        // Owned, complete files have no reader callbacks that can observe
        // parser state while the compiler consumes the syntax in batches.
        if self.closed
            && (512..=SPARE_SOURCE_LIMIT).contains(&self.source.len())
            && self.file.is_some_and(|file| file.owned)
            && self.source.memory().uses_global_allocator()
            && self.parse_locale == crate::locale::revision()
            && self.parser.can_visit_statements()
            && source_templates::Preamble::scan(&self.source).is_none()
        {
            // Bounded complete files can emit directly without building an AST.
            // Unsupported grammar leaves the ordinary parser untouched.
            if self.source.len() <= 16 * 1024
                && self.native_depth <= 96
                && let Some(program) = crate::compiler::compile_direct_file(
                    &self.source,
                    ChunkName::Bytes(&self.name),
                    &mut spare.compiler,
                )?
                && self.parse_locale == crate::locale::revision()
            {
                // The direct emitter never starts the streaming parser.
                // Its existing scratch is returned by Parser::recycle.
                return Ok(Some(program));
            }
            self.parser
                .ensure_ready(&mut spare.parser, self.native_depth)?;
            match crate::compiler::compile_closed_statements(
                &mut self.parser,
                &self.source,
                ChunkName::Bytes(&self.name),
                &mut spare.compiler,
                self.parse_locale,
            ) {
                Ok(program) => {
                    spare.parser.keep_ast(self.parser.take_reader_input());
                    return Ok(Some(program));
                }
                Err(error) if error.kind() == ErrorKind::Memory => return Err(error),
                Err(_) => self.parser.discard_reader_input()?,
            }
        }
        self.parser
            .ensure_ready(&mut spare.parser, self.native_depth)?;
        let Some(mut ast) = self.parser.resume(&self.source, self.closed)? else {
            return Ok(None);
        };
        if !self.parser.reusable()
            || (self.native.is_some() && self.source.len() > SPARE_SOURCE_LIMIT)
        {
            return crate::compiler::compile(ast, &self.source, &self.name).map(Some);
        }
        if self.closed
            && self.source.len() <= SPARE_SOURCE_LIMIT
            && self.parse_locale == crate::locale::revision()
            && !crate::memory::compilation::active()
        {
            // Observable readers still drive the parser through every chunk.
            // Once it accepts EOF, code can reuse a verified source template.
            let preamble = source_templates::Preamble::scan(&self.source);
            if let Some(program) = spare.find_text(
                &self.source,
                ChunkName::Bytes(&self.name),
                self.native_depth,
                self.parse_locale,
                preamble.as_ref(),
            ) {
                spare.parser.keep_ast(ast);
                return program.map(Some);
            }
            let candidate = preamble.and_then(|preamble| preamble.check_resources(&self.parser));
            return spare
                .finish_text(
                    ast,
                    &self.source,
                    ChunkName::Bytes(&self.name),
                    self.native_depth,
                    self.parse_locale,
                    candidate,
                )
                .map(Some);
        }
        let program = crate::compiler::compile_in(
            &mut ast,
            &self.source,
            ChunkName::Bytes(&self.name),
            &mut spare.compiler,
            self.parse_locale,
        );
        spare.parser.keep_ast(ast);
        program.map(Some)
    }
    // A complete owned text file can be read and compiled synchronously.
    // The source remains scoped to this call; a longer or growing file
    // transparently spills to the ordinary owned buffer.
    #[cfg(not(windows))]
    #[inline(never)]
    #[allow(unsafe_code)]
    fn try_scoped_file(
        &mut self,
        stream: &mut io::Stream,
        spare: &mut Spare,
        prebind: Option<(&mut Strings, &mut crate::memory::AstBuffer<Value>)>,
        whole: bool,
    ) -> Result<Option<Result<Option<(Program, bool)>, Error>>, (i32, bool)> {
        if !whole
            || !self.file.is_some_and(|file| file.owned && file.phase == 0)
            || self.source.capacity() != 0
            || !self.source.memory().uses_global_allocator()
            || crate::memory::compilation::active()
        {
            return Ok(None);
        }
        let mut storage = [std::mem::MaybeUninit::<u8>::uninit(); 16 * 1024];
        struct Scope<'a>(&'a mut Loading);
        impl Drop for Scope<'_> {
            fn drop(&mut self) {
                self.0.source.detach_bytes();
            }
        }
        let job = Scope(self);
        // SAFETY: Scope detaches before storage goes out of scope, including
        // every error path and unwinding. Only the synchronous reader and
        // compiler can access the attachment; no VM or host callback runs.
        unsafe {
            job.0.source.attach(
                std::ptr::NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                storage.len(),
            );
        }
        let read = job
            .0
            .workspace
            .clone()
            .run(|| stream.read_closed_text(&mut job.0.source))
            .map_err(|e| (e, false))?;
        if !read {
            // The first block (if any) is in the ordinary stream buffer.
            // No source bytes were published by read_closed_text.
            debug_assert!(job.0.source.is_empty());
            return Ok(None);
        }
        job.0.file.as_mut().expect("owned file reader").phase = 4;
        job.0.closed = true;
        if let Some((strings, bound)) = prebind
            && (512..=16 * 1024).contains(&job.0.source.len())
            && job.0.native_depth <= 96
            && job.0.parse_locale == crate::locale::revision()
            && job.0.source.memory().budget_usage().is_none()
            && job.0.parser.can_visit_statements()
            && source_templates::Preamble::scan(&job.0.source).is_none()
        {
            let direct = job.0.workspace.clone().run(|| {
                let mut binder = VmConstantBinder {
                    strings,
                    cache: &mut spare.constant_strings,
                    values: bound,
                };
                crate::compiler::compile_direct_file_bound(
                    &job.0.source,
                    ChunkName::Bytes(&job.0.name),
                    &mut spare.compiler,
                    Some(&mut binder),
                )
            });
            match direct {
                Ok(Some(program)) if job.0.parse_locale == crate::locale::revision() => {
                    return Ok(Some(Ok(Some((program, true)))));
                }
                Ok(_) => {
                    bound.clear();
                }
                Err(error) => {
                    bound.clear();
                    return Ok(Some(Err(error)));
                }
            }
        }
        let mut parsed = job.0.resume(spare);
        if matches!(parsed, Ok(None)) {
            // Defensive continuation: if a parser ever needs another step,
            // retain its exact source in owned storage before returning.
            if let Err(error) = job.0.source.own_bytes() {
                parsed = Err(error);
            }
        }
        Ok(Some(parsed.map(|opt| opt.map(|program| (program, false)))))
    }

    #[cfg(windows)]
    #[inline]
    fn try_scoped_file(
        &mut self,
        _: &mut io::Stream,
        _: &mut Spare,
        _: Option<(&mut Strings, &mut crate::memory::AstBuffer<Value>)>,
        _: bool,
    ) -> Result<Option<Result<Option<(Program, bool)>, Error>>, (i32, bool)> {
        Ok(None)
    }

    fn read_file(&mut self, stream: &mut io::Stream, whole: bool) -> Result<(), (i32, bool)> {
        self.workspace
            .clone()
            .run(|| self.read_file_inner(stream, whole))
    }
    fn read_file_inner(&mut self, stream: &mut io::Stream, whole: bool) -> Result<(), (i32, bool)> {
        let file = self.file.as_mut().expect("active file reader");
        #[cfg(not(windows))]
        if file.owned
            && whole
            && file.phase == 0
            && !crate::memory::compilation::active()
            && stream
                .read_closed_text(&mut self.source)
                .map_err(|e| (e, false))?
        {
            file.phase = 4;
            self.closed = true;
            return Ok(());
        }
        if !file.prepare(stream, &self.name, &mut self.source, &mut self.binary_mode)? {
            return Ok(());
        }
        // A file this load opened is closed when the load ends, so reading it
        // whole is unobservable and lets the parser see complete source.
        // Shared streams such as stdin keep the reference block size, as do
        // loads under an instruction limit, which charges each block.
        let request = if file.owned && whole {
            usize::MAX / 2
        } else {
            io::LINE_BUFFER
        };
        let before = self.source.len();
        const SIZE_PROBE: usize = 64 * 1024;
        let first = if request > SIZE_PROBE && self.source.memory().uses_global_allocator() {
            SIZE_PROBE
        } else {
            request
        };
        stream
            .read_chars(&mut self.source, first)
            .map_err(|e| (e, false))?;
        if first < request && self.source.len() - before == first {
            // Use the size as a capacity hint after observing a large file.
            // Reserve room for the EOF probe and keep reading after the hint.
            if let Some(size) = stream.regular_file_size() {
                let additional = size.saturating_add(1).saturating_sub(self.source.len());
                let _ = self.source.try_reserve_exact(additional);
            }
            stream
                .read_chars(&mut self.source, request - first)
                .map_err(|e| (e, false))?;
        }
        self.closed = self.source.len() - before < request;
        Ok(())
    }
}

impl Vm {
    pub(super) fn start_native_load(
        &mut self,
        owner: usize,
        name: &[u8],
        depth: usize,
        file: Option<FileReader>,
    ) -> Result<usize, Error> {
        let index = self.loads.len();
        let capacity = self.loads.capacity();
        let prepared = (|| -> Result<Loading, Error> {
            let workspace = Workspace::new(self.registers.memory())?;
            workspace.run(|| {
                self.loads
                    .try_reserve(1)
                    .map_err(|_| self.memory_failure())?;
                let mut parser =
                    if file.is_none() && self.registers.memory().uses_global_allocator() {
                        crate::parser::Parser::try_new_in(&mut self.compile_spare.parser, depth)?
                    } else {
                        crate::parser::Parser::with_native_depth(depth)?
                    };
                parser.enable_native_roots()?;
                Ok(Loading {
                    owner,
                    workspace: workspace.clone(),
                    parser: ParserSlot::Ready(parser),
                    decoder: None,
                    native_depth: depth,
                    parse_locale: crate::locale::revision(),
                    binary_mode: false,
                    source: Buffer::from_owned_bytes(self.try_take_buffer(0)?),
                    captured: None,
                    trace: reader_intervals::Trace::None,
                    name: LoadingName::Heap(name.try_boxed()?),
                    awaiting: false,
                    closed: false,
                    probed: false,
                    native: Some(NativeRoots::new_in(self.registers.memory().clone())),
                    file,
                })
            })
        })();
        self.gc_note_control((self.loads.capacity() - capacity) * std::mem::size_of::<Loading>());
        let job = match prepared {
            Ok(job) => job,
            Err(error) => {
                if let Some(file) = file {
                    self.close_file_reader(file);
                }
                return Err(error);
            }
        };
        self.loads.push(job);
        self.gc_note_control(name.len());
        Ok(index)
    }
    pub(super) fn feed_native_load(
        &mut self,
        index: usize,
        bytes: Option<&[u8]>,
    ) -> Result<bool, Error> {
        let job = &mut self.loads[index];
        let first = !job.probed;
        job.probed = true;
        let bytes = bytes.unwrap_or_default();
        if first {
            job.binary_mode = bytes.first() == Some(&27);
        } else if bytes.is_empty() {
            job.closed = true;
        }
        let capacity = job.source.allocated_capacity();
        job.workspace
            .run(|| job.source.try_extend_from_slice(bytes))?;
        let growth = job.source.allocated_capacity() - capacity;
        self.gc_note_control(growth);
        Ok(first)
    }
    pub(super) fn resume_native_load(&mut self, index: usize) -> Result<Option<Program>, Error> {
        let job = &mut self.loads[index];
        let before = job.arena_bytes();
        let result = job.resume(&mut self.compile_spare);
        let growth = job.arena_bytes().saturating_sub(before);
        self.gc_note_control(growth);
        result
    }
    pub(super) fn native_load_message(
        &self,
        index: usize,
        error: &Error,
    ) -> Result<Vec<u8>, Error> {
        let job = &self.loads[index];
        message(&job.name, error, job.binary_mode)
    }
    pub(super) fn end_native_load(&mut self, owner: usize) {
        if let Some(job) = self.loads.pop_if(|job| job.owner == owner) {
            if job.binary_mode || job.source.len() <= SPARE_SOURCE_LIMIT {
                job.parser.recycle(&mut self.compile_spare.parser);
            }
            self.recycle_buffer(job.source.into_owned_bytes());
        }
    }
    /// Load a file, or stdin when `path` is absent, through the native Lua loader.
    ///
    /// This uses the VM's file streams, header handling and source/binary verifier.
    /// It does not consult the mutable global `loadfile` function. The returned
    /// function is retained in the result registers until the next VM mutation;
    /// pin it if retaining it across executions or collections.
    ///
    /// # Errors
    /// Returns the loader's error object for file, syntax or bytecode errors.
    pub fn load_file(&mut self, path: Option<&[u8]>) -> Result<FunctionId, Error> {
        let argument = path.map(|p| self.try_intern(p)).transpose()?;
        // Host loading is a parser operation, not an observable Lua builtin
        // invocation. The ordinary global loadfile still delivers its hooks.
        let empty = hooks::Hooks::new_in(self.registers.memory().clone());
        let hooks = std::mem::replace(&mut self.hooks, empty);
        let result = self
            .call_unprotected(Value::Native(LOAD_FILE), argument.as_slice())
            .map(|_| ());
        self.hooks = hooks;
        result?;
        match self.registers[0] {
            Value::Function(function) => Ok(function),
            Value::Nil => {
                let value = self.registers[1];
                let Value::String(_) = value else {
                    unreachable!("file loader returns a string diagnostic")
                };
                Err(self.host_error(value))
            }
            _ => unreachable!("file loader returns a function or nil"),
        }
    }

    fn file_load_raise(&self, value: Value) -> Error {
        // dofile calls lua_error on loadfile's diagnostic: that is a runtime
        // raise, including after a protected parser returned LUA_ERRMEM.
        if value == Value::String(self.memory_error) {
            return Error::raised_static(value, "not enough memory");
        }
        if matches!(value, Value::String(_)) {
            self.host_error(value)
        } else {
            Error::raised_static(value, "Lua error")
        }
    }
    fn file_load_result(
        &mut self,
        id: u64,
        frame: Frame,
        result: Result<FunctionId, Value>,
    ) -> Result<Option<usize>, Error> {
        let base = frame.base + frame.argc();
        match result {
            Ok(function) => {
                self.reserve_registers(base + 1)?;
                self.resize_registers(self.registers.len().max(base + 1));
                self.registers[base] = Value::Function(function);
                if id == LOAD_FILE {
                    return self.return_frame(frame, base, 1);
                }
                self.frames.last_mut().expect("active dofile").pc = 4;
                if let Some(actual) = self.start_call(base, 0, OPEN, false)? {
                    self.finish_call(base, actual, OPEN);
                }
                Ok(None)
            }
            Err(value) if id == DO_FILE => {
                self.frames.last_mut().expect("active dofile").pc = 4;
                Err(self.file_load_raise(value))
            }
            Err(value) => {
                self.reserve_registers(base + 2)?;
                self.resize_registers(self.registers.len().max(base + 2));
                self.registers[base] = Value::Nil;
                self.registers[base + 1] = value;
                self.return_frame(frame, base, 2)
            }
        }
    }
    pub(super) fn file_load_error(
        &mut self,
        name: &[u8],
        what: &[u8],
        code: i32,
    ) -> Result<Value, Error> {
        if code == 12 {
            return Err(self.memory_failure());
        }
        let mut bytes = self.try_take_buffer(name.len() + 64)?;
        bytes.try_extend_from_slice(b"cannot ")?;
        bytes.try_extend_from_slice(what)?;
        bytes.try_push(b' ')?;
        bytes.try_extend_from_slice(name.get(1..).unwrap_or_default())?;
        bytes.try_extend_from_slice(b": ")?;
        bytes.try_extend_from_slice(&io::message(code)?)?;
        self.try_finish_buffer(bytes)
    }
    fn finish_file_load(&mut self) {
        let job = self.loads.pop().expect("completed file reader");
        self.finish_file_job(job);
    }

    fn finish_file_job(&mut self, job: Loading) {
        job.parser.recycle(&mut self.compile_spare.parser);
        if let Some(file) = job.file {
            self.close_file_reader(file);
        }
        if self.buffers.len() < self.buffers.capacity() {
            self.buffers.push(job.source.into_owned_bytes());
        }
    }
    pub(super) fn open_file_reader(
        &mut self,
        path: Option<&[u8]>,
    ) -> Result<Result<FileReader, i32>, Error> {
        match path {
            None => Ok(Ok(FileReader {
                key: self.standard_stream(0).get(),
                owned: false,
                phase: 0,
            })),
            Some(path) => match io::open_input(path, false)? {
                Ok(stream) => {
                    let key = self
                        .io
                        .files
                        .try_insert(stream)
                        .map_err(|_| self.memory_failure())?;
                    self.io.files[slot_index(key)]
                        .reuse_read_buffer(&mut self.io.file_reader_buffer);
                    Ok(Ok(FileReader {
                        key,
                        owned: true,
                        phase: 0,
                    }))
                }
                Err(code) => Ok(Err(code)),
            },
        }
    }
    pub(super) fn close_file_reader(&mut self, file: FileReader) {
        if file.owned
            && let Some(mut stream) = self.io.files.remove(file.key)
            && self.registers.memory().uses_global_allocator()
        {
            stream.recycle_read_buffer(&mut self.io.file_reader_buffer);
        }
    }
    pub(super) fn prepare_file_reader(
        &mut self,
        file: &mut FileReader,
        name: &[u8],
    ) -> Result<Vec<u8>, (i32, bool)> {
        let stream = &mut self.io.files[slot_index(file.key)];
        let before = stream.heap_bytes();
        let mut prefix = Vec::new();
        let mut binary = false;
        let result = loop {
            match file.prepare(stream, name, &mut prefix, &mut binary) {
                Ok(true) => break Ok(prefix),
                Ok(false) => {}
                Err(error) => break Err(error),
            }
        };
        self.io.files.note_alloc(
            self.io.files[slot_index(file.key)]
                .heap_bytes()
                .saturating_sub(before),
        );
        result
    }
    pub(super) fn read_file_reader(&mut self, file: FileReader) -> Result<Option<Vec<u8>>, i32> {
        let stream = &mut self.io.files[slot_index(file.key)];
        let before = stream.heap_bytes();
        let mut bytes = Vec::new();
        let result = stream.read_chars(&mut bytes, io::LINE_BUFFER);
        let growth = stream.heap_bytes().saturating_sub(before);
        self.io.files.note_alloc(growth);
        result?;
        Ok((!bytes.is_empty()).then_some(bytes))
    }
    #[cfg(unix)]
    #[cold]
    #[inline(never)]
    fn compile_direct_file_fallback(
        &mut self,
        src: &[u8],
        name: &[u8],
        depth: usize,
        parse_locale: u64,
    ) -> Result<Option<FunctionId>, Error> {
        let mut parser = crate::parser::Parser::try_new_in(&mut self.compile_spare.parser, depth)?;
        match crate::compiler::compile_closed_statements(
            &mut parser,
            src,
            ChunkName::Bytes(name),
            &mut self.compile_spare.compiler,
            parse_locale,
        ) {
            Ok(program) => {
                self.compile_spare
                    .parser
                    .keep_ast(parser.take_reader_input());
                parser.recycle(&mut self.compile_spare.parser);
                self.load_fresh(&program).map(Some)
            }
            Err(_) => Ok(None),
        }
    }

    /// Direct single-step fast path for regular local files called via
    /// `dofile`/`loadfile` when unhooked, unbudgeted, and using the global
    /// allocator. Bypasses `io::Stream`, `self.io.files`, `Loading`, and
    /// `file_load_step`; falls back seamlessly on any error or edge case.
    #[cfg(unix)]
    #[inline(never)]
    pub(super) fn try_direct_file_call(
        &mut self,
        id: u64,
        call: usize,
        count: usize,
        wanted: u32,
        tail: bool,
    ) -> Result<Option<Option<usize>>, Error> {
        let memory = self.registers.memory();
        if !memory.uses_global_allocator()
            || memory.budget_usage().is_some()
            || crate::memory::compilation::active()
        {
            return Ok(None);
        }
        let owner = self.frames.len();
        let depth = usize::from(self.native_calls_for(self.thread, owner));
        if depth > 96 {
            return Ok(None);
        }
        let next_barriers = self
            .frames
            .last()
            .map_or(1, |f| f.barriers.saturating_add(1));
        if id == DO_FILE {
            let thread = &self.threads[slot_index(self.thread.0)];
            if usize::from(next_barriers) + usize::from(thread.depth) >= 198
                || thread.native_bias != 0
            {
                return Ok(None);
            }
        }
        let Value::String(path_id) = self.registers[call + 1] else {
            return Ok(None);
        };
        let path = io::c_bytes(&self.strings.bytes[slot_index(path_id.0)]);
        if path.is_empty() || path.len() >= 127 {
            return Ok(None);
        }
        let mut name_buf = [0u8; 128];
        name_buf[0] = b'@';
        name_buf[1..1 + path.len()].copy_from_slice(path);
        let name = &name_buf[..1 + path.len()];
        let cpath = &name_buf[1..2 + path.len()];
        let Some((file, size)) = io::open_small_regular_file(cpath, 512, 16 * 1024) else {
            return Ok(None);
        };
        let req = DirectFileRequest {
            id,
            call,
            count,
            wanted,
            tail,
            depth,
            next_barriers,
        };
        if size <= 4096 {
            self.finish_direct_file_small(file, name, req)
        } else {
            self.finish_direct_file_large(file, name, req)
        }
    }

    #[cfg(unix)]
    #[inline(never)]
    fn finish_direct_file_small(
        &mut self,
        file: io::OpenRegularFile,
        name: &[u8],
        req: DirectFileRequest,
    ) -> Result<Option<Option<usize>>, Error> {
        let mut storage = [std::mem::MaybeUninit::<u8>::uninit(); 4096 + 1];
        let mut bound_storage = [const { std::mem::MaybeUninit::<Value>::uninit() }; 96];
        self.finish_direct_file_from_fd(file, 4096, &mut storage, &mut bound_storage, name, req)
    }

    #[cfg(unix)]
    #[inline(never)]
    fn finish_direct_file_large(
        &mut self,
        file: io::OpenRegularFile,
        name: &[u8],
        req: DirectFileRequest,
    ) -> Result<Option<Option<usize>>, Error> {
        let mut storage = [std::mem::MaybeUninit::<u8>::uninit(); 16 * 1024 + 1];
        let mut bound_storage = [const { std::mem::MaybeUninit::<Value>::uninit() }; 256];
        self.finish_direct_file_from_fd(
            file,
            16 * 1024,
            &mut storage,
            &mut bound_storage,
            name,
            req,
        )
    }

    #[cfg(unix)]
    #[inline(never)]
    #[allow(unsafe_code)]
    fn finish_direct_file_from_fd(
        &mut self,
        file: io::OpenRegularFile,
        max: usize,
        storage: &mut [std::mem::MaybeUninit<u8>],
        bound_storage: &mut [std::mem::MaybeUninit<Value>],
        name: &[u8],
        req: DirectFileRequest,
    ) -> Result<Option<Option<usize>>, Error> {
        let Some(filled) = io::read_opened_regular_file(file, 512, max, storage) else {
            return Ok(None);
        };
        // SAFETY: `0..filled` bytes were initialized by `read_opened_regular_file`.
        let src = unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), filled) };
        if matches!(src[0], b'#' | 27) || source_templates::Preamble::scan(src).is_some() {
            return Ok(None);
        }
        let mut bound = crate::memory::AstBuffer::default();
        struct BoundGuard<'a>(&'a mut crate::memory::AstBuffer<Value>);
        impl Drop for BoundGuard<'_> {
            fn drop(&mut self) {
                self.0.clear();
                self.0.detach();
            }
        }
        let bound = BoundGuard(&mut bound);
        // SAFETY: BoundGuard clears and detaches before `bound_storage` drops.
        unsafe {
            bound.0.attach(
                std::ptr::NonNull::new(bound_storage.as_mut_ptr().cast()).unwrap(),
                bound_storage.len(),
            );
        }
        let parse_locale = crate::locale::revision();
        let direct = {
            let mut binder = VmConstantBinder {
                strings: &mut self.strings,
                cache: &mut self.compile_spare.constant_strings,
                values: bound.0,
            };
            crate::compiler::compile_direct_file_bound(
                src,
                ChunkName::Bytes(name),
                &mut self.compile_spare.compiler,
                Some(&mut binder),
            )
        };
        let function = match direct {
            Ok(Some(program)) if parse_locale == crate::locale::revision() => {
                let bound_fn = self.load_fresh_prebuilt(&program, bound.0);
                drop(bound);
                match bound_fn {
                    Ok(function) => function,
                    Err(_) => return Ok(None),
                }
            }
            Ok(_) => {
                drop(bound);
                let Some(function) =
                    self.compile_direct_file_fallback(src, name, req.depth, parse_locale)?
                else {
                    return Ok(None);
                };
                function
            }
            Err(_) => {
                drop(bound);
                return Ok(None);
            }
        };
        if req.id == LOAD_FILE {
            self.registers[req.call] = Value::Function(function);
            return Ok(Some(Some(1)));
        }
        let base = self.registers.len();
        let chunk_call = base + req.count;
        let end = chunk_call + 1;
        self.reserve_registers(end)?;
        self.resize_registers(end);
        self.registers
            .copy_within(req.call + 1..req.call + 1 + req.count, base);
        self.registers[chunk_call] = Value::Function(function);
        self.push_record(frame! {
            function: FrameKind::Native(DO_FILE),
            pc: 4,
            base,
            stack_start: base,
            result: req.call,
            wanted: if req.tail {
                FRAME_OPEN
            } else {
                frame_wanted(req.wanted)
            },
            barriers: req.next_barriers,
            vararg_start: base,
            vararg_count: req.count as u32,
            tail_calls: 0,
            c_level_bias: 0,
        });
        self.push_frame(function, chunk_call, 0, OPEN)?;
        Ok(Some(None))
    }

    #[cfg(not(windows))]
    #[inline(never)]
    #[allow(unsafe_code)]
    fn try_local_scoped_file(
        &mut self,
        id: u64,
        frame: Frame,
        mut job: Loading,
    ) -> Result<LocalFileProgress, Error> {
        let file = job.file.expect("active owned file reader");
        let stream = &mut self.io.files[slot_index(file.key)];
        let before = stream.heap_bytes();
        let source_before = job.source.allocated_capacity();
        let arena_before = job.arena_bytes();
        let mut bound_storage = [const { std::mem::MaybeUninit::<Value>::uninit() }; 256];
        let mut bound = crate::memory::AstBuffer::default();
        struct BoundGuard<'a>(&'a mut crate::memory::AstBuffer<Value>);
        impl Drop for BoundGuard<'_> {
            fn drop(&mut self) {
                self.0.clear();
                self.0.detach();
            }
        }
        let bound = BoundGuard(&mut bound);
        // SAFETY: BoundGuard clears and detaches before bound_storage drops.
        unsafe {
            bound.0.attach(
                std::ptr::NonNull::new(bound_storage.as_mut_ptr().cast()).unwrap(),
                bound_storage.len(),
            );
        }
        let scoped = job.try_scoped_file(
            stream,
            &mut self.compile_spare,
            Some((&mut self.strings, bound.0)),
            true,
        );
        let growth = stream.heap_bytes().saturating_sub(before);
        self.io.files.note_alloc(growth);
        self.gc_note_control(
            job.source
                .allocated_capacity()
                .saturating_sub(source_before),
        );
        self.gc_note_control(job.arena_bytes().saturating_sub(arena_before));
        let compiled = match scoped {
            Ok(None) => return Ok(LocalFileProgress::Pending(job, false)),
            Ok(Some(Ok(None))) => return Ok(LocalFileProgress::Pending(job, true)),
            Ok(Some(result)) => result.map(|pair| pair.expect("completed source")),
            Err((code, reopen)) => {
                let result = (|| {
                    let name = job.name.try_to_vec()?;
                    self.file_load_error(&name, if reopen { b"reopen" } else { b"read" }, code)
                })();
                self.finish_file_job(job);
                return self
                    .file_load_result(id, frame, Err(result?))
                    .map(LocalFileProgress::Complete);
            }
        };
        let result = (|| -> Result<Result<FunctionId, Value>, Error> {
            Ok(match compiled {
                Ok((program, true)) => {
                    self.load_fresh_prebuilt(&program, bound.0).map_err(|error| {
                        error
                            .value()
                            .expect("binding failure has fixed Lua diagnostic")
                    })
                }
                Ok((program, false)) => self.load_fresh(&program).map_err(|error| {
                    error
                        .value()
                        .expect("binding failure has fixed Lua diagnostic")
                }),
                Err(error) if error.kind() == ErrorKind::Memory => {
                    Err(Value::String(self.memory_error))
                }
                Err(error) => {
                    let message = message(&job.name, &error, job.binary_mode)?;
                    Err(self.try_intern(&message)?)
                }
            })
        })();
        drop(bound);
        self.finish_file_job(job);
        self.file_load_result(id, frame, result?)
            .map(LocalFileProgress::Complete)
    }

    pub(super) fn file_load_step(
        &mut self,
        id: u64,
        mut frame: Frame,
    ) -> Result<Option<usize>, Error> {
        let owner = self.frames.len() - 1;
        if frame.pc == 2 {
            if id == DO_FILE {
                return Err(self.file_load_raise(self.registers[frame.base + 1]));
            }
            return self.return_frame(frame, frame.base, 2);
        }
        if frame.pc == 4 {
            let base = frame.base + frame.argc();
            return self.return_frame(frame, base, self.top - base);
        }
        if frame.pc == 0 {
            let args = frame.vararg_start - 1;
            let workspace = Workspace::new(self.registers.memory())?;
            let (name, opened) = workspace.run(|| -> Result<_, Error> {
                Ok(if self.argument(args, frame.argc(), 0) == Value::Nil {
                    (
                        LoadingName::file(b"=stdin", b"")?,
                        self.open_file_reader(None)?,
                    )
                } else {
                    let path = self.string_argument(args, frame.argc(), 0)?;
                    self.registers[frame.vararg_start] = Value::String(path);
                    let path = io::c_bytes(&self.strings.bytes[slot_index(path.0)]);
                    let name = LoadingName::file(b"@", path)?;
                    let opened = self.open_file_reader(Some(&name[1..]))?;
                    (name, opened)
                })
            })?;
            // Preserve all original arguments while the loaded chunk executes.
            self.registers.copy_within(
                frame.vararg_start..frame.vararg_start + frame.argc(),
                frame.base,
            );
            frame.vararg_start = frame.base;
            frame.pc = 1;
            self.frames[owner] = frame;
            let file = match opened {
                Ok(file) => file,
                Err(code) => {
                    let value = self.file_load_error(&name, b"open", code)?;
                    return self.file_load_result(id, frame, Err(value));
                }
            };
            // The ordinary owned-file fast path performs no Lua or host
            // callback before the source has been compiled. A first loader
            // can therefore keep its continuation local and publish it
            // only when the reader actually needs another VM step.
            let local = cfg!(not(windows))
                && file.owned
                && self.budget.is_none()
                && self.loads.capacity() == 0
                && self.registers.memory().uses_global_allocator()
                && !crate::memory::compilation::active();
            let before = self.loads.capacity();
            let prepared = workspace.run(|| -> Result<Loading, Error> {
                if !local {
                    self.loads
                        .try_reserve(1)
                        .map_err(|_| self.memory_failure())?;
                }
                let depth = self.native_depth(owner + 1);
                let parser = if local {
                    ParserSlot::Deferred
                } else if crate::memory::compilation::active() {
                    ParserSlot::Ready(crate::parser::Parser::with_native_depth(depth)?)
                } else {
                    ParserSlot::Ready(crate::parser::Parser::try_new_in(
                        &mut self.compile_spare.parser,
                        depth,
                    )?)
                };
                Ok(Loading {
                    owner,
                    workspace: workspace.clone(),
                    parser,
                    decoder: None,
                    native_depth: self.native_depth(owner + 1),
                    parse_locale: crate::locale::revision(),
                    binary_mode: false,
                    source: Buffer::from_owned_bytes(self.try_take_buffer(0)?),
                    captured: None,
                    trace: reader_intervals::Trace::None,
                    name,
                    awaiting: false,
                    closed: false,
                    probed: false,
                    native: None,
                    file: Some(file),
                })
            });
            self.gc_note_control((self.loads.capacity() - before) * std::mem::size_of::<Loading>());
            let job = match prepared {
                Ok(job) => job,
                Err(error) => {
                    self.close_file_reader(file);
                    return Err(error);
                }
            };
            #[cfg(not(windows))]
            let job = if local {
                match self.try_local_scoped_file(id, frame, job)? {
                    LocalFileProgress::Complete(result) => return Ok(result),
                    LocalFileProgress::Pending(job, advanced) => {
                        let before = self.loads.capacity();
                        let reserved = self.loads.try_reserve(1);
                        self.gc_note_control(
                            (self.loads.capacity() - before) * size_of::<Loading>(),
                        );
                        if reserved.is_err() {
                            self.finish_file_job(job);
                            return Err(self.memory_failure());
                        }
                        if advanced {
                            self.loads.push(job);
                            return Ok(None);
                        }
                        job
                    }
                }
            } else {
                job
            };
            self.loads.push(job);
        }
        let index = self.loads.len() - 1;
        debug_assert_eq!(self.loads[index].owner, owner);
        let file = self.loads[index].file.expect("active file reader");
        let stream = &mut self.io.files[slot_index(file.key)];
        let before = stream.heap_bytes();
        let source_before = self.loads[index].source.allocated_capacity();
        let arena_before = self.loads[index].arena_bytes();
        let scoped = self.loads[index]
            .try_scoped_file(stream, &mut self.compile_spare, None, self.budget.is_none())
            .map(|opt| opt.map(|res| res.map(|opt| opt.map(|(program, _)| program))));
        let (read, scoped) = match scoped {
            Ok(Some(parsed)) => (Ok(()), Some(parsed)),
            Ok(None) => (
                self.loads[index].read_file(stream, self.budget.is_none()),
                None,
            ),
            Err(error) => (Err(error), None),
        };
        let growth = stream.heap_bytes().saturating_sub(before);
        self.io.files.note_alloc(growth);
        self.gc_note_control(self.loads[index].source.allocated_capacity() - source_before);
        if let Err((code, reopen)) = read {
            let name = self.loads[index].name.try_to_vec()?;
            let value = self.file_load_error(&name, if reopen { b"reopen" } else { b"read" }, code);
            self.finish_file_load();
            return self.file_load_result(id, frame, Err(value?));
        }
        if matches!(self.loads[index].file.expect("file reader").phase, 1 | 3) {
            return Ok(None);
        }
        let job = &mut self.loads[index];
        let parsed = scoped.unwrap_or_else(|| job.resume(&mut self.compile_spare));
        let growth = job.arena_bytes().saturating_sub(arena_before);
        self.gc_note_control(growth);
        let compiled = match parsed {
            Ok(Some(program)) => Some(Ok(program)),
            Err(error) => Some(Err(error)),
            Ok(None) => None,
        };
        if let Some(compiled) = compiled {
            let result = match compiled {
                Ok(program) => self.load_fresh(&program).map_err(|error| {
                    error
                        .value()
                        .expect("binding failure has fixed Lua diagnostic")
                }),
                Err(error) => {
                    if error.kind() == ErrorKind::Memory {
                        Err(Value::String(self.memory_error))
                    } else {
                        let message = message(
                            &self.loads[index].name,
                            &error,
                            self.loads[index].binary_mode,
                        )?;
                        Err(self.try_intern(&message)?)
                    }
                }
            };
            self.finish_file_load();
            return self.file_load_result(id, frame, result);
        }
        Ok(None)
    }
    pub(super) fn trim_loads(&mut self) {
        // Cleanup also runs while reporting an allocation failure. Keep the
        // existing control storage and inspect each owner's frame directly.
        let mut jobs = std::mem::take(&mut self.loads);
        jobs.retain(|j| {
            let keep = self.frames.get(j.owner).is_some_and(|frame| {
                protected(self.body_kind(j.owner, frame.function())) && matches!(frame.pc, 1 | 3)
            });
            if !keep && let Some(file) = j.file {
                self.close_file_reader(file);
            }
            keep
        });
        self.loads = jobs;
    }
    pub(super) fn parser_nesting_for(&self, thread: ThreadId, end: usize) -> usize {
        let loads = if thread == self.thread {
            &self.loads
        } else {
            &self.threads[slot_index(thread.0)].loads
        };
        loads
            .iter()
            .filter(|j| j.owner < end)
            .map(|j| {
                j.decoder.as_ref().map_or_else(
                    || j.trace.nesting().unwrap_or_else(|| j.parser.nesting()),
                    |d| d.nesting(),
                )
            })
            .sum()
    }
    pub(super) fn load_step(&mut self, mut frame: Frame) -> Result<Option<usize>, Error> {
        let owner = self.frames.len() - 1;
        let base = frame.base;
        if frame.pc == 2 {
            return self.return_frame(frame, base + 3, 2);
        }
        if frame.pc == 0 {
            let args = frame.vararg_start - 1;
            let workspace = Workspace::new(self.registers.memory())?;
            let name = workspace.run(|| -> Result<_, Error> {
                Ok(match self.argument(args, frame.argc(), 1) {
                    Value::Nil => b"=(load)".try_to_vec()?,
                    _ => {
                        let id = self.string_argument(args, frame.argc(), 1)?;
                        self.strings.bytes[slot_index(id.0)].try_to_vec()?
                    }
                })
            })?;
            let reader = self.argument(args, frame.argc(), 0);
            if !matches!(reader, Value::Function(_) | Value::Native(_)) {
                return Err(self.argument_type_error(args, frame.argc(), 0, "function"));
            }
            let supplied_name = self.argument(args, frame.argc(), 1);
            let supplied_name = match supplied_name {
                Value::Number(n) => self.intern_number(n)?,
                v => v,
            };
            // lua_settop(3) retains an already supplied third argument until
            // the generic reader replaces its reserved result slot.
            let reserved = self.argument(args, frame.argc(), 2);
            self.registers[frame.vararg_start..frame.vararg_start + frame.argc()].fill(Value::Nil);
            self.registers[base] = reader;
            self.registers[base + 1] = supplied_name;
            self.registers[base + 2] = reserved;
            frame.vararg_start = base;
            frame.vararg_count = 3;
            frame.pc = 1;
            self.frames[owner] = frame;
            let index = self.start_native_load(owner, &name, self.native_depth(owner + 1), None)?;
            self.loads[index].trace = reader_intervals::Trace::Waiting;
        }
        let index = self.loads.len() - 1;
        debug_assert_eq!(self.loads[index].owner, owner);
        if self.loads[index].awaiting {
            self.loads[index].awaiting = false;
            // f_parser probes with luaZ_lookahead before luaY_parser fetches
            // its first character. An empty first probe is not sticky EOF.
            let first = !self.loads[index].probed;
            self.loads[index].probed = true;
            let result = self.registers[base + frame.argc()];
            let result = if let Value::Number(n) = result {
                self.intern_number(n)?
            } else {
                result
            };
            match result {
                Value::Nil => {
                    // generic_reader leaves its EOF nil on the parser stack.
                    self.loads[index].closed = !first;
                    frame.vararg_count += 1;
                }
                Value::String(id) => {
                    self.registers[base + 2] = result;
                    if first && let Some(compiled) = self.try_complete_reader(index, base, id)? {
                        self.check_calls()?;
                        self.registers[base + frame.argc()] = Value::Nil;
                        frame.vararg_count += 1;
                        self.truncate_registers(base + frame.argc());
                        return self.finish_reader(index, frame, compiled, false);
                    }
                    if first
                        && self.strings.bytes[slot_index(id.0)]
                            .first()
                            .is_some_and(|&first| first != 27)
                        && self.reader_can_omit_roots(index, self.registers[base])
                    {
                        self.loads[index].parser.disable_native_roots();
                        if self.prepare_captured_input(index, self.registers[base], id)? {
                            self.truncate_registers(base + frame.argc());
                            return self.call_load_reader(index, frame);
                        }
                    }
                    if self.loads[index].captured.is_some()
                        && !self.strings.bytes[slot_index(id.0)].is_empty()
                    {
                        if self.match_captured_fragment(index, id) {
                            self.truncate_registers(base + frame.argc());
                            return self.call_load_reader(index, frame);
                        }
                        self.replay_captured_prefix(index)?;
                    }
                    let bytes = &self.strings.bytes[slot_index(id.0)];
                    let job = &mut self.loads[index];
                    if first {
                        job.binary_mode = bytes.first() == Some(&27);
                    }
                    let capacity = job.source.allocated_capacity();
                    job.workspace
                        .run(|| job.source.try_extend_from_slice(bytes))?;
                    if bytes.is_empty() && !first {
                        job.closed = true;
                    }
                    let growth = job.source.allocated_capacity() - capacity;
                    self.gc_note_control(growth);
                }
                _ => {
                    return Err(Error::runtime_static(
                        "reader function must return a string",
                    ));
                }
            }
            self.truncate_registers(base + frame.argc());
        }
        if let Some(input) = &self.loads[index].captured {
            debug_assert!(self.loads[index].closed);
            let bytes = &self.strings.bytes[slot_index(input.source.0)];
            if input.read == bytes.len() {
                // Wait for the reader's actual EOF before publishing code.
                let compiled = if let Some(variant) = &input.variant {
                    variant.publish()
                } else {
                    let job = &mut self.loads[index];
                    let candidate = source_templates::Preamble::scan(bytes)
                        .and_then(|preamble| preamble.check_resources(&job.parser));
                    self.compile_spare.finish_text(
                        job.parser.take_reader_input(),
                        bytes,
                        ChunkName::Bytes(&job.name),
                        job.native_depth,
                        job.parse_locale,
                        candidate,
                    )
                };
                self.frames[owner] = frame;
                return self.finish_reader(index, frame, compiled, false);
            }
            self.replay_captured_prefix(index)?;
        }
        let job = &mut self.loads[index];
        let before = job.arena_bytes();
        let parsed = job.resume(&mut self.compile_spare);
        let growth = job.arena_bytes().saturating_sub(before);
        let has_parser_roots = job.binary_mode || job.parser.native_roots_enabled();
        self.gc_note_control(growth);
        let mut top = frame.argc();
        if has_parser_roots {
            self.apply_native_load_roots(index, base, &mut top, base)?;
        }
        frame.vararg_count = top as u32;
        self.frames[owner] = frame;
        let compiled = match parsed {
            Ok(Some(program)) => Some(Ok(program)),
            Err(error) => Some(Err(error)),
            Ok(None) => None,
        };
        if let Some(compiled) = compiled {
            return self.finish_reader(index, frame, compiled, has_parser_roots);
        }
        self.call_load_reader(index, frame)
    }

    fn call_load_reader(&mut self, index: usize, frame: Frame) -> Result<Option<usize>, Error> {
        let frames = self.frames.len();
        let thread = &self.threads[slot_index(self.thread.0)];
        let inherited = usize::from(thread.depth) + usize::from(thread.native_bias) + 1;
        // Each frame contributes at most one native boundary, and each
        // adjacent pair at most one iterator boundary. Count exact depth
        // only when this bound cannot prove room for the reader call.
        let entered = frames
            .saturating_mul(2)
            .saturating_add(self.parser_nesting_for(self.thread, frames))
            .saturating_add(inherited);
        if entered >= usize::from(limits::MAX_C_CALL_DEPTH) {
            self.check_c_call()?;
        }
        self.loads[index].awaiting = true;
        let call = frame.base + frame.argc();
        self.reserve_registers(call + 1)?;
        self.resize_registers(self.registers.len().max(call + 1));
        self.registers[call] = self.registers[frame.base];
        // Preparing the result slot leaves the checked C depth valid.
        if let Some(actual) = self.start_lua_call(call, 0, 1, false)? {
            self.finish_call(call, actual, 1);
        }
        Ok(None)
    }

    #[cold]
    fn prepare_captured_input(
        &mut self,
        index: usize,
        reader: Value,
        fragment: StringId,
    ) -> Result<bool, Error> {
        // A parked streaming parser can contribute to the reader's C depth.
        // Leave headroom for the grammar and the reader's own built-in calls.
        if self.loads[index].native_depth + 2 * usize::from(crate::parser::MAX_RECURSIVE_DEPTH) + 4
            >= usize::from(limits::MAX_C_CALL_DEPTH)
        {
            return Ok(false);
        }
        let fragment = &self.strings.bytes[slot_index(fragment.0)];
        let Some(source) = reader::captured_source(self, reader, fragment) else {
            return Ok(false);
        };
        let read = fragment.len();
        let bytes = &self.strings.bytes[slot_index(source.0)];
        let job = &mut self.loads[index];
        let before = job.arena_bytes();
        let variant = source_templates::Preamble::scan(bytes).and_then(|preamble| {
            self.compile_spare.source_templates.find(
                bytes,
                &job.name,
                job.native_depth,
                job.parse_locale,
                &preamble,
            )
        });
        // A valid complete parse lets us defer parsing the matching prefix.
        // Each reader call still runs and must independently supply its bytes.
        let prepared = variant.is_some() || job.parser.prepare_reader_input(bytes)?;
        let growth = job.arena_bytes().saturating_sub(before);
        self.gc_note_control(growth);
        if prepared {
            let value = Value::String(source);
            self.reserve_gc_value(value)?;
            self.loads[index].captured = Some(CapturedInput {
                source,
                read,
                variant,
            });
            self.gc_new_value(value);
        }
        Ok(prepared)
    }

    fn match_captured_fragment(&mut self, index: usize, fragment: StringId) -> bool {
        let input = self.loads[index].captured.as_mut().expect("prepared input");
        let source = &self.strings.bytes[slot_index(input.source.0)];
        let bytes = &self.strings.bytes[slot_index(fragment.0)];
        if source[input.read..].starts_with(bytes) {
            input.read += bytes.len();
            true
        } else {
            false
        }
    }

    #[cold]
    fn replay_captured_prefix(&mut self, index: usize) -> Result<(), Error> {
        let job = &mut self.loads[index];
        let input = job.captured.take().expect("prepared input");
        // The bytes preceding the mismatch were checked at each reader boundary.
        let bytes = &self.strings.bytes[slot_index(input.source.0)][..input.read];
        let capacity = job.source.allocated_capacity();
        job.workspace.run(|| {
            job.source.try_extend_from_slice(bytes)?;
            if input.variant.is_none() {
                job.parser.discard_reader_input()?;
            }
            Ok(())
        })?;
        self.gc_note_control(self.loads[index].source.allocated_capacity() - capacity);
        Ok(())
    }
    fn reader_can_omit_roots(&self, index: usize, reader: Value) -> bool {
        let job = &self.loads[index];
        job.parser.reusable()
            && self.reader_context_allows_root_elision()
            && reader::cannot_inspect_stack(self, reader)
            && !self.load_has_inherited_error_handler(job.owner)
            && !self.gc_may_call_out()
    }

    fn reader_context_allows_root_elision(&self) -> bool {
        self.hooks.mask == 0
            && self.budget.is_none()
            && !self.native_protected
            && self.native_bodies.is_empty()
            && self.gc.running == 0
            && !self.gc.closing()
            && self.gc.finalizers.is_empty()
    }

    fn try_complete_reader(
        &mut self,
        index: usize,
        base: usize,
        source: StringId,
    ) -> Result<Option<Result<Program, Error>>, Error> {
        let job = &self.loads[index];
        let bytes = &self.strings.bytes[slot_index(source.0)];
        if !job.parser.reusable()
            || job.native_depth + usize::from(crate::parser::MAX_RECURSIVE_DEPTH) + 1
                >= usize::from(limits::MAX_C_CALL_DEPTH)
            || bytes.is_empty()
            || bytes.len() > SPARE_SOURCE_LIMIT
            || bytes[0] == 27
            || !self.reader_context_allows_root_elision()
            || !eof::returns_nil(self, self.registers[base])
            || self.gc_may_call_out()
        {
            return Ok(None);
        }

        // The EOF path cannot call out or change Lua state. A valid complete
        // parse can consume this borrowed block without publishing parser roots.
        let job = &mut self.loads[index];
        let preamble = source_templates::Preamble::scan(bytes);
        if let Some(preamble) = &preamble
            && let Some(variant) = self.compile_spare.source_templates.find(
                bytes,
                &job.name,
                job.native_depth,
                job.parse_locale,
                preamble,
            )
        {
            return Ok(Some(variant.publish()));
        }
        let Some(ast) = job.parser.try_complete_reader(bytes)? else {
            return Ok(None);
        };
        let candidate = preamble.and_then(|preamble| preamble.check_resources(&job.parser));
        let result = self.compile_spare.finish_text(
            ast,
            bytes,
            ChunkName::Bytes(&job.name),
            job.native_depth,
            job.parse_locale,
            candidate,
        );
        Ok(Some(result))
    }

    fn finish_reader(
        &mut self,
        index: usize,
        mut frame: Frame,
        compiled: Result<Program, Error>,
        has_parser_roots: bool,
    ) -> Result<Option<usize>, Error> {
        let owner = self.loads[index].owner;
        let program = match compiled {
            Ok(program) => program,
            Err(error) if error.kind() == ErrorKind::Memory => return Err(self.memory_failure()),
            Err(error) => {
                let job = &self.loads[index];
                let diagnostic = message(&job.name, &error, job.binary_mode)?;
                let value = self.try_intern(&diagnostic)?;
                self.protected_failure(owner, value);
                return Ok(None);
            }
        };
        let function = self.load_fresh(&program)?;
        if has_parser_roots {
            self.retain_load_prototypes(index, function)?;
        }
        let job = &mut self.loads[index];
        self.compile_spare.reader_intervals.remember(
            &job.source,
            std::mem::take(&mut job.trace),
            &program,
        );
        self.end_native_load(owner);
        let result = frame.base + frame.argc();
        self.reserve_registers(result + 1)?;
        self.resize_registers(self.registers.len().max(result + 1));
        self.registers[result] = Value::Function(function);
        frame.vararg_count += 1;
        self.frames[owner] = frame;
        self.return_frame(frame, result, 1)
    }

    pub(super) fn retain_load_prototypes(
        &mut self,
        index: usize,
        function: FunctionId,
    ) -> Result<(), Error> {
        let mut prototypes = Buffer::new_in(self.programs.memory().clone());
        let parsed = &self.loads[index].native.as_ref().unwrap().prototypes;
        prototypes
            .try_reserve_exact(parsed.len())
            .map_err(|_| self.memory_failure())?;
        prototypes.extend_from_slice(parsed);
        let closure = &self.functions[slot_index(function.0)];
        let entry = closure.prototype;
        let loaded = closure.program;
        assert_eq!(
            prototypes.len(),
            self.programs[loaded].data.prototypes.len()
        );
        let root = prototypes[entry];
        self.reserve_gc_value(Value::ParserPrototype(root))?;
        let before =
            self.programs[loaded].parser_prototypes.capacity() * size_of::<ParserPrototypeId>();
        let bytes = prototypes.capacity() * size_of::<ParserPrototypeId>();
        self.programs.note_alloc(bytes);
        self.programs[loaded].parser_prototypes = prototypes;
        self.object_payload_bytes = self.object_payload_bytes - before + bytes;
        self.loads[index]
            .native
            .as_mut()
            .unwrap()
            .prototypes
            .clear();
        self.gc_new_value(Value::ParserPrototype(root));
        Ok(())
    }
}

#[cfg(test)]
mod allocation_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_retains_a_long_chunk_name_after_its_string_is_collected() {
        let mut vm = Vm::new();
        let name = b"source name ".repeat(128);
        let Value::String(source) = vm.try_intern(b"return 42").unwrap() else {
            unreachable!("interned source")
        };
        let Value::String(name_id) = vm.try_intern(&name).unwrap() else {
            unreachable!("interned name")
        };
        let original = vm.strings.bytes[slot_index(name_id.0)].as_ptr();
        let function = vm.load_string_program(source, name_id, 0, false).unwrap();
        let program = vm.functions[slot_index(function.0)].program;
        let data = vm.programs[program].data.clone();
        assert_eq!(data.name().as_ptr(), original);

        vm.collect_garbage().unwrap();
        assert!(!vm.strings.bytes.contains(name_id.0));
        assert_eq!(data.name(), name);
    }

    #[test]
    fn a_long_constant_shares_the_source_through_collection_and_dump() {
        let mut vm = Vm::new();
        let mut source = vec![b'a'; 16 * 1024];
        let length = source.len();
        source.extend_from_slice(b" = 5");
        let Value::String(source_id) = vm.try_intern(&source).unwrap() else {
            unreachable!()
        };
        let original = vm.strings.bytes[slot_index(source_id.0)].as_ptr();
        let function = vm
            .load_string_program(source_id, source_id, 0, false)
            .unwrap();
        let data = vm.programs[vm.functions[slot_index(function.0)].program]
            .data
            .clone();
        let entry = &data.prototypes[data.entry as usize];
        let constant = entry
            .constants()
            .iter()
            .find(|c| matches!(c, Constant::SharedString(_)))
            .unwrap();
        assert_eq!(
            constant.string(entry.constant_strings()).unwrap().as_ptr(),
            original
        );
        vm.collect_garbage().unwrap();
        assert!(!vm.strings.bytes.contains(source_id.0));
        assert_eq!(
            constant.string(entry.constant_strings()),
            Some(&source[..length])
        );

        let general = crate::compile_named(&source, &source).unwrap();
        assert_eq!(
            crate::chunk51::dump(&data, data.entry as usize).unwrap(),
            crate::chunk51::dump(&general.data, general.data.entry as usize).unwrap(),
        );
    }

    #[test]
    fn streamed_templates_preserve_observed_parser_roots_and_reuse_code_after_eof() {
        let program = crate::compile(br#"
            local function read(number)
                local first = "local function version() return " .. number .. " end; local kept = 5; "
                local tail = "return version() + kept --" .. string.rep('x', 350)
                local reads = 0
                local fn = assert(load(function()
                    reads = reads + 1
                    if reads == 1 then return first end
                    if reads == 2 then
                        local _, roots = debug.getlocal(2, 4)
                        assert(type(roots) == 'table' and roots.kept == true)
                        roots.touched = number
                        return tail
                    end
                    local _, roots = debug.getlocal(2, 4)
                    assert(roots.touched == number)
                end, '@observed.lua'))
                assert(reads == 3 and fn() == number + 5)
                return fn
            end
            local first = read(19)
            local second = read(372)
            return first, second
        "#).unwrap();
        let mut vm = Vm::new();
        let [Value::Function(first), Value::Function(second)] = *vm.execute(&program).unwrap()
        else {
            panic!("two loaded functions");
        };
        let [first, second] = [first, second].map(|id| {
            let closure = &vm.functions[slot_index(id.0)];
            let program = &vm.programs[closure.program];
            assert!(!program.parser_prototypes.is_empty());
            program.data.prototypes[closure.prototype].code().as_ptr()
        });
        assert_eq!(first, second);
    }

    #[test]
    fn constant_binding_reuses_live_ids_and_rejects_recycled_slots() {
        let mut vm = Vm::new();
        let text = b"cold\0const\xffvalue";
        let first = vm.bind_constant_string(text).unwrap();
        assert_eq!(vm.bind_constant_string(text).unwrap(), first);
        let Value::String(first) = first else {
            unreachable!();
        };

        vm.collect_garbage().unwrap();
        assert!(!vm.strings.bytes.contains(first.0));
        let Value::String(other) = vm.try_intern(b"slot filled again").unwrap() else {
            unreachable!();
        };
        assert_eq!(slot_index(other.0), slot_index(first.0));

        let Value::String(rebound) = vm.bind_constant_string(text).unwrap() else {
            unreachable!();
        };
        assert_ne!(rebound, first);
        assert_ne!(rebound, other);
        assert_eq!(vm.strings.bytes[slot_index(rebound.0)].as_ref(), text);
    }
}

#[cfg(all(test, not(windows)))]
#[test]
fn first_closed_file_needs_no_persistent_loading_continuation() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    struct File(std::path::PathBuf);
    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/lua-load-fixtures");
    std::fs::create_dir_all(&dir).unwrap();
    let file = File(dir.join(format!(
        "closed-loader-{}-{}.lua",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::write(&file.0, b"return 42").unwrap();
    let mut vm = Vm::new();
    let path = file.0.to_str().unwrap().as_bytes();
    let function = vm.load_file(Some(path)).unwrap();
    assert_eq!(vm.loads.capacity(), 0);
    assert_eq!(
        vm.call(Value::Function(function), &[]).unwrap(),
        [Value::Number(42.0)]
    );
    std::fs::write(&file.0, b"return )").unwrap();
    let mut vm = Vm::new();
    assert!(vm.load_file(Some(path)).is_err());
    assert!(vm.loads.is_empty());
}

#[cfg(test)]
#[test]
fn variadic_frontend_preference_preserves_complete_source_and_fallbacks() {
    for mut source in [
        b"local t={...}; for i=1,select('#',...) do assert(t[i]==select(i,...)) end; return t[1]"
            .to_vec(),
        b"local text='...'; local n=3; return n".to_vec(),
        b"local text=1; -- ... in a comment\nreturn text".to_vec(),
    ] {
        source.extend_from_slice(b"\n-- Medium complete source with comments exercising ordinary admission. This is not part of the compiled body.\n");
        assert!((128..2048).contains(&source.len()) && contains_ellipsis(&source));
        let name = b"=variadic-order";
        let expected = crate::compile_named(&source, name).unwrap();
        let actual =
            compile_named(&source, ChunkName::Bytes(name), 0, &mut Spare::default()).unwrap();
        assert_eq!(
            crate::chunk51::dump(&actual.data, 0).unwrap(),
            crate::chunk51::dump(&expected.data, 0).unwrap()
        );
    }
    assert!(!contains_ellipsis(b"a.b .. c"));
    assert!(contains_ellipsis(b"a..."));
}
