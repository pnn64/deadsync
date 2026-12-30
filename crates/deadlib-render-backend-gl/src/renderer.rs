//! A single render-thread-owned context, immutable atlas and index geometry,
//! pre-touched upload slots, and bounded fence retirement before any overwrite.
use crate::{
    gl::{self, Gl},
    *,
};
use std::{
    ffi::{CStr, c_void},
    marker::PhantomData,
    ptr,
    rc::Rc,
    time::Instant,
};
const MAX_SLOTS: usize = 3;
const INDEXES: [u16; 6] = [0, 1, 2, 2, 3, 0];
const MAP_FLAGS: u32 = gl::MAP_WRITE | gl::MAP_PERSISTENT | gl::MAP_COHERENT;
/// Integrate with a caller-owned, already-current OpenGL or GLES context.
/// The caller's callbacks may use any native window API (EGL, GLX, CGL, WGL).
#[derive(Clone, Copy)]
pub struct BorrowedSurface {
    pub user: *mut c_void,
    pub swap: unsafe fn(*mut c_void) -> bool,
    pub set_vsync: unsafe fn(*mut c_void, bool) -> bool,
}
pub(crate) enum Surface {
    #[cfg(windows)]
    Win32(crate::wgl::Wgl),
    Borrowed(BorrowedSurface),
}
impl Surface {
    pub(crate) fn swap(&self) -> Result<()> {
        match self {
            #[cfg(windows)]
            Self::Win32(s) => s.swap(),
            Self::Borrowed(s) => {
                if unsafe { (s.swap)(s.user) } {
                    Ok(())
                } else {
                    Err(Error::Unavailable("surface swap failed"))
                }
            }
        }
    }
    pub(crate) fn set_vsync(&self, enabled: bool) -> Result<()> {
        match self {
            #[cfg(windows)]
            Self::Win32(s) => s.set_vsync(enabled),
            Self::Borrowed(s) => {
                if unsafe { (s.set_vsync)(s.user, enabled) } {
                    Ok(())
                } else {
                    Err(Error::Unavailable("surface swap interval"))
                }
            }
        }
    }
}
#[derive(Clone, Copy)]
struct Slot {
    vao: u32,
    buffer: u32,
    mapped: *mut u8,
    fence: gl::Sync,
    query: u32,
    query_pending: bool,
}
impl Slot {
    const EMPTY: Self = Self {
        vao: 0,
        buffer: 0,
        mapped: ptr::null_mut(),
        fence: ptr::null_mut(),
        query: 0,
        query_pending: false,
    };
}
/// Only the constructing thread may draw or destroy the renderer. The GL
/// context must remain current and private to it for its entire lifetime.
pub struct Renderer {
    gl: Gl,
    surface: Surface,
    cfg: Config,
    mode: UploadMode,
    max_extent: [u32; 2],
    version: String,
    device: String,
    program: u32,
    atlas: u32,
    indices: u32,
    slots: [Slot; MAX_SLOTS],
    next: usize,
    serial: u64,
    poisoned: bool,
    captured: Option<Vec<u8>>,
    _thread: PhantomData<Rc<()>>,
}
pub(crate) fn valid_extent(w: u32, h: u32) -> bool {
    w <= i32::MAX as u32
        && h <= i32::MAX as u32
        && (w as usize)
            .checked_mul(h as usize)
            .and_then(|v| v.checked_mul(4))
            .is_some_and(|v| v <= isize::MAX as usize)
}
fn validate(config: Config, atlas: &Atlas<'_>) -> Result<isize> {
    if !valid_extent(config.width, config.height)
        || !(1..=MAX_SLOTS).contains(&config.slots)
        || config.max_sprites == 0
        || config.max_sprites > i32::MAX as usize
    {
        return Err(Error::Invalid("extent, slot count or sprite capacity"));
    }
    if atlas.width == 0
        || atlas.height == 0
        || !valid_extent(atlas.width, atlas.height)
        || atlas.pixels.len() != atlas.width as usize * atlas.height as usize * 4
    {
        return Err(Error::Invalid("atlas extent/data mismatch"));
    }
    config
        .max_sprites
        .checked_mul(size_of::<Sprite>())
        .and_then(|v| isize::try_from(v).ok())
        .ok_or(Error::Invalid("sprite capacity overflow"))
}
pub(crate) fn gl_check(gl: &Gl, operation: &'static str) -> Result<()> {
    let code = unsafe { (gl.get_error)() };
    if code == 0 {
        Ok(())
    } else {
        Err(Error::Gl { operation, code })
    }
}
pub(crate) fn gl_string(gl: &Gl, name: u32) -> Result<String> {
    let p = unsafe { (gl.get_string)(name) };
    if p.is_null() {
        Err(Error::Unavailable("OpenGL version/renderer"))
    } else {
        Ok(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }
}
pub(crate) fn gl_integer(gl: &Gl, name: u32) -> i32 {
    let mut n = 0;
    unsafe { (gl.get_integer)(name, &mut n) };
    n
}
pub(crate) fn supports_storage(gl: &Gl, major: i32, minor: i32) -> bool {
    gl.modern().buffer_storage.is_some()
        && ((major, minor) >= (4, 4)
            || (0..gl_integer(gl, gl::NUM_EXTENSIONS).max(0) as u32).any(|i| {
                let p = unsafe { (gl.modern().get_string_i)(gl::EXTENSIONS, i) };
                !p.is_null() && unsafe { CStr::from_ptr(p) } == c"GL_ARB_buffer_storage"
            }))
}
pub(crate) fn select_mode(request: UploadMode, storage: bool) -> Result<UploadMode> {
    match request {
        UploadMode::Auto => Ok(if storage {
            UploadMode::Persistent
        } else {
            UploadMode::SubData
        }),
        UploadMode::Persistent if !storage => Err(Error::Unavailable("GL_ARB_buffer_storage")),
        other => Ok(other),
    }
}
fn shader(gl: &Gl, kind: u32, src: &str) -> Result<u32> {
    unsafe {
        let id = (gl.create_shader)(kind);
        if id == 0 {
            return Err(Error::Unavailable("shader allocation"));
        }
        let p = src.as_ptr().cast();
        let len = src.len() as i32;
        (gl.shader_source)(id, 1, &p, &len);
        (gl.compile_shader)(id);
        let mut ok = 0;
        (gl.get_shader)(id, gl::COMPILE_STATUS, &mut ok);
        if ok != 0 {
            return Ok(id);
        }
        let mut n = 0;
        (gl.get_shader)(id, gl::INFO_LOG_LENGTH, &mut n);
        let mut text = vec![0; n.max(1) as usize];
        let mut written = 0;
        (gl.shader_log)(id, n.max(1), &mut written, text.as_mut_ptr().cast());
        (gl.delete_shader)(id);
        Err(Error::Shader(
            String::from_utf8_lossy(&text[..written.max(0).min(n.max(1)) as usize]).into_owned(),
        ))
    }
}
pub(crate) fn program_sources(gl: &Gl, vert: &str, frag: &str, attrs: &[&CStr]) -> Result<u32> {
    unsafe {
        let v = shader(gl, gl::VERTEX_SHADER, vert)?;
        let f = match shader(gl, gl::FRAGMENT_SHADER, frag) {
            Ok(v) => v,
            Err(e) => {
                (gl.delete_shader)(v);
                return Err(e);
            }
        };
        let p = (gl.create_program)();
        if p == 0 {
            (gl.delete_shader)(v);
            (gl.delete_shader)(f);
            return Err(Error::Unavailable("program allocation"));
        }
        (gl.attach_shader)(p, v);
        (gl.attach_shader)(p, f);
        for (index, name) in attrs.iter().enumerate() {
            (gl.bind_attrib)(p, index as u32, name.as_ptr());
        }
        (gl.link_program)(p);
        (gl.delete_shader)(v);
        (gl.delete_shader)(f);
        let mut ok = 0;
        (gl.get_program)(p, gl::LINK_STATUS, &mut ok);
        if ok != 0 {
            return Ok(p);
        }
        let mut n = 0;
        (gl.get_program)(p, gl::INFO_LOG_LENGTH, &mut n);
        let mut text = vec![0; n.max(1) as usize];
        let mut written = 0;
        (gl.program_log)(p, n.max(1), &mut written, text.as_mut_ptr().cast());
        (gl.delete_program)(p);
        Err(Error::Shader(
            String::from_utf8_lossy(&text[..written.max(0).min(n.max(1)) as usize]).into_owned(),
        ))
    }
}
fn program(gl: &Gl) -> Result<u32> {
    program_sources(
        gl,
        include_str!("../shaders/sprite.vert"),
        include_str!("../shaders/sprite.frag"),
        &[],
    )
}
/// Poll first, then request at most the remaining deadline with a flush.
/// A busy result never authorizes the caller to overwrite or retire the store.
#[inline]
pub(crate) fn fence_ready(
    deadline: Instant,
    mut wait: impl FnMut(u32, u64) -> u32,
) -> Result<bool> {
    let mut status = wait(0, 0);
    if status == gl::TIMEOUT_EXPIRED {
        let remaining = nanos(deadline.saturating_duration_since(Instant::now()));
        if remaining != 0 {
            status = wait(gl::SYNC_FLUSH_COMMANDS_BIT, remaining);
        }
    }
    match status {
        gl::ALREADY_SIGNALED | gl::CONDITION_SATISFIED => Ok(true),
        gl::TIMEOUT_EXPIRED => Ok(false),
        code => Err(Error::Gl {
            operation: "glClientWaitSync",
            code,
        }),
    }
}
impl Renderer {
    /// Own a direct WGL context on an existing Win32 HWND. No window crate,
    /// driver wrapper or context dependency.
    ///
    /// # Safety
    /// `hwnd` is a live double-buffer-capable window owned by this thread and
    /// must outlive this renderer. The thread must not change GL context until
    /// drop. Any existing window pixel format must be compatible.
    #[cfg(windows)]
    pub unsafe fn new_win32(hwnd: *mut c_void, cfg: Config, atlas: Atlas<'_>) -> Result<Self> {
        unsafe { Self::new_win32_with_options(hwnd, cfg, atlas, WglOptions::default()) }
    }
    /// Explicit WGL experiments; the existing constructor retains its policy.
    ///
    /// # Safety
    /// Same HWND/current-thread requirements as `new_win32`.
    #[cfg(windows)]
    pub unsafe fn new_win32_with_options(
        hwnd: *mut c_void,
        cfg: Config,
        atlas: Atlas<'_>,
        options: WglOptions,
    ) -> Result<Self> {
        let bytes = validate(cfg, &atlas)?;
        let surface = unsafe { crate::wgl::Wgl::new(hwnd, cfg.vsync, options)? };
        surface.set_vsync(cfg.vsync)?;
        let gl = unsafe { Gl::load(|name| surface.resolve(name))? };
        Self::init(gl, Surface::Win32(surface), cfg, atlas, bytes)
    }
    /// Use a caller-created desktop GL 3.3+ context. No GL function addresses
    /// are retained beyond the lifetime of the context.
    ///
    /// # Safety
    /// The context is fresh, with default GL state (including framebuffer,
    /// pixel pack/unpack buffers and pixel storage), current, double-buffered,
    /// and exclusively owned by the
    /// renderer until drop; no OpenGL state may be changed outside it. The
    /// callbacks and user pointer are valid on this thread for that lifetime.
    /// The loader returns correctly typed live OpenGL APIENTRY addresses, or
    /// null for unsupported functions. Its backing module must outlive us.
    pub unsafe fn new_current(
        surface: BorrowedSurface,
        resolve: impl FnMut(&CStr) -> *const c_void,
        cfg: Config,
        atlas: Atlas<'_>,
    ) -> Result<Self> {
        let bytes = validate(cfg, &atlas)?;
        let surface = Surface::Borrowed(surface);
        surface.set_vsync(cfg.vsync)?;
        let gl = unsafe { Gl::load(resolve)? };
        Self::init(gl, surface, cfg, atlas, bytes)
    }
    fn init(gl: Gl, surface: Surface, cfg: Config, atlas: Atlas<'_>, bytes: isize) -> Result<Self> {
        if gl.profile != gl::Profile::Desktop {
            return Err(Error::Unavailable("desktop OpenGL 3.3"));
        }
        let major = gl_integer(&gl, gl::MAJOR_VERSION);
        let minor = gl_integer(&gl, gl::MINOR_VERSION);
        let version = gl_string(&gl, gl::VERSION)?;
        let mut limits = [0i32; 2];
        unsafe { (gl.get_integer)(gl::MAX_VIEWPORT_DIMS, limits.as_mut_ptr()) };
        let max_extent = limits.map(|v| v.max(0) as u32);
        if cfg.width > max_extent[0] || cfg.height > max_extent[1] {
            return Err(Error::Invalid("drawable exceeds driver viewport limits"));
        }
        let max = gl_integer(&gl, gl::MAX_TEXTURE_SIZE);
        if atlas.width > max.max(0) as u32 || atlas.height > max.max(0) as u32 {
            return Err(Error::Invalid("atlas exceeds driver texture size"));
        }
        if cfg.gpu_timing {
            let mut bits = 0;
            unsafe {
                (gl.timers().get_query)(gl::TIME_ELAPSED, gl::QUERY_COUNTER_BITS, &mut bits);
            }
            if bits == 0 {
                return Err(Error::Unavailable("GPU elapsed-time queries"));
            }
        }
        let mode = select_mode(cfg.upload, supports_storage(&gl, major, minor))?;
        let device = gl_string(&gl, gl::RENDERER)?;
        // From here every successfully created object is owned even on a
        // partial initialization failure. All Rust allocations are lifecycle-only.
        let mut s = Self {
            gl,
            surface,
            cfg,
            mode,
            max_extent,
            version,
            device,
            program: 0,
            atlas: 0,
            indices: 0,
            slots: [Slot::EMPTY; MAX_SLOTS],
            next: 0,
            serial: 0,
            poisoned: false,
            captured: None,
            _thread: PhantomData,
        };
        s.program = program(&s.gl)?;
        let g = &s.gl;
        unsafe {
            (g.use_program)(s.program);
            (g.uniform_1i)((g.get_uniform)(s.program, c"u_atlas".as_ptr()), 0);
            (g.disable)(gl::DEPTH_TEST);
            (g.disable)(gl::CULL_FACE);
            (g.disable)(gl::SCISSOR_TEST);
            (g.disable)(gl::STENCIL_TEST);
            (g.disable)(gl::FRAMEBUFFER_SRGB);
            (g.enable)(gl::BLEND);
            (g.blend_equation)(gl::FUNC_ADD);
            (g.blend_func_separate)(
                gl::SRC_ALPHA,
                gl::ONE_MINUS_SRC_ALPHA,
                1,
                gl::ONE_MINUS_SRC_ALPHA,
            );
            (g.color_mask)(1, 1, 1, 1);
            (g.clear_color)(0., 0., 0., 1.);
            (g.viewport)(0, 0, cfg.width as i32, cfg.height as i32);
            (g.active_texture)(gl::TEXTURE0);
            (g.gen_textures)(1, &mut s.atlas);
            (g.bind_texture)(gl::TEXTURE_2D, s.atlas);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::NEAREST);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::NEAREST);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE);
            (g.texture_parameter)(gl::TEXTURE_2D, gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE);
            (g.pixel_store)(gl::UNPACK_ALIGNMENT, 1);
            (g.tex_image_2d)(
                gl::TEXTURE_2D,
                0,
                gl::RGBA8,
                atlas.width as i32,
                atlas.height as i32,
                0,
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                atlas.pixels.as_ptr().cast(),
            );
            (g.gen_buffers)(1, &mut s.indices);
        }
        gl_check(g, "atlas and fixed state")?;
        // Mutable stores are initialized with real zero bytes so fallback
        // pages aren't first touched during gameplay. Persistent pages are
        // touched directly. No retained CPU copy of the slot backing stores.
        let zeroes = if mode != UploadMode::Persistent {
            vec![0u8; bytes as usize]
        } else {
            Vec::new()
        };
        for (i, slot) in s.slots[..cfg.slots].iter_mut().enumerate() {
            unsafe {
                (g.modern().gen_vaos)(1, &mut slot.vao);
                (g.modern().bind_vao)(slot.vao);
                (g.bind_buffer)(gl::ELEMENT_ARRAY_BUFFER, s.indices);
                if i == 0 {
                    (g.buffer_data)(
                        gl::ELEMENT_ARRAY_BUFFER,
                        size_of_val(&INDEXES) as isize,
                        INDEXES.as_ptr().cast(),
                        gl::STATIC_DRAW,
                    );
                }
                (g.gen_buffers)(1, &mut slot.buffer);
                (g.bind_buffer)(gl::ARRAY_BUFFER, slot.buffer);
                if mode == UploadMode::Persistent {
                    g.modern().buffer_storage.unwrap()(
                        gl::ARRAY_BUFFER,
                        bytes,
                        ptr::null(),
                        MAP_FLAGS,
                    );
                    slot.mapped =
                        (g.modern().map_buffer_range)(gl::ARRAY_BUFFER, 0, bytes, MAP_FLAGS).cast();
                    if slot.mapped.is_null() {
                        return Err(Error::Unavailable("persistent VBO mapping"));
                    }
                    ptr::write_bytes(slot.mapped, 0, bytes as usize);
                } else {
                    (g.buffer_data)(
                        gl::ARRAY_BUFFER,
                        bytes,
                        zeroes.as_ptr().cast(),
                        gl::STREAM_DRAW,
                    );
                }
                for attr in 0..3 {
                    (g.enable_attrib)(attr);
                    (g.attrib_pointer)(
                        attr,
                        4,
                        gl::FLOAT,
                        0,
                        size_of::<Sprite>() as i32,
                        (attr as usize * 16) as *const c_void,
                    );
                    (g.modern().attrib_divisor)(attr, 1);
                }
                if cfg.gpu_timing {
                    (g.timers().gen_queries)(1, &mut slot.query);
                }
            }
            gl_check(g, "allocate sprite slot")?;
        }
        Ok(s)
    }
    #[cfg(windows)]
    fn wgl(&self) -> Result<&crate::wgl::Wgl> {
        match &self.surface {
            Surface::Win32(s) => Ok(s),
            Surface::Borrowed(_) => Err(Error::Unavailable("owned WGL surface")),
        }
    }
    #[cfg(windows)]
    pub fn wgl_capabilities(&self) -> Result<WglCapabilities> {
        Ok(self.wgl()?.capabilities())
    }
    #[cfg(windows)]
    pub fn wgl_extensions(&self) -> Result<&str> {
        Ok(self.wgl()?.extensions())
    }
    #[cfg(windows)]
    pub fn wgl_format(&self) -> Result<WglFormat> {
        Ok(self.wgl()?.format())
    }
    #[cfg(windows)]
    pub fn wgl_compatible_formats(&self) -> Result<Vec<WglFormat>> {
        Ok(self.wgl()?.formats())
    }
    #[cfg(windows)]
    pub fn wgl_swap_interval(&self) -> Result<Option<i32>> {
        Ok(self.wgl()?.swap_interval())
    }
    /// Optional WSI clock diagnostic, never called by the default draw path.
    #[cfg(windows)]
    pub fn wgl_sync_sample(&self) -> Result<WglSyncSample> {
        self.wgl()?.sync_sample()
    }
    /// Optional blocking late-sampling experiment for synchronized swaps.
    /// Does not establish a guaranteed deadline or modify the audio clock.
    #[cfg(windows)]
    pub fn delay_before_swap(&self, lead: Duration) -> Result<LateSwapWait> {
        if !self.cfg.vsync {
            return Err(Error::Invalid("late swap wait requires synchronized swaps"));
        }
        self.wgl()?.delay_before_swap(lead)
    }
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn device(&self) -> &str {
        &self.device
    }
    pub const fn upload_mode(&self) -> UploadMode {
        self.mode
    }
    pub const fn extent(&self) -> (u32, u32) {
        (self.cfg.width, self.cfg.height)
    }
    pub fn set_vsync(&mut self, enabled: bool) -> Result<()> {
        if enabled != self.cfg.vsync {
            self.surface.set_vsync(enabled)?;
            self.cfg.vsync = enabled;
        }
        Ok(())
    }
    /// Explicit lifecycle operation. Zero size suspends without issuing draws.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if !valid_extent(width, height) || width > self.max_extent[0] || height > self.max_extent[1]
        {
            return Err(Error::Invalid("drawable extent"));
        }
        self.cfg.width = width;
        self.cfg.height = height;
        if width != 0 && height != 0 {
            unsafe {
                (self.gl.viewport)(0, 0, width as i32, height as i32);
            }
            gl_check(&self.gl, "resize")?;
        }
        Ok(())
    }
    pub fn take_capture(&mut self) -> Option<Vec<u8>> {
        self.captured.take()
    }
    pub fn wait_idle(&mut self) -> Result<()> {
        unsafe { (self.gl.finish)() };
        gl_check(&self.gl, "idle")
    }
    /// GPU slot reuse is deadline-bounded. Once upload/record begins, no
    /// acquired frame is abandoned; the driver can still block any GL or
    /// swap call. `deadline` bounds the explicit client wait, not scanout.
    pub fn draw(
        &mut self,
        sprites: &[Sprite],
        deadline: Instant,
        capture: bool,
    ) -> Result<FrameOutcome> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if sprites.len() > self.cfg.max_sprites {
            return Err(Error::Invalid("sprite capacity exceeded"));
        }
        if self.cfg.width == 0 || self.cfg.height == 0 {
            return Ok(FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                wait_ns: 0,
            });
        }
        let g = &self.gl;
        let slot_index = self.next;
        let slot = &mut self.slots[slot_index];
        let start = Instant::now();
        // Exactly one fence belongs to each slot. The timeout is in native GL
        // nanoseconds; no sleep relative to a previous frame. A timeout does
        // not modify the slot, submit commands or rotate the ring.
        if !slot.fence.is_null() {
            match fence_ready(deadline, |flags, timeout| unsafe {
                (g.modern().client_wait)(slot.fence, flags, timeout)
            }) {
                Ok(true) => {}
                Ok(false) => {
                    return Ok(FrameOutcome::Deferred {
                        reason: DeferredReason::GpuBusy,
                        wait_ns: nanos(start.elapsed()),
                    });
                }
                Err(e) => {
                    self.poisoned = true;
                    return Err(e);
                }
            }
            unsafe { (g.modern().delete_sync)(slot.fence) };
            slot.fence = ptr::null_mut();
        }
        let retired_gpu_ns = if slot.query_pending {
            let mut available = 0;
            unsafe {
                (g.timers().query_available)(slot.query, gl::QUERY_RESULT_AVAILABLE, &mut available)
            };
            slot.query_pending = false;
            if available != 0 {
                let mut ns = 0;
                unsafe { (g.timers().query_result)(slot.query, gl::QUERY_RESULT, &mut ns) };
                Some(ns)
            } else {
                None
            }
        } else {
            None
        };
        let wait_ns = nanos(start.elapsed());
        let start = Instant::now();
        let len = size_of_val(sprites);
        unsafe {
            if len != 0 {
                let src = sprites.as_ptr().cast::<u8>();
                if self.mode == UploadMode::Persistent {
                    ptr::copy_nonoverlapping(src, slot.mapped, len);
                } else {
                    (g.bind_buffer)(gl::ARRAY_BUFFER, slot.buffer);
                    match self.mode {
                        UploadMode::SubData => {
                            (g.buffer_subdata)(gl::ARRAY_BUFFER, 0, len as isize, src.cast())
                        }
                        UploadMode::Orphan => (g.buffer_data)(
                            gl::ARRAY_BUFFER,
                            len as isize,
                            src.cast(),
                            gl::STREAM_DRAW,
                        ),
                        UploadMode::Mapped => {
                            let mapped = (g.modern().map_buffer_range)(
                                gl::ARRAY_BUFFER,
                                0,
                                len as isize,
                                gl::MAP_WRITE | gl::MAP_INVALIDATE_RANGE | gl::MAP_UNSYNCHRONIZED,
                            );
                            if mapped.is_null() {
                                self.poisoned = true;
                                return Err(Error::Unavailable("transient VBO mapping"));
                            }
                            ptr::copy_nonoverlapping(src, mapped.cast(), len);
                            if (g.modern().unmap_buffer)(gl::ARRAY_BUFFER) == 0 {
                                self.poisoned = true;
                                return Err(Error::Unavailable("mapped data corrupted"));
                            }
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
        let upload_ns = nanos(start.elapsed());
        let start = Instant::now();
        unsafe {
            if self.cfg.gpu_timing {
                (g.timers().begin_query)(gl::TIME_ELAPSED, slot.query);
            }
            (g.clear)(gl::COLOR_BUFFER_BIT);
            if len != 0 {
                (g.modern().bind_vao)(slot.vao);
                (g.modern().draw_elements_instanced)(
                    gl::TRIANGLES,
                    6,
                    gl::UNSIGNED_SHORT,
                    ptr::null(),
                    sprites.len() as i32,
                );
            }
            if self.cfg.gpu_timing {
                (g.timers().end_query)(gl::TIME_ELAPSED);
                slot.query_pending = true;
            }
            // Fence immediately follows the last access to this upload store.
            // SwapBuffers flushes the current context; an explicit wait also
            // requests a flush if an implementation has not yet submitted it.
            slot.fence = (g.modern().fence)(gl::SYNC_GPU_COMMANDS_COMPLETE, 0);
        }
        if slot.fence.is_null() {
            self.poisoned = true;
            return Err(Error::Unavailable("GPU fence allocation"));
        }
        let record_ns = nanos(start.elapsed());
        if capture {
            let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
            let row = w * 4;
            let mut pixels = vec![0; row * h];
            unsafe {
                (g.pixel_store)(gl::PACK_ALIGNMENT, 1);
                (g.read_buffer)(gl::BACK);
                (g.read_pixels)(
                    0,
                    0,
                    w as i32,
                    h as i32,
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    pixels.as_mut_ptr().cast(),
                );
            }
            if let Err(e) = gl_check(g, "readback") {
                self.poisoned = true;
                return Err(e);
            }
            for y in 0..h / 2 {
                let (before, after) = pixels.split_at_mut((h - 1 - y) * row);
                before[y * row..(y + 1) * row].swap_with_slice(&mut after[..row]);
            }
            self.captured = Some(pixels);
        }
        let start = Instant::now();
        if let Err(e) = self.surface.swap() {
            self.poisoned = true;
            return Err(e);
        }
        let swap_returned_at = Instant::now();
        let present_ns = nanos(swap_returned_at.duration_since(start));
        self.serial = self.serial.wrapping_add(1);
        self.next = (slot_index + 1) % self.cfg.slots;
        Ok(FrameOutcome::Presented(FrameReport {
            serial: self.serial,
            slot: slot_index,
            sprites: sprites.len(),
            vertices: (sprites.len() as u64) * 4,
            wait_ns,
            upload_ns,
            record_ns,
            present_ns,
            swap_returned_at,
            retired_gpu_ns,
        }))
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        let g = &self.gl;
        unsafe {
            // Lifecycle only. The owning context remains alive until all objects are retired.
            (g.finish)();
            (g.use_program)(0);
            (g.modern().bind_vao)(0);
            for slot in &self.slots {
                if !slot.fence.is_null() {
                    (g.modern().delete_sync)(slot.fence);
                }
                if slot.query != 0 {
                    (g.timers().delete_queries)(1, &slot.query);
                }
                if slot.vao != 0 {
                    (g.modern().delete_vaos)(1, &slot.vao);
                }
                if slot.buffer != 0 {
                    if !slot.mapped.is_null() {
                        (g.bind_buffer)(gl::ARRAY_BUFFER, slot.buffer);
                        (g.modern().unmap_buffer)(gl::ARRAY_BUFFER);
                    }
                    (g.delete_buffers)(1, &slot.buffer);
                }
            }
            if self.indices != 0 {
                (g.delete_buffers)(1, &self.indices);
            }
            if self.atlas != 0 {
                (g.delete_textures)(1, &self.atlas);
            }
            if self.program != 0 {
                (g.delete_program)(self.program);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capacity_and_atlas_validation() {
        let atlas = Atlas {
            width: 1,
            height: 1,
            pixels: &[255; 4],
        };
        let mut c = Config::default();
        assert_eq!(validate(c, &atlas).unwrap(), c.max_sprites as isize * 48);
        c.slots = 0;
        assert!(validate(c, &atlas).is_err());
        c.slots = 2;
        c.max_sprites = usize::MAX;
        assert!(validate(c, &atlas).is_err());
        assert!(!valid_extent(u32::MAX, 2));
    }
    #[test]
    fn expired_wait_preserves_busy_slot() {
        let mut calls = 0;
        let ready = fence_ready(Instant::now(), |flags, timeout| {
            calls += 1;
            assert_eq!((flags, timeout), (0, 0));
            gl::TIMEOUT_EXPIRED
        })
        .unwrap();
        assert!(!ready);
        assert_eq!(calls, 1);
    }
    #[test]
    fn bounded_wait_only_flushes_if_necessary_and_rejects_failure() {
        let mut calls = 0;
        let ready = fence_ready(Instant::now() + Duration::from_secs(5), |flags, timeout| {
            calls += 1;
            if calls == 1 {
                assert_eq!((flags, timeout), (0, 0));
                gl::TIMEOUT_EXPIRED
            } else {
                assert_eq!(flags, gl::SYNC_FLUSH_COMMANDS_BIT);
                assert!(timeout > 0 && timeout <= 5_000_000_000);
                gl::CONDITION_SATISFIED
            }
        })
        .unwrap();
        assert!(ready);
        assert_eq!(calls, 2);
        assert!(fence_ready(Instant::now(), |_, _| gl::ALREADY_SIGNALED).unwrap());
        assert!(fence_ready(Instant::now(), |_, _| 0x911D).is_err());
    }
    #[test]
    fn storage_is_optional() {
        assert_eq!(
            select_mode(UploadMode::Auto, false).unwrap(),
            UploadMode::SubData
        );
        assert_eq!(
            select_mode(UploadMode::Auto, true).unwrap(),
            UploadMode::Persistent
        );
        assert!(select_mode(UploadMode::Persistent, false).is_err());
        for m in [UploadMode::SubData, UploadMode::Mapped, UploadMode::Orphan] {
            assert_eq!(select_mode(m, false).unwrap(), m);
        }
    }
}
