use super::{
    EventLoopError, MonitorHandle, OsError, Window, WindowAttributes, WindowId, dpi, monitor,
};
use crate::dpi::PhysicalSize;
use crate::event::{ApplicationHandler, ControlFlow, KeyEvent, WindowEvent};
use deadlib_platform::input::KeyCode;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fmt,
    marker::PhantomData,
    mem,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    ptr,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use crate::win32::*;

pub(super) const USER_WAKE: u32 = WM_APP + 1;
pub(super) const DESTROY_WINDOW: u32 = WM_APP + 2;

// Win32 allows event loops on any thread; retain the cross-platform main
// thread default and require the explicit opt-in for auxiliary threads.
static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);
#[used]
#[unsafe(link_section = ".CRT$XCU")]
static INIT_MAIN_THREAD: unsafe extern "C" fn() = {
    unsafe extern "C" fn initialize() {
        MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    }
    initialize
};

pub(super) enum Event {
    Close,
    Resize(PhysicalSize<u32>),
    Focus(bool),
    Key {
        code: Option<KeyCode>,
        pressed: bool,
        repeat: bool,
        text: Option<String>,
    },
    Redraw,
}

enum Queued {
    Window(WindowId, Event),
    User,
}

pub(super) struct Shared {
    queue: Mutex<VecDeque<Queued>>,
    pending: AtomicBool,
    pub(super) owner: u32,
}

impl Shared {
    pub(super) fn emit(&self, id: WindowId, event: Event) {
        self.push(Queued::Window(id, event));
    }

    fn push(&self, event: Queued) {
        // Dispatch synchronous messages in a native modal move/resize loop as
        // well as normal messages. During a callback, the queue buffers messages
        // until Rust regains control (no nested mutable application borrow).
        let event = DISPATCH.with(|slot| {
            let raw = slot.get();
            if !raw.is_null() {
                let dispatch = unsafe { &*raw };
                if ptr::eq(self, dispatch.shared) {
                    // Almost every frame arrives outside another callback and
                    // needs no queue allocation, lock or extra copy.
                    if !self.pending.load(Ordering::Relaxed) {
                        return unsafe { (dispatch.direct)(dispatch.context, event) }.err();
                    }
                    self.enqueue(event);
                    unsafe { (dispatch.drain)(dispatch.context) };
                    return None;
                }
            }
            Some(event)
        });
        if let Some(event) = event {
            self.enqueue(event);
        }
    }

    fn enqueue(&self, event: Queued) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(event);
        self.pending.store(true, Ordering::Relaxed);
    }

    fn pop(&self) -> Option<Queued> {
        if !self.pending.load(Ordering::Relaxed) {
            return None;
        }
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let event = queue.pop_front();
        self.pending.store(!queue.is_empty(), Ordering::Relaxed);
        event
    }

    pub(super) fn can_dispatch(&self) -> bool {
        DISPATCH.with(|slot| {
            let raw = slot.get();
            if raw.is_null() {
                return false;
            }
            let dispatch = unsafe { &*raw };
            ptr::eq(self, dispatch.shared) && unsafe { (dispatch.ready)(dispatch.context) }
        })
    }

    pub(super) fn modal_wait(&self) {
        DISPATCH.with(|slot| {
            let raw = slot.get();
            if !raw.is_null() {
                let dispatch = unsafe { &*raw };
                if ptr::eq(self, dispatch.shared) {
                    unsafe { (dispatch.modal_wait)(dispatch.context) };
                }
            }
        });
    }
}

// This scoped pointer never leaves the owner thread. The runner is borrowed for
// the whole installation and the guard clears the pointer even on unwinding.
struct Dispatch {
    shared: *const Shared,
    context: *const (),
    drain: unsafe fn(*const ()),
    direct: unsafe fn(*const (), Queued) -> Result<(), Queued>,
    ready: unsafe fn(*const ()) -> bool,
    modal_wait: unsafe fn(*const ()),
}
thread_local! { static DISPATCH: Cell<*const Dispatch> = const { Cell::new(ptr::null()) }; }
struct DispatchGuard;
impl Drop for DispatchGuard {
    fn drop(&mut self) {
        DISPATCH.with(|slot| slot.set(ptr::null()));
    }
}

pub struct ActiveEventLoop<'a> {
    shared: &'a Arc<Shared>,
    control: Cell<ControlFlow>,
    exiting: Cell<bool>,
}

