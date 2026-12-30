//! Independent single-thread D3D11 recorder, bounded slot reuse and DXGI
//! presentation. No other thread can own or use the context.
use crate::{abi::*, *};
use std::{ffi::c_void, marker::PhantomData, ptr, rc::Rc, time::Instant};

#[path = "scene_d3d.rs"]
mod scene_d3d;
pub use scene_d3d::SceneRenderer;

const VS_INDEXED: &[u8] = include_bytes!("../shaders/vs_indexed.dxbc");
const VS_STRIP: &[u8] = include_bytes!("../shaders/vs_strip.dxbc");
const PS: &[u8] = include_bytes!("../shaders/ps_main.dxbc");
const CLEAR: [f32; 4] = [0., 0., 0., 1.];
const INDICES: [u16; 6] = [0, 1, 2, 2, 3, 0];

fn create_device(c: Config) -> Result<(Com, Com, u32)> {
    let levels = [0xb100, 0xb000, 0xa100, 0xa000]; // 11.1,11.0,10.1,10.0
    let flags = 1 | 0x20 | if c.debug { 2 } else { 0 }; // SINGLETHREADED, BGRA_SUPPORT, DEBUG
    let first = levels
        .iter()
        .position(|&l| l <= c.max_feature_level)
        .ok_or(Error::Invalid("feature level"))?;
    let mut start = first;
    loop {
        let list = &levels[start..];
        let (mut device, mut ctx, mut level) = (ptr::null_mut(), ptr::null_mut(), 0);
        let hr = unsafe {
            D3D11CreateDevice(
                ptr::null_mut(),
                if c.warp { 5 } else { 1 },
                ptr::null_mut(),
                flags,
                list.as_ptr(),
                list.len() as u32,
                7,
                &mut device,
                &mut level,
                &mut ctx,
            )
        };
        let d = unsafe { Com::owned(device) };
        let context = unsafe { Com::owned(ctx) };
        if hr == E_INVALIDARG && start == 0 {
            start = 1;
            continue;
        }
        check("D3D11CreateDevice", hr)?;
        return Ok((
            d.ok_or(Error::Unavailable("D3D11 device"))?,
            context.ok_or(Error::Unavailable("D3D11 immediate context"))?,
            level,
        ));
    }
}
fn adapter(device: &Com) -> Result<(Com, Com, String)> {
    let dx = device.query(&DXGI_DEVICE)?;
    let adapter = Com::make(
        "IDXGIDevice::GetAdapter",
        |out| call!(dx,7,(*mut Raw)->Hr,out),
    )?;
    let mut desc: AdapterDesc = unsafe { std::mem::zeroed() };
    check(
        "IDXGIAdapter::GetDesc",
        call!(adapter,8,(*mut AdapterDesc)->Hr,&mut desc),
    )?;
    let n = desc
        .description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.description.len());
    let label = String::from_utf16_lossy(&desc.description[..n]);
    let factory = Com::make(
        "IDXGIAdapter::GetParent",
        |out| call!(adapter,6,(*const Guid,*mut Raw)->Hr,&FACTORY,out),
    )?;
    Ok((dx, factory, label))
}
fn tearing_supported(factory: &Com) -> bool {
    let Ok(f) = factory.query(&FACTORY5) else {
        return false;
    };
    let mut enabled = 0i32;
    call!(f,28,(u32,Raw,u32)->Hr,0,(&mut enabled as *mut i32).cast(),4) >= 0 && enabled != 0
}

