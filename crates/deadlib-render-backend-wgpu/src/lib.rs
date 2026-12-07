use deadlib_render_core::upload::{UploadBytes, as_bytes, bytes_equal, bytes_of};
use deadlib_render_core::{
    BlendMode, ClockDomainTrace, DenseSlotMap, DrawOp, DrawStats, MeshSampler, PresentModePolicy,
    PresentModeTrace, PresentStats, RenderFrame, SamplerCache, SamplerDesc, SamplerFilter,
    SamplerWrap, SpriteInstanceRaw as InstanceRaw, TMeshCacheKey, TextureHandle,
    TexturedMeshBufferCache, TexturedMeshInstanceRaw, TexturedMeshUploads,
    TexturedMeshVertex, Yuv420Upload, draw_storage_stats, is_render_target_texture,
    render_target_base_handle, resolve_render_target_textured_mesh_geometries,
    resolve_textured_meshes, texture_sampler_desc, texture_sampler_variants,
};
use deadlib_math::Mat4 as Matrix4;
use deadlib_image::RgbaImage;
use deadlib_log::{debug, info, warn};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use std::{
    borrow::Cow,
    error::Error,
    mem,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    time::Instant,
};
use wgpu::util::DeviceExt;
use deadlib_window::window::Window;

mod block_on;
use block_on::block_on;

const WGPU_IMAGE_WAIT_THRESHOLD_US: u32 = 1_000;
const WGPU_BACK_PRESSURE_THRESHOLD_US: u32 = 1_000;
const WGPU_TMESH_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Api {
    #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
    Vulkan,
    #[cfg(target_os = "macos")]
    Metal,
    OpenGL,
    #[cfg(target_os = "windows")]
    DirectX,
}

impl Api {
    #[inline(always)]
    const fn name(self) -> &'static str {
        match self {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            Self::Vulkan => "Vulkan",
            #[cfg(target_os = "macos")]
            Self::Metal => "Metal",
            Self::OpenGL => "OpenGL",
            #[cfg(target_os = "windows")]
            Self::DirectX => "DirectX",
        }
    }

    #[inline(always)]
    const fn backends(self) -> wgpu::Backends {
        match self {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            Self::Vulkan => wgpu::Backends::VULKAN,
            #[cfg(target_os = "macos")]
            Self::Metal => wgpu::Backends::METAL,
            Self::OpenGL => wgpu::Backends::GL,
            #[cfg(target_os = "windows")]
            Self::DirectX => wgpu::Backends::DX12,
        }
    }
}

deadlib_render_core::upload_record! {
    #[derive(Clone, Copy)]
    struct Vertex {
        pos: [f32; 2],
        uv: [f32; 2],
    }
}

struct PipelineSet {
    alpha: wgpu::RenderPipeline,
    add: wgpu::RenderPipeline,
    multiply: wgpu::RenderPipeline,
    subtract: wgpu::RenderPipeline,
    no_effect: wgpu::RenderPipeline,
}

impl PipelineSet {
    #[inline(always)]
    const fn get(&self, mode: BlendMode) -> &wgpu::RenderPipeline {
        match mode {
            BlendMode::Alpha => &self.alpha,
            BlendMode::Add => &self.add,
            BlendMode::Multiply => &self.multiply,
            BlendMode::Subtract => &self.subtract,
            BlendMode::NoEffect => &self.no_effect,
        }
    }
}

struct MeshPipelineSet {
    alpha: wgpu::RenderPipeline,
    add: wgpu::RenderPipeline,
    multiply: wgpu::RenderPipeline,
    subtract: wgpu::RenderPipeline,
    no_effect: wgpu::RenderPipeline,
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

impl MeshPipelineSet {
    #[inline(always)]
    const fn get(&self, mode: BlendMode) -> &wgpu::RenderPipeline {
        match mode {
            BlendMode::Alpha => &self.alpha,
            BlendMode::Add => &self.add,
            BlendMode::Multiply => &self.multiply,
            BlendMode::Subtract => &self.subtract,
            BlendMode::NoEffect => &self.no_effect,
        }
    }
}

enum ProjState {
    Immediates,
    Uniform {
        stride: u64,
        capacity: usize,
        buffer: wgpu::Buffer,
        group: wgpu::BindGroup,
        offscreen_buffer: wgpu::Buffer,
        offscreen_group: wgpu::BindGroup,
        layout: wgpu::BindGroupLayout,
    },
}

// A handle to a wgpu texture and its bind group.
pub struct Texture {
    id: u64,
    images: TextureImages,
    sampler_desc: SamplerDesc,
    groups: SamplerCache<wgpu::BindGroup>,
}

impl Texture {
    const fn rgba_view(&self) -> Option<&wgpu::TextureView> {
        match &self.images {
            TextureImages::Rgba { _view, .. } => Some(_view),
            TextureImages::Yuv420 { .. } => None,
        }
    }
}

enum TextureImages {
    Rgba {
        texture: wgpu::Texture,
        _view: wgpu::TextureView,
    },
    Yuv420 {
        planes: Box<[YuvPlane; 3]>,
        conversion: wgpu::Buffer,
        params: [[f32; 4]; 2],
    },
}

struct YuvPlane {
    texture: wgpu::Texture,
    _view: wgpu::TextureView,
}

impl TextureImages {
    #[inline(always)]
    const fn is_yuv420(&self) -> bool {
        matches!(self, Self::Yuv420 { .. })
    }
}

pub trait TextureLookup {
    fn wgpu_texture(&self, handle: TextureHandle) -> Option<&Texture>;
}

struct CachedTMeshGeom {
    buffer: wgpu::Buffer,
    vertex_count: u32,
}

/// Render-thread-owned, session-retained AFT storage. Slots are bounded by the
/// largest render-target graph seen in one frame and are reused by list
/// position. Screen-entry changes may replace a slot; gameplay hits do no
/// allocation, pruning, scanning beyond the small active graph, or I/O.
struct OffscreenTarget {
    handle: TextureHandle,
    width: u32,
    height: u32,
    float_color: bool,
    texture: Texture,
    depth: Option<(wgpu::Texture, wgpu::TextureView)>,
    initialized: bool,
}

// Backend-lifetime pipelines for RGBA16F captures, built before any song frame.
// Fixed two alpha modes/four blends; draw recording only indexes existing sets.
struct CapturePipelines {
    sprites: [PipelineSet; 2],
    video: [PipelineSet; 2],
    meshes: [MeshPipelineSet; 2],
    textured: [PipelineSet; 2],
    depth: Option<[[PipelineSet; 6]; 2]>,
    depth_clear: Option<wgpu::RenderPipeline>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstanceBinding {
    Sprite,
    TexturedMesh,
}

/// Frame-local record of bindings that survive compatible pipeline changes.
///
/// The render thread owns this fixed scalar state for one render pass. It starts
/// cold, emits a bind on an exact-key miss, and is dropped after recording; it
/// has no heap capacity, eviction, pruning, or deferred destruction. Immediate
/// projection storage is explicitly invalidated when a pipeline layout changes,
/// while uniform groups remain compatible. Each query is constant time.
#[derive(Debug, Default)]
struct DrawBindingCache {
    camera: Option<u8>,
    texture: Option<(u64, SamplerDesc)>,
    instance: Option<InstanceBinding>,
    index_bound: bool,
}

impl DrawBindingCache {
    #[inline(always)]
    fn camera_required(&mut self, camera: u8) -> bool {
        update_binding(&mut self.camera, camera)
    }

    #[inline(always)]
    const fn reset_camera(&mut self) {
        self.camera = None;
    }

    #[inline(always)]
    fn texture_required(&mut self, texture: u64, sampler: SamplerDesc) -> bool {
        update_binding(&mut self.texture, (texture, sampler))
    }

    #[inline(always)]
    fn instance_required(&mut self, instance: InstanceBinding) -> bool {
        update_binding(&mut self.instance, instance)
    }

