use deadlib_render_backend_software as software;
#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
use deadlib_render_backend_vulkan as vulkan;
use deadlib_render_core::TextureBackend;
// The renderer and its core contract form one public umbrella.
use deadlib_image::RgbaImage;
pub use deadlib_render_core::{
    BackendType, BlendMode, CameraUploadCache, ClockDomainTrace, DRAW_STORAGE_NAMES,
    DRAW_STORAGE_SLOTS, DenseSlotMap, DrawOp, DrawStats, DrawStorageStats, FastU64Map,
    INVALID_TEXTURE_HANDLE, INVALID_TMESH_CACHE_KEY, MeshRun, MeshSampler, MeshVertex,
    PresentModePolicy, PresentModeTrace, PresentStats, ProjectionMatrix, RENDER_TARGET_TEXTURE_BIT,
    RenderFrame, RenderTargetFrame, SAMPLER_DESC_COUNT, SOFTWARE_MESH_STORAGE_SLOT,
    SOFTWARE_OBJECTS_STORAGE_SLOT, SOFTWARE_TMESH_STORAGE_SLOT, SamplerCache, SamplerDesc,
    SamplerFilter, SamplerWrap, SpriteInstanceRaw, SpriteRun, TMeshCacheKey, TextureHandle,
    TextureHandleMap, TexturedMeshBufferCache, TexturedMeshGeometry, TexturedMeshInstanceRaw,
    TexturedMeshRun, TexturedMeshSource, TexturedMeshUploads, TexturedMeshVertex,
    TexturedMeshVertices, VulkanInstanceNames, Yuv420Upload, draw_storage_stats,
    is_render_target_texture, render_target_base_handle, render_target_sample_handle,
    render_target_texture_handle, render_target_uses_nearest, resolve_textured_mesh_geometries,
    resolve_textured_meshes,
};
use deadlib_window::window::Window;
use std::{error::Error, sync::Arc};

#[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
mod directx;
#[cfg(target_os = "macos")]
mod metal;
mod opengl;
mod window_size;
pub use window_size::{
    render_size_for_physical, render_size_for_window, request_window_size,
    with_requested_window_size,
};

// --- Public API Facade ---

// A handle to a backend-specific texture resource.
pub enum Texture {
    #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
    Vulkan(vulkan::Texture),
    OpenGL(opengl::Texture),
    #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
    DirectX(directx::Texture),
    #[cfg(target_os = "macos")]
    Metal(metal::Texture),
    Software(software::Texture),
}

struct SoftwareTextureLookup<'a>(&'a TextureHandleMap<Texture>);

#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
struct VulkanTextureLookup<'a>(&'a TextureHandleMap<Texture>);
#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
impl vulkan::TextureLookup for VulkanTextureLookup<'_> {
    fn native_texture(&self, handle: TextureHandle) -> Option<&vulkan::Texture> {
        match self.0.get(&handle)? {
            Texture::Vulkan(texture) => Some(texture),
            _ => None,
        }
    }
}
impl software::TextureLookup for SoftwareTextureLookup<'_> {
    fn software_texture(&self, handle: TextureHandle) -> Option<&software::Texture> {
        match self.0.get(&handle)? {
            Texture::Software(texture) => Some(texture),
            _ => None,
        }
    }
}

// An internal enum to hold the state for the active rendering backend.
enum BackendImpl {
    #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
    Vulkan(Box<vulkan::State>),
    OpenGL(Box<opengl::State>),
    #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
    DirectX(Box<directx::State>),
    #[cfg(target_os = "macos")]
    Metal(Box<metal::State>),
    Software(Box<software::State>),
}

/// A public, opaque wrapper around the active rendering backend.
/// This hides platform-specific variants from the rest of the application.
pub struct Backend(BackendImpl);

impl Backend {
    #[cfg(target_os = "macos")]
    pub fn prepare_drawable(&self) {
        if let BackendImpl::Metal(state) = &self.0 {
            state.prepare_drawable();
        }
    }

