#![cfg(target_os = "macos")]

mod encoder_cache;

use core_graphics_types::geometry::CGSize;
use deadlib_render_core::{
    BlendMode, ClockDomainTrace, DrawOp, DrawStats, FastU64Map, MeshSampler, MeshVertex,
    PresentModePolicy, PresentModeTrace, PresentStats, RenderFrame, RenderTargetFrame,
    SamplerCache, SamplerDesc, SamplerFilter, SamplerWrap, SpriteInstanceRaw, TMeshCacheKey,
    TextureHandle, TexturedMeshBufferCache, TexturedMeshInstanceRaw, TexturedMeshUploads,
    TexturedMeshVertex, Yuv420Upload, draw_storage_stats, is_render_target_texture,
    render_target_base_handle, resolve_textured_mesh_geometries,
    resolve_textured_meshes, texture_sampler_desc, texture_sampler_variants,
};
use foreign_types::ForeignType;
use glam::Mat4 as Matrix4;
use image::RgbaImage;
use log::{debug, info, warn};
use metal::*;
use objc::{
    msg_send,
    rc::autoreleasepool,
    runtime::{Object, YES},
    sel, sel_impl,
};
use std::{
    error::Error,
    mem, ptr,
    sync::{Arc, Mutex},
    time::Instant,
};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

use encoder_cache::{BufferUpdate, CullMode, DrawKind, EncoderCache};

const FRAMES_IN_FLIGHT: usize = 3;
const IMAGE_WAIT_THRESHOLD_US: u32 = 1_000;
const BACK_PRESSURE_THRESHOLD_US: u32 = 1_000;
const TMESH_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;
const COLOR_FORMAT: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;
const DEPTH_FORMAT: MTLPixelFormat = MTLPixelFormat::Depth32Float;
const SHADER: &str = include_str!("shaders/renderer.metal");

const _: () = assert!(mem::size_of::<SpriteInstanceRaw>() == 100);
const _: () = assert!(mem::size_of::<MeshVertex>() == 24);
const _: () = assert!(mem::size_of::<TexturedMeshVertex>() == 60);
const _: () = assert!(mem::size_of::<TexturedMeshInstanceRaw>() == 184);

pub struct Texture {
    id: u64,
    images: TextureImages,
    sampler_desc: SamplerDesc,
    samplers: SamplerCache<SamplerState>,
    mipmaps: bool,
}

enum TextureImages {
    Rgba(metal::Texture),
    Yuv420 {
        planes: [metal::Texture; 3],
        levels: [f32; 4],
        coeffs: [f32; 4],
    },
}

impl TextureImages {
    #[inline(always)]
    const fn is_yuv420(&self) -> bool {
        matches!(self, Self::Yuv420 { .. })
    }

    #[inline(always)]
    fn primary(&self) -> &TextureRef {
        match self {
            Self::Rgba(texture) => texture,
            Self::Yuv420 { planes, .. } => &planes[0],
        }
    }
}

pub trait TextureLookup {
    fn metal_texture(&self, handle: TextureHandle) -> Option<&Texture>;
}

struct PipelineSet {
    alpha: RenderPipelineState,
    add: RenderPipelineState,
    multiply: RenderPipelineState,
    subtract: RenderPipelineState,
    no_effect: RenderPipelineState,
}

impl PipelineSet {
    #[inline(always)]
    fn get(&self, blend: BlendMode) -> &RenderPipelineStateRef {
        match blend {
            BlendMode::Alpha => &self.alpha,
            BlendMode::Add => &self.add,
            BlendMode::Multiply => &self.multiply,
            BlendMode::Subtract => &self.subtract,
            BlendMode::NoEffect => &self.no_effect,
        }
    }
}

struct DynamicBuffer {
    raw: Buffer,
    capacity: usize,
}

impl DynamicBuffer {
    fn new(device: &DeviceRef, capacity: usize) -> Self {
        let capacity = capacity.max(4).next_power_of_two();
        Self {
            raw: device.new_buffer(capacity as u64, MTLResourceOptions::StorageModeShared),
            capacity,
        }
    }

    fn upload<T: bytemuck::Pod>(&mut self, device: &DeviceRef, values: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(values);
        if bytes.len() > self.capacity {
            *self = Self::new(device, bytes.len());
        }
        if !bytes.is_empty() {
            // SAFETY: Metal allocated at least `capacity` writable shared bytes and the
            // source is a valid byte view whose length was checked above.
            unsafe {
                ptr::copy_nonoverlapping(bytes.as_ptr(), self.raw.contents().cast(), bytes.len());
            }
        }
    }
}

struct FrameBuffers {
    sprites: DynamicBuffer,
    meshes: DynamicBuffer,
    tmeshes: DynamicBuffer,
    tmesh_instances: DynamicBuffer,
    command: Option<CommandBuffer>,
    submitted_id: u32,
}

#[derive(Default)]
struct TextureUploadState {
    batch: Option<(CommandBuffer, BlitCommandEncoder)>,
    uploads: u64,
    batches: u64,
}

impl TextureUploadState {
    #[inline]
    fn blit(&mut self, queue: &CommandQueueRef) -> &BlitCommandEncoderRef {
        let (_, blit) = self.batch.get_or_insert_with(|| {
            let command = queue.new_command_buffer();
            command.set_label("Metal texture uploads");
            let blit = command.new_blit_command_encoder().to_owned();
            (command.to_owned(), blit)
        });
        blit
    }
}

impl FrameBuffers {
    fn new(device: &DeviceRef) -> Self {
        Self {
            sprites: DynamicBuffer::new(device, 64 * mem::size_of::<SpriteInstanceRaw>()),
            meshes: DynamicBuffer::new(device, 1024 * mem::size_of::<MeshVertex>()),
            tmeshes: DynamicBuffer::new(device, 1024 * mem::size_of::<TexturedMeshVertex>()),
            tmesh_instances: DynamicBuffer::new(
                device,
                64 * mem::size_of::<TexturedMeshInstanceRaw>(),
            ),
            command: None,
            submitted_id: 0,
        }
    }
}

struct CachedTMesh {
    buffer: Buffer,
    vertex_count: u32,
}

struct OffscreenTarget {
    handle: TextureHandle,
    width: u32,
    height: u32,
    texture: Texture,
    _depth: metal::Texture,
    pass: FramePass,
    frames: [FrameBuffers; FRAMES_IN_FLIGHT],
    uploads: TexturedMeshUploads,
    initialized: bool,
}

#[derive(Default)]
struct CacheStats {
    hits: u64,
    misses: u64,
    saturated: u64,
}

/// Direct Metal renderer state, owned and used only by the render thread.
///
/// The three dynamic upload sets live for the session and are reused only after
/// their command buffer completes. One session-lifetime render-pass descriptor
/// and its color attachment are reconfigured without per-frame object lookup.
/// Retained textured geometry is warmed on first draw, stored in dense slots
/// behind a fast key map, capped at 16 MiB, and saturates instead of pruning. A
/// saturated miss falls back to the current frame's bounded upload buffer.
/// Texture uploads share one render-thread-owned blit command per draw batch.
/// The command buffer retains staging resources from encoding through completion.
/// Texture uploads copy packed source pixels directly into staging buffers.
/// Cache entries are freed by the render thread during cleanup;
/// hit/miss/saturation counters are logged then. Per-frame maintenance is O(draw
/// ops + visible geometry), and the only unbounded GPU wait is explicit back
/// pressure or reuse of one of the three in-flight frame slots.
pub struct State {
    window: Arc<Window>,
    device: Device,
    queue: CommandQueue,
    layer: MetalLayer,
    sprite_pipelines: PipelineSet,
    opaque_sprite_pipelines: PipelineSet,
    yuv_pipelines: PipelineSet,
    opaque_yuv_pipelines: PipelineSet,
    mesh_pipelines: PipelineSet,
    opaque_mesh_pipelines: PipelineSet,
    tmesh_pipelines: PipelineSet,
    opaque_tmesh_pipelines: PipelineSet,
    depth_states: [DepthStencilState; 6],
    depth_clear: DepthStencilState,
    depth_clear_pipeline: RenderPipelineState,
    depth: metal::Texture,
    render_pass: FramePass,
    offscreen_targets: Vec<OffscreenTarget>,
    frames: [FrameBuffers; FRAMES_IN_FLIGHT],
    frame_index: usize,
    window_size: (u32, u32),
    projection: Matrix4,
    uploads: TexturedMeshUploads,
    texture_uploads: TextureUploadState,
    cached_tmesh_slots: FastU64Map<u32>,
    cached_tmeshes: Vec<CachedTMesh>,
    cached_tmesh_bytes: usize,
    cache_stats: CacheStats,
    samplers: SamplerCache<SamplerState>,
    next_texture_id: u64,
    next_present_id: u32,
    completed_present_id: u32,
    completed_host_ns: u64,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    screenshot_requested: bool,
    captured_frame: Option<RgbaImage>,
    /// The update time of the next frame to report on once it is shown.
    report_update_ns: Option<u64>,
    /// Update and presented host times of frames shown, filled by Metal's
    /// presented handlers on their own thread.
    shown: Arc<Mutex<Vec<(u64, u64)>>>,
}