    #[inline(always)]
    const fn index_required(&mut self) -> bool {
        !mem::replace(&mut self.index_bound, true)
    }
}

#[inline(always)]
fn update_binding<T: Copy + PartialEq>(current: &mut Option<T>, next: T) -> bool {
    if *current == Some(next) {
        false
    } else {
        *current = Some(next);
        true
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PresentCompletion {
    present_id: u32,
    host_ns: u64,
    interval_ns: u64,
    refresh_ns: u64,
}

/// Fixed-size atomic latest-completion cell shared by wgpu callbacks and the render thread.
///
/// Writers serialize through the odd sequence value, publish one coherent snapshot,
/// and release it by advancing to the next even value. The render thread retries if
/// publication overlaps its read. The cell is renderer-lifetime fixed storage with
/// no queue growth, allocation, pruning, or missed-completion backlog.
struct PresentCompletionCell {
    version: AtomicU32,
    present_id: AtomicU32,
    host_ns: AtomicU64,
    interval_ns: AtomicU64,
    refresh_ns: AtomicU64,
}

impl PresentCompletionCell {
    const fn new() -> Self {
        Self {
            version: AtomicU32::new(0),
            present_id: AtomicU32::new(0),
            host_ns: AtomicU64::new(0),
            interval_ns: AtomicU64::new(0),
            refresh_ns: AtomicU64::new(0),
        }
    }

    fn publish(&self, present_id: u32, host_ns: u64) {
        let version = loop {
            let version = self.version.load(Ordering::Relaxed);
            if version & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            if self
                .version
                .compare_exchange_weak(
                    version,
                    version.wrapping_add(1),
                    Ordering::Acquire,
                    Ordering::Relaxed,
                )
                .is_ok()
            {
                break version;
            }
        };

        let previous_host = self.host_ns.load(Ordering::Relaxed);
        let previous_refresh = self.refresh_ns.load(Ordering::Relaxed);
        let interval_ns = if host_ns == 0 || previous_host == 0 {
            0
        } else {
            host_ns.saturating_sub(previous_host)
        };
        let refresh_ns = smooth_present_interval(previous_refresh, interval_ns);
        self.present_id.store(present_id, Ordering::Relaxed);
        if host_ns != 0 {
            self.host_ns.store(host_ns, Ordering::Relaxed);
        }
        self.interval_ns.store(interval_ns, Ordering::Relaxed);
        self.refresh_ns.store(refresh_ns, Ordering::Relaxed);
        self.version
            .store(version.wrapping_add(2), Ordering::Release);
    }

    fn load(&self) -> PresentCompletion {
        loop {
            let before = self.version.load(Ordering::Acquire);
            if before & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let completion = PresentCompletion {
                present_id: self.present_id.load(Ordering::Relaxed),
                host_ns: self.host_ns.load(Ordering::Relaxed),
                interval_ns: self.interval_ns.load(Ordering::Relaxed),
                refresh_ns: self.refresh_ns.load(Ordering::Relaxed),
            };
            if self.version.load(Ordering::Acquire) == before {
                return completion;
            }
        }
    }

    // Report each observed interval once; the cell retains the clock and refresh
    // estimate even when no new completion arrives.
    fn load_since(&self, last_present_id: &mut u32) -> PresentCompletion {
        let mut completion = self.load();
        if completion.present_id == *last_present_id {
            completion.interval_ns = 0;
        } else {
            *last_present_id = completion.present_id;
        }
        completion
    }
}

struct OwnedWindowHandle(pub Arc<Window>);

impl std::fmt::Debug for OwnedWindowHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OwnedWindowHandle(..)")
    }
}

impl HasWindowHandle for OwnedWindowHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}
impl HasDisplayHandle for OwnedWindowHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

pub struct State {
    api: Api,
    proj: ProjState,
    _instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    projection: Matrix4,
    // Render-thread-only uniform bytes double as exact bitwise camera caches.
    // Main and batched offscreen passes keep independent GPU/CPU storage so an
    // unchanged pass cannot observe the other pass's most recent upload.
    projection_upload: Vec<u8>,
    offscreen_projection_upload: Vec<u8>,
    bind_layout: wgpu::BindGroupLayout,
    rgba_conversion: wgpu::Buffer,
    samplers: SamplerCache<wgpu::Sampler>,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: PipelineSet,
    yuv_pipelines: PipelineSet,
    mesh_pipelines: MeshPipelineSet,
    tmesh_pipelines: PipelineSet,
    tmesh_depth_pipelines: [PipelineSet; 6],
    depth_clear_pipeline: wgpu::RenderPipeline,
    capture_pipelines: [[CapturePipelines; 2]; 2],
    depth_texture: wgpu::Texture,
    depth_view: wgpu::TextureView,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    uploads: TexturedMeshUploads,
    // Render-thread, session-owned staging for the ordered offscreen workload.
    // Retains peak capacity; no eviction or destruction until backend shutdown.
    // Each frame resolves at most its geometry count and uploads its transient
    // vertices once. Cache misses use the bounded GPU cache or transient storage.
    offscreen_uploads: TexturedMeshUploads,
    offscreen_targets: Vec<OffscreenTarget>,
    cached_tmesh: DenseSlotMap<CachedTMeshGeom>,
    cached_tmesh_bytes: usize,
    mesh_vertex_buffer: wgpu::Buffer,
    mesh_vertex_capacity: usize,
    tmesh_vertex_buffer: wgpu::Buffer,
    tmesh_vertex_capacity: usize,
    tmesh_instance_buffer: wgpu::Buffer,
    tmesh_instance_capacity: usize,
    window_size: (u32, u32),
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    next_texture_id: u64,
    next_present_id: u32,
    present_done: Arc<PresentCompletionCell>,
    last_completed_present_id: u32,
    screenshot_requested: bool,
    captured_frame: Option<RgbaImage>,
}

#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
pub fn init_vulkan(
    window: Arc<Window>,
    projection: Matrix4,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    gfx_debug_enabled: bool,
) -> Result<State, Box<dyn Error>> {
    init(
        Api::Vulkan,
        window,
        projection,
        vsync_enabled,
        present_mode_policy,
        gfx_debug_enabled,
    )
}

#[cfg(target_os = "macos")]
pub fn init_metal(
    window: Arc<Window>,
    projection: Matrix4,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    gfx_debug_enabled: bool,
) -> Result<State, Box<dyn Error>> {
    init(
        Api::Metal,
        window,
        projection,
        vsync_enabled,
        present_mode_policy,
        gfx_debug_enabled,
    )
}

pub fn init_opengl(
    window: Arc<Window>,
    projection: Matrix4,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    gfx_debug_enabled: bool,
) -> Result<State, Box<dyn Error>> {
    init(
        Api::OpenGL,
        window,
        projection,
        vsync_enabled,
        present_mode_policy,
        gfx_debug_enabled,
    )
}

#[cfg(target_os = "windows")]
pub fn init_dx12(
    window: Arc<Window>,
    projection: Matrix4,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    gfx_debug_enabled: bool,
) -> Result<State, Box<dyn Error>> {
    init(
        Api::DirectX,
        window,
        projection,
        vsync_enabled,
        present_mode_policy,
        gfx_debug_enabled,
    )
}

fn init(
    api: Api,
    window: Arc<Window>,
    projection: Matrix4,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    gfx_debug_enabled: bool,
) -> Result<State, Box<dyn Error>> {
    info!("Initializing {} (wgpu) backend...", api.name());
    if gfx_debug_enabled {
        debug!("{} (wgpu) validation/debug is enabled.", api.name());
    }
    let instance_flags = if gfx_debug_enabled {
        wgpu::InstanceFlags::debugging()
    } else {
        wgpu::InstanceFlags::empty()
    };

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: api.backends(),
        flags: instance_flags,
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: wgpu::BackendOptions::default(),
        display: Some(Box::new(OwnedWindowHandle(window.clone()))),
    });

    let surface_target = OwnedWindowHandle(window.clone());
    let surface = instance
        .create_surface(surface_target)
        .map_err(|e| format!("Failed to create wgpu surface: {e}"))?;
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: Some(&surface),
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .map_err(|e| format!("No suitable {} adapter found: {e}", api.name()))?;
    log_wgpu_adapter_info(api, &adapter);

    #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
    let want_immediates = matches!(api, Api::Vulkan);
    #[cfg(any(target_pointer_width = "32", target_vendor = "win7"))]
    let want_immediates = false;
    let use_immediates = want_immediates && adapter.features().contains(wgpu::Features::IMMEDIATES);
    if want_immediates && !use_immediates {
        warn!(
            "{} adapter does not support wgpu immediates; falling back to uniform projection.",
            api.name()
        );
    }

    let required_features = if use_immediates {
        wgpu::Features::IMMEDIATES
    } else {
        wgpu::Features::empty()
    };
    let required_limits = if use_immediates {
        wgpu::Limits {
            max_immediate_size: PROJ_BYTES as u32,
            ..wgpu::Limits::default()
        }
    } else {
        wgpu::Limits::default()
    };
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wgpu render device"),
        required_features,
        required_limits,
        default_queue: wgpu::QueueDescriptor::default(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::default(),
        experimental_features: wgpu::ExperimentalFeatures::default(),
    }))?;

    let size = window.inner_size();
    let caps = surface.get_capabilities(&adapter);
    let format = pick_format(&caps);
    let present_mode = pick_present_mode(&caps.present_modes, vsync_enabled, present_mode_policy);
    let alpha_mode = pick_alpha_mode(&caps);

    let config = wgpu::SurfaceConfiguration {
        usage: pick_surface_usage(&caps),
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width: size.width.max(1),
        height: size.height.max(1),
        present_mode,
        alpha_mode,
        view_formats: vec![],
        desired_maximum_frame_latency: 0,
    };
    surface.configure(&device, &config);
    let (depth_texture, depth_view) = create_depth_target(
        &device,
        config.width.max(1),
        config.height.max(1),
        DEPTH_FORMAT,
    );

    let proj = if use_immediates {
        ProjState::Immediates
    } else {
        init_uniform_proj(&device, &queue, projection)
    };
    let projection_upload_capacity = match &proj {
        ProjState::Immediates => 0,
        ProjState::Uniform {
            stride, capacity, ..
        } => (*stride as usize) * *capacity,
    };

    let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wgpu texture layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(32),
                },
                count: None,
            },
        ],
    });
    let rgba_conversion = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wgpu unused RGBA conversion"),
        contents: &[0; 32],
        usage: wgpu::BufferUsages::UNIFORM,
    });

    let pipeline_layout = build_texture_pipeline_layout(&device, &proj, &bind_layout);
    let (shader, pipelines) = build_pipeline_set(&device, &proj, &pipeline_layout, format, false);
    let (yuv_shader, yuv_pipelines) =
        build_pipeline_set(&device, &proj, &pipeline_layout, format, true);
    let (mesh_shader, mesh_pipeline_layout, mesh_pipelines) =
        build_mesh_pipeline_set(&device, &proj, format);
    let (tmesh_shader, tmesh_pipelines, tmesh_depth_pipelines) =
        build_textured_mesh_pipeline_set(&device, &proj, &pipeline_layout, format);

    let depth_clear_pipeline = build_depth_clear(&device, format, DEPTH_FORMAT);
    // Render-thread/backend-lifetime storage: four format/depth groups and
    // two alpha modes, eagerly built at initialization. Recording only selects
    // handles; no pipeline compilation, pruning or allocation on song frames.
    let capture_pipelines = [
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Rgba16Float,
    ]
    .map(|format| {
        [None, Some(wgpu::TextureFormat::Depth16Unorm)].map(|depth_format| {
            let writes = [surface_write_mask(), wgpu::ColorWrites::ALL];
            CapturePipelines {
                sprites: writes.map(|write| {
                    build_pipelines(
                        &device,
                        &pipeline_layout,
                        format,
                        &shader,
                        write,
                        depth_format,
                    )
                }),
                video: writes.map(|write| {
                    build_pipelines(
                        &device,
                        &pipeline_layout,
                        format,
                        &yuv_shader,
                        write,
                        depth_format,
                    )
                }),
                meshes: writes.map(|write| {
                    build_mesh_pipelines(
                        &device,
                        &mesh_pipeline_layout,
                        format,
                        &mesh_shader,
                        write,
                        depth_format,
                    )
                }),
                textured: writes.map(|write| {
                    build_tmesh_pipelines(
                        &device,
                        &pipeline_layout,
                        format,
                        &tmesh_shader,
                        deadlib_render_core::DepthMode::Off,
                        write,
                        depth_format,
                    )
                }),
                depth: depth_format.map(|format_depth| {
                    writes.map(|write| {
                        deadlib_render_core::DepthMode::ALL.map(|depth_mode| {
                        build_tmesh_pipelines(
                            &device,
                            &pipeline_layout,
                            format,
                            &tmesh_shader,
                                depth_mode,
                            write,
                            Some(format_depth),
                        )
                        })
                    })
                }),
                depth_clear: depth_format
                    .map(|format_depth| build_depth_clear(&device, format, format_depth)),
            }
        })
    });

    let vertex_data = [
        Vertex {
            pos: [-0.5, -0.5],
            uv: [0.0, 1.0],
        },
        Vertex {
            pos: [0.5, -0.5],
            uv: [1.0, 1.0],
        },
        Vertex {
            pos: [0.5, 0.5],
            uv: [1.0, 0.0],
        },
        Vertex {
            pos: [-0.5, 0.5],
            uv: [0.0, 0.0],
        },
    ];
    let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wgpu quad vertices"),
        contents: cast_slice(&vertex_data),
        usage: wgpu::BufferUsages::VERTEX,
    });

    let indices: [u16; 6] = [0, 1, 2, 2, 3, 0];
    let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wgpu quad indices"),
        contents: cast_slice(&indices),
        usage: wgpu::BufferUsages::INDEX,
    });

    let instance_capacity = 64usize;
    let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu instance buffer"),
        size: (instance_capacity * mem::size_of::<InstanceRaw>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let mesh_vertex_capacity = 1024usize;
    let mesh_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu mesh vertex buffer"),
        size: (mesh_vertex_capacity * mem::size_of::<deadlib_render_core::MeshVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let tmesh_vertex_capacity = 1024usize;
    let tmesh_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu textured-mesh vertex buffer"),
        size: (tmesh_vertex_capacity * mem::size_of::<TexturedMeshVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let tmesh_instance_capacity = 256usize;
    let tmesh_instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu textured-mesh instance buffer"),
        size: (tmesh_instance_capacity * mem::size_of::<TexturedMeshInstanceRaw>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let present_done = Arc::new(PresentCompletionCell::new());

    info!("{} (wgpu) backend initialized.", api.name());

    Ok(State {
        api,
        proj,
        _instance: instance,
        surface,
        adapter,
        device,
        queue,
        config,
        projection,
        projection_upload: Vec::with_capacity(projection_upload_capacity),
        offscreen_projection_upload: Vec::with_capacity(projection_upload_capacity),
        bind_layout,
        rgba_conversion,
        samplers: SamplerCache::default(),
        pipeline_layout,
        pipelines,
        yuv_pipelines,
        mesh_pipelines,
        tmesh_pipelines,
        tmesh_depth_pipelines,
        depth_clear_pipeline,
        depth_texture,
        capture_pipelines,
        depth_view,
        vertex_buffer,
        index_buffer,
        index_count: indices.len() as u32,
        instance_buffer,
        instance_capacity,
        uploads: TexturedMeshUploads::with_capacity(tmesh_vertex_capacity, 64),
        offscreen_uploads: TexturedMeshUploads::default(),
        offscreen_targets: Vec::with_capacity(4),
        cached_tmesh: DenseSlotMap::with_capacity(256),
        cached_tmesh_bytes: 0,
        mesh_vertex_buffer,
        mesh_vertex_capacity,
        tmesh_vertex_buffer,
        tmesh_vertex_capacity,
        tmesh_instance_buffer,
        tmesh_instance_capacity,
        window_size: (size.width, size.height),
        vsync_enabled,
        present_mode_policy,
        next_texture_id: 1,
        next_present_id: 1,
        present_done,
        last_completed_present_id: 0,
        screenshot_requested: false,
        captured_frame: None,
    })
}

#[cfg(target_os = "windows")]
#[inline(always)]
fn current_host_nanos() -> u64 {
    deadlib_platform::windows_rt::current_host_nanos()
}

#[cfg(not(target_os = "windows"))]
#[inline(always)]
const fn current_host_nanos() -> u64 {
    0
}

#[cfg(target_os = "windows")]
#[inline(always)]
const fn host_clock_trace() -> ClockDomainTrace {
    ClockDomainTrace::Qpc
}

#[cfg(not(target_os = "windows"))]
#[inline(always)]
const fn host_clock_trace() -> ClockDomainTrace {
    ClockDomainTrace::Unknown
}

#[inline(always)]
const fn wgpu_present_mode_trace(mode: wgpu::PresentMode) -> PresentModeTrace {
    match mode {
        wgpu::PresentMode::Fifo | wgpu::PresentMode::AutoVsync => PresentModeTrace::Fifo,
        wgpu::PresentMode::FifoRelaxed => PresentModeTrace::FifoRelaxed,
        wgpu::PresentMode::Mailbox => PresentModeTrace::Mailbox,
        wgpu::PresentMode::Immediate | wgpu::PresentMode::AutoNoVsync => {
            PresentModeTrace::Immediate
        }
    }
}

#[inline(always)]
fn next_present_id(state: &mut State) -> u32 {
    let id = state.next_present_id.max(1);
    state.next_present_id = state.next_present_id.wrapping_add(1);
    if state.next_present_id == 0 {
        state.next_present_id = 1;
    }
    id
}

#[inline(always)]
const fn smooth_present_interval(previous: u64, interval: u64) -> u64 {
    if interval == 0 {
        previous
    } else if previous == 0 {
        interval
    } else {
        previous.saturating_mul(3).saturating_add(interval) / 4
    }
}

#[inline(always)]
const fn wgpu_vendor_name(vendor_id: u32) -> &'static str {
    match vendor_id {
        0x10DE => "NVIDIA",
        0x1002 | 0x1022 => "AMD",
        0x8086 => "Intel",
        0x13B5 => "ARM",
        0x5143 => "Qualcomm",
        0x1010 => "ImgTec",
        0x106B => "Apple",
        0x1414 => "Microsoft",
        _ => "Unknown",
    }
}

fn log_wgpu_adapter_info(api: Api, adapter: &wgpu::Adapter) {
    let info_data = adapter.get_info();
    let vendor_name = wgpu_vendor_name(info_data.vendor);
    let name = {
        let trimmed = info_data.name.trim();
        if trimmed.is_empty() {
            "<unknown>".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let driver = {
        let a = info_data.driver.trim();
        let b = info_data.driver_info.trim();
        if a.is_empty() && b.is_empty() {
            "unknown".to_string()
        } else if b.is_empty() {
            a.to_string()
        } else if a.is_empty() {
            b.to_string()
        } else {
            format!("{a}, {b}")
        }
    };
    info!(
        "{} adapter: {} [{}], driver {}, backend {:?} (vendor=0x{:04x}, device=0x{:04x}, type={:?})",
        api.name(),
        name,
        vendor_name,
        driver,
        info_data.backend,
        info_data.vendor,
        info_data.device,
        info_data.device_type
    );
}

fn init_uniform_proj(device: &wgpu::Device, queue: &wgpu::Queue, projection: Matrix4) -> ProjState {
    let align = u64::from(device.limits().min_uniform_buffer_offset_alignment);
    let stride = if align > 0 {
        PROJ_BYTES.div_ceil(align) * align
    } else {
        PROJ_BYTES
    };
    let capacity = 4usize;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu projection"),
        size: (capacity as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let proj_array = projection.to_cols_array_2d();
    queue.write_buffer(&buffer, 0, cast_slice(&proj_array));
    let offscreen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu offscreen projection"),
        size: (capacity as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&offscreen_buffer, 0, cast_slice(&proj_array));

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wgpu proj layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(PROJ_BYTES),
            },
            count: None,
        }],
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wgpu proj group"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: proj_binding(&buffer),
        }],
    });
    let offscreen_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wgpu offscreen proj group"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: proj_binding(&offscreen_buffer),
        }],
    });

    ProjState::Uniform {
        stride,
        capacity,
        buffer,
        group,
        offscreen_buffer,
        offscreen_group,
        layout,
    }
}

#[inline(always)]
const fn proj_binding(buffer: &wgpu::Buffer) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer,
        offset: 0,
        size: wgpu::BufferSize::new(PROJ_BYTES),
    })
}

pub fn create_texture(
    state: &mut State,
    image: &RgbaImage,
    sampler_desc: SamplerDesc,
) -> Result<Texture, Box<dyn Error>> {
    // wgpu otherwise panics on allocation failure. Capture the whole upload,
    // including any validation errors caused by a failed allocation.
    let validation = state.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let internal = state.device.push_error_scope(wgpu::ErrorFilter::Internal);
    let out_of_memory = state
        .device
        .push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let size = wgpu::Extent3d {
        width: image.width(),
        height: image.height(),
        depth_or_array_layers: 1,
    };

    let texture = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wgpu texture"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        texture_binding_view_dimension: None,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    state.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        image.as_raw(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * size.width),
            rows_per_image: Some(size.height),
        },
        size,
    );

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let groups = create_texture_groups(state, sampler_desc, [&view, &view, &view], None);

    // Native wgpu resolves these immediately, without waiting for GPU work.
    // Report allocation failure before secondary invalid-resource errors.
    for scope in [out_of_memory, internal, validation] {
        if let Some(error) = block_on(scope.pop()) {
            return Err(error.into());
        }
    }
    let id = next_texture_id(state);

    Ok(Texture {
        id,
        images: TextureImages::Rgba {
            texture,
            _view: view,
        },
        sampler_desc,
        groups,
    })
}

