//! Native desktop backends. Dispatch and mutation stay on the owner thread.
//! A renderer can retain the window and display after the event loop returns.
use crate::dpi::{PhysicalPosition, PhysicalSize, Size};
use crate::event::{ApplicationHandler, ControlFlow, KeyEvent, WindowEvent};
use deadlib_platform::input::KeyCode;
use std::{
    cell::{Cell, RefCell},
    collections::{LinkedList, VecDeque},
    ffi::{CStr, CString, c_char, c_void},
    fmt,
    io::Read,
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::*},
    },
    thread::{self, ThreadId},
    time::Instant,
};
mod native;
use native::*;
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use native::x11_output_name_for_index;
mod refresh;
pub use refresh::*;
#[cfg(test)]
mod tests;
mod window;
pub use window::*;

macro_rules! error {
    ($($name:ident),*)=>{$(
        #[derive(Debug)]
        pub struct $name(String);
        impl fmt::Display for $name {fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str(&self.0)}}
        impl std::error::Error for $name {}
    )*}
}
error!(EventLoopError, OsError, BadIcon);
#[derive(Debug)]
pub struct NotSupportedError;
impl fmt::Display for NotSupportedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad("the requested operation is not supported by Winit")
    }
}
impl std::error::Error for NotSupportedError {}

#[derive(Debug)]
pub struct EventLoopClosed<T>(pub T);
impl<T> fmt::Display for EventLoopClosed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tried to wake up a closed \x60EventLoop\x60")
    }
}
impl<T: fmt::Debug> std::error::Error for EventLoopClosed<T> {}

struct Wake {
    owner: ThreadId,
    waiting: AtomicBool,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    writer: UnixStream,
}
impl Wake {
    #[inline]
    fn signal(&self) {
        // Publish work before checking the wait flag. The owner arms it
        // before its final queue check, closing the check-to-sleep race.
        if self.waiting.load(SeqCst) && self.waiting.swap(false, SeqCst) {
            #[cfg(target_os = "macos")]
            unsafe {
                native::dw_wake();
            }
            #[cfg(not(target_os = "macos"))]
            {
                use std::io::Write;
                // A full socket already contains a wakeup.
                while let Err(e) = (&self.writer).write(&[1]) {
                    if e.kind() != std::io::ErrorKind::Interrupted {
                        break;
                    }
                }
            }
        }
    }
}

struct Queue<T> {
    has_items: AtomicBool,
    values: Mutex<Option<LinkedList<Vec<T>>>>,
    wake: Arc<Wake>,
}
pub struct EventLoopProxy<T: 'static>(Arc<Queue<T>>);
impl<T> Clone for EventLoopProxy<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<T> EventLoopProxy<T> {
    pub fn send_event(&self, event: T) -> Result<(), EventLoopClosed<T>> {
        let mut guard = self.0.values.lock().unwrap();
        let Some(items) = guard.as_mut() else {
            return Err(EventLoopClosed(event));
        };
        // Fixed-size batches keep bursts from relocating queued events.
        let wake = items.back().is_none_or(Vec::is_empty);
        if items.back().is_none_or(|v| v.len() == v.capacity()) {
            let count = (4096 / size_of::<T>().max(1)).clamp(1, 256);
            items.push_back(Vec::with_capacity(count));
        }
        items.back_mut().unwrap().push(event);
        self.0.has_items.store(true, Release);
        drop(guard);
        if wake {
            self.0.wake.signal();
        }
        Ok(())
    }
}

pub struct EventLoopBuilder<T: 'static> {
    any_thread: bool,
    marker: std::marker::PhantomData<fn(T)>,
}
pub struct EventLoop<T: 'static = ()> {
    core: Core,
    queue: Arc<Queue<T>>,
}
struct Core {
    _owner: std::marker::PhantomData<std::rc::Rc<()>>,
    hub: Arc<Hub>,
    reader: UnixStream,
    windows: RefCell<Vec<Arc<State>>>,
}
pub struct ActiveEventLoop<'a> {
    core: &'a Core,
    flow: Cell<ControlFlow>,
    exit: Cell<bool>,
}

