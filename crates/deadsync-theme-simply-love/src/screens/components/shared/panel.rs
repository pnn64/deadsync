//! Menu panels that are composed again only when what they show changes.

use crate::i18n;
use deadlib_assets::AssetView;
use deadlib_present::actors::{Actor, RetainedActorFrame};
use deadlib_present::space::{screen_height, screen_width};
use std::sync::Arc;

/// What every panel depends on besides its own content.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PanelScreen {
    size: [f32; 2],
    language: u64,
    textures: u64,
}

impl PanelScreen {
    pub(crate) fn current(assets: &dyn AssetView) -> Self {
        Self {
            size: [screen_width(), screen_height()],
            language: i18n::revision(),
            textures: assets.texture_context().revision(),
        }
    }

    #[inline(always)]
    pub(crate) const fn textures_revision(self) -> u64 {
        self.textures
    }
}

/// Where `value` is stored, to tell whether it is still the same one.
#[inline(always)]
pub(crate) fn address<T: ?Sized>(value: &T) -> usize {
    std::ptr::from_ref(value).cast::<()>().addr()
}

/// The actors of a panel that change on every frame, and how each one does.
pub(crate) struct Moving<M> {
    /// Whether the panel is being kept. Actors built straight into a frame are
    /// built again for the next one, so nobody needs to know which ones move.
    keep: bool,
    children: Vec<u32>,
    motions: Vec<M>,
}

impl<M> Moving<M> {
    /// For actors that are not part of a panel.
    pub(crate) const fn ignored() -> Self {
        Self {
            keep: false,
            children: Vec::new(),
            motions: Vec::new(),
        }
    }

    /// Notes that the next actor added to `actors` moves by `motion`.
    #[inline]
    pub(crate) fn next(&mut self, actors: &[Actor], motion: M) {
        if self.keep {
            self.children.push(actors.len() as u32);
            self.motions.push(motion);
        }
    }

    fn restart(&mut self, keep: bool) {
        self.keep = keep;
        self.children.clear();
        self.motions.clear();
    }
}

/// Actors kept together with the inputs they were built from.
///
/// A changed input builds the actors straight into the frame. That costs what it
/// would cost without a panel, which matters to a wheel that scrolls on every
/// frame. When the same input comes back, the panel builds a copy of its own,
/// and the composer keeps the output of that. From then on a frame clones one
/// `Arc` and updates the moving actors.
///
/// The game thread owns each panel, and drops it with its screen. `H` holds on
/// to what the addresses in an input point at, so that nothing else can turn up
/// at the same address.
pub(crate) struct Panel<I, H = (), M = ()> {
    input: Option<I>,
    held: Option<H>,
    kept: bool,
    frame: Arc<RetainedActorFrame>,
    moving: Moving<M>,
}

impl<I, H, M> Default for Panel<I, H, M> {
    fn default() -> Self {
        Self {
            input: None,
            held: None,
            kept: false,
            frame: RetainedActorFrame::live(),
            moving: Moving::ignored(),
        }
    }
}

impl<I: Copy + PartialEq, H, M> Panel<I, H, M> {
    /// Appends the panel. Apart from the actors that move, `build` may depend
    /// only on `input` and on data that is fixed for the screen. `update` moves
    /// an actor to where `build` would put it on this frame.
    pub(crate) fn push(
        &mut self,
        actors: &mut Vec<Actor>,
        input: I,
        hold: impl FnOnce() -> H,
        build: impl Fn(&mut Vec<Actor>, &mut Moving<M>),
        update: impl Fn(&M, &mut Actor),
    ) {
        if self.input != Some(input) {
            self.input = Some(input);
            self.held = Some(hold());
            self.kept = false;
            self.moving.restart(false);
            build(actors, &mut self.moving);
            return;
        }
        let Self {
            kept,
            frame,
            moving,
            ..
        } = self;
        if *kept {
            RetainedActorFrame::update_moving(frame, |position, actor| {
                update(&moving.motions[position], actor);
            });
        } else {
            *kept = true;
            moving.restart(true);
            RetainedActorFrame::refill_moving(frame, |children, indices| {
                children.clear();
                build(children, moving);
                indices.clone_from(&moving.children);
            });
        }
        #[cfg(test)]
        self.check(&build);
        if !self.frame.children().is_empty() {
            actors.push(RetainedActorFrame::actor(&self.frame));
        }
    }