fn create_texture_groups(
    state: &mut State,
    sampler_desc: SamplerDesc,
    views: [&wgpu::TextureView; 3],
    conversion: Option<&wgpu::Buffer>,
) -> SamplerCache<wgpu::BindGroup> {
    let mut groups = SamplerCache::default();
    for desc in texture_sampler_variants(sampler_desc) {
        if groups.get(desc).is_some() {
            continue;
        }
        let sampler = get_sampler(state, desc);
        let conversion = conversion.unwrap_or(&state.rgba_conversion);
        let bind_group = state.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wgpu texture bind group"),
            layout: &state.bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(views[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(views[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(views[2]),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: conversion.as_entire_binding(),
                },
            ],
        });
        groups.insert(desc, bind_group);
    }
    groups
}

#[inline(always)]
const fn next_texture_id(state: &mut State) -> u64 {
    let id = state.next_texture_id;
    state.next_texture_id = state.next_texture_id.wrapping_add(1);
    id
}

fn create_plane_texture(
    state: &State,
    width: u32,
    height: u32,
    label: &'static str,
    pixels: &[u8],
) -> Result<(wgpu::Texture, wgpu::TextureView), Box<dyn Error>> {
    if width == 0 || height == 0 || pixels.len() != width as usize * height as usize {
        return Err(std::io::Error::other("invalid YUV420 plane").into());
    }
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        texture_binding_view_dimension: None,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    write_plane(&state.queue, &texture, width, height, pixels);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Ok((texture, view))
}

#[inline(always)]
fn write_plane(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    pixels: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

pub fn create_yuv420_texture(
    state: &mut State,
    upload: Yuv420Upload<'_>,
    sampler_desc: SamplerDesc,
) -> Result<Texture, Box<dyn Error>> {
    if !upload.is_valid() {
        return Err(std::io::Error::other("invalid YUV420 planes").into());
    }
    let (y_texture, y_view) =
        create_plane_texture(state, upload.width, upload.height, "wgpu video Y", upload.y)?;
    let (u_texture, u_view) = create_plane_texture(
        state,
        upload.width / 2,
        upload.height / 2,
        "wgpu video U",
        upload.u,
    )?;
    let (v_texture, v_view) = create_plane_texture(
        state,
        upload.width / 2,
        upload.height / 2,
        "wgpu video V",
        upload.v,
    )?;
    let params = [upload.levels, upload.coeffs];
    let conversion = state
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wgpu video conversion"),
            contents: cast_slice(&params),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
    let groups = create_texture_groups(
        state,
        sampler_desc,
        [&y_view, &u_view, &v_view],
        Some(&conversion),
    );
    Ok(Texture {
        id: next_texture_id(state),
        images: TextureImages::Yuv420 {
            planes: Box::new([
                YuvPlane {
                    texture: y_texture,
                    _view: y_view,
                },
                YuvPlane {
                    texture: u_texture,
                    _view: u_view,
                },
                YuvPlane {
                    texture: v_texture,
                    _view: v_view,
                },
            ]),
            conversion,
            params,
        },
        sampler_desc,
        groups,
    })
}

fn create_depth_target(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wgpu depth texture"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        texture_binding_view_dimension: None,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn create_offscreen_target(
    state: &mut State,
    handle: TextureHandle,
    width: u32,
    height: u32,
    float_color: bool,
    with_depth: bool,
) -> OffscreenTarget {
    let width = width.max(1);
    let height = height.max(1);
    let raw = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wgpu actor-frame texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        texture_binding_view_dimension: None,
        format: if float_color {
            wgpu::TextureFormat::Rgba16Float
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = raw.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler_desc = SamplerDesc {
        filter: SamplerFilter::Linear,
        wrap: SamplerWrap::Clamp,
        mipmaps: false,
    };
    let groups = create_texture_groups(state, sampler_desc, [&view, &view, &view], None);
    let texture = Texture {
        id: next_texture_id(state),
        images: TextureImages::Rgba {
            texture: raw,
            _view: view,
        },
        sampler_desc,
        groups,
    };
    let depth = with_depth.then(|| {
        create_depth_target(
            &state.device,
            width,
            height,
            wgpu::TextureFormat::Depth16Unorm,
        )
    });
    OffscreenTarget {
        handle,
        width,
        height,
        float_color,
        texture,
        depth,
        initialized: false,
    }
}

fn ensure_offscreen_targets(state: &mut State, frame: &RenderFrame) {
    for (index, pass) in frame.render_targets.iter().enumerate() {
        let matches = state.offscreen_targets.get(index).is_some_and(|target| {
            target.handle == pass.texture_handle
                && target.width == pass.width.max(1)
                && target.height == pass.height.max(1)
                && target.float_color == pass.float_color
                && target.depth.is_some() == pass.depth
        });
        if matches {
            continue;
        }
        let target = create_offscreen_target(
            state,
            pass.texture_handle,
            pass.width,
            pass.height,
            pass.float_color,
            pass.depth,
        );
        if index < state.offscreen_targets.len() {
            state.offscreen_targets[index] = target;
        } else {
            state.offscreen_targets.push(target);
        }
    }
}

fn resolved_texture<'a, T: TextureLookup + ?Sized>(
    state: &'a State,
    textures: &'a T,
    handle: TextureHandle,
) -> Option<&'a Texture> {
    if is_render_target_texture(handle) {
        let handle = render_target_base_handle(handle);
        return state
            .offscreen_targets
            .iter()
            .find(|target| target.handle == handle)
            .map(|target| &target.texture);
    }
    textures.wgpu_texture(handle)
}

#[inline(always)]
fn texture_bind_group(
    texture: &Texture,
    handle: TextureHandle,
    repeat: bool,
    sampler: Option<MeshSampler>,
) -> &wgpu::BindGroup {
    let desc = texture_sampler_desc(texture.sampler_desc, handle, repeat, sampler);
    texture
        .groups
        .get(desc)
        .expect("texture creation prewarms every sampler binding")
}

struct PassDrawData<'a> {
    cameras: &'a [Matrix4],
    ops: &'a [DrawOp],
    sprite_buffer_offset: u64,
    mesh_buffer_offset: u64,
    tmesh_instance_offset: u64,
    geometry_sources: &'a [deadlib_render_core::TexturedMeshSource],
    camera_binding: CameraBinding,
}

#[derive(Clone, Copy)]
struct CameraBinding {
    buffer_start: usize,
    use_offscreen_proj: bool,
}

impl CameraBinding {
    const MAIN: Self = Self {
        buffer_start: 0,
        use_offscreen_proj: false,
    };
}

fn record_draw_ops<'pass, T: TextureLookup + ?Sized>(
    pass: &mut wgpu::RenderPass<'pass>,
    state: &'pass State,
    data: PassDrawData<'pass>,
    textures: &'pass T,
    write_alpha: bool,
    capture: Option<&'pass CapturePipelines>,
) -> u32 {
    let has_depth = capture.is_none_or(|p| p.depth.is_some());
    let camera_count = data.cameras.len();
    let texture_group = match state.proj {
        ProjState::Immediates => 0,
        ProjState::Uniform { .. } => 1,
    };
    let mut vertices_drawn = 0u64;
    let mut last_kind = None;
    let mut last_blend = None;
    let mut last_sprite_yuv = None;
    let mut bindings = DrawBindingCache::default();
    let mut tmesh_buffer_cache = TexturedMeshBufferCache::default();
    let mut last_tmesh_depth = None;
    let pipelines = if let Some(capture) = capture {
        &capture.sprites[write_alpha as usize]
    } else {
        &state.pipelines
    };
    let yuv_pipelines = if let Some(capture) = capture {
        &capture.video[write_alpha as usize]
    } else {
        &state.yuv_pipelines
    };
    let mesh_pipelines = if let Some(capture) = capture {
        &capture.meshes[write_alpha as usize]
    } else {
        &state.mesh_pipelines
    };
    let tmesh_pipelines = if let Some(capture) = capture {
        &capture.textured[write_alpha as usize]
    } else {
        &state.tmesh_pipelines
    };
    let tmesh_depth_pipelines = if let Some(capture) = capture {
        capture
            .depth
            .as_ref()
            .map(|p| &p[write_alpha as usize])
    } else {
        Some(&state.tmesh_depth_pipelines)
    };
    for op in data.ops {
        if has_depth && matches!(op, DrawOp::TexturedMesh(run) if run.clear_depth) {
            pass.set_pipeline(if let Some(capture) = capture {
                capture
                    .depth_clear
                    .as_ref()
                    .expect("depth capture has a clear pipeline")
            } else {
                &state.depth_clear_pipeline
            });
            pass.draw(0..3, 0..1);
            last_kind = None;
            last_blend = None;
            bindings = DrawBindingCache::default();
            tmesh_buffer_cache.reset();
        }
        match op {
            DrawOp::Sprite(run) => {
                let Some(tex) = resolved_texture(state, textures, run.texture_handle) else {
                    continue;
                };
                if last_kind != Some(0) {
                    pass.set_vertex_buffer(0, state.vertex_buffer.slice(..));
                    if bindings.instance_required(InstanceBinding::Sprite) {
                        pass.set_vertex_buffer(
                            1,
                            state.instance_buffer.slice(data.sprite_buffer_offset..),
                        );
                    }
                    if bindings.index_required() {
                        pass.set_index_buffer(
                            state.index_buffer.slice(..),
                            wgpu::IndexFormat::Uint16,
                        );
                    }
                    if last_kind == Some(1) && matches!(state.proj, ProjState::Immediates) {
                        // Only untextured meshes use a different layout. Sprites
                        // and textured meshes share immediate projection storage.
                        bindings.reset_camera();
                    }
                    last_kind = Some(0);
                    last_blend = None;
                }
                let yuv = tex.images.is_yuv420();
                if last_blend != Some(run.blend) || last_sprite_yuv != Some(yuv) {
                    pass.set_pipeline(if yuv {
                        yuv_pipelines.get(run.blend)
                    } else {
                        pipelines.get(run.blend)
                    });
                    last_blend = Some(run.blend);
                    last_sprite_yuv = Some(yuv);
                }
                if bindings.camera_required(run.camera) {
                    set_camera(
                        pass,
                        &state.proj,
                        run.camera,
                        camera_count,
                        data.cameras,
                        &state.projection,
                        data.camera_binding,
                    );
                }
                if bindings.texture_required(
                    tex.id,
                    texture_sampler_desc(tex.sampler_desc, run.texture_handle, false, None),
                ) {
                    pass.set_bind_group(
                        texture_group,
                        Some(texture_bind_group(tex, run.texture_handle, false, None)),
                        &[],
                    );
                    // Sprites share the mesh layout to retain immediate camera
                    // data. Wgpu requires its unused material group to be bound.
                    pass.set_bind_group(
                        texture_group + 1,
                        Some(texture_bind_group(tex, run.texture_handle, false, None)),
                        &[],
                    );
                }
                pass.draw_indexed(
                    0..state.index_count,
                    0,
                    run.instance_start..(run.instance_start + run.instance_count),
                );
                vertices_drawn += 4 * u64::from(run.instance_count);
            }
            DrawOp::Mesh(run) => {
                if run.vertex_count == 0 {
                    continue;
                }
                if last_kind != Some(1) {
                    pass.set_vertex_buffer(
                        0,
                        state.mesh_vertex_buffer.slice(data.mesh_buffer_offset..),
                    );
                    last_kind = Some(1);
                    last_blend = None;
                    if matches!(state.proj, ProjState::Immediates) {
                        bindings.reset_camera();
                    }
                }
                if last_blend != Some(run.blend) {
                    pass.set_pipeline(mesh_pipelines.get(run.blend));
                    last_blend = Some(run.blend);
                }
                if bindings.camera_required(run.camera) {
                    set_camera(
                        pass,
                        &state.proj,
                        run.camera,
                        camera_count,
                        data.cameras,
                        &state.projection,
                        data.camera_binding,
                    );
                }
                pass.draw(
                    run.vertex_start..(run.vertex_start + run.vertex_count),
                    0..1,
                );
                vertices_drawn += u64::from(run.vertex_count);
            }
            DrawOp::TexturedMesh(run) => {
                let Some(source) = data.geometry_sources.get(run.geometry as usize).copied() else {
                    continue;
                };
                if source.vertex_count() == 0 || run.instance_count == 0 {
                    continue;
                }
                let Some(tex) = resolved_texture(state, textures, run.texture_handle) else {
                    continue;
                };
                if last_kind != Some(2) {
                    if bindings.instance_required(InstanceBinding::TexturedMesh) {
                        pass.set_vertex_buffer(
                            1,
                            state
                                .tmesh_instance_buffer
                                .slice(data.tmesh_instance_offset..),
                        );
                    }
                    if last_kind == Some(1) && matches!(state.proj, ProjState::Immediates) {
                        bindings.reset_camera();
                    }
                    last_kind = Some(2);
                    last_blend = None;
                    tmesh_buffer_cache.reset();
                }
                let depth_mode = if has_depth {
                    run.depth_mode()
                } else {
                    deadlib_render_core::DepthMode::Off
                };
                if last_blend != Some(run.blend)
                    || last_tmesh_depth != Some(depth_mode)
                {
                    pass.set_pipeline(if let Some(pipelines) = tmesh_depth_pipelines {
                        pipelines[depth_mode as usize].get(run.blend)
                    } else {
                        tmesh_pipelines.get(run.blend)
                    });
                    last_blend = Some(run.blend);
                    last_tmesh_depth = Some(depth_mode);
                }
                if bindings.camera_required(run.camera) {
                    set_camera(
                        pass,
                        &state.proj,
                        run.camera,
                        camera_count,
                        data.cameras,
                        &state.projection,
                        data.camera_binding,
                    );
                }
                if bindings.texture_required(
                    tex.id,
                    texture_sampler_desc(tex.sampler_desc, run.texture_handle, true, run.sampler),
                ) {
                    pass.set_bind_group(
                        texture_group,
                        Some(texture_bind_group(
                            tex,
                            run.texture_handle,
                            true,
                            run.sampler,
                        )),
                        &[],
                    );
                }
                let additive =
                    resolved_texture(state, textures, run.additive_texture).unwrap_or(tex);
                pass.set_bind_group(
                    texture_group + 1,
                    Some(texture_bind_group(
                        additive,
                        run.additive_texture,
                        true,
                        None,
                    )),
                    &[],
                );
                if tmesh_buffer_cache.update_required(source) {
                    if let Some(buffer_key) = source.buffer_key() {
                        let Some(entry) = state.cached_tmesh.get_slot(buffer_key) else {
                            tmesh_buffer_cache.reset();
                            continue;
                        };
                        pass.set_vertex_buffer(0, entry.buffer.slice(..));
                    } else {
                        pass.set_vertex_buffer(0, state.tmesh_vertex_buffer.slice(..));
                    }
                }
                let draw_start = source.vertex_start();
                pass.draw(
                    draw_start..draw_start + source.vertex_count(),
                    run.instance_start..(run.instance_start + run.instance_count),
                );
                let tri_count = source.vertex_count() / 3;
                vertices_drawn += u64::from(tri_count) * u64::from(run.instance_count);
            }
        }
    }
    clamp_vertex_count(vertices_drawn)
}