impl<T> EventLoopBuilder<T> {
    #[cfg(target_os = "linux")]
    pub fn with_any_thread(&mut self, any_thread: bool) -> &mut Self {
        self.any_thread = any_thread;
        self
    }
    pub fn build(&mut self) -> Result<EventLoop<T>, EventLoopError> {
        static CREATED: AtomicBool = AtomicBool::new(false);
        if CREATED.swap(true, Relaxed) {
            return Err(EventLoopError("EventLoop can't be recreated".into()));
        }
        if !self.any_thread && !main_thread() {
            panic!(
                "Creating the window event loop outside the main thread requires with_any_thread(true)"
            );
        }
        let (reader, writer) = UnixStream::pair().map_err(|e| EventLoopError(e.to_string()))?;
        for fd in [&reader, &writer] {
            fd.set_nonblocking(true)
                .map_err(|e| EventLoopError(e.to_string()))?;
        }
        let wake = Arc::new(Wake {
            owner: thread::current().id(),
            waiting: AtomicBool::new(false),
            writer,
        });
        let hub = Arc::new(Hub::open(wake.clone())?);
        Ok(EventLoop {
            core: Core {
                _owner: std::marker::PhantomData,
                hub,
                reader,
                windows: RefCell::new(Vec::new()),
            },
            queue: Arc::new(Queue {
                has_items: AtomicBool::new(false),
                values: Mutex::new(Some(LinkedList::new())),
                wake,
            }),
        })
    }
}
impl EventLoop<()> {
    pub fn builder() -> EventLoopBuilder<()> {
        Self::with_user_event()
    }
}
impl<T> Drop for EventLoop<T> {
    fn drop(&mut self) {
        let pending = self.queue.values.lock().unwrap().take();
        drop(pending);
    }
}
impl<T> EventLoop<T> {
    pub fn with_user_event() -> EventLoopBuilder<T> {
        EventLoopBuilder {
            any_thread: false,
            marker: std::marker::PhantomData,
        }
    }
    pub fn create_proxy(&self) -> EventLoopProxy<T> {
        EventLoopProxy(self.queue.clone())
    }
    pub fn create_window(&self, attributes: WindowAttributes) -> Result<Window, OsError> {
        self.core.create(attributes)
    }
    pub fn run_app(self, app: &mut impl ApplicationHandler<T>) -> Result<(), EventLoopError> {
        let active = ActiveEventLoop {
            core: &self.core,
            flow: Cell::new(ControlFlow::Wait),
            exit: Cell::new(false),
        };
        let hub = &self.core.hub;
        let mut messages = LinkedList::new();
        let mut batch = VecDeque::new();
        let mut first = true;
        let mut timeout = 0;
        loop {
            let result = unsafe { (hub.api.pump)(hub.ptr, self.core.reader.as_raw_fd(), timeout) };
            if timeout != 0 {
                hub.wake.waiting.store(false, SeqCst);
            }
            if result < 0 {
                return Err(EventLoopError("Window server disconnected".into()));
            }
            if result > 0 {
                let _ = (&self.core.reader).read(&mut [0; 128]);
            }
            app.new_events(&active);
            if first {
                first = false;
                app.resumed(&active);
            }
            if self.queue.has_items.load(Acquire) {
                {
                    let mut guard = self.queue.values.lock().unwrap();
                    std::mem::swap(&mut messages, guard.as_mut().unwrap());
                    self.queue.has_items.store(false, Release);
                }
                while let Some(batch) = messages.front_mut() {
                    for value in batch.drain(..) {
                        app.user_event(&active, value);
                    }
                    if messages.len() == 1 {
                        break;
                    }
                    messages.pop_front();
                }
            }
            if hub.has_events.load(Acquire) {
                {
                    let mut guard = hub.events.lock().unwrap();
                    std::mem::swap(&mut batch, &mut guard);
                    hub.has_events.store(false, Release);
                }
                for event in batch.drain(..) {
                    match event {
                        Event::Command(id, cmd, a, b, c) => {
                            if let Some(w) = self.core.windows.borrow().iter().find(|w| w.id == id)
                            {
                                w.apply(cmd, a, b, c);
                            }
                        }
                        Event::Outputs => hub.refresh(),
                        Event::Window(id, event) => app.window_event(&active, id, event),
                        Event::Text(id, code, pressed, repeat, text) => app.window_event(
                            &active,
                            id,
                            WindowEvent::KeyboardInput {
                                event: KeyEvent {
                                    code,
                                    pressed,
                                    repeat,
                                    text: text.as_str(),
                                },
                            },
                        ),
                    }
                }
            }
            // Do not hold a RefCell borrow while the app can create another window.
            let count = self.core.windows.borrow().len();
            for index in 0..count {
                let redraw = {
                    let windows = self.core.windows.borrow();
                    let w = &windows[index];
                    (w.live.load(Acquire) && w.redraw.load(Acquire) && w.redraw.swap(false, AcqRel))
                        .then_some(w.id)
                };
                if let Some(id) = redraw {
                    app.window_event(&active, id, WindowEvent::RedrawRequested);
                }
            }
            app.about_to_wait(&active);
            self.core
                .windows
                .borrow_mut()
                .retain(|w| w.live.load(Acquire));
            if active.exit.get() {
                break;
            }
            let flow = active.flow.get();
            timeout = 0;
            if !matches!(flow, ControlFlow::Poll) {
                // Continuous frame loops normally re-arm redraw before reaching
                // this point; skip wake-arming and queue locks when already due.
                if self
                    .core
                    .windows
                    .borrow()
                    .iter()
                    .any(|w| w.redraw.load(Acquire) || !w.live.load(Acquire))
                {
                    continue;
                }
                hub.wake.waiting.store(true, SeqCst);
                if self
                    .queue
                    .values
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .front()
                    .is_some_and(|v| !v.is_empty())
                    || !hub.events.lock().unwrap().is_empty()
                    || self
                        .core
                        .windows
                        .borrow()
                        .iter()
                        .any(|w| w.redraw.load(SeqCst) || !w.live.load(SeqCst))
                {
                    hub.wake.waiting.store(false, SeqCst);
                    continue;
                }
                // Queue contention and the final redraw check count against
                // the absolute deadline. Only arm a sleep for the time left.
                timeout = match flow {
                    ControlFlow::Poll => unreachable!(),
                    ControlFlow::Wait => -1,
                    ControlFlow::WaitUntil(t) => t
                        .saturating_duration_since(Instant::now())
                        .as_nanos()
                        .min(i64::MAX as u128) as i64,
                };
                if timeout == 0 {
                    hub.wake.waiting.store(false, SeqCst);
                }
            }
        }
        app.exiting(&active);
        Ok(())
    }
}
impl ActiveEventLoop<'_> {
    pub fn create_window(&self, attributes: WindowAttributes) -> Result<Window, OsError> {
        self.core.create(attributes)
    }
    pub fn available_monitors(&self) -> impl Iterator<Item = MonitorHandle> {
        self.core.hub.monitors.lock().unwrap().clone().into_iter()
    }
    pub fn primary_monitor(&self) -> Option<MonitorHandle> {
        self.core
            .hub
            .monitors
            .lock()
            .unwrap()
            .iter()
            .find(|m| m.0.primary)
            .cloned()
    }
    pub fn exit(&self) {
        self.exit.set(true);
    }
    pub fn set_control_flow(&self, flow: ControlFlow) {
        self.flow.set(flow);
    }
}