    /// Appends the panel, shifting its retained frame by `offset` without
    /// rebuilding the children while `input` stays the same.
    ///
    /// When `offset` is zero on a fresh input, this behaves identically to
    /// [`Self::push`] and emits flat actors directly into `actors`. When
    /// `offset` is non-zero, the panel populates its retained frame immediately
    /// so every easing frame sharing `input` reuses the same children at a new
    /// frame offset.
    pub(crate) fn push_offset(
        &mut self,
        actors: &mut Vec<Actor>,
        input: I,
        offset: [f32; 2],
        hold: impl FnOnce() -> H,
        build: impl Fn(&mut Vec<Actor>, &mut Moving<M>),
        update: impl Fn(&M, &mut Actor),
    ) {
        let has_offset = offset[0] != 0.0 || offset[1] != 0.0;
        if self.input != Some(input) {
            self.input = Some(input);
            self.held = Some(hold());
            if !has_offset {
                self.kept = false;
                self.moving.restart(false);
                build(actors, &mut self.moving);
                return;
            }
            self.kept = true;
            self.moving.restart(true);
            let Self { frame, moving, .. } = self;
            RetainedActorFrame::refill_moving(frame, |children, indices| {
                children.clear();
                build(children, moving);
                indices.clone_from(&moving.children);
            });
        } else {
            let Self {
                kept,
                frame,
                moving,
                ..
            } = self;
            if *kept {
                RetainedActorFrame::update_moving(frame, |position, actor| {
                    update(&moving.motions[position], actor);
                });
            } else {
                *kept = true;
                moving.restart(true);
                RetainedActorFrame::refill_moving(frame, |children, indices| {
                    children.clear();
                    build(children, moving);
                    indices.clone_from(&moving.children);
                });
            }
            #[cfg(test)]
            self.check(&build);
        }
        if !self.frame.children().is_empty() {
            let mut actor = RetainedActorFrame::actor(&self.frame);
            if has_offset
                && let Actor::RetainedFrame {
                    offset: frame_offset,
                    ..
                } = &mut actor
            {
                *frame_offset = offset;
            }
            actors.push(actor);
        }
    }