impl ActiveEventLoop<'_> {
    pub fn create_window(&self, attributes: WindowAttributes) -> Result<Window, OsError> {
        Window::create(self.shared, attributes)
    }
    pub fn available_monitors(&self) -> impl Iterator<Item = MonitorHandle> {
        monitor::available().into_iter()
    }
    pub fn primary_monitor(&self) -> Option<MonitorHandle> {
        monitor::primary()
    }
    #[inline]
    pub fn set_control_flow(&self, control: ControlFlow) {
        self.control.set(control);
    }
    #[inline]
    pub fn exit(&self) {
        self.exiting.set(true);
    }
}

pub struct EventLoopBuilder<T: 'static> {
    any_thread: bool,
    marker: PhantomData<fn(T)>,
}

pub struct EventLoop<T: 'static = ()> {
    shared: Arc<Shared>,
    hidden: isize,
    sender: mpsc::Sender<T>,
    receiver: mpsc::Receiver<T>,
    // Win32 windows and the native message queue are thread-affine.
    thread: PhantomData<Rc<()>>,
}

impl EventLoop<()> {
    pub fn builder() -> EventLoopBuilder<()> {
        Self::with_user_event()
    }
}

impl<T: 'static> EventLoop<T> {
    pub fn with_user_event() -> EventLoopBuilder<T> {
        EventLoopBuilder {
            any_thread: false,
            marker: PhantomData,
        }
    }
    pub fn create_proxy(&self) -> EventLoopProxy<T> {
        EventLoopProxy {
            hidden: self.hidden,
            sender: self.sender.clone(),
        }
    }
    pub fn create_window(&self, attributes: WindowAttributes) -> Result<Window, OsError> {
        Window::create(&self.shared, attributes)
    }

    pub fn run_app(self, app: &mut impl ApplicationHandler<T>) -> Result<(), EventLoopError> {
        let runner = Runner {
            active: ActiveEventLoop {
                shared: &self.shared,
                control: Cell::new(ControlFlow::Wait),
                exiting: Cell::new(false),
            },
            app: RefCell::new(app),
            receiver: &self.receiver,
            panic: RefCell::new(None),
            redraw: Cell::new(false),
        };
        let dispatch = runner.dispatch();
        let installed = DISPATCH.with(|slot| {
            if !slot.get().is_null() {
                false
            } else {
                slot.set(&dispatch);
                true
            }
        });
        if !installed {
            return Err(EventLoopError(std::io::Error::other(
                "an event loop is already running on this thread",
            )));
        }
        let _guard = DispatchGuard;
        let mut timer = Timer::new();
        runner.call(|app, active| app.new_events(active));
        runner.call(|app, active| app.resumed(active));
        runner.drain();
        let mut msg: MSG = unsafe { mem::zeroed() };
        let mut needs_about_to_wait = true;
        let mut exit_code = 0;
        while !runner.active.exiting.get() {
            runner.call(|app, active| app.about_to_wait(active));
            needs_about_to_wait = false;
            runner.drain();
            if runner.active.exiting.get() {
                break;
            }
            timer.wait(runner.active.control.get());
            runner.call(|app, active| app.new_events(active));
            needs_about_to_wait = true;
            runner.redraw.set(false);
            while !runner.active.exiting.get() {
                if unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) } == 0 {
                    break;
                }
                if msg.message == WM_QUIT {
                    exit_code = msg.wParam as i32;
                    runner.active.exit();
                    break;
                }
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                runner.drain();
                if runner.redraw.get() {
                    break;
                }
            }
        }
        if let Some(panic) = runner.panic.borrow_mut().take() {
            resume_unwind(panic);
        }
        if needs_about_to_wait {
            runner.call(|app, active| app.about_to_wait(active));
        }
        runner.call(|app, active| app.exiting(active));
        if let Some(panic) = runner.panic.borrow_mut().take() {
            resume_unwind(panic);
        }
        if exit_code == 0 {
            Ok(())
        } else {
            Err(EventLoopError(std::io::Error::other(format!(
                "event loop exited with code {exit_code}"
            ))))
        }
    }
}

impl<T: 'static> Drop for EventLoop<T> {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hidden as HWND) };
    }
}

