use crate::objc::{self, Id, Obj, Pool, Sel, send0, send1, send2, send3, send4, send6, send9};
use crate::{
    AcquireMode, AcquireStats, Atlas, Blend, Config, DeferredReason, Error, Filter, Frame,
    FrameOutcome, FrameReport, Geometry, PresentationStats, PresentedSample, Result, Sprite,
    WaitMode, Wrap, extent_bytes, validate_config, validate_frame,
};
use std::{
    ffi::c_void,
    marker::PhantomData,
    ptr,
    rc::Rc,
    time::{Duration, Instant},
};
#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
}
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    fn CACurrentMediaTime() -> f64;
}
const RGBA8: usize = 70;
const BGRA8: usize = 80;
const SHARED: usize = 0;
const PRIVATE: usize = 2;
const SHADER_READ: usize = 1;
const RENDER_TARGET: usize = 4;
const TRIANGLE: usize = 3;
const UINT16: usize = 0;
const COMPLETED: usize = 4;
const FAILED: usize = 5;
const INDEX: [u16; 6] = [0, 1, 2, 2, 3, 0];
const SHADER: &str = include_str!("../shaders/sprite.metal");
#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: usize,
    height: usize,
    depth: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Origin {
    x: usize,
    y: usize,
    z: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CgSize {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Clear {
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
}
fn size(w: u32, h: u32) -> Size {
    Size {
        width: w as usize,
        height: h as usize,
        depth: 1,
    }
}
const ORIGIN: Origin = Origin { x: 0, y: 0, z: 0 };
fn ns(t: Duration) -> u64 {
    t.as_nanos().min(u128::from(u64::MAX)) as u64
}
// Cached once. The hot encoder sends only these resolved selectors.
macro_rules! selectors {($($field:ident:$name:literal),*$(,)?)=>{struct Sels{$($field:Sel,)*}impl Sels{fn new()->Self{Self{$($field:objc::sel($name),)*}}}};}
selectors! {
    command:c"commandBuffer",status:c"status",commit:c"commit",wait:c"waitUntilCompleted",error:c"error",gpu_start:c"GPUStartTime",gpu_end:c"GPUEndTime",
    encode:c"renderCommandEncoderWithDescriptor:",blit:c"blitCommandEncoder",end:c"endEncoding",present:c"presentDrawable:",
    drawable:c"nextDrawable",texture:c"texture",set_texture:c"setTexture:",clear:c"setClearColor:",
    pipeline:c"setRenderPipelineState:",vbuffer:c"setVertexBuffer:offset:atIndex:",offset:c"setVertexBufferOffset:atIndex:",vbytes:c"setVertexBytes:length:atIndex:",
    ftexture:c"setFragmentTexture:atIndex:",fsampler:c"setFragmentSamplerState:atIndex:",winding:c"setFrontFacingWinding:",cull:c"setCullMode:",
    draw:c"drawPrimitives:vertexStart:vertexCount:instanceCount:",indexed:c"drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:",
    read:c"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
    write:c"copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
    contents:c"contents",width:c"width",height:c"height",size:c"setDrawableSize:",vsync:c"setDisplaySyncEnabled:",
}
#[path = "scene_metal.rs"]
mod scene_metal;
pub use scene_metal::SceneRenderer;
#[path = "presentation_metal.rs"]
mod presentation_metal;
use presentation_metal::{Acquirer, DrawableLease, Feedback};
struct Store {
    buffer: Obj,
    contents: *mut u8,
    capacity: usize,
}
impl Store {
    fn new(device: Id, bytes: usize, s: &Sels) -> Result<Self> {
        let buffer = unsafe {
            Obj::owned(
                send2(
                    device,
                    objc::sel(c"newBufferWithLength:options:"),
                    bytes,
                    SHARED,
                ),
                "shared Metal buffer",
            )?
        };
        let contents: *mut u8 = unsafe { send0(buffer.id(), s.contents) };
        if contents.is_null() {
            return Err(Error::Unavailable("shared buffer mapping"));
        }
        // Touch allocation during init, never page-warm on the draw path.
        unsafe {
            ptr::write_bytes(contents, 0, bytes);
        }
        Ok(Self {
            buffer,
            contents,
            capacity: bytes,
        })
    }
}
struct Slot {
    sprites: Store,
    target: Option<Obj>,
    command: Option<Obj>,
    serial: u64,
}
struct Pass {
    descriptor: Obj,
    color: Id,
}
impl Pass {
    fn new() -> Result<Self> {
        unsafe {
            let p = Obj::retained(
                send0(
                    objc::class(c"MTLRenderPassDescriptor")?,
                    objc::sel(c"renderPassDescriptor"),
                ),
                "render pass",
            )?;
            let colors: Id = send0(p.id(), objc::sel(c"colorAttachments"));
            let color: Id = send1(colors, objc::sel(c"objectAtIndexedSubscript:"), 0usize);
            if color.is_null() {
                return Err(Error::Unavailable("render pass color attachment"));
            }
            send1::<(), _>(color, objc::sel(c"setLoadAction:"), 2usize); // Clear
            send1::<(), _>(color, objc::sel(c"setStoreAction:"), 1usize); // Store
            Ok(Self {
                descriptor: p,
                color,
            })
        }
    }
}
enum Surface {
    Offscreen,
    View {
        layer: Obj,
        view: Obj,
        worker: Option<Acquirer>,
        feedback: Option<Feedback>,
    },
}
impl Surface {
    fn layer(&self) -> Option<Id> {
        match self {
            Self::Offscreen => None,
            Self::View { layer, .. } => Some(layer.id()),
        }
    }
    fn set_size(&self, w: u32, h: u32, s: &Sels) {
        self.quiesce();
        if let Some(l) = self.layer() {
            unsafe {
                send1::<(), _>(
                    l,
                    s.size,
                    CgSize {
                        width: w.max(1) as f64,
                        height: h.max(1) as f64,
                    },
                );
            }
        }
    }
    fn begin_acquire(&self) {
        if let Self::View {
            worker: Some(w), ..
        } = self
        {
            w.begin();
        }
    }
    fn acquire(
        &self,
        deadline: Instant,
        wait: WaitMode,
        s: &Sels,
    ) -> std::result::Result<DrawableLease, DeferredReason> {
        match self {
            Self::Offscreen => Ok(DrawableLease::direct(ptr::null_mut())),
            Self::View {
                worker: Some(w), ..
            } => w.take(deadline, wait),
            Self::View { layer, .. } => {
                let d: Id = unsafe { send0(layer.id(), s.drawable) };
                if d.is_null() {
                    Err(DeferredReason::DrawableUnavailable)
                } else {
                    Ok(DrawableLease::direct(d))
                }
            }
        }
    }
    fn has_worker(&self) -> bool {
        matches!(
            self,
            Self::View {
                worker: Some(_),
                ..
            }
        )
    }
    fn register_present(&self, drawable: Id, serial: u64) {
        if let Self::View {
            feedback: Some(f), ..
        } = self
        {
            f.register(drawable, serial);
        }
    }
    fn acquire_stats(&self) -> AcquireStats {
        if let Self::View {
            worker: Some(w), ..
        } = self
        {
            w.stats()
        } else {
            AcquireStats::default()
        }
    }
    fn poll_presented(&self, out: &mut [PresentedSample]) -> PresentationStats {
        if let Self::View {
            feedback: Some(f), ..
        } = self
        {
            f.poll(out)
        } else {
            PresentationStats::default()
        }
    }
    fn quiesce(&self) {
        if let Self::View {
            worker: Some(w), ..
        } = self
        {
            w.quiesce();
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        if let Self::View {
            layer,
            view,
            worker,
            ..
        } = self
        {
            // The worker must have left nextDrawable and released its retained
            // layer/drawable before AppKit detaches the layer.
            drop(worker.take());
            unsafe {
                let bound: Id = send0(view.id(), objc::sel(c"layer"));
                if bound == layer.id() {
                    send1::<(), _>(
                        view.id(),
                        objc::sel(c"setLayer:"),
                        ptr::null_mut::<c_void>(),
                    );
                }
            }
        }
    }
}
fn new_texture(device: Id, w: u32, h: u32, format: usize, usage: usize) -> Result<Obj> {
    unsafe {
        let c = objc::class(c"MTLTextureDescriptor")?;
        let d: Id = send4(
            c,
            objc::sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
            format,
            w as usize,
            h as usize,
            0u8,
        );
        if d.is_null() {
            return Err(Error::Unavailable("texture descriptor"));
        }
        send1::<(), _>(d, objc::sel(c"setStorageMode:"), PRIVATE);
        send1::<(), _>(d, objc::sel(c"setUsage:"), usage);
        Obj::owned(
            send1(device, objc::sel(c"newTextureWithDescriptor:"), d),
            "Metal texture",
        )
    }
}
fn row_bytes(w: u32) -> Result<usize> {
    (w as usize)
        .checked_mul(4)
        .and_then(|n| n.checked_add(255))
        .map(|n| n & !255)
        .ok_or(Error::Invalid("texture row size"))
}
fn check_command(c: Id, s: &Sels) -> Result<()> {
    let status: usize = unsafe { send0(c, s.status) };
    if status == COMPLETED {
        Ok(())
    } else if status == FAILED {
        Err(objc::error(unsafe { send0(c, s.error) }))
    } else {
        Err(Error::Unavailable("command did not complete"))
    }
}
fn command(queue: Id, s: &Sels) -> Result<Id> {
    let c: Id = unsafe { send0(queue, s.command) };
    if c.is_null() {
        Err(Error::Unavailable("Metal command buffer"))
    } else {
        Ok(c)
    }
}
fn encoder(cmd: Id, s: &Sels) -> Result<Id> {
    let blit: Id = unsafe { send0(cmd, s.blit) };
    if blit.is_null() {
        Err(Error::Unavailable("Metal blit encoder"))
    } else {
        Ok(blit)
    }
}
fn upload_atlas(device: Id, queue: Id, atlas: &Atlas<'_>, s: &Sels) -> Result<Obj> {
    let texture = new_texture(device, atlas.width, atlas.height, RGBA8, SHADER_READ)?;
    let row = row_bytes(atlas.width)?;
    let bytes = row
        .checked_mul(atlas.height as usize)
        .filter(|&n| n <= isize::MAX as usize)
        .ok_or(Error::Invalid("atlas staging size"))?;
    let staging = Store::new(device, bytes, s)?;
    let source_row = atlas.width as usize * 4;
    for y in 0..atlas.height as usize {
        unsafe {
            ptr::copy_nonoverlapping(
                atlas.rgba.as_ptr().add(y * source_row),
                staging.contents.add(y * row),
                source_row,
            );
        }
    }
    let cmd = command(queue, s)?;
    let blit = encoder(cmd, s)?;
    unsafe {
        send9::<(), _, _, _, _, _, _, _, _, _>(
            blit,
            s.write,
            staging.buffer.id(),
            0usize,
            row,
            bytes,
            size(atlas.width, atlas.height),
            texture.id(),
            0usize,
            0usize,
            ORIGIN,
        );
        send0::<()>(blit, s.end);
        send0::<()>(cmd, s.commit);
        send0::<()>(cmd, s.wait);
    }
    check_command(cmd, s)?;
    Ok(texture)
}
fn pipeline(device: Id, vertex: Id, fragment: Id, blend: Blend) -> Result<Obj> {
    pipeline_variant(device, vertex, fragment, Some(blend), false, true)
}
fn pipeline_variant(
    device: Id,
    vertex: Id,
    fragment: Id,
    blend: Option<Blend>,
    depth: bool,
    alpha: bool,
) -> Result<Obj> {
    unsafe {
        let desc = objc::new_object(c"MTLRenderPipelineDescriptor")?;
        let d = desc.id();
        send1::<(), _>(d, objc::sel(c"setVertexFunction:"), vertex);
        if !fragment.is_null() {
            send1::<(), _>(d, objc::sel(c"setFragmentFunction:"), fragment);
        }
        if depth {
            send1::<(), _>(d, objc::sel(c"setDepthAttachmentPixelFormat:"), 252usize);
        }
        let a: Id = send0(d, objc::sel(c"colorAttachments"));
        let a: Id = send1(a, objc::sel(c"objectAtIndexedSubscript:"), 0usize);
        if a.is_null() {
            return Err(Error::Unavailable("pipeline color attachment"));
        }
        send1::<(), _>(a, objc::sel(c"setPixelFormat:"), BGRA8);
        if blend.is_none() || !alpha {
            send1::<(), _>(
                a,
                objc::sel(c"setWriteMask:"),
                if blend.is_some() { 14usize } else { 0 },
            );
        }
        // Native Metal's existing blend contract, including its alpha factors.
        if let Some(blend) = blend {
            let (src, dst, op, sa, da, oa): (usize, usize, usize, usize, usize, usize) = match blend
            {
                Blend::Alpha => (4, 5, 0, 4, 5, 0),
                Blend::Add => (4, 1, 0, 4, 1, 0),
                Blend::Multiply => (6, 0, 0, 8, 0, 0),
                Blend::Subtract => (1, 1, 2, 1, 1, 2),
                Blend::NoEffect => (0, 1, 0, 0, 1, 0),
            };
            send1::<(), _>(a, objc::sel(c"setBlendingEnabled:"), 1u8);
            for (selector, value) in [
                (c"setSourceRGBBlendFactor:", src),
                (c"setDestinationRGBBlendFactor:", dst),
                (c"setRgbBlendOperation:", op),
                (c"setSourceAlphaBlendFactor:", sa),
                (c"setDestinationAlphaBlendFactor:", da),
                (c"setAlphaBlendOperation:", oa),
            ] {
                send1::<(), _>(a, objc::sel(selector), value);
            }
        }
        let mut error = ptr::null_mut::<c_void>();
        let p: Id = send2(
            device,
            objc::sel(c"newRenderPipelineStateWithDescriptor:error:"),
            d,
            &mut error as *mut Id,
        );
        if p.is_null() {
            Err(objc::error(error))
        } else {
            Obj::owned(p, "pipeline")
        }
    }
}
fn sampler(device: Id, c: Config) -> Result<Obj> {
    unsafe {
        let desc = objc::new_object(c"MTLSamplerDescriptor")?;
        let filter = match c.filter {
            Filter::Nearest => 0usize,
            Filter::Linear => 1,
        };
        let wrap = match c.wrap {
            Wrap::Clamp => 0usize,
            Wrap::Repeat => 2,
        };
        for (selector, value) in [
            (c"setMinFilter:", filter),
            (c"setMagFilter:", filter),
            (c"setMipFilter:", 0usize),
            (c"setSAddressMode:", wrap),
            (c"setTAddressMode:", wrap),
        ] {
            send1::<(), _>(desc.id(), objc::sel(selector), value);
        }
        Obj::owned(
            send1(
                device,
                objc::sel(c"newSamplerStateWithDescriptor:"),
                desc.id(),
            ),
            "sampler",
        )
    }
}
fn attach(device: Id, view: Id, scale: f64, c: Config, s: &Sels) -> Result<Surface> {
    if view.is_null() || !scale.is_finite() || scale <= 0. {
        return Err(Error::Invalid("NSView or scale"));
    }
    unsafe {
        // Link QuartzCore and require the layer class at runtime.
        let _ = CACurrentMediaTime();
        let layer = Obj::retained(
            send0(objc::class(c"CAMetalLayer")?, objc::sel(c"layer")),
            "CAMetalLayer",
        )?;
        let l = layer.id();
        send1::<(), _>(l, objc::sel(c"setDevice:"), device);
        send1::<(), _>(l, objc::sel(c"setPixelFormat:"), BGRA8);
        send1::<(), _>(l, objc::sel(c"setFramebufferOnly:"), u8::from(!c.capture));
        send1::<(), _>(l, objc::sel(c"setPresentsWithTransaction:"), 0u8);
        send1::<(), _>(l, objc::sel(c"setContentsScale:"), scale);
        let drawables = objc::sel(c"setMaximumDrawableCount:");
        if objc::responds(l, drawables) {
            send1::<(), _>(l, drawables, c.drawables);
        } else if c.drawables != 3 {
            return Err(Error::Unavailable("drawable count configuration"));
        }
        let timeout = objc::sel(c"setAllowsNextDrawableTimeout:");
        if objc::responds(l, timeout) {
            send1::<(), _>(l, timeout, 1u8);
        } else if c.acquire != AcquireMode::Direct {
            return Err(Error::Unavailable(
                "drawable timeout capability for worker acquisition",
            ));
        }
        if objc::responds(l, s.vsync) {
            send1::<(), _>(l, s.vsync, u8::from(c.vsync));
        } else if !c.vsync {
            return Err(Error::Unavailable("unsynchronized Metal layer"));
        }
        let worker = if c.acquire == AcquireMode::Direct {
            None
        } else {
            Some(Acquirer::new(l)?)
        };
        let feedback = c.present_feedback.then(Feedback::new);
        let view = Obj::retained(view, "NSView")?;
        send1::<(), _>(view.id(), objc::sel(c"setWantsLayer:"), 1u8);
        send1::<(), _>(view.id(), objc::sel(c"setLayer:"), l);
        let surface = Surface::View {
            layer,
            view,
            worker,
            feedback,
        };
        surface.set_size(c.width, c.height, s);
        Ok(surface)
    }
}
struct Capture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}
/// Single-owner Metal context. All encoder calls and NSView changes must
/// stay on the creating/main thread. Driver submission and display queues
/// are distinct; a completed command buffer proves buffer reuse, not scanout.
pub struct Renderer {
    surface: Surface,
    device: Obj,
    queue: Obj,
    sels: Sels,
    config: Config,
    device_name: String,
    atlas: Obj,
    sampler: Obj,
    indices: Obj,
    pipelines: [Obj; 5],
    pass: Pass,
    slots: Vec<Slot>,
    next: usize,
    serial: u64,
    capture: Option<Capture>,
    poisoned: bool,
    _thread: PhantomData<Rc<()>>,
}
impl Renderer {
    pub fn new_offscreen(c: Config, atlas: &Atlas<'_>) -> Result<Self> {
        Self::new(c, atlas, None)
    }
    /// Attach to a caller-owned native view; no window wrapper dependency.
    /// # Safety
    /// `view` must be a live NSView on the AppKit main thread, exclusively
    /// dedicated to this renderer's layer until drop. The caller retains the
    /// enclosing window and must continue to drive the AppKit event loop.
    pub unsafe fn new_view(
        view: *mut c_void,
        scale: f64,
        c: Config,
        atlas: &Atlas<'_>,
    ) -> Result<Self> {
        Self::new(c, atlas, Some((view, scale)))
    }
    fn new(c: Config, atlas: &Atlas<'_>, view: Option<(Id, f64)>) -> Result<Self> {
        let bytes = validate_config(c, atlas)?;
        let _pool = Pool::new();
        let s = Sels::new();
        let device = unsafe { Obj::owned(MTLCreateSystemDefaultDevice(), "Metal device")? };
        let d = device.id();
        let name = objc::describe(unsafe { send0(d, objc::sel(c"name")) });
        let queue = unsafe {
            Obj::owned(
                send1(
                    d,
                    objc::sel(c"newCommandQueueWithMaxCommandBufferCount:"),
                    c.slots,
                ),
                "Metal command queue",
            )?
        };
        let atlas = upload_atlas(d, queue.id(), atlas, &s)?;
        let options = objc::new_object(c"MTLCompileOptions")?;
        let mut error = ptr::null_mut::<c_void>();
        let source = objc::string(SHADER)?;
        let library: Id = unsafe {
            send3(
                d,
                objc::sel(c"newLibraryWithSource:options:error:"),
                source,
                options.id(),
                &mut error as *mut Id,
            )
        };
        if library.is_null() {
            return Err(objc::error(error));
        }
        let library = unsafe { Obj::owned(library, "shader library")? };
        let name_str = match c.geometry {
            Geometry::Indexed => "sprite_indexed_vertex",
            Geometry::NonIndexed => "sprite_native_vertex",
        };
        let function = |name: &str| -> Result<Obj> {
            unsafe {
                Obj::owned(
                    send1(
                        library.id(),
                        objc::sel(c"newFunctionWithName:"),
                        objc::string(name)?,
                    ),
                    "Metal shader function",
                )
            }
        };
        let vertex = function(name_str)?;
        let fragment = function("sprite_fragment")?;
        let mut pipelines = Vec::with_capacity(5);
        for blend in Blend::ALL {
            pipelines.push(pipeline(d, vertex.id(), fragment.id(), blend)?);
        }
        let pipelines: [Obj; 5] = pipelines.try_into().ok().expect("five blend pipelines");
        let sampler = sampler(d, c)?;
        let indices = unsafe {
            Obj::owned(
                send3(
                    d,
                    objc::sel(c"newBufferWithBytes:length:options:"),
                    INDEX.as_ptr().cast::<c_void>(),
                    size_of_val(&INDEX),
                    SHARED,
                ),
                "quad indices",
            )?
        };
        let pass = Pass::new()?;
        let surface = if let Some((view, scale)) = view {
            attach(d, view, scale, c, &s)?
        } else {
            Surface::Offscreen
        };
        let mut slots = Vec::with_capacity(c.slots);
        for _ in 0..c.slots {
            slots.push(Slot {
                sprites: Store::new(d, bytes, &s)?,
                target: if surface.layer().is_none() && c.width != 0 && c.height != 0 {
                    Some(new_texture(d, c.width, c.height, BGRA8, RENDER_TARGET)?)
                } else {
                    None
                },
                command: None,
                serial: 0,
            });
        }
        Ok(Self {
            surface,
            device,
            queue,
            sels: s,
            config: c,
            device_name: name,
            atlas,
            sampler,
            indices,
            pipelines,
            pass,
            slots,
            next: 0,
            serial: 0,
            capture: None,
            poisoned: false,
            _thread: PhantomData,
        })
    }
    pub fn device(&self) -> &str {
        &self.device_name
    }
    pub fn acquire_stats(&self) -> AcquireStats {
        self.surface.acquire_stats()
    }
    /// Optional late preflight: start the one worker request while the
    /// caller builds its next scene. Never queues a frame or waits in Metal.
    /// Direct/offscreen/suspended rendering makes this a no-op.
    pub fn prepare_drawable(&self) {
        if self.config.width != 0
            && self.config.height != 0
            && !self.poisoned
            && self.surface.has_worker()
            && self.slots[self.next].command.as_ref().is_none_or(
                |cmd| unsafe { send0::<usize>(cmd.id(), self.sels.status) } == COMPLETED,
            )
        {
            self.surface.begin_acquire();
        }
    }
    pub fn poll_presented(&self, out: &mut [PresentedSample]) -> PresentationStats {
        self.surface.poll_presented(out)
    }
    pub fn take_capture(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        self.capture.take().map(|c| (c.width, c.height, c.rgba))
    }
    pub fn set_vsync(&mut self, enabled: bool) -> Result<()> {
        if let Some(l) = self.surface.layer() {
            if !objc::responds(l, self.sels.vsync) {
                return Err(Error::Unavailable("Metal VSync"));
            }
            self.surface.quiesce();
            unsafe {
                send1::<(), _>(l, self.sels.vsync, u8::from(enabled));
            }
        }
        self.config.vsync = enabled;
        Ok(())
    }
    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        if extent_bytes(w, h).is_none() {
            return Err(Error::Invalid("extent"));
        }
        if (w, h) == (self.config.width, self.config.height) {
            return Ok(());
        }
        if self.surface.layer().is_none() {
            self.wait_idle()?;
            let _pool = Pool::new();
            // Allocate all replacement targets before touching the live set.
            let targets = (0..self.slots.len())
                .map(|_| {
                    if w != 0 && h != 0 {
                        new_texture(self.device.id(), w, h, BGRA8, RENDER_TARGET).map(Some)
                    } else {
                        Ok(None)
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            for (slot, target) in self.slots.iter_mut().zip(targets) {
                slot.target = target;
            }
        }
        self.surface.set_size(w, h, &self.sels);
        self.config.width = w;
        self.config.height = h;
        Ok(())
    }
    pub fn wait_idle(&mut self) -> Result<()> {
        let _pool = Pool::new();
        let mut result = Ok(());
        for slot in &mut self.slots {
            if let Some(cmd) = slot.command.take() {
                unsafe {
                    send0::<()>(cmd.id(), self.sels.wait);
                }
                if let Err(e) = check_command(cmd.id(), &self.sels) {
                    self.poisoned = true;
                    if result.is_ok() {
                        result = Err(e);
                    }
                }
            }
        }
        self.surface.quiesce();
        result
    }
    /// Submit one current scene. `deadline` bounds the upload-slot wait
    /// and, with a worker policy, drawable acquisition. A busy slot returns
    /// Deferred without touching its in-flight data. Direct nextDrawable and
    /// other driver calls can still block. Submission is not scanout.
    /// Capture is synchronous and deliberately outside the latency policy.
    pub fn draw(
        &mut self,
        frame: &Frame<'_>,
        deadline: Instant,
        capture: bool,
    ) -> Result<FrameOutcome> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let count = validate_frame(frame, self.config.max_sprites)?;
        if capture && self.surface.layer().is_some() && !self.config.capture {
            return Err(Error::Invalid("window capture not enabled"));
        }
        if self.config.width == 0 || self.config.height == 0 {
            return Ok(FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                wait_ns: 0,
                acquire_ns: 0,
            });
        }
        let _pool = Pool::new();
        let s = &self.sels;
        let i = self.next;
        let slot = &mut self.slots[i];
        let start = Instant::now();
        let mut retired_gpu_ns = None;
        let mut retired_serial = None;
        if let Some(cmd) = &slot.command {
            match retire(cmd.id(), s, deadline, self.config.wait) {
                Ok(true) => {}
                Ok(false) => {
                    return Ok(FrameOutcome::Deferred {
                        reason: DeferredReason::GpuBusy,
                        wait_ns: ns(start.elapsed()),
                        acquire_ns: 0,
                    });
                }
                Err(e) => {
                    self.poisoned = true;
                    return Err(e);
                }
            }
            if self.config.gpu_timing
                && objc::responds(cmd.id(), s.gpu_start)
                && objc::responds(cmd.id(), s.gpu_end)
            {
                let a: f64 = unsafe { send0(cmd.id(), s.gpu_start) };
                let b: f64 = unsafe { send0(cmd.id(), s.gpu_end) };
                if a > 0. && b >= a {
                    retired_gpu_ns = Some(((b - a) * 1e9) as u64);
                }
            }
            retired_serial = Some(slot.serial);
            slot.command = None;
        }
        let wait_ns = ns(start.elapsed());
        // Do not acquire a drawable while still blocked on an in-use upload
        // slot. A preflight requests only if that slot is already retired.
        self.surface.begin_acquire();
        let serial = self
            .serial
            .checked_add(1)
            .ok_or(Error::Invalid("serial overflow"))?;
        let start = Instant::now();
        unsafe {
            ptr::copy_nonoverlapping(
                frame.sprites.as_ptr().cast::<u8>(),
                slot.sprites.contents,
                size_of_val(frame.sprites),
            );
        }
        let upload_ns = ns(start.elapsed());
        let start = Instant::now();
        let lease = match self.surface.acquire(deadline, self.config.wait, s) {
            Ok(lease) => lease,
            Err(reason) => {
                return Ok(FrameOutcome::Deferred {
                    reason,
                    wait_ns,
                    acquire_ns: ns(start.elapsed()),
                });
            }
        };
        let drawable = lease.id();
        let drawable_worker_ns = lease.worker_ns;
        let drawable_held_ns = lease.held_ns;
        let color: Id = if drawable.is_null() {
            slot.target
                .as_ref()
                .ok_or(Error::Unavailable("offscreen target"))?
                .id()
        } else {
            unsafe { send0(drawable, s.texture) }
        };
        if color.is_null() {
            return Err(Error::Unavailable("drawable texture"));
        }
        let acquire_ns = ns(start.elapsed());
        let start = Instant::now();
        let cmd = command(self.queue.id(), s)?;
        let c = frame.clear;
        unsafe {
            send1::<(), _>(self.pass.color, s.set_texture, color);
            send1::<(), _>(
                self.pass.color,
                s.clear,
                Clear {
                    red: c[0] as f64,
                    green: c[1] as f64,
                    blue: c[2] as f64,
                    alpha: c[3] as f64,
                },
            );
        }
        let enc: Id = unsafe { send1(cmd, s.encode, self.pass.descriptor.id()) };
        unsafe {
            send1::<(), _>(self.pass.color, s.set_texture, ptr::null_mut::<c_void>());
        }
        if enc.is_null() {
            return Err(Error::Unavailable("Metal render encoder"));
        }
        if !frame.runs.is_empty() {
            unsafe {
                send1::<(), _>(enc, s.winding, 1usize);
                send1::<(), _>(enc, s.cull, 2usize);
                send2::<(), _, _>(enc, s.ftexture, self.atlas.id(), 0usize);
                send2::<(), _, _>(enc, s.fsampler, self.sampler.id(), 0usize);
            }
        }
        let mut last_blend = None;
        let mut last_camera = None;
        let mut last_base = None;
        for r in frame.runs {
            if r.count == 0 {
                continue;
            }
            unsafe {
                if last_blend != Some(r.blend) {
                    send1::<(), _>(enc, s.pipeline, self.pipelines[r.blend as usize].id());
                    last_blend = Some(r.blend);
                }
                let base = r.first as usize * size_of::<Sprite>();
                if last_base.is_none() {
                    send3::<(), _, _, _>(enc, s.vbuffer, slot.sprites.buffer.id(), base, 0usize);
                } else if last_base != Some(base) {
                    send2::<(), _, _>(enc, s.offset, base, 0usize);
                }
                last_base = Some(base);
                let camera = if usize::from(r.camera) < frame.cameras.len() {
                    usize::from(r.camera)
                } else {
                    usize::MAX
                };
                if last_camera != Some(camera) {
                    let matrix = frame.cameras.get(camera).unwrap_or(&frame.projection);
                    send3::<(), _, _, _>(
                        enc,
                        s.vbytes,
                        matrix.as_ptr().cast::<c_void>(),
                        size_of_val(matrix),
                        1usize,
                    );
                    last_camera = Some(camera);
                }
                if self.config.geometry == Geometry::Indexed {
                    send6::<(), _, _, _, _, _, _>(
                        enc,
                        s.indexed,
                        TRIANGLE,
                        6usize,
                        UINT16,
                        self.indices.id(),
                        0usize,
                        r.count as usize,
                    );
                } else {
                    send4::<(), _, _, _, _>(
                        enc,
                        s.draw,
                        TRIANGLE,
                        0usize,
                        6usize,
                        r.count as usize,
                    );
                }
            }
        }
        unsafe {
            send0::<()>(enc, s.end);
        }
        let screenshot = if capture {
            let w: usize = unsafe { send0(color, s.width) };
            let h: usize = unsafe { send0(color, s.height) };
            let w = u32::try_from(w).map_err(|_| Error::Invalid("capture extent"))?;
            let h = u32::try_from(h).map_err(|_| Error::Invalid("capture extent"))?;
            let row = row_bytes(w)?;
            let bytes = row
                .checked_mul(h as usize)
                .filter(|&v| v <= isize::MAX as usize)
                .ok_or(Error::Invalid("readback size"))?;
            let staging = Store::new(self.device.id(), bytes, s)?;
            let blit = encoder(cmd, s)?;
            unsafe {
                send9::<(), _, _, _, _, _, _, _, _, _>(
                    blit,
                    s.read,
                    color,
                    0usize,
                    0usize,
                    ORIGIN,
                    size(w, h),
                    staging.buffer.id(),
                    0usize,
                    row,
                    bytes,
                );
                send0::<()>(blit, s.end);
            }
            Some((staging, w, h, row))
        } else {
            None
        };
        let record_ns = ns(start.elapsed());
        let start = Instant::now();
        let retained = unsafe { Obj::retained(cmd, "in-flight command")? };
        if !drawable.is_null() {
            self.surface.register_present(drawable, serial);
        }
        unsafe {
            if !drawable.is_null() {
                send1::<(), _>(cmd, s.present, drawable);
            }
            send0::<()>(cmd, s.commit);
        }
        slot.command = Some(retained);
        slot.serial = serial;
        self.serial = serial;
        self.next = (i + 1) % self.slots.len();
        drop(lease);
        let submit_ns = ns(start.elapsed());
        if let Some((staging, w, h, row)) = screenshot {
            unsafe {
                send0::<()>(cmd, s.wait);
            }
            if let Err(e) = check_command(cmd, s) {
                self.poisoned = true;
                return Err(e);
            }
            let mut rgba = vec![0; extent_bytes(w, h).ok_or(Error::Invalid("capture dimensions"))?];
            for y in 0..h as usize {
                let src = unsafe {
                    std::slice::from_raw_parts(staging.contents.add(y * row), w as usize * 4)
                };
                let dst = &mut rgba[y * w as usize * 4..(y + 1) * w as usize * 4];
                for (s, d) in src
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst.as_chunks_mut::<4>().0)
                {
                    d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
                }
            }
            self.capture = Some(Capture {
                width: w,
                height: h,
                rgba,
            });
        }
        Ok(FrameOutcome::Submitted(FrameReport {
            serial,
            slot: i,
            sprites: count,
            vertices: count.saturating_mul(4),
            wait_ns,
            upload_ns,
            acquire_ns,
            drawable_worker_ns,
            drawable_held_ns,
            record_ns,
            submit_ns,
            retired_serial,
            retired_gpu_ns,
        }))
    }
}
fn retire(cmd: Id, s: &Sels, deadline: Instant, mode: WaitMode) -> Result<bool> {
    let start = Instant::now();
    loop {
        match unsafe { send0::<usize>(cmd, s.status) } {
            COMPLETED => return Ok(true),
            FAILED => return Err(objc::error(unsafe { send0(cmd, s.error) })),
            _ => {}
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(false);
        }
        if mode == WaitMode::Adaptive
            && now.duration_since(start) >= Duration::from_micros(30)
            && deadline.saturating_duration_since(now) > Duration::from_micros(200)
        {
            std::thread::sleep(Duration::from_micros(25));
        } else {
            core::hint::spin_loop();
        }
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        let _ = self.wait_idle();
    }
}