struct WindowSurface {
    chain: Com,
    latency: Option<Handle>,
    timer: Option<WaitTimer>,
    flags: u32,
    permit: bool,
    occluded: bool,
    allow_tearing: bool,
    capabilities: Capabilities,
}
impl WindowSurface {
    fn new(
        device: &Com,
        dx: &Com,
        factory: &Com,
        hwnd: Raw,
        c: Config,
        level: u32,
    ) -> Result<Self> {
        let tear = c.tearing && tearing_supported(factory);
        let mut chosen = None;
        // Auto deliberately tries only known capability fallbacks; genuine
        // device loss / allocation errors are not masked by a new path.
        if c.swap_effect != SwapEffect::Discard {
            match factory.query(&FACTORY2) {
                Ok(f) => {
                    let effects = match c.swap_effect {
                        SwapEffect::Auto => {
                            &[SwapEffect::FlipDiscard, SwapEffect::FlipSequential][..]
                        }
                        SwapEffect::FlipDiscard => &[SwapEffect::FlipDiscard][..],
                        SwapEffect::FlipSequential => &[SwapEffect::FlipSequential][..],
                        SwapEffect::Discard => unreachable!(),
                    };
                    'choose: for &effect in effects {
                        let base = if tear { FLAG_TEARING } else { 0 };
                        let wanted = base | if c.waitable { FLAG_WAITABLE } else { 0 };
                        // Windows 8/8.1 and 10 capability differences.
                        for (i, flags) in [wanted, base, 0].into_iter().enumerate() {
                            if (i == 1 && flags == wanted)
                                || (i == 2 && (flags == wanted || flags == base))
                            {
                                continue;
                            }
                            let desc = SwapDesc1 {
                                width: c.width.max(1),
                                height: c.height.max(1),
                                format: RGBA8,
                                stereo: 0,
                                sample: SampleDesc {
                                    count: 1,
                                    quality: 0,
                                },
                                usage: BIND_RENDER_TARGET,
                                count: c.buffers,
                                scaling: 0,
                                effect: if effect == SwapEffect::FlipDiscard {
                                    4
                                } else {
                                    3
                                },
                                alpha: 3,
                                flags,
                            };
                            match Com::make("IDXGIFactory2::CreateSwapChainForHwnd", |out| {
                                call!(f,15,(Raw,Raw,*const SwapDesc1,*const c_void,Raw,*mut Raw)->Hr,
                                    device.raw(),hwnd,&desc,ptr::null(),ptr::null_mut(),out)
                            }) {
                                Ok(chain) => {
                                    chosen = Some((chain, effect, flags));
                                    break 'choose;
                                }
                                Err(e) if unsupported(&e) => {}
                                Err(e) => return Err(e),
                            }
                        }
                    }
                }
                Err(e) if unsupported(&e) => {}
                Err(e) => return Err(e),
            }
        }
        let (chain, effect, flags) = match chosen {
            Some(x) => x,
            None if matches!(c.swap_effect, SwapEffect::Auto | SwapEffect::Discard) => {
                let desc = SwapDesc {
                    mode: ModeDesc {
                        width: c.width.max(1),
                        height: c.height.max(1),
                        format: RGBA8,
                        ..Default::default()
                    },
                    sample: SampleDesc {
                        count: 1,
                        quality: 0,
                    },
                    usage: BIND_RENDER_TARGET,
                    count: c.buffers,
                    hwnd,
                    windowed: 1,
                    effect: 0,
                    flags: 0,
                };
                let chain = Com::make(
                    "IDXGIFactory::CreateSwapChain",
                    |out| call!(factory,10,(Raw,*const SwapDesc,*mut Raw)->Hr,device.raw(),&desc,out),
                )?;
                (chain, SwapEffect::Discard, 0)
            }
            None => return Err(Error::Unavailable("requested flip swap effect")),
        };
        check(
            "MakeWindowAssociation",
            call!(factory,8,(Raw,u32)->Hr,hwnd,2),
        )?;
        let (latency, max_frame_latency) = if flags & FLAG_WAITABLE != 0 {
            let swap2 = chain.query(&SWAPCHAIN2)?;
            check(
                "SetMaximumFrameLatency",
                call!(swap2,31,(u32)->Hr,c.max_frame_latency),
            )?;
            let h = Handle::new(call!(swap2,33,()->Raw))
                .ok_or(Error::Unavailable("DXGI frame latency handle"))?;
            (Some(h), Some(c.max_frame_latency))
        } else {
            let max = if let Ok(d) = dx.query(&DXGI_DEVICE1) {
                check(
                    "IDXGIDevice1::SetMaximumFrameLatency",
                    call!(d,12,(u32)->Hr,c.max_frame_latency),
                )?;
                Some(c.max_frame_latency)
            } else {
                None
            };
            (None, max)
        };
        let timer = latency.as_ref().and_then(|_| WaitTimer::new());
        Ok(Self {
            chain,
            latency,
            timer,
            flags,
            permit: false,
            occluded: false,
            allow_tearing: c.tearing,
            capabilities: Capabilities {
                feature_level: level,
                fence: FenceMode::EventQuery,
                swap_effect: effect,
                waitable: flags & FLAG_WAITABLE != 0,
                tearing: flags & FLAG_TEARING != 0,
                nonblocking: c.nonblocking && effect != SwapEffect::Discard,
                max_frame_latency,
            },
        })
    }
    fn prepare(&mut self, deadline: Instant) -> Result<Option<DeferredReason>> {
        if self.occluded {
            let hr = call!(self.chain,8,(u32,u32)->Hr,0,PRESENT_TEST);
            if hr == DXGI_OCCLUDED {
                return Ok(Some(DeferredReason::Occluded));
            }
            check("Present(TEST)", hr)?;
            self.occluded = false;
        }
        if let Some(h) = &self.latency
            && !self.permit
        {
            // A ready waitable object grants one present opportunity.
            // Never consume it twice for a frame deferred on another gate.
            if h.wait(0)? {
                self.permit = true;
                return Ok(None);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(Some(DeferredReason::QueueBusy));
            }
            // Long blocking VSync waits wake immediately on semaphore signal
            // (kernel timer quantization only affects timeout expiration).
            if left >= Duration::from_millis(32) {
                let ms = left.as_millis().min(u32::MAX as u128 - 1) as u32;
                if h.wait(ms)? {
                    self.permit = true;
                    return Ok(None);
                }
                return Ok(Some(DeferredReason::QueueBusy));
            }
            // Short bounded deadlines use a high-resolution waitable timer so
            // timeouts don't quantize to Windows' 15.6 ms tick or spin on syscalls.
            if let Some(timer) = &self.timer
                && left > Duration::from_micros(250)
            {
                if h.wait_until_with_timer(timer, left)? {
                    self.permit = true;
                    return Ok(None);
                }
                return Ok(Some(DeferredReason::QueueBusy));
            }
            loop {
                if h.wait(0)? {
                    self.permit = true;
                    break;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Ok(Some(DeferredReason::QueueBusy));
                }
                pause(left);
            }
        }
        Ok(None)
    }
    fn present(&mut self, vsync: bool) -> Result<Option<DeferredReason>> {
        let mut flags = if self.capabilities.nonblocking {
            PRESENT_DO_NOT_WAIT
        } else {
            0
        };
        if !vsync && self.allow_tearing && self.capabilities.tearing {
            flags |= PRESENT_TEARING;
        }
        let hr = call!(self.chain,8,(u32,u32)->Hr,u32::from(vsync),flags);
        // Only a successful Present consumes the acquired queue opportunity.
        if hr == DXGI_WAS_STILL_DRAWING {
            return Ok(Some(DeferredReason::PresentBusy));
        }
        if hr == DXGI_OCCLUDED {
            self.occluded = true;
            return Ok(Some(DeferredReason::Occluded));
        }
        self.permit = false;
        check("IDXGISwapChain::Present", hr)?;
        Ok(None)
    }
    fn stats(&self) -> Option<PresentationStats> {
        let mut p = NativeFrameStats::default();
        if call!(self.chain,16,(*mut NativeFrameStats)->Hr,&mut p) != 0 {
            return None;
        }
        Some(PresentationStats {
            present_count: p.present_count,
            present_refresh_count: p.present_refresh_count,
            sync_refresh_count: p.sync_refresh_count,
            sync_qpc: p.sync_qpc,
        })
    }
}
enum Surface {
    Offscreen,
    Window(WindowSurface),
}
struct Target {
    texture: Com,
    view: Com,
}
fn texture(device: &Com, desc: &TextureDesc, data: Option<&SubresourceData>) -> Result<Com> {
    Com::make("CreateTexture2D", |out| {
        call!(device,5,(*const TextureDesc,*const SubresourceData,*mut Raw)->Hr,
        desc,data.map_or(ptr::null(),|x|x),out)
    })
}
impl Target {
    fn new(device: &Com, surface: &Surface, width: u32, height: u32) -> Result<Self> {
        let texture = match surface {
            Surface::Offscreen => texture(
                device,
                &TextureDesc::rgba(
                    width.max(1),
                    height.max(1),
                    USAGE_DEFAULT,
                    BIND_RENDER_TARGET,
                    0,
                ),
                None,
            )?,
            Surface::Window(w) => Com::make(
                "GetBuffer(0)",
                |out| call!(w.chain,9,(u32,*const Guid,*mut Raw)->Hr,0,&TEXTURE2D,out),
            )?,
        };
        let view = Com::make(
            "CreateRenderTargetView",
            |out| call!(device,9,(Raw,*const c_void,*mut Raw)->Hr,texture.raw(),ptr::null(),out),
        )?;
        Ok(Self { texture, view })
    }
}
fn buffer(
    device: &Com,
    bytes: u32,
    usage: u32,
    bind: u32,
    cpu: u32,
    data: Option<&SubresourceData>,
) -> Result<Com> {
    let desc = BufferDesc {
        bytes,
        usage,
        bind,
        cpu,
        misc: 0,
        stride: 0,
    };
    Com::make("CreateBuffer", |out| {
        call!(device,3,(*const BufferDesc,*const SubresourceData,*mut Raw)->Hr,
        &desc,data.map_or(ptr::null(),|x|x),out)
    })
}
fn query(device: &Com, kind: u32) -> Result<Com> {
    let desc = QueryDesc {
        query: kind,
        misc: 0,
    };
    Com::make(
        "CreateQuery",
        |out| call!(device,24,(*const QueryDesc,*mut Raw)->Hr,&desc,out),
    )
}
fn map(ctx: &Com, res: &Com, kind: u32) -> Result<Mapped> {
    let mut m = Mapped {
        data: ptr::null_mut(),
        row_pitch: 0,
        depth_pitch: 0,
    };
    check(
        "Map",
        call!(ctx,14,(Raw,u32,u32,u32,*mut Mapped)->Hr,res.raw(),0,kind,0,&mut m),
    )?;
    if m.data.is_null() {
        call!(ctx,15,(Raw,u32)->(),res.raw(),0);
        return Err(Error::Unavailable("mapped resource pointer"));
    }
    Ok(m)
}
fn unmap(ctx: &Com, res: &Com) {
    call!(ctx,15,(Raw,u32)->(),res.raw(),0);
}
fn read_query<T>(ctx: &Com, q: &Com, data: &mut T) -> Result<bool> {
    let hr = call!(ctx,29,(Raw,Raw,u32,u32)->Hr,q.raw(),(data as *mut T).cast(),size_of::<T>() as u32,GETDATA_DONOTFLUSH);
    check("GetData", hr)?;
    Ok(hr == 0)
}
#[inline]
fn pause(left: Duration) {
    if left > Duration::from_micros(150) {
        std::thread::yield_now()
    } else {
        core::hint::spin_loop()
    }
}