impl<T: 'static> EventLoopBuilder<T> {
    pub fn with_any_thread(&mut self, any_thread: bool) -> &mut Self {
        self.any_thread = any_thread;
        self
    }
    pub fn build(&mut self) -> Result<EventLoop<T>, EventLoopError> {
        let owner = unsafe { GetCurrentThreadId() };
        assert!(
            self.any_thread || owner == MAIN_THREAD.load(Ordering::Relaxed),
            "creating an EventLoop on a worker thread requires with_any_thread(true)"
        );
        dpi::initialize();
        super::window::register_class().map_err(|e| EventLoopError(e.0))?;
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            pending: AtomicBool::new(false),
            owner,
        });
        let hidden = create_hidden(&shared)?;
        let (sender, receiver) = mpsc::channel();
        Ok(EventLoop {
            shared,
            hidden: hidden as isize,
            sender,
            receiver,
            thread: PhantomData,
        })
    }
}

pub struct EventLoopProxy<T: 'static> {
    hidden: isize,
    sender: mpsc::Sender<T>,
}

impl<T: 'static> Clone for EventLoopProxy<T> {
    fn clone(&self) -> Self {
        Self {
            hidden: self.hidden,
            sender: self.sender.clone(),
        }
    }
}

impl<T: 'static> EventLoopProxy<T> {
    #[inline]
    pub fn send_event(&self, event: T) -> Result<(), EventLoopClosed<T>> {
        self.sender.send(event).map_err(|e| EventLoopClosed(e.0))?;
        unsafe { PostMessageW(self.hidden as HWND, USER_WAKE, 0, 0) };
        Ok(())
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

struct Runner<'a, A, T: 'static> {
    active: ActiveEventLoop<'a>,
    app: RefCell<&'a mut A>,
    receiver: &'a mpsc::Receiver<T>,
    panic: RefCell<Option<Box<dyn std::any::Any + Send>>>,
    redraw: Cell<bool>,
}

impl<A: ApplicationHandler<T>, T: 'static> Runner<'_, A, T> {
    fn dispatch(&self) -> Dispatch {
        unsafe fn drain<A: ApplicationHandler<T>, T: 'static>(ctx: *const ()) {
            unsafe { &*ctx.cast::<Runner<'_, A, T>>() }.drain();
        }
        unsafe fn direct<A: ApplicationHandler<T>, T: 'static>(
            ctx: *const (),
            event: Queued,
        ) -> Result<(), Queued> {
            unsafe { &*ctx.cast::<Runner<'_, A, T>>() }.direct(event)
        }
        unsafe fn ready<A: ApplicationHandler<T>, T: 'static>(ctx: *const ()) -> bool {
            unsafe { &*ctx.cast::<Runner<'_, A, T>>() }
                .app
                .try_borrow_mut()
                .is_ok()
        }
        unsafe fn modal_wait<A: ApplicationHandler<T>, T: 'static>(ctx: *const ()) {
            let runner = unsafe { &*ctx.cast::<Runner<'_, A, T>>() };
            runner.call(|app, active| app.about_to_wait(active));
            runner.drain();
        }
        Dispatch {
            shared: Arc::as_ptr(self.active.shared),
            context: (self as *const Self).cast(),
            drain: drain::<A, T>,
            direct: direct::<A, T>,
            ready: ready::<A, T>,
            modal_wait: modal_wait::<A, T>,
        }
    }

    fn protect(&self, f: impl FnOnce()) {
        if let Err(panic) = catch_unwind(AssertUnwindSafe(f)) {
            *self.panic.borrow_mut() = Some(panic);
            self.active.exit();
        }
    }

    fn call(&self, f: impl FnOnce(&mut A, &ActiveEventLoop)) {
        if let Ok(mut app) = self.app.try_borrow_mut() {
            self.protect(|| f(&mut **app, &self.active));
        }
    }

    fn drain(&self) {
        if !self.active.shared.pending.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut app) = self.app.try_borrow_mut() else {
            return;
        };
        self.protect(|| {
            while !self.active.exiting.get() {
                let Some(event) = self.active.shared.pop() else {
                    break;
                };
                self.deliver(&mut **app, event);
            }
        });
    }

    fn direct(&self, event: Queued) -> Result<(), Queued> {
        let Ok(mut app) = self.app.try_borrow_mut() else {
            return Err(event);
        };
        self.protect(|| {
            if !self.active.exiting.get() {
                self.deliver(&mut **app, event);
            }
            while !self.active.exiting.get() {
                let Some(event) = self.active.shared.pop() else {
                    break;
                };
                self.deliver(&mut **app, event);
            }
        });
        Ok(())
    }

    #[inline]
    fn deliver(&self, app: &mut A, event: Queued) {
        match event {
            Queued::User => {
                if let Ok(event) = self.receiver.try_recv() {
                    app.user_event(&self.active, event);
                }
            }
            Queued::Window(id, event) => {
                let event = match &event {
                    Event::Close => WindowEvent::CloseRequested,
                    Event::Resize(size) => WindowEvent::Resized(*size),
                    Event::Focus(focused) => WindowEvent::Focused(*focused),
                    Event::Key {
                        code,
                        pressed,
                        repeat,
                        text,
                    } => WindowEvent::KeyboardInput {
                        event: KeyEvent {
                            code: *code,
                            pressed: *pressed,
                            repeat: *repeat,
                            text: text.as_deref(),
                        },
                    },
                    Event::Redraw => {
                        self.redraw.set(true);
                        WindowEvent::RedrawRequested
                    }
                };
                app.window_event(&self.active, id, event);
            }
        }
    }
}