pub fn init(
    window: Arc<Window>,
    projection: Matrix4,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    gfx_debug_enabled: bool,
) -> Result<State, Box<dyn Error>> {
    info!("Initializing native Metal backend...");
    let device = Device::system_default()
        .ok_or_else(|| std::io::Error::other("No Metal device is available"))?;
    info!("Using Metal device: {}", device.name());
    if gfx_debug_enabled {
        info!("Metal API validation is controlled by the MTL_DEBUG_LAYER environment variable");
    }

    let mut layer = MetalLayer::new();
    layer.set_device(&device);
    layer.set_pixel_format(COLOR_FORMAT);
    layer.set_presents_with_transaction(false);
    layer.set_framebuffer_only(false);
    layer.set_maximum_drawable_count(FRAMES_IN_FLIGHT as u64);
    layer.set_contents_scale(window.scale_factor());
    attach_layer(&window, &mut layer)?;

    let size = window.inner_size();
    let window_size = (size.width, size.height);
    set_layer_size(&layer, size.width, size.height);
    set_layer_present_config(&layer, vsync_enabled);

    let options = CompileOptions::new();
    let library = device
        .new_library_with_source(SHADER, &options)
        .map_err(std::io::Error::other)?;
    let sprite_pipelines =
        build_pipeline_set(&device, &library, "sprite_vertex", "sprite_fragment", true)?;
    let opaque_sprite_pipelines =
        build_pipeline_set(&device, &library, "sprite_vertex", "sprite_fragment", false)?;
    let yuv_pipelines = build_pipeline_set(
        &device,
        &library,
        "sprite_vertex",
        "sprite_yuv_fragment",
        true,
    )?;
    let opaque_yuv_pipelines = build_pipeline_set(
        &device,
        &library,
        "sprite_vertex",
        "sprite_yuv_fragment",
        false,
    )?;
    let mesh_pipelines =
        build_pipeline_set(&device, &library, "mesh_vertex", "mesh_fragment", true)?;
    let opaque_mesh_pipelines =
        build_pipeline_set(&device, &library, "mesh_vertex", "mesh_fragment", false)?;
    let tmesh_pipelines = build_pipeline_set(
        &device,
        &library,
        "textured_mesh_vertex",
        "textured_mesh_fragment",
        true,
    )?;
    let opaque_tmesh_pipelines = build_pipeline_set(
        &device,
        &library,
        "textured_mesh_vertex",
        "textured_mesh_fragment",
        false,
    )?;
    let depth_states = build_depth_states(&device);
    let clear_desc = DepthStencilDescriptor::new();
    clear_desc.set_depth_compare_function(MTLCompareFunction::Always);
    clear_desc.set_depth_write_enabled(true);
    let depth_clear = device.new_depth_stencil_state(&clear_desc);
    let clear_pipeline_desc = RenderPipelineDescriptor::new();
    let clear_vertex = library
        .get_function("depth_clear_vertex", None)
        .map_err(std::io::Error::other)?;
    clear_pipeline_desc.set_vertex_function(Some(&clear_vertex));
    clear_pipeline_desc.set_depth_attachment_pixel_format(DEPTH_FORMAT);
    let clear_color = clear_pipeline_desc
        .color_attachments()
        .object_at(0)
        .expect("color attachment");
    clear_color.set_pixel_format(COLOR_FORMAT);
    clear_color.set_write_mask(MTLColorWriteMask::empty());
    let depth_clear_pipeline = device
        .new_render_pipeline_state(&clear_pipeline_desc)
        .map_err(std::io::Error::other)?;
    let depth = create_depth_target(&device, size.width, size.height);
    let render_pass = create_render_pass(&depth);
    let queue = device.new_command_queue_with_max_command_buffer_count(FRAMES_IN_FLIGHT as u64);
    queue.set_label("Metal render queue");
    let frames = std::array::from_fn(|_| FrameBuffers::new(&device));

    Ok(State {
        window,
        device,
        queue,
        layer,
        sprite_pipelines,
        opaque_sprite_pipelines,
        yuv_pipelines,
        opaque_yuv_pipelines,
        mesh_pipelines,
        opaque_mesh_pipelines,
        tmesh_pipelines,
        opaque_tmesh_pipelines,
        depth_states,
        depth_clear,
        depth_clear_pipeline,
        depth,
        render_pass,
        offscreen_targets: Vec::new(),
        frames,
        frame_index: 0,
        window_size,
        projection,
        uploads: TexturedMeshUploads::with_capacity(1024, 64),
        texture_uploads: TextureUploadState::default(),
        cached_tmesh_slots: FastU64Map::with_capacity_and_hasher(256, Default::default()),
        cached_tmeshes: Vec::with_capacity(256),
        cached_tmesh_bytes: 0,
        cache_stats: CacheStats::default(),
        samplers: SamplerCache::default(),
        next_texture_id: 1,
        next_present_id: 1,
        completed_present_id: 0,
        completed_host_ns: 0,
        vsync_enabled,
        present_mode_policy,
        screenshot_requested: false,
        captured_frame: None,
        report_update_ns: None,
        shown: Arc::new(Mutex::new(Vec::new())),
    })
}

pub fn create_texture(
    state: &mut State,
    image: &RgbaImage,
    sampler_desc: SamplerDesc,
) -> Result<Texture, Box<dyn Error>> {
    validate_image(image)?;
    let desc = TextureDescriptor::new();
    desc.set_texture_type(MTLTextureType::D2);
    desc.set_pixel_format(MTLPixelFormat::RGBA8Unorm);
    desc.set_width(image.width() as u64);
    desc.set_height(image.height() as u64);
    desc.set_mipmap_level_count(mip_level_count(image, sampler_desc.mipmaps));
    desc.set_storage_mode(MTLStorageMode::Private);
    desc.set_usage(MTLTextureUsage::ShaderRead);
    let raw = state.device.new_texture(&desc);
    upload_texture(
        &state.device,
        &state.queue,
        &mut state.texture_uploads,
        &raw,
        image,
        sampler_desc.mipmaps,
    );
    let samplers = create_texture_samplers(state, sampler_desc);
    let id = state.next_texture_id;
    state.next_texture_id = state.next_texture_id.wrapping_add(1).max(1);
    Ok(Texture {
        id,
        images: TextureImages::Rgba(raw),
        sampler_desc,
        samplers,
        mipmaps: sampler_desc.mipmaps,
    })
}

pub fn update_texture(
    state: &mut State,
    texture: &mut Texture,
    image: &RgbaImage,
) -> Result<(), Box<dyn Error>> {
    validate_image(image)?;
    let TextureImages::Rgba(raw) = &texture.images else {
        return Err(std::io::Error::other("cannot upload RGBA into YUV420 texture").into());
    };
    if raw.width() != image.width() as u64 || raw.height() != image.height() as u64 {
        return Err(std::io::Error::other("Metal texture update dimensions do not match").into());
    }
    upload_texture(
        &state.device,
        &state.queue,
        &mut state.texture_uploads,
        raw,
        image,
        texture.mipmaps,
    );
    Ok(())
}

pub fn create_yuv420_texture(
    state: &mut State,
    upload: Yuv420Upload<'_>,
    sampler_desc: SamplerDesc,
) -> Result<Texture, Box<dyn Error>> {
    if !upload.is_valid() {
        return Err(std::io::Error::other("invalid YUV420 planes").into());
    }
    let make = |width: u32, height: u32| {
        let desc = TextureDescriptor::new();
        desc.set_texture_type(MTLTextureType::D2);
        desc.set_pixel_format(MTLPixelFormat::R8Unorm);
        desc.set_width(width as u64);
        desc.set_height(height as u64);
        desc.set_mipmap_level_count(1);
        desc.set_storage_mode(MTLStorageMode::Private);
        desc.set_usage(MTLTextureUsage::ShaderRead);
        state.device.new_texture(&desc)
    };
    let images = [
        make(upload.width, upload.height),
        make(upload.width / 2, upload.height / 2),
        make(upload.width / 2, upload.height / 2),
    ];
    for (texture, pixels, plane_width, plane_height) in [
        (&images[0], upload.y, upload.width, upload.height),
        (&images[1], upload.u, upload.width / 2, upload.height / 2),
        (&images[2], upload.v, upload.width / 2, upload.height / 2),
    ] {
        upload_plane(
            &state.device,
            &state.queue,
            &mut state.texture_uploads,
            texture,
            pixels,
            plane_width,
            plane_height,
        );
    }
    let samplers = create_texture_samplers(state, sampler_desc);
    let id = state.next_texture_id;
    state.next_texture_id = state.next_texture_id.wrapping_add(1).max(1);
    Ok(Texture {
        id,
        images: TextureImages::Yuv420 {
            planes: images,
            levels: upload.levels,
            coeffs: upload.coeffs,
        },
        sampler_desc,
        samplers,
        mipmaps: false,
    })
}

pub fn update_yuv420_texture(
    state: &mut State,
    texture: &mut Texture,
    upload: Yuv420Upload<'_>,
) -> Result<(), Box<dyn Error>> {
    if !upload.is_valid() {
        return Err(std::io::Error::other("invalid YUV420 planes").into());
    }
    let TextureImages::Yuv420 {
        planes: images,
        levels: texture_levels,
        coeffs: texture_coeffs,
    } = &mut texture.images
    else {
        return Err(std::io::Error::other("cannot upload YUV420 into RGBA texture").into());
    };
    for (texture, pixels, plane_width, plane_height) in [
        (&images[0], upload.y, upload.width, upload.height),
        (&images[1], upload.u, upload.width / 2, upload.height / 2),
        (&images[2], upload.v, upload.width / 2, upload.height / 2),
    ] {
        upload_plane(
            &state.device,
            &state.queue,
            &mut state.texture_uploads,
            texture,
            pixels,
            plane_width,
            plane_height,
        );
    }
    *texture_levels = upload.levels;
    *texture_coeffs = upload.coeffs;
    Ok(())
}