    /// Compares the kept actors with new ones.
    #[cfg(test)]
    fn check(&self, build: &impl Fn(&mut Vec<Actor>, &mut Moving<M>)) {
        let mut fresh = Vec::new();
        build(&mut fresh, &mut Moving::ignored());
        assert_eq!(fresh.len(), self.frame.children().len());
        for (fresh, kept) in fresh.iter().zip(self.frame.children()) {
            assert_eq!(format!("{fresh:?}"), format!("{kept:?}"), "a stale panel");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Moving, Panel};
    use crate::act;
    use deadlib_present::actors::Actor;
    use std::cell::Cell;

    fn quad(x: f32) -> Actor {
        act!(quad: xy(x, 0.0): zoomto(1.0, 1.0))
    }

    fn set_x(actor: &mut Actor, x: f32) {
        let Actor::Sprite { offset, .. } = actor else {
            panic!("the panel holds quads, got {actor:?}");
        };
        offset[0] = x;
    }

    #[test]
    fn a_panel_is_kept_once_its_input_comes_back() {
        let mut panel = Panel::<u32>::default();
        let builds = Cell::new(0);
        // The input of each frame, and whether that frame draws the kept panel.
        for (input, kept) in [
            (2, false),
            (2, true),
            (2, true),
            (1, false),
            (3, false),
            (3, true),
            (2, false),
        ] {
            let mut actors = vec![quad(9.0)];
            panel.push(
                &mut actors,
                input,
                || (),
                |out, _| {
                    builds.set(builds.get() + 1);
                    out.extend((0..input).map(|x| quad(x as f32)));
                },
                |(), _| {},
            );
            if kept {
                let [_, Actor::RetainedFrame { frame, .. }] = actors.as_slice() else {
                    panic!("a kept panel is one retained frame, got {actors:?}");
                };
                assert_eq!(frame.children().len(), input as usize);
            } else {
                assert_eq!(actors.len(), 1 + input as usize);
                assert!(matches!(actors.last(), Some(Actor::Sprite { .. })));
            }
        }
        // Four inputs, two copies, and the test's own check of three kept frames.
        assert_eq!(builds.get(), 4 + 2 + 3);
    }

    #[test]
    fn moving_actors_follow_the_frame() {
        let mut panel = Panel::<u8, (), f32>::default();
        for (frame, clock) in [0.0_f32, 1.0, 5.0, 2.0].into_iter().enumerate() {
            let mut actors = vec![quad(9.0)];
            panel.push(
                &mut actors,
                7,
                || (),
                |out, moving| {
                    out.push(quad(100.0));
                    for speed in [1.0, 3.0] {
                        moving.next(out, speed);
                        out.push(quad(speed * clock));
                        out.push(quad(200.0));
                    }
                },
                |speed, actor| set_x(actor, speed * clock),
            );
            if frame == 0 {
                continue;
            }
            let [_, Actor::RetainedFrame { frame, .. }] = actors.as_slice() else {
                panic!("a kept panel is one retained frame, got {actors:?}");
            };
            assert_eq!(frame.moving(), [1, 3]);
            let x = |index: usize| {
                let Actor::Sprite { offset, .. } = &frame.children()[index] else {
                    panic!("the panel holds quads");
                };
                offset[0]
            };
            assert_eq!([x(1), x(3)], [clock, 3.0 * clock]);
        }
    }

    #[test]
    fn an_empty_panel_adds_no_actor() {
        let mut panel = Panel::<u8>::default();
        for _ in 0..3 {
            let mut actors = Vec::new();
            panel.push(&mut actors, 0, || (), |_, _| {}, |(), _| {});
            assert!(actors.is_empty());
        }
    }

    #[test]
    fn actors_outside_a_panel_ignore_motions() {
        let mut moving = Moving::ignored();
        moving.next(&[], 1.0);
        assert!(moving.children.is_empty() && moving.motions.is_empty());
    }

    #[test]
    fn offset_panel_reuses_children_across_easing_frames() {
        let mut panel = Panel::<u32, (), f32>::default();
        let builds = Cell::new(0);
        for (dy, clock) in [(12.0_f32, 1.0_f32), (8.0, 2.0), (4.0, 3.0), (0.0, 4.0)] {
            let mut actors = Vec::new();
            panel.push_offset(
                &mut actors,
                42,
                [0.0, dy],
                || (),
                |out, moving| {
                    builds.set(builds.get() + 1);
                    moving.next(out, 2.0);
                    out.push(quad(2.0 * clock));
                },
                |speed, actor| set_x(actor, speed * clock),
            );
            let [Actor::RetainedFrame { offset, frame, .. }] = actors.as_slice() else {
                panic!("offset panel should emit a RetainedFrame, got {actors:?}");
            };
            assert_eq!(*offset, [0.0, dy]);
            let Actor::Sprite {
                offset: child_offset,
                ..
            } = &frame.children()[0]
            else {
                panic!("expected quad child");
            };
            assert_eq!(child_offset[0], 2.0 * clock);
        }
        // 1 initial build at dy=12.0 + 3 test-only `check` builds on kept frames.
        assert_eq!(builds.get(), 1 + 3);
    }
}