fn create_hidden(shared: &Arc<Shared>) -> Result<HWND, EventLoopError> {
    const CLASS: *const u16 = deadlib_platform::win32_wide!("DeadlibWindowEventTarget");
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(hidden_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(EventLoopError::last());
        }
        let hwnd = CreateWindowExW(
            0,
            CLASS,
            ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            ptr::null_mut(),
            instance,
            Arc::as_ptr(shared).cast(),
        );
        if hwnd.is_null() {
            Err(EventLoopError::last())
        } else {
            Ok(hwnd)
        }
    }
}

unsafe extern "system" fn hidden_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let shared = (*(lp as *const CREATESTRUCTW))
                .lpCreateParams
                .cast::<Shared>();
            Arc::increment_strong_count(shared);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, shared as isize as _);
            return 1;
        }
        let shared = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
        if !shared.is_null() {
            if msg == WM_NCDESTROY {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                Arc::decrement_strong_count(shared);
            } else if msg == USER_WAKE {
                (&*shared).push(Queued::User);
                return 0;
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

struct Timer {
    handle: HANDLE,
    attempted: bool,
}
impl Timer {
    fn new() -> Self {
        Self {
            handle: ptr::null_mut(),
            attempted: false,
        }
    }
    fn wait(&mut self, control: ControlFlow) {
        let mut handles = 0;
        let mut timeout = INFINITE;
        match control {
            ControlFlow::Poll => return,
            ControlFlow::Wait => {
                // Fast path: when input or WM_PAINT is already queued (the
                // common case in continuous rendering), skip the wait syscall.
                if (unsafe { GetQueueStatus(QS_ALLINPUT) } & 0xffff) != 0 {
                    return;
                }
            }
            ControlFlow::WaitUntil(deadline) => {
                if (unsafe { GetQueueStatus(QS_ALLINPUT) } & 0xffff) != 0 {
                    return;
                }
                let delay = deadline.saturating_duration_since(Instant::now());
                if delay.is_zero() {
                    return;
                }
                let delay = delay.clamp(
                    Duration::from_nanos(100),
                    Duration::from_secs(50 * 24 * 60 * 60),
                );
                // CREATE_WAITABLE_TIMER_HIGH_RESOLUTION was introduced in
                // Win10; older systems use a rounded-up millisecond timeout.
                if !self.attempted {
                    self.attempted = true;
                    self.handle = unsafe {
                        CreateWaitableTimerExW(ptr::null(), ptr::null(), 2, TIMER_ALL_ACCESS)
                    };
                }
                if !self.handle.is_null() {
                    let due = -((delay.as_secs() * 10_000_000 + (delay.subsec_nanos() / 100) as u64)
                        as i64);
                    if unsafe { SetWaitableTimer(self.handle, &due, 0, None, ptr::null(), 0) } != 0
                    {
                        handles = 1;
                    }
                }
                timeout = (delay.as_secs() * 1000 + delay.subsec_nanos().div_ceil(1_000_000) as u64)
                    .min(INFINITE as u64) as u32;
            }
        }
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(
                handles,
                if handles == 0 {
                    ptr::null()
                } else {
                    &self.handle
                },
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if result == WAIT_FAILED {
            deadlib_log::warn!(
                "Win32 message wait failed: {}",
                std::io::Error::last_os_error()
            );
        }
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { CloseHandle(self.handle) };
        }
    }
}
