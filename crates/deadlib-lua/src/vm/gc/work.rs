//! Allocator-owned trace storage; publication requires a completed reservation.
use super::*;

// A frontier item has a full identity payload but needs only four-byte
// alignment. Table slices use the extra word for the high cursor bits;
// the top bit identifies this representation. The cursor is twice a
// table index (plus one), and the backing arrays contain non-byte values,
// so even a maximum-sized allocation cannot reach bit 63. Virtual arrays
// are bounded by LUA51_MAX_ARRAY.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct PackedTrace {
    lo: u32,
    hi: u32,
    kind: u32,
}
const _: () = assert!(size_of::<PackedTrace>() == 12);
impl PackedTrace {
    const SLICE: u32 = 1 << 31;

    #[inline]
    fn pack(item: Trace) -> Self {
        let (payload, kind) = match item {
            Trace::String(id) => (id.0, 0),
            Trace::Table(id, marked) => (id.0, 2 + u32::from(marked)),
            Trace::Function(id, marked) => (id.0, 4 + u32::from(marked)),
            Trace::Thread(id, marked) => (id.0, 6 + u32::from(marked)),
            Trace::Userdata(id, marked) => (id.0, 8 + u32::from(marked)),
            Trace::ParserPrototype(id, marked) => (id.0, 10 + u32::from(marked)),
            Trace::Native(id, marked) => (id, 12 + u32::from(marked)),
            Trace::ThreadAgain(id) => (id.0, 14),
            Trace::TableAgain(id) => (id.0, 15),
            Trace::CellAgain(index) => (index as u64, 16),
            Trace::Program(index) => (index as u64, 17),
            Trace::Cell(index) => (index as u64, 18),
            Trace::File(id) => (id, 19),
            Trace::TableSlice(slot, cursor) => {
                let cursor = cursor as u64;
                assert!(cursor < 1 << 63);
                return Self {
                    lo: slot,
                    hi: cursor as u32,
                    kind: Self::SLICE | (cursor >> 32) as u32,
                };
            }
        };
        Self {
            lo: payload as u32,
            hi: (payload >> 32) as u32,
            kind,
        }
    }
    #[inline]
    fn unpack(self) -> Trace {
        let payload = u64::from(self.lo) | (u64::from(self.hi) << 32);
        let marked = self.kind & 1 != 0;
        match self.kind {
            0 => Trace::String(StringId(payload)),
            2 | 3 => Trace::Table(TableId(payload), marked),
            4 | 5 => Trace::Function(FunctionId(payload), marked),
            6 | 7 => Trace::Thread(ThreadId(payload), marked),
            8 | 9 => Trace::Userdata(UserdataId(payload), marked),
            10 | 11 => Trace::ParserPrototype(ParserPrototypeId(payload), marked),
            12 | 13 => Trace::Native(payload, marked),
            14 => Trace::ThreadAgain(ThreadId(payload)),
            15 => Trace::TableAgain(TableId(payload)),
            16 => Trace::CellAgain(payload as usize),
            17 => Trace::Program(payload as usize),
            18 => Trace::Cell(payload as usize),
            19 => Trace::File(payload),
            kind if kind & Self::SLICE != 0 => Trace::TableSlice(
                self.lo,
                (u64::from(self.hi) | (u64::from(kind & !Self::SLICE) << 32)) as usize,
            ),
            _ => unreachable!("invalid packed trace"),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Work(Buffer<PackedTrace>);
impl Work {
    pub(super) const ITEM_BYTES: usize = size_of::<PackedTrace>();
    #[inline]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
    #[inline]
    pub(super) fn capacity(&self) -> usize {
        self.0.capacity()
    }
    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    #[inline]
    pub(super) fn clear(&mut self) {
        self.0.clear()
    }
    #[inline]
    pub(super) fn try_reserve(&mut self, additional: usize) -> Result<(), Error> {
        self.0.try_reserve(additional)
    }
    #[cfg(test)]
    pub(super) fn try_reserve_exact(&mut self, additional: usize) -> Result<(), Error> {
        self.0.try_reserve_exact(additional)
    }
    #[inline]
    pub(super) fn last(&self) -> Option<Trace> {
        self.0.last().map(|&item| item.unpack())
    }
    #[inline]
    pub(super) fn pop(&mut self) {
        self.0.pop();
    }
    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = Trace> + ExactSizeIterator + '_ {
        self.0.iter().map(|&item| item.unpack())
    }

    pub(super) fn new_in(memory: Memory) -> Self {
        Self(Buffer::new_in(memory))
    }
    pub(super) fn push(&mut self, item: Trace) {
        assert!(
            self.len() < self.capacity(),
            "reserve trace work before publication"
        );
        self.0.push(PackedTrace::pack(item));
    }
    #[cfg(test)]
    pub(super) fn with_capacity(capacity: usize) -> Self {
        let mut work = Self::default();
        work.try_reserve_exact(capacity).unwrap();
        work
    }
}
impl Extend<Trace> for Work {
    fn extend<I: IntoIterator<Item = Trace>>(&mut self, items: I) {
        for item in items {
            self.push(item);
        }
    }
}
#[cfg(test)]
impl<const N: usize> From<[Trace; N]> for Work {
    fn from(items: [Trace; N]) -> Self {
        let mut work = Self::with_capacity(N);
        work.extend(items);
        work
    }
}

#[cfg(test)]
#[test]
fn packed_trace_preserves_every_identity_and_full_slice_cursor() {
    let id = u64::MAX;
    let cursor = (usize::MAX >> 2) | 1;
    let expected = [
        Trace::String(StringId(id)),
        Trace::Table(TableId(id), true),
        Trace::Function(FunctionId(id), false),
        Trace::Thread(ThreadId(id), true),
        Trace::Userdata(UserdataId(id), false),
        Trace::ParserPrototype(ParserPrototypeId(id), true),
        Trace::Native(id, false),
        Trace::ThreadAgain(ThreadId(id)),
        Trace::TableAgain(TableId(id)),
        Trace::CellAgain(usize::MAX),
        Trace::Program(usize::MAX),
        Trace::Cell(usize::MAX),
        Trace::File(id),
        Trace::TableSlice(u32::MAX, cursor),
    ];
    let work = Work::from(expected);
    assert_eq!(work.last(), Some(Trace::TableSlice(u32::MAX, cursor)));
    assert!(work.iter().eq(expected));
}