#[inline(always)]
const fn clamp_vertex_count(count: u64) -> u32 {
    if count > u32::MAX as u64 {
        u32::MAX
    } else {
        count as u32
    }
}

pub fn update_texture(
    state: &mut State,
    texture: &mut Texture,
    image: &RgbaImage,
) -> Result<(), Box<dyn Error>> {
    let size = wgpu::Extent3d {
        width: image.width(),
        height: image.height(),
        depth_or_array_layers: 1,
    };
    state.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: match &texture.images {
                TextureImages::Rgba { texture, .. } => texture,
                TextureImages::Yuv420 { .. } => {
                    return Err(
                        std::io::Error::other("cannot upload RGBA into YUV420 texture").into(),
                    );
                }
            },
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        image.as_raw(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * size.width),
            rows_per_image: Some(size.height),
        },
        size,
    );
    Ok(())
}

pub fn update_yuv420_texture(
    state: &mut State,
    texture: &mut Texture,
    upload: Yuv420Upload<'_>,
) -> Result<(), Box<dyn Error>> {
    let TextureImages::Yuv420 {
        planes,
        conversion,
        params,
        ..
    } = &mut texture.images
    else {
        return Err(std::io::Error::other("cannot upload YUV420 into RGBA texture").into());
    };
    if !upload.is_valid() {
        return Err(std::io::Error::other("invalid YUV420 planes").into());
    }
    write_plane(
        &state.queue,
        &planes[0].texture,
        upload.width,
        upload.height,
        upload.y,
    );
    write_plane(
        &state.queue,
        &planes[1].texture,
        upload.width / 2,
        upload.height / 2,
        upload.u,
    );
    write_plane(
        &state.queue,
        &planes[2].texture,
        upload.width / 2,
        upload.height / 2,
        upload.v,
    );
    let next_params = [upload.levels, upload.coeffs];
    if *params != next_params {
        state
            .queue
            .write_buffer(conversion, 0, cast_slice(&next_params));
        *params = next_params;
    }
    Ok(())
}

#[inline(always)]
#[must_use]
pub const fn texture_is_yuv420(texture: &Texture) -> bool {
    texture.images.is_yuv420()
}

fn ensure_cached_tmesh(
    device: &wgpu::Device,
    cached_tmesh: &mut DenseSlotMap<CachedTMeshGeom>,
    cached_tmesh_bytes: &mut usize,
    cache_key: TMeshCacheKey,
    vertices: &[deadlib_render_core::TexturedMeshVertex],
) -> Option<u64> {
    if let Some((buffer_key, entry)) = cached_tmesh.get(cache_key) {
        return (entry.vertex_count == vertices.len() as u32).then_some(buffer_key);
    }

    let bytes = std::mem::size_of_val(vertices);
    if bytes > WGPU_TMESH_CACHE_MAX_BYTES
        || cached_tmesh_bytes.saturating_add(bytes) > WGPU_TMESH_CACHE_MAX_BYTES
    {
        return None;
    }

    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wgpu cached textured-mesh vertex buffer"),
        contents: cast_slice(vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let buffer_key = cached_tmesh.insert(
        cache_key,
        CachedTMeshGeom {
            buffer,
            vertex_count: vertices.len() as u32,
        },
    );
    *cached_tmesh_bytes = cached_tmesh_bytes.saturating_add(bytes);
    Some(buffer_key)
}

#[inline(always)]
pub const fn request_screenshot(state: &mut State) {
    state.screenshot_requested = true;
}

pub fn capture_frame(state: &mut State) -> Result<RgbaImage, Box<dyn Error>> {
    state
        .captured_frame
        .take()
        .ok_or_else(|| std::io::Error::other("No captured screenshot frame available").into())
}

pub fn draw(
    state: &mut State,
    frame: &RenderFrame,
    textures: &impl TextureLookup,
    apply_present_back_pressure: bool,
) -> Result<DrawStats, Box<dyn Error>> {
    #[inline(always)]
    fn elapsed_us_since(started: Instant) -> u32 {
        let elapsed = started.elapsed().as_micros();
        if elapsed > u128::from(u32::MAX) {
            u32::MAX
        } else {
            elapsed as u32
        }
    }

    let mut stats = DrawStats::default();
    let (width, height) = state.window_size;
    if width == 0 || height == 0 {
        return Ok(stats);
    }

    ensure_offscreen_targets(state, frame);
    stats.vertices = draw_offscreen_targets(state, frame, textures, &mut stats)?;

    let backend_prepare_started = Instant::now();
    {
        let uploads = &mut state.uploads;
        let device = &state.device;
        let cached_tmesh = &mut state.cached_tmesh;
        let cached_tmesh_bytes = &mut state.cached_tmesh_bytes;
        resolve_textured_meshes(frame, uploads, |cache_key, vertices| {
            ensure_cached_tmesh(
                device,
                cached_tmesh,
                cached_tmesh_bytes,
                cache_key,
                vertices,
            )
        });
        stats.storage = draw_storage_stats(frame, Some(uploads));
        // Report both retained staging stores; neither shrinks on live frames.
        stats.storage.capacities[1] = stats.storage.capacities[1].saturating_add(
            clamp_vertex_count(state.offscreen_uploads.vertices.capacity() as u64),
        );
        stats.storage.capacities[4] = stats.storage.capacities[4].saturating_add(
            clamp_vertex_count(state.offscreen_uploads.sources.capacity() as u64),
        );
    }
    stats.backend_prepare_us = stats
        .backend_prepare_us
        .saturating_add(elapsed_us_since(backend_prepare_started));

    let backend_upload_started = Instant::now();
    let instance_len = frame.sprite_instances.len();
    ensure_instance_capacity(state, instance_len);
    if instance_len > 0 {
        state.queue.write_buffer(
            &state.instance_buffer,
            0,
            cast_slice(frame.sprite_instances.as_slice()),
        );
    }
    let mesh_len = frame.mesh_vertices.len();
    ensure_mesh_vertex_capacity(state, mesh_len);
    if mesh_len > 0 {
        state.queue.write_buffer(
            &state.mesh_vertex_buffer,
            0,
            cast_slice(frame.mesh_vertices.as_slice()),
        );
    }
    let tmesh_len = state.uploads.vertices.len();
    ensure_tmesh_vertex_capacity(state, tmesh_len);
    if tmesh_len > 0 {
        state.queue.write_buffer(
            &state.tmesh_vertex_buffer,
            0,
            cast_slice(state.uploads.vertices.as_slice()),
        );
    }
    let tmesh_instance_len = frame.tmesh_instances.len();
    ensure_tmesh_instance_capacity(state, tmesh_instance_len);
    if tmesh_instance_len > 0 {
        state.queue.write_buffer(
            &state.tmesh_instance_buffer,
            0,
            cast_slice(frame.tmesh_instances.as_slice()),
        );
    }
    upload_projections(state, &frame.cameras);
    stats.backend_upload_us = stats
        .backend_upload_us
        .saturating_add(elapsed_us_since(backend_upload_started));

    let acquire_started = Instant::now();
    let (surface_frame, suboptimal) = match state.surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(frame) => (frame, false),
        wgpu::CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
        wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
            stats.acquire_us = elapsed_us_since(acquire_started);
            reconfigure_surface(state);
            return Ok(stats);
        }
        wgpu::CurrentSurfaceTexture::Timeout
        | wgpu::CurrentSurfaceTexture::Occluded
        | wgpu::CurrentSurfaceTexture::Validation => {
            stats.acquire_us = elapsed_us_since(acquire_started);
            return Ok(stats);
        }
    };
    stats.acquire_us = elapsed_us_since(acquire_started);
    let waited_for_image = stats.acquire_us >= WGPU_IMAGE_WAIT_THRESHOLD_US;
    let backend_setup_started = Instant::now();
    let view = surface_frame
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = state
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wgpu encoder"),
        });
    stats.backend_setup_us = stats
        .backend_setup_us
        .saturating_add(elapsed_us_since(backend_setup_started));

    let backend_record_started = Instant::now();
    let vertices_drawn;
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wgpu render pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(frame.clear_color[0]),
                        g: f64::from(frame.clear_color[1]),
                        b: f64::from(frame.clear_color[2]),
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &state.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });

        vertices_drawn = record_draw_ops(
            &mut pass,
            state,
            PassDrawData {
                cameras: &frame.cameras,
                ops: &frame.ops,
                sprite_buffer_offset: 0,
                mesh_buffer_offset: 0,
                tmesh_instance_offset: 0,
                geometry_sources: &state.uploads.sources,
                camera_binding: CameraBinding::MAIN,
            },
            textures,
            false,
            None,
        );
    }

    let screenshot_readback = if state.screenshot_requested {
        state.screenshot_requested = false;
        if state.config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
            let format = state.config.format;
            debug!(
                "wgpu screenshot: surface format={:?} size={}x{}",
                format, state.config.width, state.config.height
            );
            let width = state.config.width.max(1);
            let height = state.config.height.max(1);
            let bytes_per_row = 4 * width;
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded_bytes_per_row = bytes_per_row.div_ceil(align) * align;
            let readback_size = u64::from(padded_bytes_per_row) * u64::from(height);
            let readback_buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("wgpu screenshot readback"),
                size: readback_size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &surface_frame.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback_buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_bytes_per_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            Some((
                readback_buffer,
                width as usize,
                height as usize,
                padded_bytes_per_row as usize,
                state.config.format,
            ))
        } else {
            state.captured_frame = None;
            warn!(
                "{} (wgpu) surface does not support COPY_SRC; screenshot unavailable.",
                state.api.name()
            );
            None
        }
    } else {
        None
    };
    stats.backend_record_us = stats
        .backend_record_us
        .saturating_add(elapsed_us_since(backend_record_started));

    let submit_started = Instant::now();
    let submission_index = state
        .queue
        .submit(Some(encoder.finish()))
        .ok_or_else(|| std::io::Error::other("wgpu frame submission failed"))?;
    stats.submit_us = stats
        .submit_us
        .saturating_add(elapsed_us_since(submit_started));
    let submitted_present_id = next_present_id(state);
    let present_done = Arc::clone(&state.present_done);
    state.queue.on_submitted_work_done(move || {
        present_done.publish(submitted_present_id, current_host_nanos());
    });
    let present_started = Instant::now();
    state.queue.present(surface_frame);
    stats.present_us = elapsed_us_since(present_started);
    let mut back_pressure_waited = false;
    if apply_present_back_pressure && screenshot_readback.is_none() {
        // Uncapped wgpu submission can otherwise keep the CPU hot by queuing
        // work continuously; wait for this frame to retire before proceeding.
        let wait_started = Instant::now();
        let _ = state.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission_index),
            timeout: None,
        });
        let wait_us = elapsed_us_since(wait_started);
        stats.gpu_wait_us = stats.gpu_wait_us.saturating_add(wait_us);
        back_pressure_waited = wait_us >= WGPU_BACK_PRESSURE_THRESHOLD_US;
    }
    let mut queue_idle_waited = false;
    if let Some((readback_buffer, width, height, padded_row_bytes, format)) = screenshot_readback {
        let slice = readback_buffer.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let wait_started = Instant::now();
        let _ = state.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let wait_us = elapsed_us_since(wait_started);
        stats.gpu_wait_us = stats.gpu_wait_us.saturating_add(wait_us);
        queue_idle_waited = wait_us != 0;
        if rx.recv().is_ok_and(|res| res.is_ok()) {
            match slice.get_mapped_range() {
                Ok(data) => {
                    let row_bytes = width * 4;
                    let mut rgba = vec![0u8; row_bytes * height];
                    let swap_rb = matches!(
                        format,
                        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                    );
                    for y in 0..height {
                        let src = y * padded_row_bytes;
                        // Surface readback rows are already top-to-bottom for this path.
                        let dst = y * row_bytes;
                        if swap_rb {
                            let mut x = 0usize;
                            while x < width {
                                let s = src + x * 4;
                                let d = dst + x * 4;
                                rgba[d] = data[s + 2];
                                rgba[d + 1] = data[s + 1];
                                rgba[d + 2] = data[s];
                                rgba[d + 3] = data[s + 3];
                                x += 1;
                            }
                        } else {
                            rgba[dst..dst + row_bytes].copy_from_slice(&data[src..src + row_bytes]);
                        }
                    }
                    drop(data);
                    readback_buffer.unmap();
                    if let Some(img) = RgbaImage::from_raw(width as u32, height as u32, rgba) {
                        state.captured_frame = Some(img);
                    }
                }
                Err(err) => {
                    readback_buffer.unmap();
                    state.captured_frame = None;
                    warn!("wgpu screenshot readback failed: {err}");
                }
            }
        } else {
            readback_buffer.unmap();
            state.captured_frame = None;
            warn!("wgpu screenshot readback failed: map_async returned error");
        }
    }
    let completion = state
        .present_done
        .load_since(&mut state.last_completed_present_id);
    let in_flight_images = if completion.present_id == 0 {
        1
    } else if submitted_present_id >= completion.present_id {
        submitted_present_id
            .saturating_sub(completion.present_id)
            .min(u32::from(u8::MAX)) as u8
    } else {
        0
    };
    stats.present_stats = PresentStats {
        mode: wgpu_present_mode_trace(state.config.present_mode),
        display_clock: ClockDomainTrace::Unknown,
        host_clock: if completion.host_ns != 0 {
            host_clock_trace()
        } else {
            ClockDomainTrace::Unknown
        },
        in_flight_images,
        waited_for_image,
        applied_back_pressure: back_pressure_waited,
        queue_idle_waited,
        suboptimal,
        submitted_present_id,
        completed_present_id: completion.present_id,
        refresh_ns: completion.refresh_ns,
        actual_interval_ns: completion.interval_ns,
        present_margin_ns: 0,
        host_present_ns: completion.host_ns,
        calibration_error_ns: 0,
    };
    if suboptimal {
        reconfigure_surface(state);
    }

    stats.vertices = stats.vertices.saturating_add(vertices_drawn);
    Ok(stats)
}