#[inline(always)]
pub const fn texture_is_yuv420(texture: &Texture) -> bool {
    texture.images.is_yuv420()
}

#[inline(always)]
pub fn request_screenshot(state: &mut State) {
    state.screenshot_requested = true;
}

/// Asks Metal to report when the next frame presented, updated at
/// `update_ns`, reaches the screen.
pub const fn report_next_present(state: &mut State, update_ns: u64) {
    state.report_update_ns = Some(update_ns);
}

/// Moves the reports that have arrived into `shown`: the update and
/// presented host times of each frame shown.
pub fn take_shown(state: &mut State, shown: &mut Vec<(u64, u64)>) {
    if let Ok(mut reports) = state.shown.lock() {
        shown.append(&mut reports);
    }
}

/// Has `drawable` report its presented time, in host nanoseconds, with the
/// frame's update time. Metal leaves presentedTime zero for a drawable that
/// was never shown.
fn report_presented(
    drawable: &MetalDrawableRef,
    update_ns: u64,
    shown: &Arc<Mutex<Vec<(u64, u64)>>>,
) {
    let shown = Arc::clone(shown);
    let handler = block::ConcreteBlock::new(move |drawable: &DrawableRef| {
        // presentedTime is in seconds of the host clock, mach_absolute_time.
        let seconds = drawable.presented_time();
        if seconds > 0.0
            && let Ok(mut shown) = shown.lock()
        {
            shown.push((update_ns, (seconds * 1e9).round() as u64));
        }
    })
    .copy();
    drawable.add_presented_handler(&handler);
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
    autoreleasepool(|| draw_inner(state, frame, textures, apply_present_back_pressure))
}

