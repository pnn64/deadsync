//! Adapter for the existing desktop backend. Keep the backend types private to
//! allow native implementations to replace them without changing consumers.

use crate::dpi::{PhysicalPosition, PhysicalSize, Size};
use crate::event::{ApplicationHandler, ControlFlow, KeyEvent, WindowEvent};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use std::fmt;

mod key_code;

macro_rules! backend_error {
    ($name:ident, $native:path) => {
        #[derive(Debug)]
        pub struct $name($native);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl std::error::Error for $name {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                self.0.source()
            }
        }
    };
}

backend_error!(EventLoopError, ::winit::error::EventLoopError);
backend_error!(OsError, ::winit::error::OsError);
backend_error!(NotSupportedError, ::winit::error::NotSupportedError);
backend_error!(BadIcon, ::winit::window::BadIcon);

#[inline(always)]
fn physical_size(size: ::winit::dpi::PhysicalSize<u32>) -> PhysicalSize<u32> {
    PhysicalSize::new(size.width, size.height)
}

#[inline(always)]
fn physical_position(position: ::winit::dpi::PhysicalPosition<i32>) -> PhysicalPosition<i32> {
    PhysicalPosition::new(position.x, position.y)
}

#[inline(always)]
fn native_size(size: Size) -> ::winit::dpi::Size {
    match size {
        Size::Physical(size) => ::winit::dpi::PhysicalSize::new(size.width, size.height).into(),
        Size::Logical(size) => ::winit::dpi::LogicalSize::new(size.width, size.height).into(),
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(::winit::window::WindowId);

#[repr(transparent)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorHandle(::winit::monitor::MonitorHandle);

impl MonitorHandle {
    #[cfg(windows)]
    #[inline]
    pub(crate) fn hmonitor(&self) -> isize {
        use ::winit::platform::windows::MonitorHandleExtWindows;
        self.0.hmonitor()
    }
    #[inline]
    pub fn name(&self) -> Option<String> {
        self.0.name()
    }
    #[inline]
    pub fn size(&self) -> PhysicalSize<u32> {
        physical_size(self.0.size())
    }
    #[inline]
    pub fn position(&self) -> PhysicalPosition<i32> {
        physical_position(self.0.position())
    }
    #[inline]
    pub fn refresh_rate_millihertz(&self) -> Option<u32> {
        self.0.refresh_rate_millihertz()
    }
    #[inline]
    pub fn video_modes(&self) -> impl Iterator<Item = VideoModeHandle> {
        self.0.video_modes().map(VideoModeHandle)
    }
}

#[repr(transparent)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoModeHandle(::winit::monitor::VideoModeHandle);

impl VideoModeHandle {
    #[inline]
    pub fn size(&self) -> PhysicalSize<u32> {
        physical_size(self.0.size())
    }
    #[inline]
    pub fn refresh_rate_millihertz(&self) -> u32 {
        self.0.refresh_rate_millihertz()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fullscreen {
    Exclusive(VideoModeHandle),
    Borderless(Option<MonitorHandle>),
}

impl Fullscreen {
    #[inline]
    fn into_native(self) -> ::winit::window::Fullscreen {
        match self {
            Self::Exclusive(mode) => ::winit::window::Fullscreen::Exclusive(mode.0),
            Self::Borderless(monitor) => {
                ::winit::window::Fullscreen::Borderless(monitor.map(|m| m.0))
            }
        }
    }

    #[inline]
    fn from_native(mode: ::winit::window::Fullscreen) -> Self {
        match mode {
            ::winit::window::Fullscreen::Exclusive(mode) => Self::Exclusive(VideoModeHandle(mode)),
            ::winit::window::Fullscreen::Borderless(monitor) => {
                Self::Borderless(monitor.map(MonitorHandle))
            }
        }
    }
}

#[repr(transparent)]
#[derive(Clone, Debug)]
pub struct Icon(::winit::window::Icon);

impl Icon {
    pub fn from_rgba(rgba: Vec<u8>, width: u32, height: u32) -> Result<Self, BadIcon> {
        ::winit::window::Icon::from_rgba(rgba, width, height)
            .map(Self)
            .map_err(BadIcon)
    }
}

#[repr(transparent)]
#[derive(Clone, Debug)]
pub struct WindowAttributes(::winit::window::WindowAttributes);

impl WindowAttributes {
    #[inline]
    pub fn with_title(self, title: impl Into<String>) -> Self {
        Self(self.0.with_title(title))
    }
    #[inline]
    pub fn with_inner_size(self, size: impl Into<Size>) -> Self {
        Self(self.0.with_inner_size(native_size(size.into())))
    }
    #[inline]
    pub fn with_position(self, position: PhysicalPosition<i32>) -> Self {
        Self(
            self.0
                .with_position(::winit::dpi::PhysicalPosition::new(position.x, position.y)),
        )
    }
    #[inline]
    pub fn with_resizable(self, resizable: bool) -> Self {
        Self(self.0.with_resizable(resizable))
    }
    #[inline]
    pub fn with_transparent(self, transparent: bool) -> Self {
        Self(self.0.with_transparent(transparent))
    }
    #[inline]
    pub fn with_visible(self, visible: bool) -> Self {
        Self(self.0.with_visible(visible))
    }
    #[inline]
    pub fn with_fullscreen(self, fullscreen: Option<Fullscreen>) -> Self {
        Self(
            self.0
                .with_fullscreen(fullscreen.map(Fullscreen::into_native)),
        )
    }
    #[inline]
    pub fn with_window_icon(self, icon: Option<Icon>) -> Self {
        Self(self.0.with_window_icon(icon.map(|icon| icon.0)))
    }
    #[cfg(target_os = "macos")]
    #[inline]
    pub fn with_disallow_hidpi(self, disallow: bool) -> Self {
        use ::winit::platform::macos::WindowAttributesExtMacOS;
        Self(self.0.with_disallow_hidpi(disallow))
    }
}

/// The window owns its native handle for as long as a renderer retains it.
/// Its current backend has the same layout and allocation behavior as the
/// previous window object.
#[repr(transparent)]
#[derive(Debug)]
pub struct Window(::winit::window::Window);

impl Window {
    #[inline]
    pub fn default_attributes() -> WindowAttributes {
        WindowAttributes(::winit::window::Window::default_attributes())
    }
    #[inline]
    pub fn id(&self) -> WindowId {
        WindowId(self.0.id())
    }
    #[inline]
    pub fn inner_size(&self) -> PhysicalSize<u32> {
        physical_size(self.0.inner_size())
    }
    #[inline]
    pub fn outer_position(&self) -> Result<PhysicalPosition<i32>, NotSupportedError> {
        self.0
            .outer_position()
            .map(physical_position)
            .map_err(NotSupportedError)
    }
    #[inline]
    pub fn request_inner_size(&self, size: impl Into<Size>) -> Option<PhysicalSize<u32>> {
        self.0
            .request_inner_size(native_size(size.into()))
            .map(physical_size)
    }
    #[inline]
    pub fn set_outer_position(&self, position: PhysicalPosition<i32>) {
        self.0
            .set_outer_position(::winit::dpi::PhysicalPosition::new(position.x, position.y));
    }
    #[inline]
    pub fn scale_factor(&self) -> f64 {
        self.0.scale_factor()
    }
    #[inline]
    pub fn current_monitor(&self) -> Option<MonitorHandle> {
        self.0.current_monitor().map(MonitorHandle)
    }
    #[inline]
    pub fn request_redraw(&self) {
        self.0.request_redraw();
    }
    #[inline]
    pub fn has_focus(&self) -> bool {
        self.0.has_focus()
    }
    #[inline]
    pub fn is_minimized(&self) -> Option<bool> {
        self.0.is_minimized()
    }
    #[inline]
    pub fn set_minimized(&self, minimized: bool) {
        self.0.set_minimized(minimized);
    }
    #[inline]
    pub fn fullscreen(&self) -> Option<Fullscreen> {
        self.0.fullscreen().map(Fullscreen::from_native)
    }
    #[inline]
    pub fn set_fullscreen(&self, fullscreen: Option<Fullscreen>) {
        self.0
            .set_fullscreen(fullscreen.map(Fullscreen::into_native));
    }
    #[inline]
    pub fn set_visible(&self, visible: bool) {
        self.0.set_visible(visible);
    }
    #[inline]
    pub fn set_transparent(&self, transparent: bool) {
        self.0.set_transparent(transparent);
    }
    #[inline]
    pub fn set_cursor_visible(&self, visible: bool) {
        self.0.set_cursor_visible(visible);
    }
}

impl HasWindowHandle for Window {
    #[inline]
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for Window {
    #[inline]
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

#[repr(transparent)]
pub struct EventLoop<T: 'static = ()>(::winit::event_loop::EventLoop<T>);

#[repr(transparent)]
pub struct EventLoopBuilder<T: 'static>(::winit::event_loop::EventLoopBuilder<T>);

impl<T: 'static> EventLoopBuilder<T> {
    #[cfg(windows)]
    pub fn with_any_thread(&mut self, any_thread: bool) -> &mut Self {
        use ::winit::platform::windows::EventLoopBuilderExtWindows;
        self.0.with_any_thread(any_thread);
        self
    }

    #[cfg(target_os = "linux")]
    pub fn with_any_thread(&mut self, any_thread: bool) -> &mut Self {
        // Explicit auxiliary/test event loops may opt out of main-thread
        // construction. Both backend extensions set the same Linux flag;
        // this does not force either X11 or Wayland.
        ::winit::platform::x11::EventLoopBuilderExtX11::with_any_thread(&mut self.0, any_thread);
        self
    }

    pub fn build(&mut self) -> Result<EventLoop<T>, EventLoopError> {
        self.0.build().map(EventLoop).map_err(EventLoopError)
    }
}

impl EventLoop<()> {
    pub fn builder() -> EventLoopBuilder<()> {
        EventLoopBuilder(::winit::event_loop::EventLoop::builder())
    }
}

impl<T: 'static> EventLoop<T> {
    pub fn with_user_event() -> EventLoopBuilder<T> {
        EventLoopBuilder(::winit::event_loop::EventLoop::with_user_event())
    }

    pub fn create_proxy(&self) -> EventLoopProxy<T> {
        EventLoopProxy(self.0.create_proxy())
    }

    /// Create an auxiliary window before dispatch starts, for rendering tests.
    #[allow(deprecated)]
    pub fn create_window(&self, attributes: WindowAttributes) -> Result<Window, OsError> {
        self.0
            .create_window(attributes.0)
            .map(Window)
            .map_err(OsError)
    }

    pub fn run_app(self, app: &mut impl ApplicationHandler<T>) -> Result<(), EventLoopError> {
        self.0.run_app(&mut Handler(app)).map_err(EventLoopError)
    }
}

#[repr(transparent)]
pub struct EventLoopProxy<T: 'static>(::winit::event_loop::EventLoopProxy<T>);

impl<T: 'static> Clone for EventLoopProxy<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[derive(Debug)]
pub struct EventLoopClosed<T>(pub T);

impl<T> fmt::Display for EventLoopClosed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tried to wake up a closed `EventLoop`")
    }
}

impl<T: fmt::Debug> std::error::Error for EventLoopClosed<T> {}

impl<T: 'static> EventLoopProxy<T> {
    #[inline]
    pub fn send_event(&self, event: T) -> Result<(), EventLoopClosed<T>> {
        self.0
            .send_event(event)
            .map_err(|error| EventLoopClosed(error.0))
    }
}

/// A borrowed application-thread event-loop context.
#[repr(transparent)]
pub struct ActiveEventLoop<'a>(&'a ::winit::event_loop::ActiveEventLoop);