    /// Acquires the next presentation slot / swapchain image prior to gameplay
    /// stepping and scene composition so display-paced waits occur before
    /// sampling audio time rather than holding a stale composed frame.
    pub fn prepare_frame(&mut self) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.prepare_frame(),
            BackendImpl::OpenGL(state) => state.prepare_frame(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state.prepare_frame(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.prepare_frame(),
            BackendImpl::Software(_) => {}
        }
    }
    pub fn draw(
        &mut self,
        frame: &RenderFrame,
        textures: &TextureHandleMap<Texture>,
        apply_present_back_pressure: bool,
    ) -> Result<DrawStats, Box<dyn Error>> {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.draw(
                frame,
                &VulkanTextureLookup(textures),
                apply_present_back_pressure,
            ),
            BackendImpl::OpenGL(state) => state.draw(frame, textures),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state.draw(frame, textures),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.draw(frame, textures),
            BackendImpl::Software(state) => software::draw(
                state,
                frame,
                &SoftwareTextureLookup(textures),
                apply_present_back_pressure,
            ),
        }
    }

    pub fn request_screenshot(&mut self) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.request_screenshot(),
            BackendImpl::OpenGL(state) => state.request_screenshot(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state.request_screenshot(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.request_screenshot(),
            BackendImpl::Software(state) => software::request_screenshot(state),
        }
    }

    #[cfg(feature = "offline-screenshot")]
    pub fn draw_screenshot_offline(
        &mut self,
        frame: &RenderFrame,
        textures: &TextureHandleMap<Texture>,
    ) -> Result<DrawStats, Box<dyn Error>> {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => {
                state.draw_screenshot_offline(frame, &VulkanTextureLookup(textures))
            }
            _ => Err(std::io::Error::other(
                "Offline screenshot capture requires the Vulkan renderer",
            )
            .into()),
        }
    }

    #[cfg(feature = "offline-screenshot")]
    pub fn capture_screenshot_offline(&mut self) -> Result<RgbaImage, Box<dyn Error>> {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.capture_screenshot_offline(),
            _ => Err(std::io::Error::other(
                "Offline screenshot capture requires the Vulkan renderer",
            )
            .into()),
        }
    }

    pub fn capture_frame(&mut self) -> Result<RgbaImage, Box<dyn Error>> {
        match &mut self.0 {
            BackendImpl::OpenGL(state) => state.capture_frame(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state.capture_frame(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.capture_frame(),
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.capture_frame(),
            BackendImpl::Software(_) => Err(std::io::Error::other(
                "Screenshot capture is not implemented for Software renderer yet",
            )
            .into()),
        }
    }

    pub fn configure_software_threads(&mut self, threads: Option<usize>) {
        if let BackendImpl::Software(state) = &mut self.0 {
            software::set_thread_hint(state, threads);
        }
    }

    /// Resizes surface pixels while preserving the current default projection.
    pub fn resize(&mut self, width: u32, height: u32) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.resize(width, height),
            BackendImpl::OpenGL(state) => state.resize(width, height),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state.resize(width, height),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.resize(width, height),
            BackendImpl::Software(state) => software::resize(state, width, height),
        }
    }

    /// Sets the fallback camera used by draws with no matching frame camera.
    pub fn set_default_projection(&mut self, projection: ProjectionMatrix) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.set_default_projection(projection),
            BackendImpl::OpenGL(state) => state.set_default_projection(projection),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state.set_default_projection(projection),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.set_default_projection(projection),
            BackendImpl::Software(state) => software::set_default_projection(state, projection),
        }
    }

    pub fn cleanup(&mut self) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.cleanup(),
            BackendImpl::OpenGL(state) => state.cleanup(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state.cleanup(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.cleanup(),
            BackendImpl::Software(state) => software::cleanup(state),
        }
    }

    pub fn create_texture(
        &mut self,
        image: &RgbaImage,
        sampler: SamplerDesc,
    ) -> Result<Texture, Box<dyn Error>> {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.create_texture(image, sampler).map(Texture::Vulkan),
            BackendImpl::OpenGL(state) => state.create_texture(image, sampler).map(Texture::OpenGL),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => {
                state.create_texture(image, sampler).map(Texture::DirectX)
            }
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.create_texture(image, sampler).map(Texture::Metal),
            BackendImpl::Software(_state) => {
                let tex = software::create_texture(image, sampler)?;
                Ok(Texture::Software(tex))
            }
        }
    }

    pub fn update_texture(
        &mut self,
        texture: &mut Texture,
        image: &RgbaImage,
    ) -> Result<(), Box<dyn Error>> {
        match (&mut self.0, texture) {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            (BackendImpl::Vulkan(state), Texture::Vulkan(texture)) => {
                state.update_texture(texture, image)
            }
            (BackendImpl::OpenGL(state), Texture::OpenGL(texture)) => {
                state.update_texture(texture, image)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::DirectX(state), Texture::DirectX(texture)) => {
                state.update_texture(texture, image)
            }
            #[cfg(target_os = "macos")]
            (BackendImpl::Metal(state), Texture::Metal(texture)) => {
                state.update_texture(texture, image)
            }
            (BackendImpl::Software(_state), Texture::Software(texture)) => {
                software::update_texture(texture, image)
            }
            _ => Err(std::io::Error::other("texture/backend mismatch").into()),
        }
    }

    pub fn create_yuv420_texture(
        &mut self,
        upload: Yuv420Upload<'_>,
        sampler: SamplerDesc,
    ) -> Result<Texture, Box<dyn Error>> {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state
                .create_yuv420_texture(upload, sampler)
                .map(Texture::Vulkan),
            BackendImpl::OpenGL(state) => state
                .create_yuv420_texture(upload, sampler)
                .map(Texture::OpenGL),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state
                .create_yuv420_texture(upload, sampler)
                .map(Texture::DirectX),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state
                .create_yuv420_texture(upload, sampler)
                .map(Texture::Metal),
            BackendImpl::Software(_) => {
                software::create_yuv420_texture(upload, sampler).map(Texture::Software)
            }
        }
    }

    pub fn update_yuv420_texture(
        &mut self,
        texture: &mut Texture,
        upload: Yuv420Upload<'_>,
    ) -> Result<(), Box<dyn Error>> {
        match (&mut self.0, texture) {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            (BackendImpl::Vulkan(state), Texture::Vulkan(texture)) => {
                state.update_yuv420_texture(texture, upload)
            }
            (BackendImpl::OpenGL(state), Texture::OpenGL(texture)) => {
                state.update_yuv420_texture(texture, upload)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::DirectX(state), Texture::DirectX(texture)) => {
                state.update_yuv420_texture(texture, upload)
            }
            #[cfg(target_os = "macos")]
            (BackendImpl::Metal(state), Texture::Metal(texture)) => {
                state.update_yuv420_texture(texture, upload)
            }
            (BackendImpl::Software(_), Texture::Software(texture)) => {
                software::update_yuv420_texture(texture, upload)
            }
            _ => Err(std::io::Error::other("texture/backend mismatch").into()),
        }
    }

    #[must_use]
    pub const fn texture_is_yuv420(texture: &Texture) -> bool {
        match texture {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            Texture::Vulkan(texture) => texture.is_yuv420(),
            Texture::OpenGL(texture) => texture.is_yuv420(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            Texture::DirectX(texture) => texture.is_yuv420(),
            #[cfg(target_os = "macos")]
            Texture::Metal(texture) => texture.is_yuv420(),
            Texture::Software(texture) => software::texture_is_yuv420(texture),
        }
    }

    pub fn retire_texture(&mut self, texture: Texture) {
        match (&mut self.0, texture) {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            (BackendImpl::Vulkan(state), Texture::Vulkan(texture)) => state.retire_texture(texture),
            (BackendImpl::OpenGL(state), Texture::OpenGL(texture)) => state.delete_texture(texture),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::DirectX(state), Texture::DirectX(texture)) => {
                state.delete_texture(texture)
            }
            #[cfg(target_os = "macos")]
            (BackendImpl::Metal(state), Texture::Metal(texture)) => state.delete_texture(texture),
            (_, texture) => drop(texture),
        }
    }

    pub fn dispose_textures(&mut self, textures: &mut TextureHandleMap<Texture>) {
        self.wait_for_idle();

        let old_textures = std::mem::take(textures);
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(_) => drop(old_textures),
            BackendImpl::OpenGL(state) => {
                for tex in old_textures.into_values() {
                    if let Texture::OpenGL(texture) = tex {
                        state.delete_texture(texture);
                    }
                }
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => {
                for tex in old_textures.into_values() {
                    if let Texture::DirectX(texture) = tex {
                        state.delete_texture(texture);
                    }
                }
            }
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => {
                for tex in old_textures.into_values() {
                    if let Texture::Metal(texture) = tex {
                        state.delete_texture(texture);
                    }
                }
            }
            BackendImpl::Software(_) => {
                drop(old_textures);
            }
        }
    }

    pub fn wait_for_idle(&mut self) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.wait_for_idle(),
            BackendImpl::OpenGL(state) => state.wait_for_idle(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => state.wait_for_idle(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.wait_for_idle(),
            BackendImpl::Software(_) => {
                // CPU renderer is synchronous; nothing to wait for.
            }
        }
    }
}

