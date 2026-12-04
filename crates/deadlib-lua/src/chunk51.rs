//! Bounded, resumable decoding of native Lua 5.1 precompiled chunks.
//! Prototypes and continuations are flat; input prefixes are never replayed.
use crate::{
    Error, ErrorKind,
    bytecode::Constant,
    memory::fallible::{self, SliceExt, VecExt},
};

fn invalid(why: &'static str) -> Error {
    Error::new_static(ErrorKind::Syntax, 0, why)
}

const DEPTH_LIMIT: usize = 200;
pub(crate) const HEADER_SIZE: usize = 12;
pub(crate) fn header() -> [u8; HEADER_SIZE] {
    [
        27,
        b'L',
        b'u',
        b'a',
        0x51,
        0,
        u8::from(cfg!(target_endian = "little")),
        4,
        std::mem::size_of::<usize>() as u8,
        4,
        8,
        0,
    ]
}

#[derive(Debug, Default)]
struct Local {
    name: Option<Box<[u8]>>,
    start: u32,
    end: u32,
}
#[derive(Debug, Default)]
struct Prototype {
    source: Option<Box<[u8]>>,
    defined: [u32; 2],
    nups: u8,
    params: u8,
    vararg: u8,
    stack: u8,
    code: Vec<u32>,
    constants: Vec<Constant>,
    children: Vec<usize>,
    lines: Vec<u32>,
    locals: Vec<Local>,
    names: Vec<Option<Box<[u8]>>>,
}
#[derive(Debug, Default)]
struct Chunk {
    prototypes: Vec<Prototype>,
}

/// Native words/debug offsets retained for re-export of imported code.
#[derive(Clone, Debug)]
pub(crate) struct Wire {
    pub(crate) code: Box<[u32]>,
    pub(crate) lines: Box<[u32]>,
    pub(crate) locals: Box<[[u32; 2]]>,
    pub(crate) children: Box<[usize]>,
    pub(crate) constants: usize,
    pub(crate) names: usize,
    pub(crate) vararg: u8,
}
impl Wire {
    pub fn heap_bytes(&self) -> usize {
        std::mem::size_of_val(self.code.as_ref())
            + std::mem::size_of_val(self.lines.as_ref())
            + std::mem::size_of_val(self.locals.as_ref())
            + std::mem::size_of_val(self.children.as_ref())
    }
}

