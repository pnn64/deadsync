//! Shown times from Wayland's presentation-time protocol.
//!
//! The compositor reports when each frame committed to a surface reached the
//! screen, stamped in a clock it names; the reports count only when that is
//! the host clock. The window is winit's, so the reports share its display
//! connection on an event queue of their own. Whoever reads the connection
//! next, winit or the graphics driver, queues their events there, and
//! `deliver` handles the queued ones without blocking.

use super::{PresentClock, VblankGrid};
use crate::host_time::{CLOCK_ID, timespec_nanos};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use smithay_client_toolkit::reexports::client::globals::{GlobalListContents, registry_queue_init};
use smithay_client_toolkit::reexports::client::protocol::wl_registry::{self, WlRegistry};
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use smithay_client_toolkit::reexports::protocols::wp::presentation_time::client::{
    wp_presentation::{self, WpPresentation},
    wp_presentation_feedback::{self, Kind, WpPresentationFeedback},
};
use std::sync::Arc;
use wayland_backend::client::{Backend, ObjectId};
use winit::window::Window;

pub(super) struct Reports {
    queue: EventQueue<Feedback>,
    feedback: Feedback,
    presentation: WpPresentation,
    surface: WlSurface,
    /// Keeps the surface and winit's display connection open; dropped last.
    _window: Arc<Window>,
}

/// What the compositor has reported since the last delivery.
#[derive(Default)]
struct Feedback {
    clock_id: Option<u32>,
    /// Update and shown host times of each frame shown.
    shown: Vec<(u64, u64)>,
    /// The vblank and refresh period of the latest frame shown at a vblank.
    grid: Option<VblankGrid>,
}

impl Reports {
    pub(super) fn new(window: &Arc<Window>) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: winit's display stays connected while any of its windows
        // lives, and the reports hold the window.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        // SAFETY: the window handle holds the window's live `wl_surface`.
        let surface =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), handle.surface.as_ptr().cast()) };
        let surface = WlSurface::from_id(&conn, surface.ok()?).ok()?;

        let (globals, mut queue) = registry_queue_init::<Feedback>(&conn).ok()?;
        let presentation: WpPresentation = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
        // The compositor names its clock as soon as the global is bound.
        let mut feedback = Feedback::default();
        if queue.roundtrip(&mut feedback).is_err()
            || feedback.clock_id != u32::try_from(CLOCK_ID).ok()
        {
            presentation.destroy();
            return None;
        }
        Some(Self {
            queue,
            feedback,
            presentation,
            surface,
            _window: Arc::clone(window),
        })
    }

    pub(super) fn request(&mut self, update_ns: u64) {
        self.presentation
            .feedback(&self.surface, &self.queue.handle(), update_ns);
    }

    pub(super) fn deliver(&mut self, clock: &mut PresentClock) {
        if self.queue.dispatch_pending(&mut self.feedback).is_err() {
            return;
        }
        for (update_ns, shown_ns) in self.feedback.shown.drain(..) {
            clock.observe_shown(update_ns, shown_ns);
        }
    }

    pub(super) const fn vblank_grid(&self) -> Option<VblankGrid> {
        self.feedback.grid
    }
}

impl Drop for Reports {
    fn drop(&mut self) {
        self.presentation.destroy();
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Feedback {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpPresentation, ()> for Feedback {
    fn event(
        feedback: &mut Self,
        _: &WpPresentation,
        event: wp_presentation::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            feedback.clock_id = Some(clk_id);
        }
    }
}

/// Each frame's feedback object carries the frame's update time.
impl Dispatch<WpPresentationFeedback, u64> for Feedback {
    fn event(
        feedback: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        update_ns: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // A discarded frame was replaced before it could be shown.
        let wp_presentation_feedback::Event::Presented {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
            refresh,
            flags,
            ..
        } = event
        else {
            return;
        };
        let seconds = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
        let Some(shown_ns) = i64::try_from(seconds)
            .ok()
            .and_then(|seconds| timespec_nanos(seconds, tv_nsec))
        else {
            return;
        };
        feedback.shown.push((*update_ns, shown_ns));
        // A zero refresh means the rate varies.
        let vsync = matches!(flags, WEnum::Value(flags) if flags.contains(Kind::Vsync));
        if vsync && refresh > 0 {
            feedback.grid = Some(VblankGrid {
                vblank_ns: shown_ns,
                period_ns: u64::from(refresh),
            });
        }
    }
}