impl TextureBackend for Backend {
    type Texture = Texture;
    type RgbaImage = RgbaImage;

    fn create_texture(
        &mut self,
        image: &RgbaImage,
        sampler: SamplerDesc,
    ) -> Result<Texture, Box<dyn Error>> {
        Backend::create_texture(self, image, sampler)
    }

    fn update_texture(
        &mut self,
        texture: &mut Texture,
        image: &RgbaImage,
    ) -> Result<(), Box<dyn Error>> {
        Backend::update_texture(self, texture, image)
    }

    fn create_yuv420_texture(
        &mut self,
        image: Yuv420Upload<'_>,
        sampler: SamplerDesc,
    ) -> Result<Texture, Box<dyn Error>> {
        Backend::create_yuv420_texture(self, image, sampler)
    }

    fn update_yuv420_texture(
        &mut self,
        texture: &mut Texture,
        image: Yuv420Upload<'_>,
    ) -> Result<(), Box<dyn Error>> {
        Backend::update_yuv420_texture(self, texture, image)
    }

    fn texture_is_yuv420(&self, texture: &Texture) -> bool {
        Backend::texture_is_yuv420(texture)
    }

    fn retire_texture(&mut self, texture: Texture) {
        Backend::retire_texture(self, texture);
    }
}

/// Creates a graphics backend with the caller's default projection.
///
/// Surface resizing preserves `projection`. Frame and render-target cameras
/// override it per draw; missing camera indices use this default.
///
/// # Errors
/// Returns an error if the graphics device or surface cannot be initialized.
pub fn create_backend(
    backend_type: BackendType,
    window: Arc<Window>,
    projection: ProjectionMatrix,
    vsync_enabled: bool,
    present_mode_policy: PresentModePolicy,
    gfx_debug_enabled: bool,
    high_dpi_enabled: bool,
) -> Result<Backend, Box<dyn Error>> {
    create_backend_with_options(
        backend_type,
        window,
        projection,
        BackendOptions {
            vsync_enabled,
            present_mode_policy,
            gfx_debug_enabled,
            high_dpi_enabled,
            vulkan_instance_names: VulkanInstanceNames::default(),
        },
    )
}