fn draw_inner(
    state: &mut State,
    frame: &RenderFrame,
    textures: &impl TextureLookup,
    apply_present_back_pressure: bool,
) -> Result<DrawStats, Box<dyn Error>> {
    flush_texture_uploads(&mut state.texture_uploads);
    let mut stats = DrawStats::default();
    let (width, height) = state.window_size;
    if width == 0 || height == 0 {
        return Ok(stats);
    }

    let prepare_started = Instant::now();
    ensure_offscreen_targets(state, &frame.render_targets);
    for (index, target_frame) in frame.render_targets.iter().enumerate() {
        let State {
            device,
            cached_tmesh_slots,
            cached_tmeshes,
            cached_tmesh_bytes,
            cache_stats,
            offscreen_targets,
            ..
        } = state;
        resolve_textured_mesh_geometries(
            &target_frame.tmesh_geometries,
            &mut offscreen_targets[index].uploads,
            |key, vertices| {
                ensure_cached_tmesh(
                    device,
                    cached_tmesh_slots,
                    cached_tmeshes,
                    cached_tmesh_bytes,
                    cache_stats,
                    key,
                    vertices,
                )
            },
        );
    }
    {
        let device = &state.device;
        let slots = &mut state.cached_tmesh_slots;
        let cache = &mut state.cached_tmeshes;
        let cache_bytes = &mut state.cached_tmesh_bytes;
        let cache_stats = &mut state.cache_stats;
        resolve_textured_meshes(frame, &mut state.uploads, |key, vertices| {
            ensure_cached_tmesh(
                device,
                slots,
                cache,
                cache_bytes,
                cache_stats,
                key,
                vertices,
            )
        });
        stats.storage = draw_storage_stats(frame, Some(&state.uploads));
    }
    stats.backend_prepare_us = elapsed_us(prepare_started);

    let slot_index = state.frame_index;
    let upload_started = Instant::now();
    retire_frame_slot(state, slot_index, &mut stats);
    {
        let slot = &mut state.frames[slot_index];
        slot.sprites.upload(&state.device, &frame.sprite_instances);
        slot.meshes.upload(&state.device, &frame.mesh_vertices);
        slot.tmeshes.upload(&state.device, &state.uploads.vertices);
        slot.tmesh_instances
            .upload(&state.device, &frame.tmesh_instances);
    }
    for (index, target_frame) in frame.render_targets.iter().enumerate() {
        let target = &mut state.offscreen_targets[index];
        let slot = &mut target.frames[slot_index];
        slot.sprites
            .upload(&state.device, &target_frame.sprite_instances);
        slot.meshes
            .upload(&state.device, &target_frame.mesh_vertices);
        slot.tmeshes.upload(&state.device, &target.uploads.vertices);
        slot.tmesh_instances
            .upload(&state.device, &target_frame.tmesh_instances);
    }
    stats.backend_upload_us = elapsed_us(upload_started);

    let acquire_started = Instant::now();
    // draw()'s autorelease pool keeps the borrowed drawable alive through presentation.
    let Some(drawable) = state.layer.next_drawable() else {
        stats.acquire_us = elapsed_us(acquire_started);
        return Ok(stats);
    };
    stats.acquire_us = elapsed_us(acquire_started);
    let waited_for_image = stats.acquire_us >= IMAGE_WAIT_THRESHOLD_US;
    let submitted_id = next_present_id(&mut state.next_present_id);

    let setup_started = Instant::now();
    configure_render_pass(
        &state.render_pass.color,
        drawable.texture(),
        frame.clear_color,
    );
    let command = state.queue.new_command_buffer();
    command.set_label("Metal frame");
    let mut offscreen_vertices = 0u32;
    for (index, target_frame) in frame.render_targets.iter().enumerate() {
        let target = &state.offscreen_targets[index];
        target
            .pass
            .color
            .set_load_action(if target_frame.preserve && target.initialized {
                MTLLoadAction::Load
            } else {
                MTLLoadAction::Clear
            });
        target.pass.color.set_clear_color(MTLClearColor::new(
            0.0,
            0.0,
            0.0,
            if target_frame.alpha { 0.0 } else { 1.0 },
        ));
        let target_encoder = command.new_render_command_encoder(&target.pass.descriptor);
        target_encoder.set_label("Metal offscreen pass");
        target_encoder.set_front_facing_winding(MTLWinding::CounterClockwise);
        offscreen_vertices = offscreen_vertices.saturating_add(record_offscreen_pass(
            state,
            target_encoder,
            target_frame,
            &target.frames[slot_index],
            &target.uploads,
            textures,
        ));
        target_encoder.end_encoding();
        state.offscreen_targets[index].initialized = true;
    }
    let encoder = command.new_render_command_encoder(&state.render_pass.descriptor);
    clear_render_target(&state.render_pass.color);
    encoder.set_label("Metal render pass");
    encoder.set_front_facing_winding(MTLWinding::CounterClockwise);
    stats.backend_setup_us = elapsed_us(setup_started);

    let record_started = Instant::now();
    let mut vertices_drawn = 0u32;
    let mut cache = EncoderCache::default();
    let mut tmesh_buffer_cache = TexturedMeshBufferCache::default();
    for op in &frame.ops {
        if matches!(op, DrawOp::TexturedMesh(run) if run.clear_depth) {
            encoder.set_render_pipeline_state(&state.depth_clear_pipeline);
            encoder.set_depth_stencil_state(&state.depth_clear);
            encoder.set_cull_mode(MTLCullMode::None);
            encoder.draw_primitives(MTLPrimitiveType::Triangle, 0, 3);
            cache = EncoderCache::default();
        }
        match op {
            DrawOp::Sprite(run) => {
                let Some(texture) = resolved_texture(state, textures, run.texture_handle) else {
                    continue;
                };
                let sprite_offset =
                    run.instance_start as u64 * mem::size_of::<SpriteInstanceRaw>() as u64;
                match cache.instance_buffer(DrawKind::Sprite) {
                    BufferUpdate::Bind => {
                        encoder.set_vertex_buffer(
                            0,
                            Some(&state.frames[slot_index].sprites.raw),
                            sprite_offset,
                        );
                    }
                    BufferUpdate::Offset => encoder.set_vertex_buffer_offset(0, sprite_offset),
                }
                if cache.cull_changed(CullMode::Back) {
                    encoder.set_cull_mode(MTLCullMode::Back);
                }
                if cache.depth_changed(deadlib_render_core::DepthMode::Off) {
                    encoder.set_depth_stencil_state(&state.depth_states[0]);
                }
                let yuv420 = texture.images.is_yuv420();
                if cache.pipeline_changed(DrawKind::Sprite, blend_key(run.blend), yuv420) {
                    encoder.set_render_pipeline_state(if yuv420 {
                        state.yuv_pipelines.get(run.blend)
                    } else {
                        state.sprite_pipelines.get(run.blend)
                    });
                }
                set_camera(
                    encoder,
                    1,
                    0,
                    run.camera,
                    &frame.cameras,
                    &state.projection,
                    &mut cache,
                );
                if cache.texture_changed(texture.id) {
                    match &texture.images {
                        TextureImages::Rgba(raw) => {
                            encoder.set_fragment_texture(0, Some(raw));
                        }
                        TextureImages::Yuv420 {
                            planes: [y, u, v],
                            levels,
                            coeffs,
                        } => {
                            encoder.set_fragment_texture(0, Some(y));
                            encoder.set_fragment_texture(1, Some(u));
                            encoder.set_fragment_texture(2, Some(v));
                            encoder.set_fragment_bytes(
                                0,
                                mem::size_of_val(levels) as u64,
                                levels.as_ptr().cast(),
                            );
                            encoder.set_fragment_bytes(
                                1,
                                mem::size_of_val(coeffs) as u64,
                                coeffs.as_ptr().cast(),
                            );
                        }
                    }
                }
                let sampler = texture_sampler(texture, run.texture_handle, false, None);
                if cache.sampler_changed(sampler.as_ptr() as usize) {
                    encoder.set_fragment_sampler_state(0, Some(sampler));
                }
                encoder.draw_primitives_instanced(
                    MTLPrimitiveType::Triangle,
                    0,
                    6,
                    run.instance_count as u64,
                );
                vertices_drawn = vertices_drawn.saturating_add(4 * run.instance_count);
            }
            DrawOp::Mesh(run) => {
                if run.vertex_count == 0 {
                    continue;
                }
                if cache.kind_changed(DrawKind::Mesh) {
                    encoder.set_vertex_buffer(0, Some(&state.frames[slot_index].meshes.raw), 0);
                }
                if cache.cull_changed(CullMode::None) {
                    encoder.set_cull_mode(MTLCullMode::None);
                }
                if cache.depth_changed(deadlib_render_core::DepthMode::Off) {
                    encoder.set_depth_stencil_state(&state.depth_states[0]);
                }
                if cache.pipeline_changed(DrawKind::Mesh, blend_key(run.blend), false) {
                    encoder.set_render_pipeline_state(state.mesh_pipelines.get(run.blend));
                }
                set_camera(
                    encoder,
                    1,
                    0,
                    run.camera,
                    &frame.cameras,
                    &state.projection,
                    &mut cache,
                );
                encoder.draw_primitives(
                    MTLPrimitiveType::Triangle,
                    run.vertex_start as u64,
                    run.vertex_count as u64,
                );
                vertices_drawn = vertices_drawn.saturating_add(run.vertex_count);
            }
            DrawOp::TexturedMesh(run) => {
                let Some(source) = state.uploads.source(run.geometry) else {
                    continue;
                };
                if source.vertex_count() == 0 || run.instance_count == 0 {
                    continue;
                }
                let Some(texture) = resolved_texture(state, textures, run.texture_handle) else {
                    continue;
                };
                let instance_offset =
                    run.instance_start as u64 * mem::size_of::<TexturedMeshInstanceRaw>() as u64;
                match cache.instance_buffer(DrawKind::TexturedMesh) {
                    BufferUpdate::Bind => {
                        tmesh_buffer_cache.reset();
                        encoder.set_vertex_buffer(
                            1,
                            Some(&state.frames[slot_index].tmesh_instances.raw),
                            instance_offset,
                        );
                    }
                    BufferUpdate::Offset => {
                        encoder.set_vertex_buffer_offset(1, instance_offset);
                    }
                }
                if cache.pipeline_changed(DrawKind::TexturedMesh, blend_key(run.blend), false) {
                    encoder.set_render_pipeline_state(state.tmesh_pipelines.get(run.blend));
                }
                if cache.depth_changed(run.depth_mode()) {
                    encoder.set_depth_stencil_state(&state.depth_states[run.depth_mode() as usize]);
                }
                let cull = if run.depth_test {
                    CullMode::Back
                } else {
                    CullMode::None
                };
                if cache.cull_changed(cull) {
                    encoder.set_cull_mode(if run.depth_test {
                        MTLCullMode::Back
                    } else {
                        MTLCullMode::None
                    });
                }
                set_camera(
                    encoder,
                    2,
                    1,
                    run.camera,
                    &frame.cameras,
                    &state.projection,
                    &mut cache,
                );
                if cache.texture_changed(texture.id) {
                    encoder.set_fragment_texture(0, Some(texture.images.primary()));
                }
                let sampler = texture_sampler(texture, run.texture_handle, true, run.sampler);
                if cache.sampler_changed(sampler.as_ptr() as usize) {
                    encoder.set_fragment_sampler_state(0, Some(sampler));
                }
                let additive =
                    resolved_texture(state, textures, run.additive_texture).unwrap_or(texture);
                encoder.set_fragment_texture(1, Some(additive.images.primary()));
                encoder.set_fragment_sampler_state(
                    1,
                    Some(texture_sampler(additive, run.additive_texture, true, None)),
                );
                if tmesh_buffer_cache.update_required(source) {
                    if let Some(buffer_key) = source.buffer_key() {
                        let Some(index) = cached_tmesh_index(buffer_key) else {
                            tmesh_buffer_cache.reset();
                            continue;
                        };
                        let Some(cached) = state.cached_tmeshes.get(index) else {
                            tmesh_buffer_cache.reset();
                            continue;
                        };
                        encoder.set_vertex_buffer(0, Some(&cached.buffer), 0);
                    } else {
                        encoder.set_vertex_buffer(
                            0,
                            Some(&state.frames[slot_index].tmeshes.raw),
                            0,
                        );
                    }
                }
                encoder.draw_primitives_instanced(
                    MTLPrimitiveType::Triangle,
                    source.vertex_start() as u64,
                    source.vertex_count() as u64,
                    run.instance_count as u64,
                );
                vertices_drawn = vertices_drawn
                    .saturating_add((source.vertex_count() / 3).saturating_mul(run.instance_count));
            }
        }
    }
    encoder.end_encoding();

    let screenshot = if state.screenshot_requested {
        state.screenshot_requested = false;
        Some(encode_screenshot(
            command,
            drawable.texture(),
            width,
            height,
        ))
    } else {
        None
    };
    stats.backend_record_us = elapsed_us(record_started);

    let present_started = Instant::now();
    if let Some(update_ns) = state.report_update_ns.take() {
        report_presented(drawable, update_ns, &state.shown);
    }
    command.present_drawable(drawable);
    stats.present_us = elapsed_us(present_started);
    let submit_started = Instant::now();
    command.commit();
    stats.submit_us = elapsed_us(submit_started);
    let mut applied_back_pressure = false;
    let mut queue_idle_waited = false;
    if apply_present_back_pressure || screenshot.is_some() {
        let wait_started = Instant::now();
        command.wait_until_completed();
        let waited = elapsed_us(wait_started);
        stats.gpu_wait_us = stats.gpu_wait_us.saturating_add(waited);
        applied_back_pressure = apply_present_back_pressure && waited >= BACK_PRESSURE_THRESHOLD_US;
        queue_idle_waited = screenshot.is_some() && waited != 0;
        mark_completed(state, submitted_id);
    } else {
        // The slot was emptied before upload; only in-flight work needs an owner.
        state.frames[slot_index].command = Some(command.to_owned());
    }
    if let Some((buffer, row_bytes)) = screenshot {
        state.captured_frame = read_screenshot(&buffer, width, height, row_bytes);
    }
    state.frames[slot_index].submitted_id = submitted_id;
    state.frame_index = (slot_index + 1) % FRAMES_IN_FLIGHT;
    poll_completions(state);

    let in_flight_images = submitted_id
        .saturating_sub(state.completed_present_id)
        .min(u32::from(u8::MAX)) as u8;
    stats.present_stats = PresentStats {
        mode: present_mode(state.vsync_enabled, state.present_mode_policy),
        display_clock: ClockDomainTrace::Unknown,
        host_clock: ClockDomainTrace::Monotonic,
        in_flight_images,
        waited_for_image,
        applied_back_pressure,
        queue_idle_waited,
        suboptimal: false,
        submitted_present_id: submitted_id,
        completed_present_id: state.completed_present_id,
        refresh_ns: 0,
        actual_interval_ns: 0,
        present_margin_ns: 0,
        host_present_ns: state.completed_host_ns,
        calibration_error_ns: 0,
    };
    stats.vertices = vertices_drawn.saturating_add(offscreen_vertices);
    Ok(stats)
}

pub fn resize(state: &mut State, width: u32, height: u32) {
    state.window_size = (width, height);
    state.layer.set_contents_scale(state.window.scale_factor());
    set_layer_size(&state.layer, width, height);
    state.depth = create_depth_target(&state.device, width, height);
    set_depth_target(&state.render_pass.descriptor, &state.depth);
}

pub fn set_default_projection(state: &mut State, projection: Matrix4) {
    state.projection = projection;
}

pub fn set_present_config(
    state: &mut State,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
) {
    state.vsync_enabled = vsync_enabled;
    state.present_mode_policy = present_mode_policy;
    set_layer_present_config(&state.layer, vsync_enabled);
}

pub fn wait_for_idle(state: &mut State) {
    if let Some(command) = flush_texture_uploads(&mut state.texture_uploads) {
        command.wait_until_completed();
    }
    for index in 0..FRAMES_IN_FLIGHT {
        if let Some(command) = state.frames[index].command.take() {
            command.wait_until_completed();
            mark_completed(state, state.frames[index].submitted_id);
        }
    }
}

pub fn cleanup(state: &mut State) {
    wait_for_idle(state);
    debug!(
        "Native Metal textured-mesh cache: {} hits, {} misses, {} saturated, {} bytes",
        state.cache_stats.hits,
        state.cache_stats.misses,
        state.cache_stats.saturated,
        state.cached_tmesh_bytes,
    );
    debug!(
        "Native Metal texture uploads: {} uploads in {} batches",
        state.texture_uploads.uploads, state.texture_uploads.batches,
    );
    state.cached_tmesh_slots.clear();
    state.cached_tmeshes.clear();
    state.cached_tmesh_bytes = 0;
    state.samplers.clear();
    if let Err(error) = detach_layer(&state.window) {
        warn!("Failed to detach native Metal layer: {error}");
    }
}