#[derive(Clone, Copy, Debug)]
enum StringTarget {
    Source(usize),
    Constant(usize),
    Local(usize),
    Upvalue(usize),
}
#[derive(Clone, Copy, Debug)]
enum Task {
    Header,
    Function(Option<usize>),
    Defined(usize, bool),
    Flags(usize),
    CodeCount(usize),
    Code(usize, usize),
    ConstantsCount(usize),
    Constants(usize, usize),
    Constant(usize, u8),
    ChildrenCount(usize),
    Children(usize, usize),
    LinesCount(usize),
    Lines(usize, usize),
    LocalsCount(usize),
    Locals(usize, usize),
    LocalBounds(usize),
    LocalBoundsEnd(usize),
    NamesCount(usize),
    Names(usize, usize),
    String(StringTarget, Option<usize>),
    Verify(usize),
}
#[derive(Debug)]
pub(crate) struct Decoder {
    chunk: Chunk,
    tasks: Vec<Task>,
    position: usize,
    depth: usize,
    base_depth: usize,
    native_events: Option<Vec<crate::parser::NativeRootEvent>>,
}
impl Decoder {
    pub(crate) fn try_new(base_depth: usize) -> Result<Self, Error> {
        Ok(Self {
            chunk: Chunk::default(),
            tasks: fallible::vec([Task::Function(None), Task::Header])?,
            position: 0,
            depth: 0,
            base_depth,
            native_events: None,
        })
    }
    pub(crate) fn nesting(&self) -> usize {
        self.depth
    }
    pub(crate) fn shift_native_depth(&mut self, change: u16) {
        self.base_depth = (self.base_depth as u16).wrapping_add(change) as usize;
    }
    pub(crate) fn enable_native_roots(&mut self) {
        self.native_events = Some(Vec::new());
    }
    pub(crate) fn take_native_events(&mut self) -> Vec<crate::parser::NativeRootEvent> {
        self.native_events
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }
    pub(crate) fn heap_bytes(&self) -> usize {
        let mut bytes = self.tasks.capacity() * std::mem::size_of::<Task>()
            + self.chunk.prototypes.capacity() * std::mem::size_of::<Prototype>()
            + crate::parser::native_root_bytes(&self.native_events);
        for p in &self.chunk.prototypes {
            bytes += p.source.as_ref().map_or(0, |s| s.len())
                + p.code.capacity() * 4
                + p.constants.capacity() * std::mem::size_of::<Constant>()
                + p.children.capacity() * std::mem::size_of::<usize>()
                + p.lines.capacity() * 4
                + p.locals.capacity() * std::mem::size_of::<Local>()
                + p.names.capacity() * std::mem::size_of::<Option<Box<[u8]>>>();
            bytes += p.constants.iter().map(Constant::owned_bytes).sum::<usize>();
            bytes += p
                .locals
                .iter()
                .map(|l| l.name.as_ref().map_or(0, |s| s.len()))
                .sum::<usize>();
            bytes += p.names.iter().flatten().map(|s| s.len()).sum::<usize>();
        }
        bytes
    }
    fn read<'a>(
        &mut self,
        input: &'a [u8],
        count: usize,
        closed: bool,
    ) -> Result<Option<&'a [u8]>, Error> {
        let Some(end) = self.position.checked_add(count) else {
            return Err(invalid("unexpected end"));
        };
        match input.get(self.position..end) {
            Some(bytes) => {
                self.position = end;
                Ok(Some(bytes))
            }
            None if closed => Err(invalid("unexpected end")),
            None => Ok(None),
        }
    }
    /// `input` retains its prefix between calls; true means the root ended.
    /// The caller may leave trailing input unread, as Lua's binary loader does.
    pub(crate) fn resume(&mut self, input: &[u8], closed: bool) -> Result<bool, Error> {
        macro_rules! read {
            ($n:expr) => {
                match self.read(input, $n, closed)? {
                    Some(b) => b,
                    None => return Ok(false),
                }
            };
        }
        macro_rules! count {
            () => {{
                let n = i32::from_ne_bytes(read!(4).try_into().unwrap());
                if n < 0 {
                    return Err(invalid("bad integer"));
                }
                n as usize
            }};
        }
        while let Some(task) = self.tasks.last().copied() {
            match task {
                Task::Header => {
                    if read!(HEADER_SIZE) != header() {
                        return Err(invalid("bad header"));
                    }
                    self.tasks.pop();
                }
                Task::Function(parent) => {
                    if (self.base_depth as u16)
                        .wrapping_add(self.depth as u16)
                        .wrapping_add(1)
                        > DEPTH_LIMIT as u16
                    {
                        return Err(invalid("code too deep"));
                    }
                    self.depth += 1;
                    if let Some(events) = &mut self.native_events {
                        events.try_push(crate::parser::NativeRootEvent::Open)?;
                    }
                    self.tasks.pop();
                    let id = self.chunk.prototypes.len();
                    self.chunk.prototypes.try_push(Prototype::default())?;
                    if let Some(parent) = parent {
                        self.chunk.prototypes[parent].children.try_push(id)?;
                    }
                    self.tasks.try_extend([
                        Task::Verify(id),
                        Task::NamesCount(id),
                        Task::LocalsCount(id),
                        Task::LinesCount(id),
                        Task::ChildrenCount(id),
                        Task::ConstantsCount(id),
                        Task::CodeCount(id),
                        Task::Flags(id),
                        Task::Defined(id, true),
                        Task::Defined(id, false),
                        Task::String(StringTarget::Source(id), None),
                    ])?;
                }
                Task::Defined(id, last) => {
                    let line = count!() as u32;
                    self.chunk.prototypes[id].defined[usize::from(last)] = line;
                    self.tasks.pop();
                }
                Task::Flags(id) => {
                    let bytes = read!(4);
                    let p = &mut self.chunk.prototypes[id];
                    p.nups = bytes[0];
                    p.params = bytes[1];
                    p.vararg = bytes[2];
                    p.stack = bytes[3];
                    self.tasks.pop();
                }
                Task::CodeCount(id)
                | Task::ConstantsCount(id)
                | Task::ChildrenCount(id)
                | Task::LinesCount(id)
                | Task::LocalsCount(id)
                | Task::NamesCount(id) => {
                    let n = count!();
                    *self.tasks.last_mut().unwrap() = match task {
                        Task::CodeCount(_) => Task::Code(id, n),
                        Task::ConstantsCount(_) => Task::Constants(id, n),
                        Task::ChildrenCount(_) => Task::Children(id, n),
                        Task::LinesCount(_) => Task::Lines(id, n),
                        Task::LocalsCount(_) => Task::Locals(id, n),
                        _ => Task::Names(id, n),
                    };
                }
                Task::Code(_, 0)
                | Task::Constants(_, 0)
                | Task::Children(_, 0)
                | Task::Lines(_, 0)
                | Task::Locals(_, 0)
                | Task::Names(_, 0) => {
                    self.tasks.pop();
                }
                Task::Code(id, n) | Task::Lines(id, n) => {
                    let first = u32::from_ne_bytes(read!(4).try_into().unwrap());
                    let p = &mut self.chunk.prototypes[id];
                    let is_code = matches!(task, Task::Code(..));
                    let out = if is_code { &mut p.code } else { &mut p.lines };
                    out.try_push(first)?;

                    // Copy only whole words that fit without growing the vector.
                    // The scalar push keeps the original allocation points.
                    let (words, _) = input[self.position..].as_chunks::<4>();
                    let ready = (n - 1).min(words.len()).min(out.capacity() - out.len());
                    if ready != 0 {
                        out.extend(words[..ready].iter().copied().map(u32::from_ne_bytes));
                        self.position += ready * 4;
                    }
                    let remaining = n - 1 - ready;
                    *self.tasks.last_mut().unwrap() = if is_code {
                        Task::Code(id, remaining)
                    } else {
                        Task::Lines(id, remaining)
                    };
                }
                Task::Constants(id, n) => {
                    let kind = read!(1)[0];
                    *self.tasks.last_mut().unwrap() = Task::Constants(id, n - 1);
                    match kind {
                        0 => {
                            self.chunk.prototypes[id]
                                .constants
                                .try_push(Constant::Nil)?;
                            if let Some(events) = &mut self.native_events {
                                events.try_push(crate::parser::NativeRootEvent::Constant(
                                    Constant::Nil,
                                ))?;
                            }
                        }
                        1 | 3 => self.tasks.try_push(Task::Constant(id, kind))?,
                        4 => self
                            .tasks
                            .try_push(Task::String(StringTarget::Constant(id), None))?,
                        _ => return Err(invalid("bad constant")),
                    }
                }
                Task::Constant(id, kind) => {
                    let value = if kind == 1 {
                        Constant::Boolean(read!(1)[0] != 0)
                    } else {
                        Constant::Number(f64::from_ne_bytes(read!(8).try_into().unwrap()))
                    };
                    if let Some(events) = &mut self.native_events {
                        events.try_push(crate::parser::NativeRootEvent::Constant(value.clone()))?;
                    }
                    self.chunk.prototypes[id].constants.try_push(value)?;
                    self.tasks.pop();
                }
                Task::Children(id, n) => {
                    *self.tasks.last_mut().unwrap() = Task::Children(id, n - 1);
                    self.tasks.try_push(Task::Function(Some(id)))?;
                }
                Task::Locals(id, n) => {
                    self.chunk.prototypes[id]
                        .locals
                        .try_push(Local::default())?;
                    *self.tasks.last_mut().unwrap() = Task::Locals(id, n - 1);
                    self.tasks.try_extend([
                        Task::LocalBounds(id),
                        Task::String(StringTarget::Local(id), None),
                    ])?;
                }
                Task::LocalBounds(id) => {
                    // Keep each integer separate so a negative first bound is
                    // rejected without requesting bytes for the second one.
                    let start = count!() as u32;
                    self.chunk.prototypes[id].locals.last_mut().unwrap().start = start;
                    *self.tasks.last_mut().unwrap() = Task::LocalBoundsEnd(id);
                }
                Task::LocalBoundsEnd(id) => {
                    let end = count!() as u32;
                    self.chunk.prototypes[id].locals.last_mut().unwrap().end = end;
                    self.tasks.pop();
                }
                Task::Names(id, n) => {
                    *self.tasks.last_mut().unwrap() = Task::Names(id, n - 1);
                    self.tasks
                        .try_push(Task::String(StringTarget::Upvalue(id), None))?;
                }
                Task::String(target, None) => {
                    let size = usize::from_ne_bytes(
                        read!(std::mem::size_of::<usize>()).try_into().unwrap(),
                    );
                    *self.tasks.last_mut().unwrap() = Task::String(target, Some(size));
                }
                Task::String(target, Some(size)) => {
                    if let StringTarget::Constant(id) = target {
                        if size == 0 {
                            return Err(invalid("bad constant"));
                        }
                        let bytes = &read!(size)[..size - 1];
                        let value = Constant::try_string(bytes)?;
                        if let Some(events) = &mut self.native_events {
                            events.try_push(crate::parser::NativeRootEvent::Constant(
                                Constant::try_string(bytes)?,
                            ))?;
                        }
                        self.chunk.prototypes[id].constants.try_push(value)?;
                        self.tasks.pop();
                        continue;
                    }
                    let value: Option<Box<[u8]>> = if size == 0 {
                        None
                    } else {
                        Some(read!(size)[..size - 1].try_boxed()?)
                    };
                    if let Some(bytes) = &value
                        && let Some(events) = &mut self.native_events
                    {
                        use crate::parser::NativeRootEvent;
                        events.try_push(match target {
                            StringTarget::Source(_) => NativeRootEvent::Source(bytes.try_boxed()?),
                            _ => {
                                NativeRootEvent::DebugString(crate::memory::text::Text::new(bytes)?)
                            }
                        })?;
                    }
                    match target {
                        StringTarget::Source(id) => self.chunk.prototypes[id].source = value,
                        StringTarget::Constant(_) => unreachable!("constant already read"),
                        StringTarget::Local(id) => {
                            self.chunk.prototypes[id].locals.last_mut().unwrap().name = value
                        }
                        StringTarget::Upvalue(id) => {
                            self.chunk.prototypes[id].names.try_push(value)?
                        }
                    }
                    self.tasks.pop();
                }
                Task::Verify(id) => {
                    verify(&self.chunk, id)?;
                    self.tasks.pop();
                    self.depth -= 1;
                    if let Some(events) = &mut self.native_events {
                        events.try_push(crate::parser::NativeRootEvent::Close)?;
                    }
                }
            }
        }
        Ok(true)
    }
}

