use deadsync_noteskin::NoteskinSlot;
use std::cell::Cell;

const SAMPLE_COUNT: usize = 128;

#[derive(Clone, Copy)]
pub(crate) enum NoteFrameClock {
    Phase(f32),
    Actor { seconds: f32, beat: f32 },
}

impl NoteFrameClock {
    #[inline]
    pub(crate) fn sample_uv<S: NoteskinSlot>(
        self,
        slot: &S,
        uv_elapsed: f32,
        translation: Option<[f32; 2]>,
    ) -> [f32; 4] {
        let frame = match self {
            Self::Phase(phase) => slot.frame_index_from_phase(phase),
            Self::Actor { seconds, beat } => slot.frame_index(seconds, beat),
        };
        if let Some(translation) = translation {
            slot.uv_for_note_at(frame, uv_elapsed, translation)
        } else {
            slot.uv_for_frame_at(frame, uv_elapsed)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SampleKey {
    slot: u64,
    clock: [u32; 2],
    actor_clock: bool,
    uv_elapsed: u32,
    translation: Option<[u32; 2]>,
}

#[derive(Debug, Default)]
struct SampleEntry {
    frame: Cell<u64>,
    key: Cell<SampleKey>,
    uv: Cell<[f32; 4]>,
}

/// Fixed storage shared by the visible note passes. Collisions replace one
/// sample, and a frame boundary invalidates samples without clearing the table.
#[derive(Debug, Default)]
pub(crate) struct NoteAnimationSamples {
    frame: u64,
    entries: Option<Box<[SampleEntry; SAMPLE_COUNT]>>,
}

impl NoteAnimationSamples {
    pub(crate) fn new() -> Self {
        // Allocate directly in the stage's scratch storage. The frame path
        // keeps only the table pointer on the stack.
        let entries = std::iter::repeat_with(SampleEntry::default)
            .take(SAMPLE_COUNT)
            .collect::<Box<[_]>>()
            .try_into()
            .expect("note animation sample table has a fixed length");
        Self {
            frame: 1,
            entries: Some(entries),
        }
    }

    #[inline]
    pub(crate) fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        if self.frame == 0 {
            if let Some(entries) = &self.entries {
                for entry in entries.as_ref() {
                    entry.frame.set(0);
                }
            }
            self.frame = 1;
        }
    }

    #[inline]
    pub(crate) fn note_uv<S: NoteskinSlot>(
        &self,
        slot: &S,
        phase: f32,
        elapsed: f32,
        translation: [f32; 2],
    ) -> [f32; 4] {
        if let Some(uv) = slot.static_note_uv(Some(translation)) {
            return uv;
        }
        let uv_elapsed = if slot.uv_uses_phase() { phase } else { elapsed };
        self.animated_uv(
            slot,
            NoteFrameClock::Phase(phase),
            uv_elapsed,
            Some(translation),
        )
    }

    #[inline]
    pub(crate) fn uv<S: NoteskinSlot>(
        &self,
        slot: &S,
        frame_clock: NoteFrameClock,
        uv_elapsed: f32,
        translation: Option<[f32; 2]>,
    ) -> [f32; 4] {
        if let Some(uv) = slot.static_note_uv(translation) {
            return uv;
        }
        self.animated_uv(slot, frame_clock, uv_elapsed, translation)
    }

    #[inline]
    fn animated_uv<S: NoteskinSlot>(
        &self,
        slot: &S,
        frame_clock: NoteFrameClock,
        uv_elapsed: f32,
        translation: Option<[f32; 2]>,
    ) -> [f32; 4] {
        let Some(entries) = &self.entries else {
            return frame_clock.sample_uv(slot, uv_elapsed, translation);
        };
        let (actor_clock, clock) = match frame_clock {
            NoteFrameClock::Phase(phase) => (false, [phase.to_bits(), 0]),
            NoteFrameClock::Actor { seconds, beat } => (true, [seconds.to_bits(), beat.to_bits()]),
        };
        let key = SampleKey {
            slot: slot.stable_id(),
            clock,
            actor_clock,
            uv_elapsed: uv_elapsed.to_bits(),
            translation: translation.map(|offset| offset.map(f32::to_bits)),
        };
        let slot_hash = key.slot.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let [u, v] = key.translation.unwrap_or_default();
        let variant = clock[0] ^ u.rotate_left(9) ^ v.rotate_left(17);
        let variant = variant ^ (variant >> 11) ^ (variant >> 22);
        let bucket = (slot_hash ^ (slot_hash >> 32) ^ u64::from(variant)) as usize;
        let entry = &entries[bucket & (SAMPLE_COUNT - 1)];
        if entry.frame.get() == self.frame && entry.key.get() == key {
            return entry.uv.get();
        }
        let uv = frame_clock.sample_uv(slot, uv_elapsed, translation);
        entry.key.set(key);
        entry.uv.set(uv);
        entry.frame.set(self.frame);
        uv
    }
}