/// Record the complete AFT workload in one command buffer. Disjoint slices
/// of the retained vertex and projection buffers let dependent targets execute
/// in order without a queue submission between every target. The buffers are
/// session-owned and grow only when a larger graph first appears; steady
/// gameplay performs bounded writes over the current frame and one submit.
fn draw_offscreen_targets(
    state: &mut State,
    frame: &RenderFrame,
    textures: &impl TextureLookup,
    stats: &mut DrawStats,
) -> Result<u32, std::io::Error> {
    if frame.render_targets.is_empty() {
        return Ok(0);
    }
    let prepare_started = Instant::now();
    resolve_render_target_textured_mesh_geometries(
        &frame.render_targets,
        &mut state.offscreen_uploads,
        |key, vertices| {
            ensure_cached_tmesh(
                &state.device,
                &mut state.cached_tmesh,
                &mut state.cached_tmesh_bytes,
                key,
                vertices,
            )
        },
    );
    stats.backend_prepare_us = stats
        .backend_prepare_us
        .saturating_add(elapsed_us(prepare_started.elapsed()));
    let mut total_tmesh_instances = 0;
    let mut total_instances = 0;
    let mut total_mesh_vertices = 0;
    for target in &frame.render_targets {
        total_tmesh_instances += target.tmesh_instances.len();
        total_instances += target.sprite_instances.len();
        total_mesh_vertices += target.mesh_vertices.len();
    }

    let upload_started = Instant::now();
    ensure_instance_capacity(state, total_instances);
    ensure_mesh_vertex_capacity(state, total_mesh_vertices);
    ensure_tmesh_instance_capacity(state, total_tmesh_instances);
    ensure_tmesh_vertex_capacity(state, state.offscreen_uploads.vertices.len());
    if !state.offscreen_uploads.vertices.is_empty() {
        state.queue.write_buffer(
            &state.tmesh_vertex_buffer,
            0,
            cast_slice(&state.offscreen_uploads.vertices),
        );
    }
    upload_offscreen_projections(state, frame);
    upload_buffer_slices(
        &state.queue,
        &state.instance_buffer,
        total_instances * mem::size_of::<InstanceRaw>(),
        frame
            .render_targets
            .iter()
            .map(|target| cast_slice(&target.sprite_instances)),
    );
    upload_buffer_slices(
        &state.queue,
        &state.mesh_vertex_buffer,
        total_mesh_vertices * mem::size_of::<deadlib_render_core::MeshVertex>(),
        frame
            .render_targets
            .iter()
            .map(|target| cast_slice(&target.mesh_vertices)),
    );
    upload_buffer_slices(
        &state.queue,
        &state.tmesh_instance_buffer,
        total_tmesh_instances * mem::size_of::<TexturedMeshInstanceRaw>(),
        frame
            .render_targets
            .iter()
            .map(|target| cast_slice(&target.tmesh_instances)),
    );
    stats.backend_upload_us = stats
        .backend_upload_us
        .saturating_add(elapsed_us(upload_started.elapsed()));

    let setup_started = Instant::now();
    let mut encoder = state
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wgpu batched actor-frame texture encoder"),
        });
    stats.backend_setup_us = stats
        .backend_setup_us
        .saturating_add(elapsed_us(setup_started.elapsed()));

    let record_started = Instant::now();
    let mut vertices = 0u32;
    let mut instance_start = 0usize;
    let mut mesh_start = 0usize;
    let mut tmesh_instance_start = 0usize;
    let mut camera_start = 0usize;
    let mut geometry_start = 0usize;
    for (index, target_frame) in frame.render_targets.iter().enumerate() {
        let target = &state.offscreen_targets[index];
        let color_view = target
            .texture
            .rgba_view()
            .expect("offscreen targets are RGBA textures");
        let color_load = if target_frame.preserve && target.initialized {
            wgpu::LoadOp::Load
        } else {
            wgpu::LoadOp::Clear(wgpu::Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: if target_frame.alpha { 0.0 } else { 1.0 },
            })
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wgpu batched actor-frame texture pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: color_load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: target.depth.as_ref().map(|(_, view)| {
                wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: if target_frame.preserve && target.initialized {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(1.0)
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }
            }),
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        let [viewport_width, viewport_height] =
            deadlib_render_core::render_target_viewport(target_frame);
        pass.set_viewport(
            0.0,
            0.0,
            viewport_width as f32,
            viewport_height as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(0, 0, viewport_width, viewport_height);
        vertices = vertices.saturating_add(record_draw_ops(
            &mut pass,
            state,
            PassDrawData {
                cameras: &target_frame.cameras,
                ops: &target_frame.ops,
                sprite_buffer_offset: (instance_start * mem::size_of::<InstanceRaw>()) as u64,
                mesh_buffer_offset: (mesh_start * mem::size_of::<deadlib_render_core::MeshVertex>())
                    as u64,
                tmesh_instance_offset: (tmesh_instance_start
                    * mem::size_of::<TexturedMeshInstanceRaw>())
                    as u64,
                // Transient sources already address the combined vertex upload;
                // cached sources keep their own buffer and start at zero.
                geometry_sources: &state.offscreen_uploads.sources
                    [geometry_start..geometry_start + target_frame.tmesh_geometries.len()],
                camera_binding: CameraBinding {
                    buffer_start: camera_start,
                    use_offscreen_proj: true,
                },
            },
            textures,
            target_frame.alpha,
            Some(
                &state.capture_pipelines[target_frame.float_color as usize]
                    [target_frame.depth as usize],
            ),
        ));
        drop(pass);
        geometry_start += target_frame.tmesh_geometries.len();
        tmesh_instance_start += target_frame.tmesh_instances.len();
        instance_start += target_frame.sprite_instances.len();
        mesh_start += target_frame.mesh_vertices.len();
        camera_start += target_frame.cameras.len() + 1;
    }
    stats.backend_record_us = stats
        .backend_record_us
        .saturating_add(elapsed_us(record_started.elapsed()));

    let submit_started = Instant::now();
    state
        .queue
        .submit(Some(encoder.finish()))
        .ok_or_else(|| std::io::Error::other("wgpu offscreen submission failed"))?;
    stats.submit_us = stats
        .submit_us
        .saturating_add(elapsed_us(submit_started.elapsed()));
    for target in &mut state.offscreen_targets[..frame.render_targets.len()] {
        target.initialized = true;
    }
    Ok(vertices)
}

#[inline(always)]
fn elapsed_us(elapsed: std::time::Duration) -> u32 {
    elapsed.as_micros().min(u128::from(u32::MAX)) as u32
}

fn upload_buffer_slices<'a>(
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    byte_len: usize,
    slices: impl Iterator<Item = &'a [u8]>,
) {
    let Some(size) = wgpu::BufferSize::new(byte_len as u64) else {
        return;
    };
    let mut slices = slices.filter(|bytes| !bytes.is_empty());
    let first = slices.next().expect("nonempty buffer upload");
    if first.len() == byte_len {
        queue.write_buffer(buffer, 0, first);
        return;
    }
    // Fill wgpu's staging memory directly, with one transfer for this buffer
    // across all targets. The destination offsets remain in target order.
    let Some(mut upload) = queue.write_buffer_with(buffer, 0, size) else {
        return;
    };
    let mut offset = 0;
    for bytes in std::iter::once(first).chain(slices) {
        let end = offset + bytes.len();
        upload.slice(offset..end).copy_from_slice(bytes);
        offset = end;
    }
    debug_assert_eq!(offset, byte_len);
}

fn upload_offscreen_projections(state: &mut State, frame: &RenderFrame) {
    let ProjState::Uniform { stride, .. } = &state.proj else {
        return;
    };
    let stride = *stride as usize;
    let matrix_count = frame
        .render_targets
        .iter()
        .map(|target| target.cameras.len() + 1)
        .sum::<usize>();
    ensure_projection_capacity(state, matrix_count.max(1));
    let changed = stage_offscreen_projection_upload(
        &mut state.offscreen_projection_upload,
        frame
            .render_targets
            .iter()
            .map(|target| target.cameras.as_slice()),
        &state.projection,
        stride,
        matrix_count,
    );
    if matrix_count == 0 || !changed {
        return;
    }

    let ProjState::Uniform {
        offscreen_buffer, ..
    } = &state.proj
    else {
        return;
    };
    state
        .queue
        .write_buffer(offscreen_buffer, 0, &state.offscreen_projection_upload);
}

fn stage_offscreen_projection_upload<'a>(
    upload: &mut Vec<u8>,
    camera_sets: impl IntoIterator<Item = &'a [Matrix4]>,
    fallback: &Matrix4,
    stride: usize,
    matrix_count: usize,
) -> bool {
    debug_assert!(stride >= PROJ_BYTES as usize);
    if matrix_count == 0 {
        // No offscreen targets is the usual case. Keep the allocation but
        // invalidate the staged bytes so the next pass will upload again.
        debug_assert!(camera_sets.into_iter().next().is_none());
        let changed = !upload.is_empty();
        upload.clear();
        return changed;
    }
    // Matrix starts need alignment; the final binding ends after its 64 bytes.
    let required_len = (matrix_count - 1) * stride + PROJ_BYTES as usize;
    let resized = upload.len() != required_len;
    if resized {
        upload.resize(required_len, 0);
    }
    let mut changed = resized;
    let mut offset = 0;
    let fallback = matrix_bytes(fallback);
    for cameras in camera_sets {
        let end = offset + cameras.len() * stride + PROJ_BYTES as usize;
        changed |= stage_camera_set(
            &mut upload[offset..end],
            cameras,
            fallback,
            stride,
            resized,
        );
        offset = end - PROJ_BYTES as usize + stride;
    }
    debug_assert_eq!(offset, matrix_count * stride);
    changed
}

#[inline(always)]
fn upload_projections(state: &mut State, cameras: &[Matrix4]) {
    let ProjState::Uniform { .. } = state.proj else {
        return;
    };
    let needed = cameras.len().saturating_add(1).max(1);
    ensure_projection_capacity(state, needed);

    let ProjState::Uniform { stride, .. } = &state.proj else {
        return;
    };
    let stride = *stride as usize;
    debug_assert!(stride >= PROJ_BYTES as usize);
    let changed = stage_projection_upload(
        &mut state.projection_upload,
        cameras,
        &state.projection,
        stride,
    );
    if !changed {
        return;
    }

    let ProjState::Uniform { buffer, .. } = &state.proj else {
        return;
    };
    state
        .queue
        .write_buffer(buffer, 0, &state.projection_upload);
}

fn stage_projection_upload(
    upload: &mut Vec<u8>,
    cameras: &[Matrix4],
    fallback: &Matrix4,
    stride: usize,
) -> bool {
    debug_assert!(stride >= PROJ_BYTES as usize);
    let required_len = cameras.len() * stride + PROJ_BYTES as usize;
    let resized = upload.len() != required_len;
    if resized {
        upload.resize(required_len, 0);
    }
    stage_camera_set(upload, cameras, matrix_bytes(fallback), stride, resized) | resized
}

#[inline(always)]
fn matrix_bytes(matrix: &Matrix4) -> &[u8; 64] {
    bytes_of::<[f32; 16]>(matrix.as_ref()).first_chunk().unwrap()
}

#[inline(always)]
fn stage_matrix(destination: &mut [u8; 64], source: &[u8; 64], resized: bool) -> bool {
    if resized || !bytes_equal(destination, source) {
        *destination = *source;
        true
    } else {
        false
    }
}

#[inline(always)]
fn stage_camera_set(
    upload: &mut [u8],
    cameras: &[Matrix4],
    fallback: &[u8; 64],
    stride: usize,
    resized: bool,
) -> bool {
    let (slots, last) = upload.split_at_mut(cameras.len() * stride);
    let mut changed = stage_matrix(last.first_chunk_mut().unwrap(), fallback, resized);
    if cameras.is_empty() {
        return changed;
    }
    if stride == 64 {
        // Packed matrices form a single span, so no per-matrix comparisons.
        let source = as_bytes(Matrix4::slice_as_cols_arrays(cameras));
        if resized || slots != source {
            slots.copy_from_slice(source);
            changed = true;
        }
    } else {
        for (destination, matrix) in slots.chunks_exact_mut(stride).zip(cameras) {
            changed |= stage_matrix(
                destination.first_chunk_mut().unwrap(),
                matrix_bytes(matrix),
                resized,
            );
        }
    }
    changed
}

fn set_camera(
    pass: &mut wgpu::RenderPass<'_>,
    proj: &ProjState,
    camera: u8,
    camera_count: usize,
    cameras: &[Matrix4],
    fallback: &Matrix4,
    binding: CameraBinding,
) {
    match proj {
        ProjState::Immediates => {
            let vp = cameras.get(camera as usize).unwrap_or(fallback);
            pass.set_immediates(0, bytes_of::<[f32; 16]>(vp.as_ref()));
        }
        ProjState::Uniform {
            group,
            offscreen_group,
            stride,
            ..
        } => {
            let idx = if (camera as usize) < camera_count {
                camera as usize
            } else {
                camera_count
            };
            let offset = (((binding.buffer_start + idx) as u64) * *stride) as u32;
            let group = if binding.use_offscreen_proj {
                offscreen_group
            } else {
                group
            };
            pass.set_bind_group(0, group, &[offset]);
        }
    }
}

pub fn resize(state: &mut State, width: u32, height: u32) {
    state.window_size = (width, height);
    if width == 0 || height == 0 {
        return;
    }
    reconfigure_surface(state);
}

pub const fn set_default_projection(state: &mut State, projection: Matrix4) {
    state.projection = projection;
}

pub fn cleanup(state: &mut State) {
    info!("{} (wgpu) backend cleanup complete.", state.api.name());
}

pub fn wait_for_idle(state: &mut State) {
    let _ = state.device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
}

