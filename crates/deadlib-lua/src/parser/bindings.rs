//! Lexical capture limits while parsing, including unfinished reader input.
use super::{NameBinding, RootText, SHORT_TEXT_HASH, Text, hash};
use crate::lexer::Lexeme;
use crate::{
    Error, ErrorKind,
    memory::{
        AstBuffer,
        fallible::{self, VecExt},
    },
};
const NONE: u32 = u32::MAX;
const MAX_UPVALUES: u8 = 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BindingFault {
    Memory,
    UpvalueLimit(u32),
}
type BindingResult<T = ()> = Result<T, BindingFault>;
impl From<Error> for BindingFault {
    #[cold]
    fn from(error: Error) -> Self {
        // Binding storage can fail only on allocation. The one resource
        // diagnostic below is represented by its line, not another Error.
        debug_assert_eq!(error, Error::memory());
        Self::Memory
    }
}
impl BindingFault {
    #[cold]
    fn into_error(self) -> Error {
        match self {
            Self::Memory => Error::memory(),
            Self::UpvalueLimit(line) => Error::new_static(ErrorKind::Limit, line, "upvalue limit"),
        }
    }
}
const _: () = assert!(std::mem::size_of::<BindingFault>() <= 8);

pub(super) enum Reference {
    Local { register: u16, visible: u8 },
    Upvalue,
    Global(u32),
}
impl Reference {
    pub(super) fn binding(&self) -> NameBinding {
        match *self {
            Self::Local { visible, .. } => NameBinding::local(visible),
            Self::Upvalue => NameBinding::UPVALUE,
            Self::Global(_) => NameBinding::GLOBAL,
        }
    }
}

#[derive(Debug)]
struct Name {
    start: usize,
    len: usize,
    hash: u64,
}
#[derive(Clone, Copy, Debug)]
struct Local {
    symbol: u32,
    // Slot among source-level variables. Logical stack accounting also
    // includes the hidden numeric and generic for loop controls.
    visible: u8,
}
#[derive(Debug)]
struct Scope {
    base: usize,
    head: u32,
    count: u8,
    line: u32,
}
#[derive(Debug)]
struct Capture {
    name: u32,
    next: u32,
}

/// Bounded temporary storage for a synchronous closed-source compilation.
pub(super) struct Workspace {
    names: [std::mem::MaybeUninit<Name>; 64],
    buckets: [std::mem::MaybeUninit<u32>; 128],
    locals: [std::mem::MaybeUninit<Local>; 64],
    captures: [std::mem::MaybeUninit<Capture>; 32],
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            names: [const { std::mem::MaybeUninit::uninit() }; 64],
            buckets: [const { std::mem::MaybeUninit::uninit() }; 128],
            locals: [const { std::mem::MaybeUninit::uninit() }; 64],
            captures: [const { std::mem::MaybeUninit::uninit() }; 32],
        }
    }
}

