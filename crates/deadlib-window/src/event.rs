//! The event contract consumed by the application thread.

use std::time::Instant;

use deadlib_platform::input::KeyCode;

use crate::dpi::PhysicalSize;
use crate::event_loop::ActiveEventLoop;
use crate::window::WindowId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlFlow {
    Poll,
    Wait,
    WaitUntil(Instant),
}

/// Window keyboard text borrows the native event for the duration of dispatch.
/// Linux uses focused window events for keyboard controls; other platforms
/// can use the separate timestamped native input path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent<'a> {
    pub code: Option<KeyCode>,
    pub pressed: bool,
    pub repeat: bool,
    pub text: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowEvent<'a> {
    CloseRequested,
    Resized(PhysicalSize<u32>),
    Focused(bool),
    Occluded(bool),
    KeyboardInput { event: KeyEvent<'a> },
    RedrawRequested,
}

pub trait ApplicationHandler<T: 'static = ()> {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop) {}
    fn resumed(&mut self, event_loop: &ActiveEventLoop);
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: T) {}
    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent<'_>,
    );
    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {}
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {}
}