fn ensure_instance_capacity(state: &mut State, needed: usize) {
    if needed <= state.instance_capacity {
        return;
    }
    let new_cap = needed.next_power_of_two().max(64);
    state.instance_buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu instance buffer"),
        size: (new_cap * mem::size_of::<InstanceRaw>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    state.instance_capacity = new_cap;
}

fn ensure_mesh_vertex_capacity(state: &mut State, needed: usize) {
    if needed <= state.mesh_vertex_capacity {
        return;
    }
    let new_cap = needed.next_power_of_two().max(1024);
    state.mesh_vertex_buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu mesh vertex buffer"),
        size: (new_cap * mem::size_of::<deadlib_render_core::MeshVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    state.mesh_vertex_capacity = new_cap;
}

fn ensure_tmesh_vertex_capacity(state: &mut State, needed: usize) {
    if needed <= state.tmesh_vertex_capacity {
        return;
    }
    let new_cap = needed.next_power_of_two().max(1024);
    state.tmesh_vertex_buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu textured-mesh vertex buffer"),
        size: (new_cap * mem::size_of::<TexturedMeshVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    state.tmesh_vertex_capacity = new_cap;
}

fn ensure_tmesh_instance_capacity(state: &mut State, needed: usize) {
    if needed <= state.tmesh_instance_capacity {
        return;
    }
    let new_cap = needed.next_power_of_two().max(256);
    state.tmesh_instance_buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu textured-mesh instance buffer"),
        size: (new_cap * mem::size_of::<TexturedMeshInstanceRaw>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    state.tmesh_instance_capacity = new_cap;
}

fn ensure_projection_capacity(state: &mut State, needed: usize) {
    let ProjState::Uniform {
        stride,
        capacity,
        buffer,
        group,
        offscreen_buffer,
        offscreen_group,
        layout,
    } = &mut state.proj
    else {
        return;
    };
    if needed <= *capacity {
        return;
    }
    let new_cap = needed.next_power_of_two().max(4);
    *buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu projection"),
        size: (new_cap as u64) * *stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    *offscreen_buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wgpu offscreen projection"),
        size: (new_cap as u64) * *stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    *group = state.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wgpu proj group"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: proj_binding(buffer),
        }],
    });
    *offscreen_group = state.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wgpu offscreen proj group"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: proj_binding(offscreen_buffer),
        }],
    });
    *capacity = new_cap;
    // Empty staging forces the next upload to initialize each new buffer.
    state.projection_upload.clear();
    state.offscreen_projection_upload.clear();
}

fn reconfigure_surface(state: &mut State) {
    if state.window_size.0 == 0 || state.window_size.1 == 0 {
        return;
    }
    let caps = state.surface.get_capabilities(&state.adapter);
    let new_format = pick_format(&caps);
    let format_changed = new_format != state.config.format;
    state.config.format = new_format;
    state.config.present_mode = pick_present_mode(
        &caps.present_modes,
        state.vsync_enabled,
        state.present_mode_policy,
    );
    state.config.alpha_mode = pick_alpha_mode(&caps);
    state.config.usage = pick_surface_usage(&caps);
    state.config.width = state.window_size.0;
    state.config.height = state.window_size.1;
    state.surface.configure(&state.device, &state.config);
    (state.depth_texture, state.depth_view) = create_depth_target(
        &state.device,
        state.config.width.max(1),
        state.config.height.max(1),
        DEPTH_FORMAT,
    );

    if matches!(state.proj, ProjState::Uniform { .. }) {
        let fallback = state.projection.to_cols_array_2d();
        if let ProjState::Uniform {
            buffer,
            offscreen_buffer,
            ..
        } = &state.proj
        {
            state.queue.write_buffer(buffer, 0, cast_slice(&fallback));
            state
                .queue
                .write_buffer(offscreen_buffer, 0, cast_slice(&fallback));
        }
        state.projection_upload.clear();
        state.offscreen_projection_upload.clear();
    }

    if format_changed {
        let (_, pipelines) = build_pipeline_set(
            &state.device,
            &state.proj,
            &state.pipeline_layout,
            state.config.format,
            false,
        );
        let (_, yuv_pipelines) = build_pipeline_set(
            &state.device,
            &state.proj,
            &state.pipeline_layout,
            state.config.format,
            true,
        );
        let (_, _, mesh_pipelines) =
            build_mesh_pipeline_set(&state.device, &state.proj, state.config.format);
        let (_, tmesh_pipelines, tmesh_depth_pipelines) = build_textured_mesh_pipeline_set(
            &state.device,
            &state.proj,
            &state.pipeline_layout,
            state.config.format,
        );
        state.pipelines = pipelines;
        state.yuv_pipelines = yuv_pipelines;
        state.mesh_pipelines = mesh_pipelines;
        state.tmesh_pipelines = tmesh_pipelines;
        state.tmesh_depth_pipelines = tmesh_depth_pipelines;
        state.depth_clear_pipeline =
            build_depth_clear(&state.device, state.config.format, DEPTH_FORMAT);
    }
}

fn pick_format(caps: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat {
    // Prefer 8-bit non-sRGB formats for consistent colors and correct screenshot
    // readback. The screenshot path assumes 4 bytes/pixel RGBA or BGRA; formats
    // like Rgb10a2 or Rgba16Float would produce garbled captures.
    const PREFERRED: &[wgpu::TextureFormat] = &[
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ];
    for &pref in PREFERRED {
        if caps.formats.contains(&pref) {
            return pref;
        }
    }
    // Fall back to the first non-sRGB, then the first format overall.
    caps.formats
        .iter()
        .copied()
        .find(|f| !f.has_srgb_suffix())
        .unwrap_or_else(|| caps.formats[0])
}

#[inline(always)]
fn pick_surface_usage(caps: &wgpu::SurfaceCapabilities) -> wgpu::TextureUsages {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
        usage |= wgpu::TextureUsages::COPY_SRC;
    }
    usage
}

#[inline(always)]
fn pick_alpha_mode(caps: &wgpu::SurfaceCapabilities) -> wgpu::CompositeAlphaMode {
    caps.alpha_modes
        .iter()
        .copied()
        .find(|mode| *mode == wgpu::CompositeAlphaMode::Opaque)
        .unwrap_or_else(|| {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Opaque)
        })
}

#[inline(always)]
const fn surface_write_mask() -> wgpu::ColorWrites {
    wgpu::ColorWrites::RED
        .union(wgpu::ColorWrites::GREEN)
        .union(wgpu::ColorWrites::BLUE)
}

fn pick_present_mode(
    modes: &[wgpu::PresentMode],
    vsync: bool,
    present_mode_policy: PresentModePolicy,
) -> wgpu::PresentMode {
    let preferred = if vsync {
        [
            wgpu::PresentMode::AutoVsync,
            wgpu::PresentMode::Fifo,
            wgpu::PresentMode::FifoRelaxed,
        ]
    } else if present_mode_policy == PresentModePolicy::Immediate {
        [
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::AutoNoVsync,
            wgpu::PresentMode::Mailbox,
        ]
    } else {
        [
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::AutoNoVsync,
            wgpu::PresentMode::Immediate,
        ]
    };

    preferred
        .iter()
        .copied()
        .find(|p| modes.contains(p))
        .unwrap_or_else(|| modes[0])
}

pub fn set_present_config(
    state: &mut State,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
) {
    if state.vsync_enabled == vsync_enabled && state.present_mode_policy == present_mode_policy {
        return;
    }
    state.vsync_enabled = vsync_enabled;
    state.present_mode_policy = present_mode_policy;
    reconfigure_surface(state);
}

fn blend_state(mode: BlendMode) -> Option<wgpu::BlendState> {
    let comp = |src, dst, op| wgpu::BlendComponent {
        src_factor: src,
        dst_factor: dst,
        operation: op,
    };
    match mode {
        BlendMode::NoEffect => Some(wgpu::BlendState {
            color: comp(
                wgpu::BlendFactor::Zero,
                wgpu::BlendFactor::One,
                wgpu::BlendOperation::Add,
            ),
            alpha: comp(
                wgpu::BlendFactor::Zero,
                wgpu::BlendFactor::One,
                wgpu::BlendOperation::Add,
            ),
        }),
        BlendMode::Alpha => Some(wgpu::BlendState {
            color: comp(
                wgpu::BlendFactor::SrcAlpha,
                wgpu::BlendFactor::OneMinusSrcAlpha,
                wgpu::BlendOperation::Add,
            ),
            alpha: comp(
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::OneMinusSrcAlpha,
                wgpu::BlendOperation::Add,
            ),
        }),
        BlendMode::Add => Some(wgpu::BlendState {
            color: comp(
                wgpu::BlendFactor::SrcAlpha,
                wgpu::BlendFactor::One,
                wgpu::BlendOperation::Add,
            ),
            alpha: comp(
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::OneMinusSrcAlpha,
                wgpu::BlendOperation::Add,
            ),
        }),
        BlendMode::Multiply => Some(wgpu::BlendState {
            color: comp(
                wgpu::BlendFactor::Dst,
                wgpu::BlendFactor::Zero,
                wgpu::BlendOperation::Add,
            ),
            alpha: comp(
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::OneMinusSrcAlpha,
                wgpu::BlendOperation::Add,
            ),
        }),
        BlendMode::Subtract => Some(wgpu::BlendState {
            color: comp(
                wgpu::BlendFactor::SrcAlpha,
                wgpu::BlendFactor::OneMinusSrcAlpha,
                wgpu::BlendOperation::ReverseSubtract,
            ),
            alpha: comp(
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::OneMinusSrcAlpha,
                wgpu::BlendOperation::ReverseSubtract,
            ),
        }),
    }
}

// All textured pipelines use these exact bindings. Reusing the layout also
// keeps wgpu from clearing immediate data when switching between them.
fn build_texture_pipeline_layout(
    device: &wgpu::Device,
    proj: &ProjState,
    bind_layout: &wgpu::BindGroupLayout,
) -> wgpu::PipelineLayout {
    match proj {
        ProjState::Immediates => {
            let layouts = [Some(bind_layout), Some(bind_layout)];
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("wgpu pipeline layout"),
                bind_group_layouts: &layouts,
                immediate_size: PROJ_BYTES as u32,
            })
        }
        ProjState::Uniform { layout, .. } => {
            let layouts = [Some(layout), Some(bind_layout), Some(bind_layout)];
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("wgpu pipeline layout"),
                bind_group_layouts: &layouts,
                immediate_size: 0,
            })
        }
    }
}

fn build_pipeline_set(
    device: &wgpu::Device,
    proj: &ProjState,
    pipeline_layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    yuv420: bool,
) -> (wgpu::ShaderModule, PipelineSet) {
    let shader_src = match (proj, yuv420) {
        (ProjState::Immediates, false) => SHADER_IMM,
        (ProjState::Uniform { .. }, false) => SHADER_UBO,
        (ProjState::Immediates, true) => YUV_SHADER_IMM,
        (ProjState::Uniform { .. }, true) => YUV_SHADER_UBO,
    };
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wgpu shader module"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(shader_src)),
    });

    let pipelines = build_pipelines(
        device,
        pipeline_layout,
        format,
        &shader,
        surface_write_mask(),
        Some(DEPTH_FORMAT),
    );

    (shader, pipelines)
}

fn build_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    write_mask: wgpu::ColorWrites,
    depth_format: Option<wgpu::TextureFormat>,
) -> PipelineSet {
    PipelineSet {
        alpha: build_pipeline(
            device,
            layout,
            format,
            BlendMode::Alpha,
            shader,
            write_mask,
            depth_format,
        ),
        add: build_pipeline(
            device,
            layout,
            format,
            BlendMode::Add,
            shader,
            write_mask,
            depth_format,
        ),
        multiply: build_pipeline(
            device,
            layout,
            format,
            BlendMode::Multiply,
            shader,
            write_mask,
            depth_format,
        ),
        subtract: build_pipeline(
            device,
            layout,
            format,
            BlendMode::Subtract,
            shader,
            write_mask,
            depth_format,
        ),
        no_effect: build_pipeline(
            device,
            layout,
            format,
            BlendMode::NoEffect,
            shader,
            write_mask,
            depth_format,
        ),
    }
}

fn build_mesh_pipeline_set(
    device: &wgpu::Device,
    proj: &ProjState,
    format: wgpu::TextureFormat,
) -> (wgpu::ShaderModule, wgpu::PipelineLayout, MeshPipelineSet) {
    let shader_src = match proj {
        ProjState::Immediates => MESH_SHADER_IMM,
        ProjState::Uniform { .. } => MESH_SHADER_UBO,
    };
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wgpu mesh shader module"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(shader_src)),
    });

    let pipeline_layout = match proj {
        ProjState::Immediates => device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wgpu mesh pipeline layout"),
            bind_group_layouts: &[],
            immediate_size: PROJ_BYTES as u32,
        }),
        ProjState::Uniform { layout, .. } => {
            let layouts = [Some(layout)];
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("wgpu mesh pipeline layout"),
                bind_group_layouts: &layouts,
                immediate_size: 0,
            })
        }
    };

    let pipelines = build_mesh_pipelines(
        device,
        &pipeline_layout,
        format,
        &shader,
        surface_write_mask(),
        Some(DEPTH_FORMAT),
    );

    (shader, pipeline_layout, pipelines)
}

fn build_mesh_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    write_mask: wgpu::ColorWrites,
    depth_format: Option<wgpu::TextureFormat>,
) -> MeshPipelineSet {
    MeshPipelineSet {
        alpha: build_mesh_pipeline(
            device,
            layout,
            format,
            BlendMode::Alpha,
            shader,
            write_mask,
            depth_format,
        ),
        add: build_mesh_pipeline(
            device,
            layout,
            format,
            BlendMode::Add,
            shader,
            write_mask,
            depth_format,
        ),
        multiply: build_mesh_pipeline(
            device,
            layout,
            format,
            BlendMode::Multiply,
            shader,
            write_mask,
            depth_format,
        ),
        subtract: build_mesh_pipeline(
            device,
            layout,
            format,
            BlendMode::Subtract,
            shader,
            write_mask,
            depth_format,
        ),
        no_effect: build_mesh_pipeline(
            device,
            layout,
            format,
            BlendMode::NoEffect,
            shader,
            write_mask,
            depth_format,
        ),
    }
}

fn build_textured_mesh_pipeline_set(
    device: &wgpu::Device,
    proj: &ProjState,
    pipeline_layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> (wgpu::ShaderModule, PipelineSet, [PipelineSet; 6]) {
    let shader_src = match proj {
        ProjState::Immediates => TMESH_SHADER_IMM,
        ProjState::Uniform { .. } => TMESH_SHADER_UBO,
    };
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wgpu textured-mesh shader module"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(shader_src)),
    });

    let pipelines = build_tmesh_pipelines(
        device,
        pipeline_layout,
        format,
        &shader,
        deadlib_render_core::DepthMode::Off,
        surface_write_mask(),
        Some(DEPTH_FORMAT),
    );
    let depth_pipelines = deadlib_render_core::DepthMode::ALL.map(|depth_mode| {
        build_tmesh_pipelines(
        device,
        pipeline_layout,
        format,
        &shader,
            depth_mode,
        surface_write_mask(),
        Some(DEPTH_FORMAT),
        )
    });

    (shader, pipelines, depth_pipelines)
}