#[derive(Clone, Copy, Debug)]
pub struct BackendOptions<'a> {
    pub vsync_enabled: bool,
    pub present_mode_policy: PresentModePolicy,
    pub gfx_debug_enabled: bool,
    pub high_dpi_enabled: bool,
    pub vulkan_instance_names: VulkanInstanceNames<'a>,
}

/// Creates a graphics backend with explicit initialization options.
///
/// # Errors
/// Returns an error if the graphics device or surface cannot be initialized.
pub fn create_backend_with_options(
    backend_type: BackendType,
    window: Arc<Window>,
    projection: ProjectionMatrix,
    options: BackendOptions<'_>,
) -> Result<Backend, Box<dyn Error>> {
    let backend_impl = match backend_type {
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        BackendType::Vulkan => {
            BackendImpl::Vulkan(Box::new(vulkan::State::new_with_instance_names(
                window,
                projection,
                options.vsync_enabled,
                options.present_mode_policy,
                options.gfx_debug_enabled,
                options.vulkan_instance_names,
            )?))
        }
        BackendType::OpenGL => {
            BackendImpl::OpenGL(Box::new(opengl::State::new(window, projection, options)?))
        }
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        BackendType::DirectX => BackendImpl::DirectX(Box::new(directx::State::new(
            window, projection, options,
        )?)),
        #[cfg(target_os = "macos")]
        BackendType::Metal => {
            BackendImpl::Metal(Box::new(metal::State::new(window, projection, options)?))
        }
        BackendType::Software => BackendImpl::Software(Box::new(software::init(
            window,
            projection,
            options.vsync_enabled,
        )?)),
    };
    Ok(Backend(backend_impl))
}

impl Backend {
    pub fn set_present_config(
        &mut self,
        vsync_enabled: bool,
        present_mode_policy: PresentModePolicy,
    ) {
        #[cfg(all(
            not(target_os = "macos"),
            any(target_pointer_width = "32", target_vendor = "win7")
        ))]
        let _ = present_mode_policy;
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => {
                state.set_present_config(vsync_enabled, present_mode_policy)
            }
            BackendImpl::OpenGL(state) => state.set_vsync(vsync_enabled),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectX(state) => {
                state.set_present_config(vsync_enabled, present_mode_policy)
            }
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => state.set_vsync(vsync_enabled),
            BackendImpl::Software(_) => {}
        }
    }
}