fn attach_layer(window: &Window, layer: &mut MetalLayer) -> Result<(), Box<dyn Error>> {
    let RawWindowHandle::AppKit(handle) = window.window_handle()?.as_raw() else {
        return Err(std::io::Error::other("Native Metal requires an AppKit window").into());
    };
    let view = handle.ns_view.as_ptr().cast::<Object>();
    // SAFETY: winit owns a live NSView on the main thread. AppKit retains the
    // CAMetalLayer assigned to it, while `State` also keeps an owning reference.
    unsafe {
        let layer_ptr = layer.as_ptr().cast::<Object>();
        let _: () = msg_send![view, setWantsLayer: YES];
        let _: () = msg_send![view, setLayer: layer_ptr];
    }
    Ok(())
}

fn detach_layer(window: &Window) -> Result<(), Box<dyn Error>> {
    let RawWindowHandle::AppKit(handle) = window.window_handle()?.as_raw() else {
        return Ok(());
    };
    let view = handle.ns_view.as_ptr().cast::<Object>();
    // SAFETY: This reverses `attach_layer` on the same live winit NSView.
    unsafe {
        let _: () = msg_send![view, setLayer: ptr::null_mut::<Object>()];
    }
    Ok(())
}

fn set_layer_size(layer: &MetalLayerRef, width: u32, height: u32) {
    layer.set_drawable_size(CGSize::new(
        f64::from(width.max(1)),
        f64::from(height.max(1)),
    ));
}

fn set_layer_present_config(layer: &MetalLayerRef, vsync_enabled: bool) {
    layer.set_display_sync_enabled(vsync_enabled);
}

fn build_pipeline_set(
    device: &DeviceRef,
    library: &LibraryRef,
    vertex_name: &str,
    fragment_name: &str,
    write_alpha: bool,
) -> Result<PipelineSet, Box<dyn Error>> {
    let vertex = library
        .get_function(vertex_name, None)
        .map_err(std::io::Error::other)?;
    let fragment = library
        .get_function(fragment_name, None)
        .map_err(std::io::Error::other)?;
    Ok(PipelineSet {
        alpha: build_pipeline(device, &vertex, &fragment, BlendMode::Alpha, write_alpha)?,
        add: build_pipeline(device, &vertex, &fragment, BlendMode::Add, write_alpha)?,
        multiply: build_pipeline(device, &vertex, &fragment, BlendMode::Multiply, write_alpha)?,
        subtract: build_pipeline(device, &vertex, &fragment, BlendMode::Subtract, write_alpha)?,
        no_effect: build_pipeline(device, &vertex, &fragment, BlendMode::NoEffect, write_alpha)?,
    })
}

fn build_pipeline(
    device: &DeviceRef,
    vertex: &FunctionRef,
    fragment: &FunctionRef,
    blend: BlendMode,
    write_alpha: bool,
) -> Result<RenderPipelineState, Box<dyn Error>> {
    let desc = RenderPipelineDescriptor::new();
    desc.set_vertex_function(Some(vertex));
    desc.set_fragment_function(Some(fragment));
    desc.set_depth_attachment_pixel_format(DEPTH_FORMAT);
    let attachment = desc
        .color_attachments()
        .object_at(0)
        .ok_or_else(|| std::io::Error::other("Metal pipeline has no color attachment"))?;
    attachment.set_pixel_format(COLOR_FORMAT);
    let write_mask = MTLColorWriteMask::Red
        | MTLColorWriteMask::Green
        | MTLColorWriteMask::Blue
        | if write_alpha {
            MTLColorWriteMask::Alpha
        } else {
            MTLColorWriteMask::empty()
        };
    attachment.set_write_mask(write_mask);
    configure_blend(attachment, blend);
    device
        .new_render_pipeline_state(&desc)
        .map_err(|error| std::io::Error::other(error).into())
}

fn configure_blend(attachment: &RenderPipelineColorAttachmentDescriptorRef, blend: BlendMode) {
    let (src, dst, op, src_alpha, dst_alpha, alpha_op) = match blend {
        BlendMode::NoEffect => (
            MTLBlendFactor::Zero,
            MTLBlendFactor::One,
            MTLBlendOperation::Add,
            MTLBlendFactor::Zero,
            MTLBlendFactor::One,
            MTLBlendOperation::Add,
        ),
        BlendMode::Alpha => (
            MTLBlendFactor::SourceAlpha,
            MTLBlendFactor::OneMinusSourceAlpha,
            MTLBlendOperation::Add,
            MTLBlendFactor::SourceAlpha,
            MTLBlendFactor::OneMinusSourceAlpha,
            MTLBlendOperation::Add,
        ),
        BlendMode::Add => (
            MTLBlendFactor::SourceAlpha,
            MTLBlendFactor::One,
            MTLBlendOperation::Add,
            MTLBlendFactor::SourceAlpha,
            MTLBlendFactor::One,
            MTLBlendOperation::Add,
        ),
        BlendMode::Multiply => (
            MTLBlendFactor::DestinationColor,
            MTLBlendFactor::Zero,
            MTLBlendOperation::Add,
            MTLBlendFactor::DestinationAlpha,
            MTLBlendFactor::Zero,
            MTLBlendOperation::Add,
        ),
        BlendMode::Subtract => (
            MTLBlendFactor::One,
            MTLBlendFactor::One,
            MTLBlendOperation::ReverseSubtract,
            MTLBlendFactor::One,
            MTLBlendFactor::One,
            MTLBlendOperation::ReverseSubtract,
        ),
    };
    attachment.set_blending_enabled(true);
    attachment.set_source_rgb_blend_factor(src);
    attachment.set_destination_rgb_blend_factor(dst);
    attachment.set_rgb_blend_operation(op);
    attachment.set_source_alpha_blend_factor(src_alpha);
    attachment.set_destination_alpha_blend_factor(dst_alpha);
    attachment.set_alpha_blend_operation(alpha_op);
}

fn build_depth_states(device: &DeviceRef) -> [DepthStencilState; 6] {
    deadlib_render_core::DepthMode::ALL.map(|mode| {
    let desc = DepthStencilDescriptor::new();
        desc.set_depth_compare_function(if mode.on_fail() {
            MTLCompareFunction::Greater
        } else if mode.tests() {
            MTLCompareFunction::LessEqual
        } else {
            MTLCompareFunction::Always
        });
        desc.set_depth_write_enabled(mode.writes());
        device.new_depth_stencil_state(&desc)
    })
}

fn create_depth_target(device: &DeviceRef, width: u32, height: u32) -> metal::Texture {
    let desc = TextureDescriptor::new();
    desc.set_texture_type(MTLTextureType::D2);
    desc.set_pixel_format(DEPTH_FORMAT);
    desc.set_width(width.max(1) as u64);
    desc.set_height(height.max(1) as u64);
    desc.set_storage_mode(MTLStorageMode::Private);
    desc.set_usage(MTLTextureUsage::RenderTarget);
    device.new_texture(&desc)
}

struct FramePass {
    descriptor: RenderPassDescriptor,
    color: RenderPassColorAttachmentDescriptor,
}

fn create_render_pass(depth: &TextureRef) -> FramePass {
    let descriptor = RenderPassDescriptor::new().to_owned();
    let color = descriptor
        .color_attachments()
        .object_at(0)
        .expect("attachment 0")
        .to_owned();
    color.set_load_action(MTLLoadAction::Clear);
    color.set_store_action(MTLStoreAction::Store);
    let depth_attachment = descriptor.depth_attachment().expect("depth attachment");
    depth_attachment.set_texture(Some(depth));
    depth_attachment.set_load_action(MTLLoadAction::Clear);
    depth_attachment.set_store_action(MTLStoreAction::DontCare);
    depth_attachment.set_clear_depth(1.0);
    FramePass { descriptor, color }
}

#[inline(always)]
fn configure_render_pass(
    attachment: &RenderPassColorAttachmentDescriptorRef,
    color: &TextureRef,
    clear: [f32; 4],
) {
    attachment.set_texture(Some(color));
    attachment.set_clear_color(MTLClearColor::new(
        f64::from(clear[0]),
        f64::from(clear[1]),
        f64::from(clear[2]),
        f64::from(clear[3]),
    ));
}

#[inline(always)]
fn clear_render_target(attachment: &RenderPassColorAttachmentDescriptorRef) {
    attachment.set_texture(None);
}

fn set_depth_target(pass: &RenderPassDescriptorRef, depth: &TextureRef) {
    pass.depth_attachment()
        .expect("depth attachment")
        .set_texture(Some(depth));
}