fn build_tmesh_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    depth_mode: deadlib_render_core::DepthMode,
    write_mask: wgpu::ColorWrites,
    depth_format: Option<wgpu::TextureFormat>,
) -> PipelineSet {
    PipelineSet {
        alpha: build_tmesh_pipeline(
            device,
            layout,
            format,
            BlendMode::Alpha,
            shader,
            depth_mode,
            write_mask,
            depth_format,
        ),
        add: build_tmesh_pipeline(
            device,
            layout,
            format,
            BlendMode::Add,
            shader,
            depth_mode,
            write_mask,
            depth_format,
        ),
        multiply: build_tmesh_pipeline(
            device,
            layout,
            format,
            BlendMode::Multiply,
            shader,
            depth_mode,
            write_mask,
            depth_format,
        ),
        subtract: build_tmesh_pipeline(
            device,
            layout,
            format,
            BlendMode::Subtract,
            shader,
            depth_mode,
            write_mask,
            depth_format,
        ),
        no_effect: build_tmesh_pipeline(
            device,
            layout,
            format,
            BlendMode::NoEffect,
            shader,
            depth_mode,
            write_mask,
            depth_format,
        ),
    }
}

fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    mode: BlendMode,
    shader: &wgpu::ShaderModule,
    write_mask: wgpu::ColorWrites,
    depth_format: Option<wgpu::TextureFormat>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wgpu pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(vertex_layout()), Some(instance_layout())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: blend_state(mode),
                write_mask,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: Some(wgpu::Face::Back),
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: depth_format.map(|format| wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn build_mesh_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    mode: BlendMode,
    shader: &wgpu::ShaderModule,
    write_mask: wgpu::ColorWrites,
    depth_format: Option<wgpu::TextureFormat>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wgpu mesh pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(mesh_vertex_layout())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: blend_state(mode),
                write_mask,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: depth_format.map(|format| wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

// One prebuilt, buffer-free triangle resets depth without splitting the color pass.
fn build_depth_clear(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    depth_format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("model depth reset"),
        source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(
            r#"
            @vertex fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                let p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
                return vec4(p[i], 1.0, 1.0);
            }
            @fragment fn fs_main() -> @location(0) vec4<f32> { return vec4(0.0); }
        "#,
        )),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("model depth reset"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn build_tmesh_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    mode: BlendMode,
    shader: &wgpu::ShaderModule,
    depth_mode: deadlib_render_core::DepthMode,
    write_mask: wgpu::ColorWrites,
    depth_format: Option<wgpu::TextureFormat>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wgpu textured-mesh pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[
                Some(textured_mesh_vertex_layout()),
                Some(textured_mesh_instance_layout()),
            ],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: blend_state(mode),
                write_mask,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            // Culling is selected per instance in the fragment shader.
            // Hold strips use depth testing while remaining two-sided.
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: depth_format.map(|format| wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(depth_mode.writes()),
            depth_compare: Some(if depth_mode.on_fail() {
                wgpu::CompareFunction::Greater
            } else if depth_mode.tests() {
                wgpu::CompareFunction::LessEqual
            } else {
                wgpu::CompareFunction::Always
            }),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

const fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: mem::size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &VERT_ATTRS,
    }
}

const fn instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: mem::size_of::<InstanceRaw>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &INSTANCE_ATTRS,
    }
}

const fn mesh_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: mem::size_of::<deadlib_render_core::MeshVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &MESH_ATTRS,
    }
}

const fn textured_mesh_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: mem::size_of::<TexturedMeshVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &TMESH_ATTRS,
    }
}

const fn textured_mesh_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: mem::size_of::<TexturedMeshInstanceRaw>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &TMESH_INSTANCE_ATTRS,
    }
}

const VERT_ATTRS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
    0 => Float32x2,
    1 => Float32x2,
];

const MESH_ATTRS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
    0 => Float32x2, // pos
    1 => Float32x4, // color
];

const TMESH_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    4 => Float32x4, // normal and texture generation modes
    0 => Float32x3, // position
    1 => Float32x2, // texture coordinates
    2 => Float32x4, // color
    3 => Float32x2, // texture-matrix scale
];

// Pack adjacent UV/control fields to stay within the 16-attribute device limit.
const TMESH_INSTANCE_ATTRS: [wgpu::VertexAttribute; 11] = wgpu::vertex_attr_array![
    5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4,
    9 => Float32x4, 10 => Float32x4, 11 => Float32x4,
    12 => Float32x4, 13 => Float32x4, 14 => Float32x4, 15 => Float32x4,
];

const INSTANCE_ATTRS: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
    2 => Float32x4, // center xyz + pad
    3 => Float32x2, // size
    4 => Float32x2, // sin/cos
    5 => Float32x4, // tint
    6 => Float32x2, // uv scale
    7 => Float32x2, // uv offset
    8 => Float32x2, // local offset
    9 => Float32x2, // local offset sin/cos
    10 => Float32x4, // edge fade
    11 => Float32, // texture alpha-mask mode
];

const PROJ_BYTES: u64 = mem::size_of::<[[f32; 4]; 4]>() as u64;

#[inline(always)]
fn cast_slice<T: UploadBytes>(data: &[T]) -> &[u8] {
    as_bytes(data)
}

#[inline(always)]
const fn wgpu_filter_mode(filter: SamplerFilter) -> wgpu::FilterMode {
    match filter {
        SamplerFilter::Linear => wgpu::FilterMode::Linear,
        SamplerFilter::Nearest => wgpu::FilterMode::Nearest,
    }
}

#[inline(always)]
const fn wgpu_address_mode(wrap: SamplerWrap) -> wgpu::AddressMode {
    match wrap {
        SamplerWrap::Clamp => wgpu::AddressMode::ClampToEdge,
        SamplerWrap::Repeat => wgpu::AddressMode::Repeat,
    }
}

#[inline(always)]
fn sampler_descriptor(desc: SamplerDesc) -> wgpu::SamplerDescriptor<'static> {
    let filter = wgpu_filter_mode(desc.filter);
    let address = wgpu_address_mode(desc.wrap);
    let mip_filter = if desc.mipmaps {
        match desc.filter {
            SamplerFilter::Linear => wgpu::MipmapFilterMode::Linear,
            SamplerFilter::Nearest => wgpu::MipmapFilterMode::Nearest,
        }
    } else {
        wgpu::MipmapFilterMode::Nearest
    };
    wgpu::SamplerDescriptor {
        label: Some("wgpu sampler"),
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: filter,
        min_filter: filter,
        mipmap_filter: mip_filter,
        ..Default::default()
    }
}

fn get_sampler(state: &mut State, desc: SamplerDesc) -> wgpu::Sampler {
    if let Some(existing) = state.samplers.get(desc) {
        return existing.clone();
    }
    let sampler = state.device.create_sampler(&sampler_descriptor(desc));
    state.samplers.insert(desc, sampler.clone());
    sampler
}

const SHADER_IMM: &str = include_str!("shaders/wgpu_sprite.wgsl");
const YUV_SHADER_IMM: &str = include_str!("shaders/wgpu_sprite_yuv.wgsl");
const MESH_SHADER_IMM: &str = include_str!("shaders/wgpu_mesh.wgsl");
const TMESH_SHADER_IMM: &str = include_str!("shaders/wgpu_tmesh.wgsl");
const SHADER_UBO: &str = include_str!("shaders/wgpu_sprite_ubo.wgsl");
const YUV_SHADER_UBO: &str = include_str!("shaders/wgpu_sprite_yuv_ubo.wgsl");
const MESH_SHADER_UBO: &str = include_str!("shaders/wgpu_mesh_ubo.wgsl");
const TMESH_SHADER_UBO: &str = include_str!("shaders/wgpu_tmesh_ubo.wgsl");

#[cfg(all(
    test,
    target_os = "windows",
    not(target_pointer_width = "32"),
    not(target_vendor = "win7")
))]
mod pipeline_state_tests;

