//! HUD parts that are rebuilt only when what they show changes.

use deadlib_math::Mat4 as Matrix4;
use deadlib_present::actors::{Actor, RetainedActorFrame};
use std::sync::Arc;

/// Actors kept together with the inputs they were built from.
///
/// The game thread owns each fragment for one song. While its input stays the
/// same, a frame clones one `Arc` and the composer copies the output it kept.
/// A changed input rebuilds these actors in place, reusing their storage.
pub(crate) struct Fragment<I> {
    input: Option<I>,
    frame: Arc<RetainedActorFrame>,
}

impl<I> Default for Fragment<I> {
    fn default() -> Self {
        Self {
            input: None,
            frame: RetainedActorFrame::live(),
        }
    }
}

impl<I: Copy + PartialEq> Fragment<I> {
    /// Appends the fragment. `build` may read only `input` and data that is
    /// fixed for the song, because nothing else causes a rebuild.
    #[inline]
    pub(crate) fn push(
        &mut self,
        actors: &mut Vec<Actor>,
        input: I,
        build: impl FnOnce(&mut Vec<Actor>, &I),
    ) {
        if self.input != Some(input) {
            self.rebuild(input, build);
        }
        if !self.frame.children().is_empty() {
            actors.push(RetainedActorFrame::actor(&self.frame));
        }
    }

    #[inline(never)]
    fn rebuild(&mut self, input: I, build: impl FnOnce(&mut Vec<Actor>, &I)) {
        self.input = Some(input);
        RetainedActorFrame::refill(&mut self.frame, |children| {
            children.clear();
            build(children, &input);
        });
    }
}

/// Actors drawn through a camera of their own. They are built every frame, into
/// the storage the previous frame used.
pub(crate) struct CameraScope(Arc<RetainedActorFrame>);

impl Default for CameraScope {
    fn default() -> Self {
        Self(RetainedActorFrame::live())
    }
}

impl CameraScope {
    #[inline]
    pub(crate) fn push(
        &mut self,
        actors: &mut Vec<Actor>,
        view_proj: Matrix4,
        build: impl FnOnce(&mut Vec<Actor>),
    ) {
        RetainedActorFrame::refill(&mut self.0, |slot| {
            if slot.is_empty() {
                slot.push(Actor::Camera {
                    view_proj,
                    children: Vec::new(),
                });
            }
            if let [
                Actor::Camera {
                    view_proj: camera,
                    children,
                },
            ] = slot.as_mut_slice()
            {
                *camera = view_proj;
                children.clear();
                build(children);
            }
        });
        actors.push(RetainedActorFrame::actor(&self.0));
    }
}

/// A value derived from its input, kept until that input changes.
pub(crate) struct Derived<I, V>(Option<(I, V)>);

impl<I, V> Default for Derived<I, V> {
    fn default() -> Self {
        Self(None)
    }
}

impl<I: Copy + PartialEq, V: Copy> Derived<I, V> {
    #[inline]
    pub(crate) fn get(&mut self, input: I, derive: impl FnOnce(I) -> V) -> &V {
        if !matches!(&self.0, Some((kept, _)) if *kept == input) {
            self.0 = Some((input, derive(input)));
        }
        &self.0.as_ref().expect("the value was just derived").1
    }
}

#[cfg(test)]
mod tests {
    use super::{CameraScope, Derived, Fragment};
    use crate::act;
    use deadlib_math::{Mat4 as Matrix4, Vec3 as Vector3};
    use deadlib_present::actors::Actor;

    fn quad(x: f32) -> Actor {
        act!(quad: xy(x, 0.0): zoomto(1.0, 1.0))
    }

    #[test]
    fn a_fragment_is_built_once_per_input() {
        let mut fragment = Fragment::<u32>::default();
        let mut built = Vec::new();
        for input in [2, 2, 1, 1, 1, 2] {
            let mut actors = Vec::new();
            fragment.push(&mut actors, input, |children, &input| {
                built.push(input);
                children.extend((0..input).map(|x| quad(x as f32)));
            });
            let [Actor::RetainedFrame { frame, .. }] = actors.as_slice() else {
                panic!("a fragment is one retained frame, got {actors:?}");
            };
            assert_eq!(frame.children().len(), input as usize);
        }
        assert_eq!(built, [2, 1, 2]);
    }

    #[test]
    fn an_empty_fragment_adds_no_actor() {
        let mut fragment = Fragment::<bool>::default();
        let mut actors = Vec::new();
        for shown in [false, true, false] {
            actors.clear();
            fragment.push(&mut actors, shown, |children, &shown| {
                children.extend(shown.then(|| quad(1.0)));
            });
            assert_eq!(actors.len(), usize::from(shown));
        }
    }

    #[test]
    fn a_camera_scope_takes_new_children_and_view_every_frame() {
        let mut scope = CameraScope::default();
        for (scale, count) in [(1.0, 3), (2.0, 1), (0.5, 2)] {
            let view = Matrix4::from_scale(Vector3::splat(scale));
            let mut actors = Vec::new();
            scope.push(&mut actors, view, |children| {
                assert!(children.is_empty());
                children.extend((0..count).map(|x| quad(x as f32)));
            });
            let [Actor::RetainedFrame { frame, .. }] = actors.as_slice() else {
                panic!("a camera scope is one retained frame, got {actors:?}");
            };
            let [
                Actor::Camera {
                    view_proj,
                    children,
                },
            ] = frame.children()
            else {
                panic!("a camera scope holds one camera");
            };
            assert_eq!(*view_proj, view);
            assert_eq!(children.len(), count);
        }
    }

    #[test]
    fn a_derived_value_is_kept_until_its_input_changes() {
        let mut derived = Derived::default();
        let mut runs = 0;
        for (input, expected) in [(3_u32, 9), (3, 9), (4, 16), (3, 9)] {
            let value = *derived.get(input, |input| {
                runs += 1;
                input * input
            });
            assert_eq!(value, expected);
        }
        assert_eq!(runs, 3);
    }
}