fn create_offscreen_target(state: &mut State, pass: &RenderTargetFrame) -> OffscreenTarget {
    let width = pass.width.max(1);
    let height = pass.height.max(1);
    let desc = TextureDescriptor::new();
    desc.set_texture_type(MTLTextureType::D2);
    desc.set_pixel_format(COLOR_FORMAT);
    desc.set_width(u64::from(width));
    desc.set_height(u64::from(height));
    desc.set_storage_mode(MTLStorageMode::Private);
    desc.set_usage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    let raw = state.device.new_texture(&desc);
    let sampler_desc = SamplerDesc {
        filter: SamplerFilter::Linear,
        wrap: SamplerWrap::Clamp,
        mipmaps: false,
    };
    let samplers = create_texture_samplers(state, sampler_desc);
    let id = state.next_texture_id;
    state.next_texture_id = state.next_texture_id.wrapping_add(1).max(1);
    let depth = create_depth_target(&state.device, width, height);
    let target_pass = create_render_pass(&depth);
    // Offscreen attachments share the target's lifetime; only window drawables
    // need to be attached and released each frame.
    target_pass.color.set_texture(Some(&raw));
    OffscreenTarget {
        handle: pass.texture_handle,
        width,
        height,
        texture: Texture {
            id,
            images: TextureImages::Rgba(raw),
            sampler_desc,
            samplers,
            mipmaps: false,
        },
        _depth: depth,
        pass: target_pass,
        frames: std::array::from_fn(|_| FrameBuffers::new(&state.device)),
        uploads: TexturedMeshUploads::with_capacity(1024, 64),
        initialized: false,
    }
}

fn ensure_offscreen_targets(state: &mut State, passes: &[RenderTargetFrame]) {
    let matches = state.offscreen_targets.len() == passes.len()
        && state
            .offscreen_targets
            .iter()
            .zip(passes)
            .all(|(target, pass)| {
                target.handle == pass.texture_handle
                    && target.width == pass.width.max(1)
                    && target.height == pass.height.max(1)
            });
    if matches {
        return;
    }
    if !state.offscreen_targets.is_empty() {
        wait_for_idle(state);
    }
    state.offscreen_targets.clear();
    state.offscreen_targets.reserve(passes.len());
    for pass in passes {
        let target = create_offscreen_target(state, pass);
        state.offscreen_targets.push(target);
    }
}

fn resolved_texture<'a>(
    state: &'a State,
    textures: &'a impl TextureLookup,
    handle: TextureHandle,
) -> Option<&'a Texture> {
    if is_render_target_texture(handle) {
        let handle = render_target_base_handle(handle);
        state
            .offscreen_targets
            .iter()
            .find(|target| target.handle == handle)
            .map(|target| &target.texture)
    } else {
        textures.metal_texture(handle)
    }
}

#[inline(always)]
fn texture_sampler(
    texture: &Texture,
    handle: TextureHandle,
    repeat: bool,
    sampler: Option<MeshSampler>,
) -> &SamplerState {
    let desc = texture_sampler_desc(texture.sampler_desc, handle, repeat, sampler);
    texture
        .samplers
        .get(desc)
        .expect("texture creation prewarms every sampler binding")
}

fn create_texture_samplers(state: &mut State, desc: SamplerDesc) -> SamplerCache<SamplerState> {
    let mut samplers = SamplerCache::default();
    for choice in texture_sampler_variants(desc) {
        if samplers.get(choice).is_none() {
            let sampler = get_sampler(&state.device, &mut state.samplers, choice);
            samplers.insert(choice, sampler);
        }
    }
    samplers
}

fn record_offscreen_pass(
    state: &State,
    encoder: &RenderCommandEncoderRef,
    frame: &RenderTargetFrame,
    buffers: &FrameBuffers,
    uploads: &TexturedMeshUploads,
    textures: &impl TextureLookup,
) -> u32 {
    let mut vertices_drawn = 0u32;
    let mut cache = EncoderCache::default();
    let mut tmesh_buffer_cache = TexturedMeshBufferCache::default();
    let sprite_pipelines = if frame.alpha {
        &state.sprite_pipelines
    } else {
        &state.opaque_sprite_pipelines
    };
    let yuv_pipelines = if frame.alpha {
        &state.yuv_pipelines
    } else {
        &state.opaque_yuv_pipelines
    };
    let mesh_pipelines = if frame.alpha {
        &state.mesh_pipelines
    } else {
        &state.opaque_mesh_pipelines
    };
    let tmesh_pipelines = if frame.alpha {
        &state.tmesh_pipelines
    } else {
        &state.opaque_tmesh_pipelines
    };
    for op in &frame.ops {
        if matches!(op, DrawOp::TexturedMesh(run) if run.clear_depth) {
            encoder.set_render_pipeline_state(&state.depth_clear_pipeline);
            encoder.set_depth_stencil_state(&state.depth_clear);
            encoder.set_cull_mode(MTLCullMode::None);
            encoder.draw_primitives(MTLPrimitiveType::Triangle, 0, 3);
            cache = EncoderCache::default();
        }
        match *op {
            DrawOp::Sprite(run) => {
                let Some(texture) = resolved_texture(state, textures, run.texture_handle) else {
                    continue;
                };
                let offset = run.instance_start as u64 * mem::size_of::<SpriteInstanceRaw>() as u64;
                match cache.instance_buffer(DrawKind::Sprite) {
                    BufferUpdate::Bind => {
                        encoder.set_vertex_buffer(0, Some(&buffers.sprites.raw), offset);
                    }
                    BufferUpdate::Offset => encoder.set_vertex_buffer_offset(0, offset),
                }
                if cache.cull_changed(CullMode::Back) {
                    encoder.set_cull_mode(MTLCullMode::Back);
                }
                if cache.depth_changed(deadlib_render_core::DepthMode::Off) {
                    encoder.set_depth_stencil_state(&state.depth_states[0]);
                }
                let yuv420 = texture.images.is_yuv420();
                if cache.pipeline_changed(DrawKind::Sprite, blend_key(run.blend), yuv420) {
                    encoder.set_render_pipeline_state(if yuv420 {
                        yuv_pipelines.get(run.blend)
                    } else {
                        sprite_pipelines.get(run.blend)
                    });
                }
                set_camera(
                    encoder,
                    1,
                    0,
                    run.camera,
                    &frame.cameras,
                    &state.projection,
                    &mut cache,
                );
                if cache.texture_changed(texture.id) {
                    match &texture.images {
                        TextureImages::Rgba(raw) => {
                            encoder.set_fragment_texture(0, Some(raw));
                        }
                        TextureImages::Yuv420 {
                            planes: [y, u, v],
                            levels,
                            coeffs,
                        } => {
                            encoder.set_fragment_texture(0, Some(y));
                            encoder.set_fragment_texture(1, Some(u));
                            encoder.set_fragment_texture(2, Some(v));
                            encoder.set_fragment_bytes(
                                0,
                                mem::size_of_val(levels) as u64,
                                levels.as_ptr().cast(),
                            );
                            encoder.set_fragment_bytes(
                                1,
                                mem::size_of_val(coeffs) as u64,
                                coeffs.as_ptr().cast(),
                            );
                        }
                    }
                }
                let sampler = texture_sampler(texture, run.texture_handle, false, None);
                if cache.sampler_changed(sampler.as_ptr() as usize) {
                    encoder.set_fragment_sampler_state(0, Some(sampler));
                }
                encoder.draw_primitives_instanced(
                    MTLPrimitiveType::Triangle,
                    0,
                    6,
                    run.instance_count as u64,
                );
                vertices_drawn = vertices_drawn.saturating_add(4 * run.instance_count);
            }
            DrawOp::Mesh(run) => {
                if run.vertex_count == 0 {
                    continue;
                }
                if cache.kind_changed(DrawKind::Mesh) {
                    encoder.set_vertex_buffer(0, Some(&buffers.meshes.raw), 0);
                }
                if cache.cull_changed(CullMode::None) {
                    encoder.set_cull_mode(MTLCullMode::None);
                }
                if cache.depth_changed(deadlib_render_core::DepthMode::Off) {
                    encoder.set_depth_stencil_state(&state.depth_states[0]);
                }
                if cache.pipeline_changed(DrawKind::Mesh, blend_key(run.blend), false) {
                    encoder.set_render_pipeline_state(mesh_pipelines.get(run.blend));
                }
                set_camera(
                    encoder,
                    1,
                    0,
                    run.camera,
                    &frame.cameras,
                    &state.projection,
                    &mut cache,
                );
                encoder.draw_primitives(
                    MTLPrimitiveType::Triangle,
                    run.vertex_start as u64,
                    run.vertex_count as u64,
                );
                vertices_drawn = vertices_drawn.saturating_add(run.vertex_count);
            }
            DrawOp::TexturedMesh(run) => {
                let Some(source) = uploads.source(run.geometry) else {
                    continue;
                };
                if source.vertex_count() == 0 || run.instance_count == 0 {
                    continue;
                }
                let Some(texture) = resolved_texture(state, textures, run.texture_handle) else {
                    continue;
                };
                let instance_offset =
                    run.instance_start as u64 * mem::size_of::<TexturedMeshInstanceRaw>() as u64;
                match cache.instance_buffer(DrawKind::TexturedMesh) {
                    BufferUpdate::Bind => {
                        tmesh_buffer_cache.reset();
                        encoder.set_vertex_buffer(
                            1,
                            Some(&buffers.tmesh_instances.raw),
                            instance_offset,
                        );
                    }
                    BufferUpdate::Offset => encoder.set_vertex_buffer_offset(1, instance_offset),
                }
                if cache.pipeline_changed(DrawKind::TexturedMesh, blend_key(run.blend), false) {
                    encoder.set_render_pipeline_state(tmesh_pipelines.get(run.blend));
                }
                if cache.depth_changed(run.depth_mode()) {
                    encoder.set_depth_stencil_state(&state.depth_states[run.depth_mode() as usize]);
                }
                let cull = if run.depth_test {
                    CullMode::Back
                } else {
                    CullMode::None
                };
                if cache.cull_changed(cull) {
                    encoder.set_cull_mode(if run.depth_test {
                        MTLCullMode::Back
                    } else {
                        MTLCullMode::None
                    });
                }
                set_camera(
                    encoder,
                    2,
                    1,
                    run.camera,
                    &frame.cameras,
                    &state.projection,
                    &mut cache,
                );
                if cache.texture_changed(texture.id) {
                    encoder.set_fragment_texture(0, Some(texture.images.primary()));
                }
                let sampler = texture_sampler(texture, run.texture_handle, true, run.sampler);
                if cache.sampler_changed(sampler.as_ptr() as usize) {
                    encoder.set_fragment_sampler_state(0, Some(sampler));
                }
                let additive =
                    resolved_texture(state, textures, run.additive_texture).unwrap_or(texture);
                encoder.set_fragment_texture(1, Some(additive.images.primary()));
                encoder.set_fragment_sampler_state(
                    1,
                    Some(texture_sampler(additive, run.additive_texture, true, None)),
                );
                if tmesh_buffer_cache.update_required(source) {
                    if let Some(buffer_key) = source.buffer_key() {
                        let Some(index) = cached_tmesh_index(buffer_key) else {
                            tmesh_buffer_cache.reset();
                            continue;
                        };
                        let Some(cached) = state.cached_tmeshes.get(index) else {
                            tmesh_buffer_cache.reset();
                            continue;
                        };
                        encoder.set_vertex_buffer(0, Some(&cached.buffer), 0);
                    } else {
                        encoder.set_vertex_buffer(0, Some(&buffers.tmeshes.raw), 0);
                    }
                }
                encoder.draw_primitives_instanced(
                    MTLPrimitiveType::Triangle,
                    source.vertex_start() as u64,
                    source.vertex_count() as u64,
                    run.instance_count as u64,
                );
                vertices_drawn = vertices_drawn
                    .saturating_add((source.vertex_count() / 3).saturating_mul(run.instance_count));
            }
        }
    }
    vertices_drawn
}

