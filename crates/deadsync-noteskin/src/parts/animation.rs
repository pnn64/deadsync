use super::{NOTE_ANIM_PART_COUNT, NoteAnimPart};
use deadlib_math::Wrap;

#[derive(Debug, Clone, Copy)]
pub struct NotePartAnimation {
    pub length: f32,
    pub vivid: bool,
    pub beat_based: bool,
}

impl Default for NotePartAnimation {
    fn default() -> Self {
        Self {
            length: 1.0,
            vivid: false,
            beat_based: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct AnimationClock {
    length: f32,
    vivid_interval: f32,
    beat_based: bool,
    single_bucket_vivid: bool,
}

impl AnimationClock {
    #[inline]
    fn sample(self, seconds: f32, beat: f32) -> f32 {
        // NoteDisplay::SetActiveFrame with a zero length seeks NaN; Sprite
        // rewinds to state zero and its state-advance comparison is false.
        // Express the resulting frozen frame directly instead of inventing
        // a microsecond-long animation.
        if self.length == 0.0 {
            return 0.0;
        }
        let clock = if self.beat_based { beat } else { seconds };
        clock.wrap(self.length) / self.length
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PreparedNoteAnimations {
    clocks: [AnimationClock; NOTE_ANIM_PART_COUNT],
    clock_count: usize,
    part_clocks: [u8; NOTE_ANIM_PART_COUNT],
    vivid: [bool; NOTE_ANIM_PART_COUNT],
}

impl Default for PreparedNoteAnimations {
    fn default() -> Self {
        Self {
            clocks: [AnimationClock {
                length: 1.0,
                vivid_interval: 1.0,
                beat_based: false,
                single_bucket_vivid: true,
            }; NOTE_ANIM_PART_COUNT],
            clock_count: 1,
            part_clocks: [0; NOTE_ANIM_PART_COUNT],
            vivid: [false; NOTE_ANIM_PART_COUNT],
        }
    }
}

impl PreparedNoteAnimations {
    pub(super) fn new(parts: [NotePartAnimation; NOTE_ANIM_PART_COUNT]) -> Self {
        let mut prepared = Self {
            clock_count: 0,
            ..Self::default()
        };
        for (part, settings) in parts.into_iter().enumerate() {
            let length = if settings.length == 0.0 {
                0.0
            } else {
                settings.length.max(1e-6)
            };
            let index = prepared.clocks[..prepared.clock_count]
                .iter()
                .position(|clock| clock.length == length && clock.beat_based == settings.beat_based)
                .unwrap_or_else(|| {
                    let index = prepared.clock_count;
                    prepared.clocks[index] = AnimationClock {
                        length,
                        vivid_interval: if length > 0.0 { 1.0 / length } else { 1.0 },
                        beat_based: settings.beat_based,
                        single_bucket_vivid: length <= 1.0,
                    };
                    prepared.clock_count += 1;
                    index
                });
            prepared.part_clocks[part] = index as u8;
            prepared.vivid[part] = settings.vivid;
        }
        prepared
    }

    pub(super) fn part(&self, part: NoteAnimPart) -> NotePartAnimation {
        let part = part as usize;
        let clock = self.clocks[self.part_clocks[part] as usize];
        NotePartAnimation {
            length: clock.length,
            vivid: self.vivid[part],
            beat_based: clock.beat_based,
        }
    }

    pub(super) fn sample(&self, seconds: f32, beat: f32) -> [NotePartPhase; NOTE_ANIM_PART_COUNT] {
        if self.clock_count == NOTE_ANIM_PART_COUNT {
            // Insertion order matches part order when every clock is distinct.
            return std::array::from_fn(|part| {
                let clock = self.clocks[part];
                self.part_phase(part, clock, clock.sample(seconds, beat))
            });
        }
        let mut phases = [0.0; NOTE_ANIM_PART_COUNT];
        for (phase, clock) in phases.iter_mut().zip(&self.clocks[..self.clock_count]) {
            *phase = clock.sample(seconds, beat);
        }
        std::array::from_fn(|part| {
            let index = self.part_clocks[part] as usize;
            self.part_phase(part, self.clocks[index], phases[index])
        })
    }

    pub(super) fn sample_part(&self, part: NoteAnimPart, seconds: f32, beat: f32) -> NotePartPhase {
        let part = part as usize;
        let clock = self.clocks[self.part_clocks[part] as usize];
        self.part_phase(part, clock, clock.sample(seconds, beat))
    }

    #[inline]
    fn part_phase(&self, part: usize, clock: AnimationClock, base_phase: f32) -> NotePartPhase {
        NotePartPhase {
            base_phase,
            vivid_interval: clock.vivid_interval,
            single_bucket_vivid: clock.single_bucket_vivid,
            vivid: self.vivid[part] && clock.length > 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NotePartPhase {
    base_phase: f32,
    vivid_interval: f32,
    single_bucket_vivid: bool,
    vivid: bool,
}

impl NotePartPhase {
    #[inline(always)]
    #[must_use]
    pub fn phase_for_note(self, note_beat: f32) -> f32 {
        if !self.vivid || (self.single_bucket_vivid && note_beat.is_finite()) {
            return self.base_phase;
        }
        let note_fraction = note_beat_fraction(note_beat);
        let vivid_offset = (note_fraction / self.vivid_interval).floored() * self.vivid_interval;
        wrap_vivid_phase(self.base_phase + vivid_offset)
    }

    // Preview uses the original Euclidean wraps, including their behavior at
    // floating-point boundaries.
    #[inline]
    pub(crate) fn preview_phase(self, note_beat: f32) -> f32 {
        if !self.vivid {
            return self.base_phase;
        }
        let note_fraction = note_beat.fraction();
        let vivid_offset = (note_fraction / self.vivid_interval).floor() * self.vivid_interval;
        (self.base_phase + vivid_offset).fraction()
    }
}

#[inline(always)]
fn note_beat_fraction(note_beat: f32) -> f32 {
    note_beat - note_beat.floored()
}

#[inline(always)]
fn wrap_vivid_phase(phase: f32) -> f32 {
    if phase < 1.0 {
        phase
    } else if phase < 2.0 {
        phase - 1.0
    } else {
        phase.rem_euclid(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_length_hold_animation_stays_on_frame_zero() {
        let mut parts = [NotePartAnimation::default(); NOTE_ANIM_PART_COUNT];
        for part in [NoteAnimPart::HoldHead, NoteAnimPart::RollHead] {
            parts[part as usize] = NotePartAnimation {
                length: 0.0,
                vivid: true,
                beat_based: part == NoteAnimPart::HoldHead,
            };
        }
        let prepared = PreparedNoteAnimations::new(parts);
        for (seconds, beat) in [
            (-1.234, -0.456),
            (0.0, 0.0),
            (1.967, 3.456),
            (100.5, 225.25),
        ] {
            let phases = prepared.sample(seconds, beat);
            for part in [NoteAnimPart::HoldHead, NoteAnimPart::RollHead] {
                assert_eq!(prepared.part(part).length, 0.0);
                let phase = phases[part as usize];
                assert_eq!(phase.phase_for_note(0.125), 0.0);
                assert_eq!(phase.preview_phase(0.875), 0.0);
                assert_eq!(
                    prepared
                        .sample_part(part, seconds, beat)
                        .phase_for_note(0.25),
                    0.0
                );
            }
        }
    }

    #[test]
    fn parts_share_clocks_without_sharing_vivid_settings() {
        let parts = NoteAnimPart::ALL.map(|part| NotePartAnimation {
            length: if part == NoteAnimPart::Mine { 0.5 } else { 2.0 },
            vivid: matches!(part, NoteAnimPart::HoldBody | NoteAnimPart::Mine),
            beat_based: part != NoteAnimPart::Lift,
        });
        let prepared = PreparedNoteAnimations::new(parts);
        assert_eq!(prepared.clock_count, 3);

        let phases = prepared.sample(5.5, 3.25);
        assert_eq!(
            phases[NoteAnimPart::Tap as usize].phase_for_note(0.25),
            0.625
        );
        assert_eq!(
            phases[NoteAnimPart::Lift as usize].phase_for_note(0.25),
            0.75
        );
        let vivid = phases[NoteAnimPart::HoldBody as usize];
        assert_eq!(vivid.phase_for_note(0.25), 0.625);
        assert_eq!(vivid.phase_for_note(0.75), 0.125);
        let mine = phases[NoteAnimPart::Mine as usize];
        assert_eq!(mine.phase_for_note(0.75), 0.5);
        assert!(mine.phase_for_note(f32::NAN).is_nan());

        // Direct sampling is used for a separate mine provider.
        let mine = prepared.sample_part(NoteAnimPart::Mine, 5.5, 3.25);
        assert_eq!(mine.phase_for_note(-0.25), 0.5);
    }

    #[test]
    fn distinct_clocks_sample_in_part_order() {
        let prepared =
            PreparedNoteAnimations::new(NoteAnimPart::ALL.map(|part| NotePartAnimation {
                length: 1.0 + part as usize as f32,
                vivid: true,
                beat_based: part as usize % 2 == 0,
            }));
        assert_eq!(prepared.clock_count, NOTE_ANIM_PART_COUNT);
        let phases = prepared.sample(5.5, 3.25);
        for part in NoteAnimPart::ALL {
            let direct = prepared.sample_part(part, 5.5, 3.25);
            assert_eq!(
                phases[part as usize].phase_for_note(0.75),
                direct.phase_for_note(0.75),
            );
        }
    }

    #[test]
    fn floor_fraction_matches_euclidean_note_fraction() {
        for note_beat in [
            -4096.9375,
            -1024.5,
            -4.0,
            -0.75,
            -0.0,
            0.0,
            0.125,
            12.75,
            1_024.937_5,
            f32::MAX,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::NAN,
        ] {
            let expected = note_beat.rem_euclid(1.0);
            let actual = note_beat_fraction(note_beat);
            if expected.is_nan() {
                assert!(actual.is_nan(), "note_beat={note_beat}");
            } else {
                assert_eq!(actual, expected, "note_beat={note_beat}");
            }
        }
    }

    #[test]
    fn bounded_vivid_phase_wrap_matches_euclidean_wrap() {
        for phase in [
            -0.0_f32,
            0.0,
            0.125,
            0.999_999,
            1.0,
            1.125,
            1.999_999,
            2.0,
            2.75,
            f32::INFINITY,
            f32::NAN,
        ] {
            let expected = phase.rem_euclid(1.0);
            let actual = wrap_vivid_phase(phase);
            if expected.is_nan() {
                assert!(actual.is_nan(), "phase={phase}");
            } else {
                assert_eq!(actual.to_bits(), expected.to_bits(), "phase={phase}");
            }
        }
    }
}