impl ActiveEventLoop<'_> {
    pub fn create_window(&self, attributes: WindowAttributes) -> Result<Window, OsError> {
        self.0
            .create_window(attributes.0)
            .map(Window)
            .map_err(OsError)
    }
    #[inline]
    pub fn available_monitors(&self) -> impl Iterator<Item = MonitorHandle> {
        self.0.available_monitors().map(MonitorHandle)
    }
    #[inline]
    pub fn primary_monitor(&self) -> Option<MonitorHandle> {
        self.0.primary_monitor().map(MonitorHandle)
    }
    #[inline]
    pub fn exit(&self) {
        self.0.exit();
    }
    #[inline]
    pub fn set_control_flow(&self, control: ControlFlow) {
        use ::winit::event_loop::ControlFlow as Native;
        self.0.set_control_flow(match control {
            ControlFlow::Poll => Native::Poll,
            ControlFlow::Wait => Native::Wait,
            ControlFlow::WaitUntil(deadline) => Native::WaitUntil(deadline),
        });
    }
}

struct Handler<'a, A>(&'a mut A);

#[inline(always)]
fn application_event(event: &::winit::event::WindowEvent) -> Option<WindowEvent<'_>> {
    use ::winit::event::{ElementState, WindowEvent as Native};
    use ::winit::keyboard::PhysicalKey;
    Some(match event {
        Native::CloseRequested => WindowEvent::CloseRequested,
        Native::Resized(size) => WindowEvent::Resized(physical_size(*size)),
        Native::Focused(focused) => WindowEvent::Focused(*focused),
        Native::Occluded(occluded) => WindowEvent::Occluded(*occluded),
        // Linux uses window events for keyboard controls. Focus changes
        // already clear held inputs, so discard synthetic focus-crossing
        // presses and releases instead of treating them as player input.
        #[cfg(target_os = "linux")]
        Native::KeyboardInput {
            is_synthetic: true, ..
        } => return None,
        Native::KeyboardInput { event, .. } => WindowEvent::KeyboardInput {
            event: KeyEvent {
                code: match event.physical_key {
                    PhysicalKey::Code(code) => key_code::key_code_from_winit(code),
                    PhysicalKey::Unidentified(_) => None,
                },
                pressed: event.state == ElementState::Pressed,
                repeat: event.repeat,
                text: event.text.as_deref(),
            },
        },
        Native::RedrawRequested => WindowEvent::RedrawRequested,
        // No application callback or window reference-count update is needed
        // for events the shell did not consume before the migration.
        _ => return None,
    })
}