fn create_sampler(device: &DeviceRef, sampler: SamplerDesc) -> SamplerState {
    let desc = SamplerDescriptor::new();
    let filter = match sampler.filter {
        SamplerFilter::Linear => MTLSamplerMinMagFilter::Linear,
        SamplerFilter::Nearest => MTLSamplerMinMagFilter::Nearest,
    };
    let address = match sampler.wrap {
        SamplerWrap::Clamp => MTLSamplerAddressMode::ClampToEdge,
        SamplerWrap::Repeat => MTLSamplerAddressMode::Repeat,
    };
    desc.set_min_filter(filter);
    desc.set_mag_filter(filter);
    desc.set_mip_filter(if sampler.mipmaps {
        MTLSamplerMipFilter::Linear
    } else {
        MTLSamplerMipFilter::NotMipmapped
    });
    desc.set_address_mode_s(address);
    desc.set_address_mode_t(address);
    device.new_sampler(&desc)
}

fn get_sampler(
    device: &DeviceRef,
    samplers: &mut SamplerCache<SamplerState>,
    desc: SamplerDesc,
) -> SamplerState {
    if let Some(sampler) = samplers.get(desc) {
        return sampler.clone();
    }
    let sampler = create_sampler(device, desc);
    samplers.insert(desc, sampler.clone());
    sampler
}

fn validate_image(image: &RgbaImage) -> Result<(), Box<dyn Error>> {
    if image.width() == 0 || image.height() == 0 {
        Err(std::io::Error::other("Metal textures must have non-zero dimensions").into())
    } else {
        Ok(())
    }
}

fn mip_level_count(image: &RgbaImage, mipmaps: bool) -> u64 {
    if !mipmaps {
        return 1;
    }
    u64::from(u32::BITS - image.width().max(image.height()).leading_zeros())
}

fn upload_texture(
    device: &DeviceRef,
    queue: &CommandQueueRef,
    uploads: &mut TextureUploadState,
    texture: &TextureRef,
    image: &RgbaImage,
    mipmaps: bool,
) {
    // Metal blits require pixel-aligned row strides, not 256-byte padding.
    let row_bytes = u64::from(image.width()) * 4;
    let pixels = image.as_raw();
    let staging = autoreleasepool(|| {
        device.new_buffer_with_data(
            pixels.as_ptr().cast(),
            pixels.len() as u64,
            MTLResourceOptions::StorageModeShared,
        )
    });
    let blit = uploads.blit(queue);
    blit.copy_from_buffer_to_texture(
        &staging,
        0,
        row_bytes,
        0,
        MTLSize::new(image.width() as u64, image.height() as u64, 1),
        texture,
        0,
        0,
        MTLOrigin::default(),
        MTLBlitOption::None,
    );
    if mipmaps {
        blit.generate_mipmaps(texture);
    }
    uploads.uploads = uploads.uploads.saturating_add(1);
}

fn upload_plane(
    device: &DeviceRef,
    queue: &CommandQueueRef,
    uploads: &mut TextureUploadState,
    texture: &TextureRef,
    pixels: &[u8],
    width: u32,
    height: u32,
) {
    let staging = autoreleasepool(|| {
        device.new_buffer_with_data(
            pixels.as_ptr().cast(),
            pixels.len() as u64,
            MTLResourceOptions::StorageModeShared,
        )
    });
    let blit = uploads.blit(queue);
    blit.copy_from_buffer_to_texture(
        &staging,
        0,
        u64::from(width),
        0,
        MTLSize::new(width as u64, height as u64, 1),
        texture,
        0,
        0,
        MTLOrigin::default(),
        MTLBlitOption::None,
    );
    uploads.uploads = uploads.uploads.saturating_add(1);
}

fn flush_texture_uploads(uploads: &mut TextureUploadState) -> Option<CommandBuffer> {
    let (command, blit) = uploads.batch.take()?;
    blit.end_encoding();
    command.commit();
    uploads.batches = uploads.batches.saturating_add(1);
    Some(command)
}

fn ensure_cached_tmesh(
    device: &DeviceRef,
    slots: &mut FastU64Map<u32>,
    cache: &mut Vec<CachedTMesh>,
    cache_bytes: &mut usize,
    stats: &mut CacheStats,
    key: TMeshCacheKey,
    vertices: &[TexturedMeshVertex],
) -> Option<u64> {
    if let Some(&slot) = slots.get(&key) {
        stats.hits = stats.hits.saturating_add(1);
        let entry = &cache[slot as usize];
        return (entry.vertex_count == vertices.len() as u32).then_some(u64::from(slot) + 1);
    }
    stats.misses = stats.misses.saturating_add(1);
    let bytes = mem::size_of_val(vertices);
    if bytes == 0
        || bytes > TMESH_CACHE_MAX_BYTES
        || cache_bytes.saturating_add(bytes) > TMESH_CACHE_MAX_BYTES
    {
        stats.saturated = stats.saturated.saturating_add(1);
        return None;
    }
    let slot = u32::try_from(cache.len()).ok()?;
    let buffer = device.new_buffer_with_data(
        vertices.as_ptr().cast(),
        bytes as u64,
        MTLResourceOptions::StorageModeShared,
    );
    cache.push(CachedTMesh {
        buffer,
        vertex_count: vertices.len() as u32,
    });
    slots.insert(key, slot);
    *cache_bytes = cache_bytes.saturating_add(bytes);
    Some(u64::from(slot) + 1)
}

fn set_camera(
    encoder: &RenderCommandEncoderRef,
    buffer_index: u64,
    cache_slot: usize,
    camera: u8,
    cameras: &[Matrix4],
    fallback: &Matrix4,
    cache: &mut EncoderCache,
) {
    if !cache.camera_changed(cache_slot, camera) {
        return;
    }
    let projection = cameras.get(camera as usize).unwrap_or(fallback);
    let columns: &[f32; 16] = projection.as_ref();
    encoder.set_vertex_bytes(
        buffer_index,
        mem::size_of_val(columns) as u64,
        columns.as_ptr().cast(),
    );
}

fn retire_frame_slot(state: &mut State, index: usize, stats: &mut DrawStats) {
    let Some(command) = state.frames[index].command.take() else {
        return;
    };
    let wait_started = Instant::now();
    if !command_complete(&command) {
        command.wait_until_completed();
    }
    stats.gpu_wait_us = stats.gpu_wait_us.saturating_add(elapsed_us(wait_started));
    mark_completed(state, state.frames[index].submitted_id);
}

fn poll_completions(state: &mut State) {
    let mut completed = state.completed_present_id;
    for frame in &state.frames {
        // Older IDs cannot advance this snapshot, regardless of command status.
        if frame.submitted_id > completed
            && frame
                .command
                .as_ref()
                .is_some_and(|command| command_complete(command))
        {
            completed = frame.submitted_id;
        }
    }
    if completed > state.completed_present_id {
        mark_completed(state, completed);
    }
}

fn command_complete(command: &CommandBufferRef) -> bool {
    matches!(
        command.status(),
        MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
    )
}

fn mark_completed(state: &mut State, present_id: u32) {
    if present_id > state.completed_present_id {
        state.completed_present_id = present_id;
        state.completed_host_ns = deadlib_platform::host_time::now_nanos();
    }
}