struct Pipeline {
    // Retain all native state; the immediate context also holds references.
    _vs: Com,
    _ps: Com,
    _layout: Com,
    _atlas: Com,
    _view: Com,
    _sampler: Com,
    _blend: Com,
    _raster: Com,
    _index: Option<Com>,
}
impl Pipeline {
    fn new(device: &Com, ctx: &Com, c: Config, a: &Atlas<'_>) -> Result<Self> {
        let vs_bytes = if c.geometry == Geometry::Indexed {
            VS_INDEXED
        } else {
            VS_STRIP
        };
        let vs = Com::make("CreateVertexShader", |out| {
            call!(device,12,(*const c_void,usize,Raw,*mut Raw)->Hr,
                vs_bytes.as_ptr().cast(),vs_bytes.len(),ptr::null_mut(),out)
        })?;
        let ps = Com::make("CreatePixelShader", |out| {
            call!(device,15,(*const c_void,usize,Raw,*mut Raw)->Hr,
                PS.as_ptr().cast(),PS.len(),ptr::null_mut(),out)
        })?;
        let elem = |semantic: &'static std::ffi::CStr, offset| InputElement {
            semantic: semantic.as_ptr(),
            semantic_index: 0,
            format: 2,
            slot: 0,
            offset,
            class: 1,
            step: 1,
        };
        let elems = [elem(c"RECT", 0), elem(c"TEXCOORD", 16), elem(c"COLOR", 32)];
        let layout = Com::make("CreateInputLayout", |out| {
            call!(device,11,(*const InputElement,u32,*const c_void,usize,*mut Raw)->Hr,
                elems.as_ptr(),3,vs_bytes.as_ptr().cast(),vs_bytes.len(),out)
        })?;
        let atlas = texture(
            device,
            &TextureDesc::rgba(a.width, a.height, USAGE_IMMUTABLE, BIND_SHADER_RESOURCE, 0),
            Some(&SubresourceData {
                data: a.pixels.as_ptr().cast(),
                pitch: a.width * 4,
                slice_pitch: 0,
            }),
        )?;
        let view = Com::make(
            "CreateShaderResourceView",
            |out| call!(device,7,(Raw,*const c_void,*mut Raw)->Hr,atlas.raw(),ptr::null(),out),
        )?;
        let sampler_desc = SamplerDesc {
            filter: 0,
            u: 3,
            v: 3,
            w: 3,
            mip_bias: 0.,
            anisotropy: 1,
            compare: 8,
            border: [0.; 4],
            min_lod: 0.,
            max_lod: f32::MAX,
        };
        let sampler = Com::make(
            "CreateSamplerState",
            |out| call!(device,23,(*const SamplerDesc,*mut Raw)->Hr,&sampler_desc,out),
        )?;
        let mut blend_desc = BlendDesc {
            alpha_to_coverage: 0,
            independent: 0,
            targets: [BlendTarget::default(); 8],
        };
        // Straight RGBA, preserve alpha over opaque black exactly like native GL.
        blend_desc.targets[0] = BlendTarget {
            enabled: 1,
            src: 5,
            dst: 6,
            op: 1,
            src_alpha: 2,
            dst_alpha: 6,
            op_alpha: 1,
            mask: 15,
            _pad: [0; 3],
        };
        let blend = Com::make(
            "CreateBlendState",
            |out| call!(device,20,(*const BlendDesc,*mut Raw)->Hr,&blend_desc,out),
        )?;
        let raster_desc = RasterizerDesc {
            fill: 3,
            cull: 1,
            ccw: 0,
            bias: 0,
            bias_clamp: 0.,
            slope_bias: 0.,
            depth_clip: 1,
            scissor: 0,
            multisample: 0,
            aa_line: 0,
        };
        let raster = Com::make(
            "CreateRasterizerState",
            |out| call!(device,22,(*const RasterizerDesc,*mut Raw)->Hr,&raster_desc,out),
        )?;
        let index = if c.geometry == Geometry::Indexed {
            Some(buffer(
                device,
                size_of_val(&INDICES) as u32,
                USAGE_IMMUTABLE,
                BIND_INDEX,
                0,
                Some(&SubresourceData {
                    data: INDICES.as_ptr().cast(),
                    pitch: 0,
                    slice_pitch: 0,
                }),
            )?)
        } else {
            None
        };
        call!(ctx,17,(Raw)->(),layout.raw());
        call!(ctx,11,(Raw,*const Raw,u32)->(),vs.raw(),ptr::null(),0);
        call!(ctx,9,(Raw,*const Raw,u32)->(),ps.raw(),ptr::null(),0);
        call!(ctx,8,(u32,u32,*const Raw)->(),0,1,&view.raw());
        call!(ctx,10,(u32,u32,*const Raw)->(),0,1,&sampler.raw());
        call!(ctx,35,(Raw,*const f32,u32)->(),blend.raw(),ptr::null(),u32::MAX);
        call!(ctx,43,(Raw)->(),raster.raw());
        call!(ctx,24,(u32)->(),if index.is_some(){4}else{5});
        if let Some(i) = &index {
            call!(ctx,19,(Raw,u32,u32)->(),i.raw(),57,0); // R16_UINT
        }
        Ok(Self {
            _vs: vs,
            _ps: ps,
            _layout: layout,
            _atlas: atlas,
            _view: view,
            _sampler: sampler,
            _blend: blend,
            _raster: raster,
            _index: index,
        })
    }
}
struct Timing {
    start: Com,
    end: Com,
    disjoint: Com,
}
impl Timing {
    fn new(device: &Com) -> Result<Self> {
        Ok(Self {
            start: query(device, 2)?,
            end: query(device, 2)?,
            disjoint: query(device, 3)?,
        })
    }
    fn begin(&self, ctx: &Com) {
        call!(ctx,27,(Raw)->(),self.disjoint.raw());
        call!(ctx,28,(Raw)->(),self.start.raw());
    }
    fn end(&self, ctx: &Com) {
        call!(ctx,28,(Raw)->(),self.end.raw());
        call!(ctx,28,(Raw)->(),self.disjoint.raw());
    }
    fn elapsed(&self, ctx: &Com) -> Result<Option<u64>> {
        let mut d = Disjoint::default();
        let (mut start, mut end) = (0u64, 0u64);
        if read_query(ctx, &self.disjoint, &mut d)?
            && d.disjoint == 0
            && d.frequency > 0
            && read_query(ctx, &self.start, &mut start)?
            && read_query(ctx, &self.end, &mut end)?
            && end >= start
        {
            Ok(Some(
                ((end - start) as u128 * 1_000_000_000 / d.frequency as u128).min(u64::MAX as u128)
                    as u64,
            ))
        } else {
            Ok(None)
        }
    }
}
struct Fence {
    context: Com,
    fence: Com,
}
impl Fence {
    fn new(device: &Com, ctx: &Com, mode: FenceMode) -> Result<Option<Self>> {
        if mode == FenceMode::EventQuery {
            return Ok(None);
        }
        let make = || -> Result<Self> {
            let d = device.query(&DEVICE5)?;
            let context = ctx.query(&CONTEXT4)?;
            let fence = Com::make(
                "ID3D11Device5::CreateFence",
                |out| call!(d,68,(u64,u32,*const Guid,*mut Raw)->Hr,0,0,&FENCE,out),
            )?;
            Ok(Self { context, fence })
        };
        match make() {
            Ok(f) => Ok(Some(f)),
            Err(e) if mode == FenceMode::Auto && unsupported(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn complete(&self, serial: u64) -> Result<bool> {
        let value = call!(self.fence,8,()->u64);
        if value == u64::MAX {
            return Err(Error::HResult {
                operation: "fence device removed",
                code: 0x887a0005u32 as i32,
            });
        }
        Ok(value >= serial)
    }
    fn signal(&self, serial: u64) -> Result<()> {
        check(
            "ID3D11DeviceContext4::Signal",
            call!(self.context,147,(Raw,u64)->Hr,self.fence.raw(),serial),
        )
    }
}
struct Slot {
    buffer: Com,
    event: Option<Com>,
    timing: Option<Timing>,
    pending: bool,
    serial: u64,
}
impl Slot {
    fn new(device: &Com, ctx: &Com, c: Config, bytes: u32, fence: bool) -> Result<Self> {
        let buffer = if c.upload == UploadMode::Update {
            buffer(device, bytes, USAGE_DEFAULT, BIND_VERTEX, 0, None)?
        } else {
            let b = buffer(device, bytes, USAGE_DYNAMIC, BIND_VERTEX, CPU_WRITE, None)?;
            let m = map(ctx, &b, MAP_DISCARD)?;
            // Touch the entire capacity once, before the measured loop.
            unsafe { ptr::write_bytes(m.data.cast::<u8>(), 0, bytes as usize) }
            unmap(ctx, &b);
            b
        };
        Ok(Self {
            buffer,
            event: if fence { None } else { Some(query(device, 0)?) },
            timing: if c.gpu_timing {
                Some(Timing::new(device)?)
            } else {
                None
            },
            pending: false,
            serial: 0,
        })
    }
    fn retire(
        &mut self,
        ctx: &Com,
        fence: Option<&Fence>,
        deadline: Instant,
        report: &mut FrameReport,
    ) -> Result<bool> {
        if !self.pending {
            return Ok(true);
        }
        let start = Instant::now();
        loop {
            let ready = if let Some(f) = fence {
                f.complete(self.serial)?
            } else {
                let mut complete = 0i32;
                read_query(ctx, self.event.as_ref().expect("query slot"), &mut complete)?
                    && complete != 0
            };
            if ready {
                self.pending = false;
                report.retired_serial = Some(self.serial);
                if let Some(t) = &self.timing {
                    report.retired_gpu_ns = t.elapsed(ctx)?;
                }
                report.wait_ns = ns(start.elapsed());
                return Ok(true);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                report.wait_ns = ns(start.elapsed());
                return Ok(false);
            }
            pause(left);
        }
    }
    fn upload<T: Copy>(&self, ctx: &Com, mode: UploadMode, sprites: &[T]) -> Result<()> {
        upload_stream(ctx, &self.buffer, mode, sprites)
    }
}
fn upload_stream<T: Copy>(ctx: &Com, buffer: &Com, mode: UploadMode, sprites: &[T]) -> Result<()> {
    if sprites.is_empty() {
        return Ok(());
    }
    let n = size_of_val(sprites);
    if mode == UploadMode::Update {
        // A D3D11 buffer box uses byte coordinates, not pixels.
        let region = Box3D {
            left: 0,
            top: 0,
            front: 0,
            right: n as u32,
            bottom: 1,
            back: 1,
        };
        call!(ctx,48,(Raw,u32,*const Box3D,*const c_void,u32,u32)->(),
                buffer.raw(),0,&region,sprites.as_ptr().cast(),0,0);
    } else {
        let m = map(
            ctx,
            buffer,
            if mode == UploadMode::Discard {
                MAP_DISCARD
            } else {
                MAP_NO_OVERWRITE
            },
        )?;
        // Only write mapped memory (may be write-combined); never read it.
        unsafe {
            ptr::copy_nonoverlapping(sprites.as_ptr().cast::<u8>(), m.data.cast::<u8>(), n);
        }
        unmap(ctx, buffer);
    }
    Ok(())
}

/// Single-owner hardware renderer. HWND, device, context and slot storage
/// must stay on the creating thread until drop. GPU completion and DXGI
/// queue availability are separate; neither is a physical scanout event.
pub struct Renderer {
    surface: Surface,
    target: Option<Target>,
    staging: Option<Com>,
    _pipeline: Pipeline,
    slots: Vec<Slot>,
    fence: Option<Fence>,
    ctx: Com,
    device: Com,
    config: Config,
    capabilities: Capabilities,
    name: String,
    next: usize,
    serial: u64,
    captured: Option<Vec<u8>>,
    poisoned: bool,
    _thread: PhantomData<Rc<()>>,
}
impl Renderer {
    pub fn new_offscreen(c: Config, a: &Atlas<'_>) -> Result<Self> {
        Self::new(c, a, None)
    }
    /// # Safety
    /// hwnd must be a live dedicated window, owned by the calling thread.
    /// Keep it alive and pump its messages until this renderer is dropped.
    pub unsafe fn new_win32(hwnd: *mut c_void, c: Config, a: &Atlas<'_>) -> Result<Self> {
        if hwnd.is_null() {
            return Err(Error::Invalid("HWND"));
        }
        Self::new(c, a, Some(hwnd))
    }
    fn new(c: Config, a: &Atlas<'_>, hwnd: Option<Raw>) -> Result<Self> {
        let bytes = validate(c, a)?;
        let (device, ctx, level) = create_device(c)?;
        let (dx, factory, name) = adapter(&device)?;
        let (surface, mut capabilities) = if let Some(hwnd) = hwnd {
            let w = WindowSurface::new(&device, &dx, &factory, hwnd, c, level)?;
            let caps = w.capabilities;
            (Surface::Window(w), caps)
        } else {
            (
                Surface::Offscreen,
                Capabilities {
                    feature_level: level,
                    fence: FenceMode::EventQuery,
                    swap_effect: SwapEffect::Auto,
                    waitable: false,
                    tearing: false,
                    nonblocking: false,
                    max_frame_latency: None,
                },
            )
        };
        let fence = Fence::new(&device, &ctx, c.fence)?;
        capabilities.fence = if fence.is_some() {
            FenceMode::Native
        } else {
            FenceMode::EventQuery
        };
        let pipeline = Pipeline::new(&device, &ctx, c, a)?;
        let target = Some(Target::new(&device, &surface, c.width, c.height)?);
        let slots = (0..c.slots)
            .map(|_| Slot::new(&device, &ctx, c, bytes, fence.is_some()))
            .collect::<Result<Vec<_>>>()?;
        let s = Self {
            surface,
            target,
            staging: None,
            _pipeline: pipeline,
            slots,
            fence,
            ctx,
            device,
            config: c,
            capabilities,
            name,
            next: 0,
            serial: 0,
            captured: None,
            poisoned: false,
            _thread: PhantomData,
        };
        s.viewport();
        Ok(s)
    }
    pub fn device(&self) -> &str {
        &self.name
    }
    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }
    pub fn extent(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }
    pub fn presentation_stats(&self) -> Option<PresentationStats> {
        if let Surface::Window(w) = &self.surface {
            w.stats()
        } else {
            None
        }
    }
    pub fn take_capture(&mut self) -> Option<Vec<u8>> {
        self.captured.take()
    }
    pub fn set_vsync(&mut self, enabled: bool) {
        self.config.vsync = enabled;
    }
    fn viewport(&self) {
        let vp = Viewport {
            x: 0.,
            y: 0.,
            w: self.config.width.max(1) as f32,
            h: self.config.height.max(1) as f32,
            min_depth: 0.,
            max_depth: 1.,
        };
        call!(self.ctx,44,(u32,*const Viewport)->(),1,&vp);
    }
    fn unbind(&self) {
        call!(self.ctx,33,(u32,*const Raw,Raw)->(),0,ptr::null(),ptr::null_mut());
    }
    fn prepare(
        &mut self,
        deadline: Instant,
        r: &mut FrameReport,
    ) -> Result<Option<DeferredReason>> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if self.config.width == 0 || self.config.height == 0 {
            return Ok(Some(DeferredReason::Suspended));
        }
        if !self.slots[self.next].retire(&self.ctx, self.fence.as_ref(), deadline, r)? {
            return Ok(Some(DeferredReason::GpuBusy));
        }
        if let Surface::Window(w) = &mut self.surface {
            let start = Instant::now();
            let status = w.prepare(deadline)?;
            r.queue_wait_ns = ns(start.elapsed());
            return Ok(status);
        }
        Ok(None)
    }
    /// Optional late preflight: wait for a reusable slot and one DXGI queue
    /// opportunity *before* sampling song time. Returns None if ready. If
    /// deferred, callers should skip this draw rather than queue a stale scene.
    pub fn prepare_frame(&mut self, deadline: Instant) -> Result<Option<DeferredReason>> {
        let result = self.prepare(deadline, &mut FrameReport::default());
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }
    pub fn wait_idle(&mut self) -> Result<()> {
        call!(self.ctx,111,()->());
        let deadline = Instant::now() + Duration::from_secs(5);
        for slot in &mut self.slots {
            if !slot.retire(
                &self.ctx,
                self.fence.as_ref(),
                deadline,
                &mut FrameReport::default(),
            )? {
                return Err(Error::Timeout);
            }
        }
        Ok(())
    }
    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        if !valid_extent(w, h) {
            return Err(Error::Invalid("resize extent"));
        }
        if self.extent() == (w, h) {
            return Ok(());
        }
        if w == 0 || h == 0 {
            self.config.width = w;
            self.config.height = h;
            return Ok(());
        }
        self.wait_idle()?;
        self.unbind();
        self.target = None;
        self.staging = None;
        self.captured = None;
        self.poisoned = true;
        if let Surface::Window(s) = &mut self.surface {
            // No references to swap-chain buffers remain, including context bindings.
            call!(self.ctx,111,()->());
            check(
                "ResizeBuffers",
                call!(s.chain,13,(u32,u32,u32,u32,u32)->Hr,0,w,h,0,s.flags),
            )?;
            // ResizeBuffers does not re-signal the waitable semaphore; retain
            // any already-acquired permit so the next draw cannot deadlock.
            s.occluded = false;
        }
        self.target = Some(Target::new(&self.device, &self.surface, w, h)?);
        self.config.width = w;
        self.config.height = h;
        self.viewport();
        self.poisoned = false;
        Ok(())
    }
    fn capture_texture(&mut self) -> Result<()> {
        if self.staging.is_none() {
            self.staging = Some(texture(
                &self.device,
                &TextureDesc::rgba(
                    self.config.width,
                    self.config.height,
                    USAGE_STAGING,
                    0,
                    CPU_READ,
                ),
                None,
            )?);
        }
        let src = &self.target.as_ref().ok_or(Error::Poisoned)?.texture;
        let dst = self.staging.as_ref().unwrap();
        call!(self.ctx,47,(Raw,Raw)->(),dst.raw(),src.raw());
        Ok(())
    }
    fn read_capture(&mut self) -> Result<()> {
        let w = self.config.width as usize;
        let h = self.config.height as usize;
        let dst = self.staging.as_ref().ok_or(Error::Poisoned)?;
        let m = map(&self.ctx, dst, MAP_READ)?;
        let row = w * 4;
        if (m.row_pitch as usize) < row
            || (m.row_pitch as usize)
                .checked_mul(h.saturating_sub(1))
                .and_then(|n| n.checked_add(row))
                .is_none_or(|n| n > isize::MAX as usize)
        {
            unmap(&self.ctx, dst);
            return Err(Error::Unavailable("capture row pitch"));
        }
        let mut pixels = vec![0; row * h];
        for y in 0..h {
            unsafe {
                ptr::copy_nonoverlapping(
                    m.data.cast::<u8>().add(y * m.row_pitch as usize),
                    pixels.as_mut_ptr().add(y * row),
                    row,
                )
            }
        }
        unmap(&self.ctx, dst);
        self.captured = Some(pixels);
        Ok(())
    }
    /// Bounded explicitly-requested waits; driver calls such as Map, Draw,
    /// and Present can still stall in the OS. Never modify caller time.
    pub fn draw(
        &mut self,
        sprites: &[Sprite],
        deadline: Instant,
        capture: bool,
    ) -> Result<FrameOutcome> {
        if sprites.len() > self.config.max_sprites {
            return Err(Error::Invalid("instance range"));
        }
        let mut r = FrameReport {
            slot: self.next,
            sprites: sprites.len(),
            vertices: sprites.len() as u64 * 4,
            ..Default::default()
        };
        let prepared = self.prepare(deadline, &mut r);
        if prepared.is_err() {
            self.poisoned = true;
        }
        if let Some(reason) = prepared? {
            return Ok(FrameOutcome::Deferred { reason, report: r });
        }
        self.poisoned = true;
        let i = self.next;
        let start = Instant::now();
        self.slots[i].upload(&self.ctx, self.config.upload, sprites)?;
        r.upload_ns = ns(start.elapsed());
        let start = Instant::now();
        let slot = &self.slots[i];
        let target = self.target.as_ref().ok_or(Error::Poisoned)?;
        if let Some(t) = &slot.timing {
            t.begin(&self.ctx);
        }
        // Flip-model Present unbinds RTV slot zero; bind anew every frame,
        // while all shader, atlas, blend and IA state remains persistent.
        call!(self.ctx,33,(u32,*const Raw,Raw)->(),1,&target.view.raw(),ptr::null_mut());
        call!(self.ctx,50,(Raw,*const f32)->(),target.view.raw(),CLEAR.as_ptr());
        if !sprites.is_empty() {
            call!(self.ctx,18,(u32,u32,*const Raw,*const u32,*const u32)->(),
                0,1,&slot.buffer.raw(),&48,&0);
            if self.config.geometry == Geometry::Indexed {
                call!(self.ctx,20,(u32,u32,u32,i32,u32)->(),6,sprites.len() as u32,0,0,0);
            } else {
                call!(self.ctx,21,(u32,u32,u32,u32)->(),4,sprites.len() as u32,0,0);
            }
        }
        if let Some(t) = &slot.timing {
            t.end(&self.ctx);
        }
        if capture {
            self.capture_texture()?;
        }
        let serial = self
            .serial
            .checked_add(1)
            .ok_or(Error::Invalid("serial overflow"))?;
        if let Some(f) = &self.fence {
            f.signal(serial)?;
        } else {
            call!(self.ctx,28,(Raw)->(),self.slots[i].event.as_ref().expect("query slot").raw());
        }
        self.slots[i].pending = true;
        self.slots[i].serial = serial;
        self.serial = serial;
        self.next = (i + 1) % self.slots.len();
        r.serial = serial;
        r.record_ns = ns(start.elapsed());
        let start = Instant::now();
        let deferred = match &mut self.surface {
            Surface::Offscreen => {
                call!(self.ctx,111,()->());
                None
            }
            Surface::Window(w) => {
                let status = w.present(self.config.vsync)?;
                // Failed nonblocking presentation may not submit the event
                // query. Flush once in this exceptional path so it can retire.
                if status.is_some() {
                    call!(self.ctx,111,()->());
                }
                status
            }
        };
        let returned = Instant::now();
        r.present_ns = ns(returned.duration_since(start));
        if deferred.is_none() && matches!(self.surface, Surface::Window(_)) {
            r.present_returned_at = Some(returned);
        }
        if deferred.is_none() && capture {
            self.read_capture()?;
        }
        self.poisoned = false;
        Ok(if let Some(reason) = deferred {
            FrameOutcome::Deferred { reason, report: r }
        } else {
            FrameOutcome::Submitted(r)
        })
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        // D3D11 keeps command references itself. No unbounded wait in Drop.
        // Clear bindings so swap-chain/window resources are released promptly.
        call!(self.ctx,110,()->());
        drop(self.target.take());
        drop(self.staging.take());
        drop(std::mem::replace(&mut self.surface, Surface::Offscreen));
        // DXGI flip-chain destruction may be deferred until a context flush.
        call!(self.ctx,111,()->());
    }
}