#[cfg(test)]
mod tests {
    use deadlib_render_core::upload::as_bytes;
    #[cfg(all(
        target_os = "windows",
        not(target_pointer_width = "32"),
        not(target_vendor = "win7")
    ))]
    #[test]
    #[ignore = "requires a Vulkan device and a window system"]
    fn texture_upload_recovers() {
        use super::{Api, PresentModePolicy, SamplerDesc, Window, create_texture, init};

        let event_loop = deadlib_window::event_loop::EventLoop::builder()
            .with_any_thread(true)
            .build()
            .expect("test event loop");
        let window = event_loop
            .create_window(Window::default_attributes().with_visible(false))
            .expect("hidden test window");
        let mut state = init(
            Api::Vulkan,
            Arc::new(window),
            Matrix4::IDENTITY,
            false,
            PresentModePolicy::Immediate,
            false,
        )
        .expect("wgpu backend");
        let invalid = deadlib_image::RgbaImage::new(0, 1);
        let valid = deadlib_image::RgbaImage::from_pixel(2, 2, deadlib_image::Rgba([255; 4]));
        for _ in 0..2 {
            let result = create_texture(&mut state, &invalid, SamplerDesc::default());
            assert!(matches!(
                result
                    .as_ref()
                    .err()
                    .and_then(|error| error.downcast_ref::<wgpu::Error>()),
                Some(wgpu::Error::Validation { .. })
            ));
            create_texture(&mut state, &valid, SamplerDesc::default())
                .expect("valid upload after failure");
        }
    }

    #[cfg(all(
        target_os = "windows",
        not(target_pointer_width = "32"),
        not(target_vendor = "win7")
    ))]
    #[test]
    #[ignore = "requires OpenGL, Vulkan, and DirectX devices and a window system"]
    fn surface_resize_preserves_caller_projection() {
        use super::{Api, PresentModePolicy, Window, init, resize, set_default_projection};

        let event_loop = deadlib_window::event_loop::EventLoop::builder()
            .with_any_thread(true)
            .build()
            .expect("test event loop");
        let projection =
            deadlib_math::Mat4::orthographic_rh_gl(-10.0, 10.0, -5.0, 5.0, -1.0, 1.0);
        for api in [Api::OpenGL, Api::Vulkan, Api::DirectX] {
            let window = event_loop
                .create_window(Window::default_attributes().with_visible(false))
                .expect("hidden test window");
            let mut state = init(
                api,
                Arc::new(window),
                projection,
                false,
                PresentModePolicy::Immediate,
                false,
            )
            .expect("wgpu backend");
            assert_eq!(state.projection, projection);
            let mut columns = projection.to_cols_array();
            columns[12] = 0.25;
            columns[13] = -0.5;
            let custom = Matrix4::from_cols_array(&columns);
            set_default_projection(&mut state, custom);
            for (width, height) in [
                (640, 480),
                (1920, 1080),
                (3840, 780),
                (0, 480),
                (640, 0),
                (80, 60),
            ] {
                resize(&mut state, width, height);
                assert_eq!(state.projection, custom);
                assert_eq!(state.window_size, (width, height));
            }
        }
    }

    use super::{
        DrawBindingCache, InstanceBinding, MESH_SHADER_IMM, MESH_SHADER_UBO, Matrix4,
        PresentCompletion, PresentCompletionCell, SHADER_IMM, SHADER_UBO, TMESH_SHADER_IMM,
        TMESH_SHADER_UBO, YUV_SHADER_IMM, YUV_SHADER_UBO, clamp_vertex_count,
        stage_offscreen_projection_upload, stage_projection_upload,
    };
    use deadlib_render_core::{SamplerDesc, SamplerFilter, SamplerWrap};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    const STRIDE: usize = 256;

    #[test]
    fn shaders_validate() {
        for source in [
            SHADER_IMM,
            SHADER_UBO,
            YUV_SHADER_IMM,
            YUV_SHADER_UBO,
            MESH_SHADER_IMM,
            MESH_SHADER_UBO,
            TMESH_SHADER_IMM,
            TMESH_SHADER_UBO,
        ] {
            let module = naga::front::wgsl::parse_str(source).expect("shader parses");
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .expect("shader validates");
        }
    }

    #[cfg(all(
        target_os = "windows",
        not(target_pointer_width = "32"),
        not(target_vendor = "win7")
    ))]
    #[test]
    #[ignore = "requires a Vulkan device and a window system"]
    fn textured_backfaces_are_culled() {
        use super::{
            Api, PresentModePolicy, SamplerDesc, Texture, TextureLookup, Window, capture_frame,
            create_texture, draw, init, request_screenshot,
        };
        use deadlib_render_core::{
            BlendMode, DrawOp, RenderFrame, TexturedMeshGeometry, TexturedMeshInstanceRaw,
            TexturedMeshRun, TexturedMeshVertex, TexturedMeshVertices,
        };
        struct Textures(Texture);
        impl TextureLookup for Textures {
            fn wgpu_texture(&self, _: deadlib_render_core::TextureHandle) -> Option<&Texture> {
                Some(&self.0)
            }
        }
        let event_loop = deadlib_window::event_loop::EventLoop::builder()
            .with_any_thread(true)
            .build()
            .expect("test event loop");
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(deadlib_window::dpi::PhysicalSize::new(64, 64)),
            )
            .expect("hidden test window");
        let mut state = init(
            Api::Vulkan,
            Arc::new(window),
            Matrix4::IDENTITY,
            false,
            PresentModePolicy::Immediate,
            false,
        )
        .expect("wgpu backend");
        let image = deadlib_image::RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                deadlib_image::Rgba([0, 255, 0, 255])
            } else {
                deadlib_image::Rgba([255; 4])
            }
        });
        let textures = Textures(
            create_texture(&mut state, &image, SamplerDesc::default()).expect("fixture texture"),
        );
        let mut vertices = Vec::new();
        for (points, uv) in [
            (
                [[-0.8, -0.8, 0.0], [0.8, -0.8, 0.0], [0.0, 0.8, 0.0]],
                [0.25, 0.5],
            ),
            (
                [[-0.8, -0.8, 0.0], [0.0, 0.8, 0.0], [0.8, -0.8, 0.0]],
                [0.75, 0.5],
            ),
        ] {
            for pos in points {
                vertices.push(TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos,
                    uv,
                    color: [1.0; 4],
                    tex_matrix_scale: [1.0; 2],
                });
            }
        }
        let mut frame = RenderFrame {
            clear_color: [0.0, 0.0, 0.0, 1.0],
            render_targets: Vec::new(),
            cameras: Vec::new(),
            sprite_instances: Vec::new(),
            mesh_vertices: Vec::new(),
            tmesh_instances: vec![TexturedMeshInstanceRaw::new(
                Matrix4::IDENTITY,
                [1.0; 4],
                [1.0; 2],
                [0.0; 2],
                [0.0; 2],
                false,
            )],
            tmesh_geometries: vec![TexturedMeshGeometry {
                vertices: TexturedMeshVertices::Shared(vertices.into()),
                cache_key: 0,
            }],
            ops: vec![DrawOp::TexturedMesh(TexturedMeshRun {
                sampler: None,
                additive_texture: 0,
                texture_handle: 1,
                blend: BlendMode::Alpha,
                camera: 0,
                geometry: 0,
                instance_start: 0,
                instance_count: 1,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
            })],
        };
        // Depth testing must preserve the same per-instance cull choice.
        for depth in [false, true] {
            let DrawOp::TexturedMesh(run) = &mut frame.ops[0] else {
                unreachable!()
            };
            run.depth_test = depth;
            run.depth_write = depth;
            for (transform, expected) in [
                (Matrix4::IDENTITY, [0, 255, 0]),
                (
                    Matrix4::from_rotation_z(std::f32::consts::FRAC_PI_2),
                    [0, 255, 0],
                ),
                (Matrix4::from_rotation_y(std::f32::consts::PI), [255; 3]),
            ] {
                for cull in [false, true] {
                    let mut instance = TexturedMeshInstanceRaw::new(
                        transform, [1.0; 4], [1.0; 2], [0.0; 2], [0.0; 2], false,
                    );
                    instance.cull_mode = f32::from(cull);
                    frame.tmesh_instances[0] = instance;
                    request_screenshot(&mut state);
                    draw(&mut state, &frame, &textures, false).expect("render fixture");
                    let captured = capture_frame(&mut state).expect("read fixture pixels");
                    assert_eq!(
                        captured
                            .get_pixel(captured.width() / 2, captured.height() / 2)
                            .0[..3],
                        if cull { expected } else { [255; 3] },
                        "depth={depth} cull={cull} transform={transform:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn draw_binding_cache_keeps_exact_camera_and_texture_bindings() {
        let mut cache = DrawBindingCache::default();

        assert!(cache.camera_required(2));
        assert!(!cache.camera_required(2));
        cache.reset_camera();
        assert!(cache.camera_required(2));

        assert!(cache.texture_required(7, SamplerDesc::default()));
        assert!(!cache.texture_required(7, SamplerDesc::default()));
        assert!(cache.texture_required(
            7,
            SamplerDesc {
                wrap: SamplerWrap::Repeat,
                ..SamplerDesc::default()
            }
        ));
        assert!(cache.texture_required(
            8,
            SamplerDesc {
                wrap: SamplerWrap::Repeat,
                ..SamplerDesc::default()
            }
        ));
        assert!(!cache.texture_required(
            8,
            SamplerDesc {
                wrap: SamplerWrap::Repeat,
                ..SamplerDesc::default()
            }
        ));
    }

    #[test]
    fn draw_binding_cache_retains_index_and_tracks_instance_slot_kind() {
        let mut cache = DrawBindingCache::default();

        assert!(cache.index_required());
        assert!(!cache.index_required());
        assert!(cache.instance_required(InstanceBinding::Sprite));
        assert!(!cache.instance_required(InstanceBinding::Sprite));
        assert!(cache.instance_required(InstanceBinding::TexturedMesh));
        assert!(!cache.instance_required(InstanceBinding::TexturedMesh));
        assert!(cache.instance_required(InstanceBinding::Sprite));
    }

    #[test]
    fn draw_binding_cache_rebinds_filter_on_the_same_image() {
        let mut cache = DrawBindingCache::default();
        let linear = SamplerDesc::default();
        let nearest = SamplerDesc {
            filter: SamplerFilter::Nearest,
            ..linear
        };
        assert!(cache.texture_required(7, nearest));
        assert!(!cache.texture_required(7, nearest));
        assert!(cache.texture_required(7, linear));
        assert!(cache.texture_required(7, nearest));
        assert!(cache.texture_required(7, linear));
    }

    #[test]
    fn vertex_count_clamps_only_at_the_u32_stats_boundary() {
        assert_eq!(clamp_vertex_count(0), 0);
        assert_eq!(clamp_vertex_count(u64::from(u32::MAX) - 1), u32::MAX - 1);
        assert_eq!(clamp_vertex_count(u64::from(u32::MAX)), u32::MAX);
        assert_eq!(clamp_vertex_count(u64::from(u32::MAX) + 1), u32::MAX);
    }

    #[test]
    fn projection_staging_matches_scalar_native_endian_reference() {
        fn reference(
            upload: &mut Vec<u8>,
            sets: &[&[Matrix4]],
            fallback: &Matrix4,
            stride: usize,
        ) -> bool {
            let count: usize = sets.iter().map(|c| c.len() + 1).sum();
            let len = if count == 0 {
                0
            } else {
                (count - 1) * stride + 64
            };
            let mut changed = upload.len() != len;
            upload.resize(len, 0);
            for (i, matrix) in sets
                .iter()
                .flat_map(|set| set.iter().chain(Some(fallback)))
                .enumerate()
            {
                for (j, value) in matrix.to_cols_array().iter().enumerate() {
                    let bytes = value.to_ne_bytes();
                    let offset = i * stride + j * 4;
                    let slot = &mut upload[offset..offset + 4];
                    changed |= slot != bytes;
                    slot.copy_from_slice(&bytes);
                }
            }
            changed
        }

        let mut seed = 123456789u32;
        let mut matrix = || {
            Matrix4::from_cols_array(&std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                f32::from_bits(seed)
            }))
        };
        let cameras: Vec<_> = (0..40).map(|_| matrix()).collect();
        let mut dirty = cameras.clone();
        dirty[20].w_axis.x = f32::from_bits(dirty[20].w_axis.x.to_bits() ^ 1);
        let fallback = matrix();
        for stride in [64, 128, 256, 512] {
            let mut old = Vec::new();
            let mut native = Vec::new();
            for len in [0, 1, 1, 4, 40, 40, 8, 0, 40, 2] {
                let values = &cameras[..len];
                let a = reference(&mut old, &[values], &fallback, stride);
                let b = stage_projection_upload(&mut native, values, &fallback, stride);
                assert_eq!(a, b);
                assert_eq!(old, native);
                // Alignment padding is preserved, not cleared on a cache hit.
                if len > 0 && stride > 64 {
                    old[64] = 0x5e;
                    native[64] = 0x5e;
                }
            }
            for values in [cameras.as_slice(), dirty.as_slice(), dirty.as_slice(), &cameras[..]] {
                let a = reference(&mut old, &[values], &fallback, stride);
                let b = stage_projection_upload(&mut native, values, &fallback, stride);
                assert_eq!(a, b);
                assert_eq!(old, native);
            }
            for sets in [
                vec![],
                vec![&cameras[..0]],
                vec![&cameras[..1], &cameras[3..7]],
                vec![&cameras[..1], &cameras[3..7]],
                vec![&cameras[..40], &cameras[..0], &cameras[3..9]],
                vec![&dirty[..40], &cameras[..0], &cameras[3..9]],
                vec![&cameras[..2]],
                vec![],
            ] {
                let count = sets.iter().map(|c| c.len() + 1).sum();
                let a = reference(&mut old, &sets, &fallback, stride);
                let b = stage_offscreen_projection_upload(
                    &mut native,
                    sets.iter().copied(),
                    &fallback,
                    stride,
                    count,
                );
                assert_eq!(a, b);
                assert_eq!(old, native);
            }
        }
    }

    #[test]
    fn projection_cache_compares_float_bits() {
        let mut upload = Vec::new();
        let positive_zero = Matrix4::from_cols_array(&[0.0; 16]);
        let mut negative_zero_bits = [0.0; 16];
        negative_zero_bits[12] = -0.0;
        let negative_zero = Matrix4::from_cols_array(&negative_zero_bits);

        assert!(stage_projection_upload(
            &mut upload,
            &[],
            &positive_zero,
            STRIDE,
        ));
        assert!(stage_projection_upload(
            &mut upload,
            &[],
            &negative_zero,
            STRIDE,
        ));
        assert!(!stage_projection_upload(
            &mut upload,
            &[],
            &negative_zero,
            STRIDE,
        ));
    }

    #[test]
    fn projection_cache_stages_cameras_then_fallback_with_zero_padding() {
        let mut upload = Vec::new();
        let cameras = [Matrix4::from_scale([2.0, 3.0, 4.0].into())];
        let fallback = Matrix4::from_translation([5.0, 6.0, 7.0].into());

        assert!(stage_projection_upload(
            &mut upload,
            &cameras,
            &fallback,
            STRIDE,
        ));
        assert_eq!(upload.len(), STRIDE + 64);
        assert_eq!(
            &upload[..64],
            as_bytes(&cameras[0].to_cols_array())
        );
        assert_eq!(
            &upload[STRIDE..STRIDE + 64],
            as_bytes(&fallback.to_cols_array())
        );
        assert!(upload[64..STRIDE].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn offscreen_projection_upload_keeps_each_pass_fallback_adjacent() {
        let mut upload = Vec::new();
        let first = [Matrix4::from_translation([1.0, 2.0, 3.0].into())];
        let second = [
            Matrix4::from_scale([2.0, 3.0, 4.0].into()),
            Matrix4::from_rotation_z(0.5),
        ];
        let fallback = Matrix4::from_translation([5.0, 6.0, 7.0].into());

        assert!(stage_offscreen_projection_upload(
            &mut upload,
            [first.as_slice(), second.as_slice()],
            &fallback,
            STRIDE,
            5,
        ));

        let expected = [first[0], fallback, second[0], second[1], fallback];
        assert_eq!(upload.len(), (expected.len() - 1) * STRIDE + 64);
        for (slot, matrix) in upload.chunks(STRIDE).zip(&expected) {
            assert_eq!(&slot[..64], as_bytes(&matrix.to_cols_array()));
            assert!(slot[64..].iter().all(|byte| *byte == 0));
        }
        assert!(!stage_offscreen_projection_upload(
            &mut upload,
            [first.as_slice(), second.as_slice()],
            &fallback,
            STRIDE,
            5,
        ));

        let allocation = upload.as_ptr();
        let empty: [Matrix4; 0] = [];
        assert!(stage_offscreen_projection_upload(
            &mut upload,
            [empty.as_slice()],
            &fallback,
            STRIDE,
            1,
        ));
        assert_eq!(upload.as_ptr(), allocation);
        assert_eq!(upload.len(), 64);
        assert_eq!(
            &upload[..64],
            as_bytes(&fallback.to_cols_array())
        );

        assert!(stage_offscreen_projection_upload(
            &mut upload,
            [first.as_slice(), second.as_slice()],
            &fallback,
            STRIDE,
            5,
        ));
        assert_eq!(upload.as_ptr(), allocation);

        assert!(stage_offscreen_projection_upload(
            &mut upload,
            std::iter::empty::<&[Matrix4]>(),
            &fallback,
            STRIDE,
            0,
        ));
        assert!(upload.is_empty());
        assert!(!stage_offscreen_projection_upload(
            &mut upload,
            std::iter::empty::<&[Matrix4]>(),
            &fallback,
            STRIDE,
            0,
        ));
    }

    #[test]
    fn completion_cell_publishes_coherent_intervals_and_smoothing() {
        let cell = PresentCompletionCell::new();
        assert_eq!(cell.load().present_id, 0);

        cell.publish(1, 100);
        assert_eq!(
            cell.load(),
            PresentCompletion {
                present_id: 1,
                host_ns: 100,
                interval_ns: 0,
                refresh_ns: 0,
            }
        );

        cell.publish(2, 116);
        assert_eq!(
            cell.load(),
            PresentCompletion {
                present_id: 2,
                host_ns: 116,
                interval_ns: 16,
                refresh_ns: 16,
            }
        );

        cell.publish(3, 136);
        assert_eq!(
            cell.load(),
            PresentCompletion {
                present_id: 3,
                host_ns: 136,
                interval_ns: 20,
                refresh_ns: 17,
            }
        );

        cell.publish(4, 0);
        assert_eq!(
            cell.load(),
            PresentCompletion {
                present_id: 4,
                host_ns: 136,
                interval_ns: 0,
                refresh_ns: 17,
            }
        );
    }

    #[test]
    fn completion_cell_reports_each_observed_interval_once() {
        let cell = PresentCompletionCell::new();
        let mut last_present_id = 0;
        assert_eq!(
            cell.load_since(&mut last_present_id),
            PresentCompletion::default()
        );

        // The reader may skip completions; smoothing still includes them all.
        cell.publish(1, 100);
        cell.publish(2, 116);
        cell.publish(3, 136);
        let latest = PresentCompletion {
            present_id: 3,
            host_ns: 136,
            interval_ns: 20,
            refresh_ns: 17,
        };
        assert_eq!(cell.load_since(&mut last_present_id), latest);
        assert_eq!(last_present_id, 3);
        assert_eq!(
            cell.load_since(&mut last_present_id),
            PresentCompletion {
                interval_ns: 0,
                ..latest
            }
        );

        // An unavailable timestamp preserves the clock and refresh estimate.
        cell.publish(u32::MAX, 0);
        assert_eq!(
            cell.load_since(&mut last_present_id),
            PresentCompletion {
                present_id: u32::MAX,
                interval_ns: 0,
                ..latest
            }
        );
        // Present IDs wrap to one, which must still be observed as new.
        cell.publish(1, 140);
        assert_eq!(
            cell.load_since(&mut last_present_id),
            PresentCompletion {
                present_id: 1,
                host_ns: 140,
                interval_ns: 4,
                refresh_ns: 13,
            }
        );
        assert_eq!(last_present_id, 1);
    }

    #[test]
    fn completion_cell_never_exposes_a_torn_snapshot() {
        let cell = Arc::new(PresentCompletionCell::new());
        let done = Arc::new(AtomicBool::new(false));
        let writer_cell = Arc::clone(&cell);
        let writer_done = Arc::clone(&done);
        let writer = std::thread::spawn(move || {
            for present_id in 1..=10_000 {
                writer_cell.publish(present_id, u64::from(present_id) * 10);
            }
            writer_done.store(true, Ordering::Release);
        });

        while !done.load(Ordering::Acquire) {
            let snapshot = cell.load();
            if snapshot.present_id == 0 {
                continue;
            }
            assert_eq!(snapshot.host_ns, u64::from(snapshot.present_id) * 10);
            if snapshot.present_id == 1 {
                assert_eq!(snapshot.interval_ns, 0);
                assert_eq!(snapshot.refresh_ns, 0);
            } else {
                assert_eq!(snapshot.interval_ns, 10);
                assert_eq!(snapshot.refresh_ns, 10);
            }
        }
        writer.join().expect("completion writer");
        assert_eq!(cell.load().present_id, 10_000);
    }
}