/// Names borrow offsets in the retained source prefix. Scopes share one local
/// stack; linked capture indices allow parent captures to survive child scopes.
#[derive(Debug)]
pub(super) struct Bindings {
    names: AstBuffer<Name>,
    buckets: AstBuffer<u32>,
    locals: AstBuffer<Local>,
    scopes: Vec<Scope>,
    captures: AstBuffer<Capture>,
    free: u32,
    last_token: Option<u32>,
}
impl Bindings {
    pub(super) fn try_new() -> Result<Self, Error> {
        Ok(Self {
            names: AstBuffer::default(),
            buckets: AstBuffer::default(),
            locals: AstBuffer::default(),
            scopes: fallible::vec([Scope {
                base: 0,
                head: NONE,
                count: 0,
                line: 0,
            }])?,
            captures: AstBuffer::default(),
            free: NONE,
            last_token: None,
        })
    }
}
impl Bindings {
    pub(super) fn workspace_ready(&self) -> bool {
        self.names.capacity() != 0
            && self.buckets.capacity() != 0
            && self.locals.capacity() != 0
            && self.captures.capacity() != 0
    }
    /// The exclusive storage must outlive this attachment, and all indexes
    /// into its arrays must be retired before the caller leaves the scope.
    #[allow(unsafe_code)]
    pub(super) unsafe fn attach_workspace(&mut self, workspace: &mut Workspace) {
        // SAFETY: this parser exclusively borrows all four disjoint arrays.
        fn attach<T>(buffer: &mut AstBuffer<T>, storage: &mut [std::mem::MaybeUninit<T>]) {
            if buffer.capacity() == 0 {
                // SAFETY: the caller retains the scoped storage.
                unsafe {
                    buffer.attach(
                        std::ptr::NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                        storage.len(),
                    );
                }
            }
        }
        attach(&mut self.names, &mut workspace.names);
        attach(&mut self.buckets, &mut workspace.buckets);
        attach(&mut self.locals, &mut workspace.locals);
        attach(&mut self.captures, &mut workspace.captures);
    }
    pub(super) fn detach_workspace(&mut self) {
        if self.names.capacity() != self.names.allocated_capacity()
            || self.buckets.capacity() != self.buckets.allocated_capacity()
            || self.locals.capacity() != self.locals.allocated_capacity()
            || self.captures.capacity() != self.captures.allocated_capacity()
        {
            // A closed compilation consumes the descriptors before this
            // point. Retire the entire interdependent symbol/capture state;
            // buffers which spilled retain their owned capacity.
            self.names.clear();
            self.buckets.clear();
            self.locals.clear();
            self.captures.clear();
            self.free = NONE;
            self.last_token = None;
            self.scopes.truncate(1);
            self.scopes[0] = Scope {
                base: 0,
                head: NONE,
                count: 0,
                line: 0,
            };
            self.names.detach();
            self.buckets.detach();
            self.locals.detach();
            self.captures.detach();
        }
    }
    /// Return to the state of `try_new`, keeping storage.
    pub(super) fn reset(&mut self) -> Result<(), Error> {
        self.names.clear();
        self.buckets.clear();
        self.locals.clear();
        self.captures.clear();
        self.free = NONE;
        self.last_token = None;
        self.scopes.clear();
        self.scopes.try_push(Scope {
            base: 0,
            head: NONE,
            count: 0,
            line: 0,
        })
    }
    pub(super) fn heap_bytes(&self) -> usize {
        self.names.allocated_capacity() * size_of::<Name>()
            + self.buckets.allocated_capacity() * size_of::<u32>()
            + self.locals.allocated_capacity() * size_of::<Local>()
            + self.scopes.capacity() * size_of::<Scope>()
            + self.captures.allocated_capacity() * size_of::<Capture>()
    }
    fn lookup(&self, input: &[u8], bytes: &[u8], hash: u64) -> Option<u32> {
        if bytes == b"arg" {
            return Some(0);
        }
        if bytes == b"self" {
            return Some(1);
        }
        if self.buckets.is_empty() {
            return None;
        }
        let mut slot = hash as usize & (self.buckets.len() - 1);
        loop {
            let id = self.buckets[slot];
            if id == 0 {
                return None;
            }
            let name = &self.names[id as usize - 2];
            if name.hash == hash
                && (hash & SHORT_TEXT_HASH != 0
                    || input[name.start..name.start + name.len] == *bytes)
            {
                return Some(id);
            }
            slot = (slot + 1) & (self.buckets.len() - 1);
        }
    }
    pub(super) fn intern(&mut self, input: &[u8], start: usize, end: usize) -> Result<u32, Error> {
        self.intern_compact(input, start, end)
            .map_err(BindingFault::into_error)
    }
    pub(super) fn intern_compact(
        &mut self,
        input: &[u8],
        start: usize,
        end: usize,
    ) -> BindingResult<u32> {
        let bytes = &input[start..end];
        if let Some(id) = self.last_token
            && self.bytes(input, id) == bytes
        {
            return Ok(id);
        }
        let hash = hash(bytes);
        if let Some(id) = self.lookup(input, bytes, hash) {
            self.last_token = Some(id);
            return Ok(id);
        }
        if (self.names.len() + 1) * 2 >= self.buckets.len() {
            let size = (self.buckets.len() * 2).max(16);
            self.buckets.clear();
            self.buckets.try_resize_copy(size, 0)?;
            for (index, name) in self.names.iter().enumerate() {
                let mut slot = name.hash as usize & (self.buckets.len() - 1);
                while self.buckets[slot] != 0 {
                    slot = (slot + 1) & (self.buckets.len() - 1);
                }
                self.buckets[slot] = index as u32 + 2;
            }
        }
        let mut slot = hash as usize & (self.buckets.len() - 1);
        while self.buckets[slot] != 0 {
            slot = (slot + 1) & (self.buckets.len() - 1);
        }
        let id = self.names.len() as u32 + 2;
        self.names.try_push(Name {
            start,
            len: bytes.len(),
            hash,
        })?;
        self.buckets[slot] = id;
        self.last_token = Some(id);
        Ok(id)
    }
    pub(super) fn name(&self, input: &[u8], bytes: &[u8]) -> u32 {
        // The lexer usually just interned the name that the grammar resolves.
        if let Some(id) = self.last_token
            && self.bytes(input, id) == bytes
        {
            return id;
        }
        self.lookup(input, bytes, hash(bytes))
            .expect("lexer interned identifier")
    }
    pub(super) fn bytes<'a>(&self, input: &'a [u8], name: u32) -> &'a [u8] {
        match name {
            0 => b"arg",
            1 => b"self",
            _ => {
                let n = &self.names[name as usize - 2];
                &input[n.start..n.start + n.len]
            }
        }
    }
    pub(super) fn root_text(&self, input: &[u8], symbol: u32) -> Result<RootText, Error> {
        Ok(match symbol {
            0 => RootText::Static(b"arg"),
            1 => RootText::Static(b"self"),
            _ => {
                let name = &self.names[symbol as usize - 2];
                let end = name.start + name.len;
                if let Ok(end) = u32::try_from(end) {
                    RootText::Source {
                        start: name.start as u32,
                        end,
                    }
                } else {
                    RootText::Owned(Text::new(&input[name.start..end])?)
                }
            }
        })
    }
    pub(super) fn symbol_hash(&self, symbol: u32) -> u64 {
        match symbol {
            0 => hash(b"arg"),
            1 => hash(b"self"),
            _ => self.names[symbol as usize - 2].hash,
        }
    }
    pub(super) fn intern_lexeme_compact(
        &mut self,
        input: &[u8],
        name: &Lexeme,
    ) -> BindingResult<u32> {
        if let Lexeme::Source { start, end, .. } = *name {
            self.intern_compact(input, start as usize, end as usize)
        } else {
            // Synthesized parameters and heap-backed names already have a symbol.
            Ok(self.name(input, name.bytes(input)))
        }
    }
    pub(super) fn declare(&mut self, input: &[u8], name: &Lexeme) -> Result<(), Error> {
        self.declare_compact(input, name)
            .map_err(BindingFault::into_error)
    }
    pub(super) fn declare_compact(&mut self, input: &[u8], name: &Lexeme) -> BindingResult<()> {
        let symbol = self.intern_lexeme_compact(input, name)?;
        self.declare_symbol(symbol)
    }
    fn declare_symbol(&mut self, symbol: u32) -> BindingResult<()> {
        let visible = self.next_visible();
        Ok(self.locals.try_push(Local { symbol, visible })?)
    }
    fn next_visible(&self) -> u8 {
        self.locals[self.scopes.last().unwrap().base..]
            .last()
            .map_or(0, |local| local.visible + u8::from(local.symbol != NONE))
    }
    pub(super) fn hidden(&mut self, count: usize) -> Result<(), Error> {
        self.hidden_compact(count).map_err(BindingFault::into_error)
    }
    pub(super) fn hidden_compact(&mut self, count: usize) -> BindingResult<()> {
        let visible = self.next_visible();
        self.locals.try_resize_copy(
            self.locals.len() + count,
            Local {
                symbol: NONE,
                visible,
            },
        )?;
        Ok(())
    }
    pub(super) fn truncate(&mut self, count: u16) {
        self.locals
            .truncate(self.scopes.last().unwrap().base + usize::from(count));
    }
    pub(super) fn enter(
        &mut self,
        input: &[u8],
        line: u32,
        params: &[Lexeme],
        vararg: bool,
    ) -> Result<(), Error> {
        self.enter_compact(input, line, params, vararg)
            .map_err(BindingFault::into_error)
    }
    pub(super) fn enter_compact(
        &mut self,
        input: &[u8],
        line: u32,
        params: &[Lexeme],
        vararg: bool,
    ) -> BindingResult<()> {
        self.scopes.try_push(Scope {
            base: self.locals.len(),
            head: NONE,
            count: 0,
            line,
        })?;
        for param in params {
            self.declare_compact(input, param)?;
        }
        if vararg {
            self.declare_symbol(0)?;
        }
        Ok(())
    }
    pub(super) fn has_captures(&self) -> bool {
        self.scopes.last().expect("function scope").count != 0
    }

    pub(super) fn leave(&mut self) {
        let scope = self.scopes.pop().expect("nested function");
        self.locals.truncate(scope.base);
        let mut index = scope.head;
        while index != NONE {
            let capture = &mut self.captures[index as usize];
            let next = capture.next;
            capture.next = self.free;
            self.free = index;
            index = next;
        }
    }
    fn captured(&self, scope: usize, name: u32) -> bool {
        let mut index = self.scopes[scope].head;
        while index != NONE {
            let capture = &self.captures[index as usize];
            if capture.name == name {
                return true;
            }
            index = capture.next;
        }
        false
    }
    /// Return the first overflowing function's definition line. Captures must
    /// propagate from the owning scope outwards, as for nested closures in 5.1.
    pub(super) fn reference_symbol(&mut self, name: u32) -> Result<Reference, Error> {
        self.reference_symbol_compact(name)
            .map_err(BindingFault::into_error)
    }
    pub(super) fn reference_symbol_compact(&mut self, name: u32) -> BindingResult<Reference> {
        let mut end = self.locals.len();
        let mut owner = None;
        for index in (0..self.scopes.len()).rev() {
            let start = self.scopes[index].base;
            let local = self.locals[start..end]
                .iter()
                .rposition(|n| n.symbol == name);
            if index + 1 == self.scopes.len()
                && let Some(reg) = local
            {
                return Ok(Reference::Local {
                    register: reg as u16,
                    visible: self.locals[start + reg].visible,
                });
            }
            if local.is_some() || self.captured(index, name) {
                owner = Some(index);
                break;
            }
            end = start;
        }
        let Some(owner) = owner else {
            return Ok(Reference::Global(name));
        }; // Global.
        for scope in owner + 1..self.scopes.len() {
            if self.scopes[scope].count == MAX_UPVALUES {
                return Err(BindingFault::UpvalueLimit(self.scopes[scope].line));
            }
            let capture = Capture {
                name,
                next: self.scopes[scope].head,
            };
            let index = if self.free == NONE {
                let index = self.captures.len() as u32;
                self.captures.try_push(capture)?;
                index
            } else {
                let index = self.free;
                self.free = self.captures[index as usize].next;
                self.captures[index as usize] = capture;
                index
            };
            self.scopes[scope].head = index;
            self.scopes[scope].count += 1;
        }
        Ok(Reference::Upvalue)
    }
}

#[cfg(test)]
#[test]
#[allow(unsafe_code)]
fn closed_binding_workspace_spills_and_detaches_all_symbol_state() {
    let mut workspace = Workspace::default();
    let mut bindings = Bindings::try_new().unwrap();
    // SAFETY: the workspace outlives this synchronous test and detach.
    unsafe {
        bindings.attach_workspace(&mut workspace);
    }
    let mut source = String::new();
    for i in 0..100 {
        let start = source.len();
        source.push_str(&format!("name{i}"));
        let end = source.len();
        source.push(' ');
        assert_eq!(
            bindings.intern(source.as_bytes(), start, end).unwrap(),
            i + 2
        );
    }
    assert!(bindings.names.allocated_capacity() >= 100);
    assert_eq!(bindings.bytes(source.as_bytes(), 101), b"name99");
    bindings.detach_workspace();
    assert!(bindings.names.is_empty() && bindings.buckets.is_empty() && bindings.locals.is_empty());
    assert_eq!(
        bindings.names.capacity(),
        bindings.names.allocated_capacity()
    );
    assert_eq!(
        bindings.buckets.capacity(),
        bindings.buckets.allocated_capacity()
    );
    assert_eq!(bindings.intern(b"new", 0, 3).unwrap(), 2);
}