impl<T: 'static, A: ApplicationHandler<T>> ::winit::application::ApplicationHandler<T>
    for Handler<'_, A>
{
    #[inline]
    fn new_events(
        &mut self,
        loop_: &::winit::event_loop::ActiveEventLoop,
        _: ::winit::event::StartCause,
    ) {
        self.0.new_events(&ActiveEventLoop(loop_));
    }
    #[inline]
    fn resumed(&mut self, loop_: &::winit::event_loop::ActiveEventLoop) {
        self.0.resumed(&ActiveEventLoop(loop_));
    }
    #[inline]
    fn user_event(&mut self, loop_: &::winit::event_loop::ActiveEventLoop, event: T) {
        self.0.user_event(&ActiveEventLoop(loop_), event);
    }
    #[inline]
    fn window_event(
        &mut self,
        loop_: &::winit::event_loop::ActiveEventLoop,
        id: ::winit::window::WindowId,
        event: ::winit::event::WindowEvent,
    ) {
        if let Some(event) = application_event(&event) {
            self.0
                .window_event(&ActiveEventLoop(loop_), WindowId(id), event);
        }
    }
    #[inline]
    fn about_to_wait(&mut self, loop_: &::winit::event_loop::ActiveEventLoop) {
        self.0.about_to_wait(&ActiveEventLoop(loop_));
    }
    #[inline]
    fn exiting(&mut self, loop_: &::winit::event_loop::ActiveEventLoop) {
        self.0.exiting(&ActiveEventLoop(loop_));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_and_proxy_preserve_backend_layout() {
        use std::mem::{align_of, size_of};
        assert_eq!(size_of::<Window>(), size_of::<::winit::window::Window>());
        assert_eq!(align_of::<Window>(), align_of::<::winit::window::Window>());
        assert_eq!(
            size_of::<EventLoopProxy<u32>>(),
            size_of::<::winit::event_loop::EventLoopProxy<u32>>()
        );
        assert_eq!(
            size_of::<WindowId>(),
            size_of::<::winit::window::WindowId>()
        );
    }

    #[test]
    fn application_event_filter_preserves_consumed_events() {
        use ::winit::event::WindowEvent as Native;
        let size = ::winit::dpi::PhysicalSize::new(853, 479);
        for (native, expected) in [
            (Native::CloseRequested, WindowEvent::CloseRequested),
            (
                Native::Resized(size),
                WindowEvent::Resized(PhysicalSize::new(853, 479)),
            ),
            (Native::Focused(true), WindowEvent::Focused(true)),
            (Native::Focused(false), WindowEvent::Focused(false)),
            (Native::Occluded(true), WindowEvent::Occluded(true)),
            (Native::Occluded(false), WindowEvent::Occluded(false)),
            (Native::RedrawRequested, WindowEvent::RedrawRequested),
        ] {
            assert_eq!(application_event(&native), Some(expected));
        }
        assert_eq!(application_event(&Native::Destroyed), None);
        assert_eq!(
            application_event(&Native::Moved(::winit::dpi::PhysicalPosition::new(-10, 20))),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn hidden_window_and_ordered_worker_events() {
        struct App {
            window: Option<Window>,
            proxy: EventLoopProxy<u32>,
            received: Vec<u32>,
        }

        impl ApplicationHandler<u32> for App {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                if self.window.is_some() {
                    return;
                }
                let window = event_loop
                    .create_window(
                        Window::default_attributes()
                            .with_visible(false)
                            .with_inner_size(PhysicalSize::new(128, 96)),
                    )
                    .unwrap();
                assert_eq!(window.inner_size(), PhysicalSize::new(128, 96));
                assert!(matches!(
                    window.window_handle().unwrap().as_raw(),
                    raw_window_handle::RawWindowHandle::Win32(_)
                ));
                assert!(window.display_handle().is_ok());
                self.window = Some(window);
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    proxy.send_event(1).unwrap();
                    proxy.send_event(2).unwrap();
                });
            }

            fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent<'_>) {}

            fn user_event(&mut self, event_loop: &ActiveEventLoop, event: u32) {
                self.received.push(event);
                if self.received.len() == 2 {
                    event_loop.exit();
                }
            }
        }

        let event_loop = EventLoop::<u32>::with_user_event()
            .with_any_thread(true)
            .build()
            .unwrap();
        let mut app = App {
            window: None,
            proxy: event_loop.create_proxy(),
            received: Vec::new(),
        };
        event_loop.run_app(&mut app).unwrap();
        assert_eq!(app.received, [1, 2]);
        assert_eq!(app.proxy.send_event(3).unwrap_err().0, 3);
    }
}