fn next_present_id(next: &mut u32) -> u32 {
    let id = (*next).max(1);
    *next = id.wrapping_add(1).max(1);
    id
}

fn encode_screenshot(
    command: &CommandBufferRef,
    source: &TextureRef,
    width: u32,
    height: u32,
) -> (Buffer, usize) {
    let row_bytes = (width as usize * 4).next_multiple_of(256);
    let buffer = source.device().new_buffer(
        (row_bytes * height as usize) as u64,
        MTLResourceOptions::StorageModeShared,
    );
    let blit = command.new_blit_command_encoder();
    blit.copy_from_texture_to_buffer(
        source,
        0,
        0,
        MTLOrigin::default(),
        MTLSize::new(width as u64, height as u64, 1),
        &buffer,
        0,
        row_bytes as u64,
        (row_bytes * height as usize) as u64,
        MTLBlitOption::None,
    );
    blit.end_encoding();
    (buffer, row_bytes)
}

fn read_screenshot(
    buffer: &BufferRef,
    width: u32,
    height: u32,
    row_bytes: usize,
) -> Option<RgbaImage> {
    let width = width as usize;
    let height = height as usize;
    let mut rgba = vec![0; width * height * 4];
    // SAFETY: The completed blit filled `row_bytes * height` bytes in this
    // shared buffer, and each source row access remains inside that allocation.
    unsafe {
        let bytes = std::slice::from_raw_parts(buffer.contents().cast::<u8>(), row_bytes * height);
        for y in 0..height {
            let src = y * row_bytes;
            let dst = y * width * 4;
            for x in 0..width {
                let s = src + x * 4;
                let d = dst + x * 4;
                rgba[d] = bytes[s + 2];
                rgba[d + 1] = bytes[s + 1];
                rgba[d + 2] = bytes[s];
                rgba[d + 3] = bytes[s + 3];
            }
        }
    }
    RgbaImage::from_raw(width as u32, height as u32, rgba)
}

#[inline(always)]
const fn blend_key(blend: BlendMode) -> u8 {
    match blend {
        BlendMode::Alpha => 0,
        BlendMode::Add => 1,
        BlendMode::Multiply => 2,
        BlendMode::Subtract => 3,
        BlendMode::NoEffect => 4,
    }
}

#[inline(always)]
fn cached_tmesh_index(buffer_key: u64) -> Option<usize> {
    usize::try_from(buffer_key.checked_sub(1)?).ok()
}

#[inline(always)]
fn elapsed_us(started: Instant) -> u32 {
    started.elapsed().as_micros().min(u128::from(u32::MAX)) as u32
}

#[inline(always)]
fn present_mode(vsync: bool, policy: PresentModePolicy) -> PresentModeTrace {
    if vsync {
        PresentModeTrace::Fifo
    } else if policy == PresentModePolicy::Immediate {
        PresentModeTrace::Immediate
    } else {
        PresentModeTrace::Mailbox
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_texture_uploads_round_trip_after_source_pools_drain() {
        autoreleasepool(|| {
            let device = Device::system_default().expect("Metal device");
            let queue = device.new_command_queue();
            let mut uploads = TextureUploadState::default();
            let mut textures = Vec::new();
            let mut batch_command = None;

            for (format, bytes_per_pixel) in [
                (MTLPixelFormat::RGBA8Unorm, 4),
                (MTLPixelFormat::R8Unorm, 1),
            ] {
                // Exercise packed rows on both sides of the old 256-byte boundary,
                // including odd-width R8 planes and multiple rows per texture.
                for width in [1u32, 3, 63, 64, 65, 255, 256, 257] {
                    let height = 3;
                    let desc = TextureDescriptor::new();
                    desc.set_texture_type(MTLTextureType::D2);
                    desc.set_pixel_format(format);
                    desc.set_width(u64::from(width));
                    desc.set_height(u64::from(height));
                    desc.set_storage_mode(MTLStorageMode::Private);
                    desc.set_usage(MTLTextureUsage::ShaderRead);
                    let texture = device.new_texture(&desc);
                    let pixels = (0..width * height * bytes_per_pixel)
                        .map(|i| (i * 29 + width + bytes_per_pixel) as u8)
                        .collect::<Vec<_>>();

                    // Drain each local pool before submission. The command buffer
                    // must retain staging after the upload drops its local owner.
                    autoreleasepool(|| {
                        if bytes_per_pixel == 4 {
                            let image = RgbaImage::from_raw(width, height, pixels.clone())
                                .expect("RGBA image");
                            upload_texture(&device, &queue, &mut uploads, &texture, &image, false);
                        } else {
                            upload_plane(
                                &device,
                                &queue,
                                &mut uploads,
                                &texture,
                                &pixels,
                                width,
                                height,
                            );
                        }
                    });
                    let (command, _) = uploads.batch.as_ref().expect("pending batch");
                    let command = command.as_ptr();
                    assert_eq!(*batch_command.get_or_insert(command), command);
                    textures.push((
                        texture,
                        pixels,
                        (width * bytes_per_pixel) as usize,
                        width,
                        height,
                    ));
                }
            }

            assert_eq!(uploads.uploads, textures.len() as u64);
            let command = flush_texture_uploads(&mut uploads).expect("pending batch");
            command.wait_until_completed();
            assert_eq!(command.status(), MTLCommandBufferStatus::Completed);
            assert!(uploads.batch.is_none());
            assert_eq!(uploads.batches, 1);
            assert!(flush_texture_uploads(&mut uploads).is_none());

            // Reopen a flushed batch and replace pixels before readback, so the
            // second upload must use a fresh, still-open command encoder.
            let (texture, pixels, _, width, height) = &mut textures[0];
            pixels.fill(71);
            let replacement = RgbaImage::from_raw(*width, *height, pixels.clone())
                .expect("replacement RGBA image");
            autoreleasepool(|| {
                upload_texture(&device, &queue, &mut uploads, texture, &replacement, false);
            });
            assert_eq!(uploads.uploads, textures.len() as u64 + 1);
            let command = flush_texture_uploads(&mut uploads).expect("second batch");
            command.wait_until_completed();
            assert_eq!(command.status(), MTLCommandBufferStatus::Completed);
            assert_eq!(uploads.batches, 2);
            assert!(uploads.batch.is_none());
            assert!(flush_texture_uploads(&mut uploads).is_none());

            for (texture, expected, packed_row_bytes, width, height) in textures {
                let readback = queue.new_command_buffer();
                let (buffer, row_bytes) = encode_screenshot(readback, &texture, width, height);
                readback.commit();
                readback.wait_until_completed();
                assert_eq!(readback.status(), MTLCommandBufferStatus::Completed);
                for row in 0..height as usize {
                    // SAFETY: The completed blit initialized these pixel bytes
                    // within the live shared buffer; padding is excluded.
                    let actual = unsafe {
                        std::slice::from_raw_parts(
                            buffer.contents().cast::<u8>().add(row * row_bytes),
                            packed_row_bytes,
                        )
                    };
                    assert_eq!(
                        actual,
                        &expected[row * packed_row_bytes..(row + 1) * packed_row_bytes]
                    );
                }
            }
        });
    }

    #[test]
    fn retained_render_pass_keeps_identity_when_reconfigured() {
        autoreleasepool(|| {
            let device = Device::system_default().expect("Metal device");
            let depth = create_depth_target(&device, 64, 64);
            let color_desc = TextureDescriptor::new();
            color_desc.set_texture_type(MTLTextureType::D2);
            color_desc.set_pixel_format(COLOR_FORMAT);
            color_desc.set_width(64);
            color_desc.set_height(64);
            color_desc.set_usage(MTLTextureUsage::RenderTarget);
            let color = device.new_texture(&color_desc);
            let pass = create_render_pass(&depth);
            let descriptor_identity = pass.descriptor.as_ptr();
            let color_identity = pass.color.as_ptr();

            configure_render_pass(&pass.color, &color, [0.1, 0.2, 0.3, 1.0]);
            clear_render_target(&pass.color);
            configure_render_pass(&pass.color, &color, [0.4, 0.5, 0.6, 1.0]);
            clear_render_target(&pass.color);

            assert_eq!(pass.descriptor.as_ptr(), descriptor_identity);
            assert_eq!(pass.color.as_ptr(), color_identity);
            assert!(pass.color.texture().is_none());
        });
    }

    #[test]
    fn retained_mesh_cache_returns_stable_dense_slots() {
        autoreleasepool(|| {
            let device = Device::system_default().expect("Metal device");
            let mut slots = FastU64Map::default();
            let mut cache = Vec::new();
            let mut bytes = 0;
            let mut stats = CacheStats::default();
            let vertices = [TexturedMeshVertex::default(); 3];

            let first = ensure_cached_tmesh(
                &device, &mut slots, &mut cache, &mut bytes, &mut stats, 41, &vertices,
            );
            let hit = ensure_cached_tmesh(
                &device, &mut slots, &mut cache, &mut bytes, &mut stats, 41, &vertices,
            );
            let second = ensure_cached_tmesh(
                &device, &mut slots, &mut cache, &mut bytes, &mut stats, 99, &vertices,
            );

            assert_eq!(first, Some(1));
            assert_eq!(hit, first);
            assert_eq!(second, Some(2));
            assert_eq!(cache.len(), 2);
            assert_eq!(stats.hits, 1);
            assert_eq!(stats.misses, 2);
        });
    }
}