pub(crate) fn diagnostic(name: &[u8], why: &str) -> Error {
    let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
    let name = if matches!(name.first(), Some(b'@' | b'=')) {
        &name[1..]
    } else if name.first() == Some(&27) {
        b"binary string"
    } else {
        name
    };
    let build = || -> Result<Error, Error> {
        let mut message = name.try_to_vec()?;
        message.try_extend_from_slice(b": ")?;
        message.try_extend_from_slice(why.as_bytes())?;
        message.try_extend_from_slice(b" in precompiled chunk")?;
        Ok(Error::try_from_bytes(ErrorKind::Syntax, 0, message))
    };
    build().unwrap_or_else(|error| error)
}
impl Decoder {
    pub fn program(&mut self, name: &[u8]) -> Result<crate::Program, Error> {
        let chunk = std::mem::take(&mut self.chunk);
        translate::program(chunk).map_err(|error| named_error(name, error))
    }
}
pub(crate) fn compile(source: &[u8], name: &[u8], depth: usize) -> Result<crate::Program, Error> {
    let mut decoder = Decoder::try_new(depth)?;
    decoder
        .resume(source, true)
        .map_err(|error| named_error(name, error))?;
    decoder.program(name)
}

mod dump;
mod translate;
pub(crate) use dump::dump;
pub(crate) use dump::dump_blocks;
mod verify;
use verify::verify;

#[cfg(test)]
mod tests;

pub(crate) fn named_error(name: &[u8], error: Error) -> Error {
    if error.kind() == ErrorKind::Memory {
        error
    } else {
        diagnostic(name, error.message())
    }
}
