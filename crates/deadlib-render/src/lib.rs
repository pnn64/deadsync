use deadlib_render_backend_gl as opengl;
#[cfg(target_os = "macos")]
use deadlib_render_backend_metal as metal;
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
mod directx_preview;
#[cfg(target_os = "macos")]
mod metal_preview;
#[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
mod opengl_preview;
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
    #[cfg(target_os = "macos")]
    Metal(metal::Texture),
    OpenGL(opengl::Texture),
    #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
    OpenGLPreview(opengl_preview::Texture),
    #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
    DirectXPreview(directx_preview::Texture),
    #[cfg(target_os = "macos")]
    MetalPreview(metal_preview::Texture),
    Software(software::Texture),
}

struct SoftwareTextureLookup<'a>(&'a TextureHandleMap<Texture>);

struct OpenGlTextureLookup<'a>(&'a TextureHandleMap<Texture>);

#[cfg(target_os = "macos")]
struct MetalTextureLookup<'a>(&'a TextureHandleMap<Texture>);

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
impl opengl::TextureLookup for OpenGlTextureLookup<'_> {
    fn opengl_texture(&self, handle: TextureHandle) -> Option<&opengl::Texture> {
        match self.0.get(&handle)? {
            Texture::OpenGL(texture) => Some(texture),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
impl metal::TextureLookup for MetalTextureLookup<'_> {
    fn metal_texture(&self, handle: TextureHandle) -> Option<&metal::Texture> {
        match self.0.get(&handle)? {
            Texture::Metal(texture) => Some(texture),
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
    #[cfg(target_os = "macos")]
    Metal(Box<metal::State>),
    OpenGL(Box<opengl::State>),
    #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
    OpenGLPreview(Box<opengl_preview::State>),
    #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
    DirectXPreview(Box<directx_preview::State>),
    #[cfg(target_os = "macos")]
    MetalPreview(Box<metal_preview::State>),
    Software(Box<software::State>),
}

/// A public, opaque wrapper around the active rendering backend.
/// This hides platform-specific variants from the rest of the application.
pub struct Backend(BackendImpl);

impl Backend {
    #[cfg(target_os = "macos")]
    pub fn prepare_drawable(&self) {
        if let BackendImpl::MetalPreview(state) = &self.0 {
            state.prepare_drawable();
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
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::draw(
                state,
                frame,
                &MetalTextureLookup(textures),
                apply_present_back_pressure,
            ),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state.draw(frame, textures),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state.draw(frame, textures),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state.draw(frame, textures),
            BackendImpl::OpenGL(state) => opengl::draw(
                state,
                frame,
                &OpenGlTextureLookup(textures),
                apply_present_back_pressure,
            ),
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
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::request_screenshot(state),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state.request_screenshot(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state.request_screenshot(),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state.request_screenshot(),
            BackendImpl::OpenGL(state) => opengl::request_screenshot(state),
            BackendImpl::Software(state) => software::request_screenshot(state),
        }
    }

    pub fn capture_frame(&mut self) -> Result<RgbaImage, Box<dyn Error>> {
        match &mut self.0 {
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state.capture_frame(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state.capture_frame(),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state.capture_frame(),
            BackendImpl::OpenGL(state) => opengl::capture_frame(state),
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.capture_frame(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::capture_frame(state),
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
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::resize(state, width, height),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state.resize(width, height),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state.resize(width, height),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state.resize(width, height),
            BackendImpl::OpenGL(state) => opengl::resize(state, width, height),
            BackendImpl::Software(state) => software::resize(state, width, height),
        }
    }

    /// Sets the fallback camera used by draws with no matching frame camera.
    pub fn set_default_projection(&mut self, projection: ProjectionMatrix) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.set_default_projection(projection),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::set_default_projection(state, projection),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state.set_default_projection(projection),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state.set_default_projection(projection),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state.set_default_projection(projection),
            BackendImpl::OpenGL(state) => opengl::set_default_projection(state, projection),
            BackendImpl::Software(state) => software::set_default_projection(state, projection),
        }
    }

    pub fn cleanup(&mut self) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => state.cleanup(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::cleanup(state),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state.cleanup(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state.cleanup(),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state.cleanup(),
            BackendImpl::OpenGL(state) => opengl::cleanup(state),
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
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => {
                let tex = metal::create_texture(state, image, sampler)?;
                Ok(Texture::Metal(tex))
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state
                .create_texture(image, sampler)
                .map(Texture::OpenGLPreview),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state
                .create_texture(image, sampler)
                .map(Texture::DirectXPreview),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state
                .create_texture(image, sampler)
                .map(Texture::MetalPreview),
            BackendImpl::OpenGL(state) => {
                let tex = opengl::create_texture(state, image, sampler)?;
                Ok(Texture::OpenGL(tex))
            }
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
            #[cfg(target_os = "macos")]
            (BackendImpl::Metal(state), Texture::Metal(texture)) => {
                metal::update_texture(state, texture, image)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::OpenGLPreview(state), Texture::OpenGLPreview(texture)) => {
                state.update_texture(texture, image)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::DirectXPreview(state), Texture::DirectXPreview(texture)) => {
                state.update_texture(texture, image)
            }
            #[cfg(target_os = "macos")]
            (BackendImpl::MetalPreview(state), Texture::MetalPreview(texture)) => {
                state.update_texture(texture, image)
            }
            (BackendImpl::OpenGL(state), Texture::OpenGL(texture)) => {
                opengl::update_texture(state, texture, image)?;
                Ok(())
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
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => {
                metal::create_yuv420_texture(state, upload, sampler).map(Texture::Metal)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state
                .create_yuv420_texture(upload, sampler)
                .map(Texture::OpenGLPreview),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state
                .create_yuv420_texture(upload, sampler)
                .map(Texture::DirectXPreview),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state
                .create_yuv420_texture(upload, sampler)
                .map(Texture::MetalPreview),
            BackendImpl::OpenGL(state) => opengl::create_yuv420_texture(state, upload, sampler)
                .map(Texture::OpenGL)
                .map_err(Into::into),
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
            #[cfg(target_os = "macos")]
            (BackendImpl::Metal(state), Texture::Metal(texture)) => {
                metal::update_yuv420_texture(state, texture, upload)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::OpenGLPreview(state), Texture::OpenGLPreview(texture)) => {
                state.update_yuv420_texture(texture, upload)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::DirectXPreview(state), Texture::DirectXPreview(texture)) => {
                state.update_yuv420_texture(texture, upload)
            }
            #[cfg(target_os = "macos")]
            (BackendImpl::MetalPreview(state), Texture::MetalPreview(texture)) => {
                state.update_yuv420_texture(texture, upload)
            }
            (BackendImpl::OpenGL(state), Texture::OpenGL(texture)) => {
                opengl::update_yuv420_texture(state, texture, upload).map_err(Into::into)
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
            #[cfg(target_os = "macos")]
            Texture::Metal(texture) => metal::texture_is_yuv420(texture),
            Texture::OpenGL(texture) => opengl::texture_is_yuv420(texture),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            Texture::OpenGLPreview(texture) => texture.is_yuv420(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            Texture::DirectXPreview(texture) => texture.is_yuv420(),
            #[cfg(target_os = "macos")]
            Texture::MetalPreview(texture) => texture.is_yuv420(),
            Texture::Software(texture) => software::texture_is_yuv420(texture),
        }
    }

    pub fn retire_texture(&mut self, texture: Texture) {
        match (&mut self.0, texture) {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            (BackendImpl::Vulkan(state), Texture::Vulkan(texture)) => state.retire_texture(texture),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::OpenGLPreview(state), Texture::OpenGLPreview(texture)) => {
                state.delete_texture(texture)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            (BackendImpl::DirectXPreview(state), Texture::DirectXPreview(texture)) => {
                state.delete_texture(texture)
            }
            #[cfg(target_os = "macos")]
            (BackendImpl::MetalPreview(state), Texture::MetalPreview(texture)) => {
                state.delete_texture(texture)
            }
            (BackendImpl::OpenGL(state), Texture::OpenGL(texture)) => {
                opengl::delete_texture(state, &texture);
            }
            (_, texture) => drop(texture),
        }
    }

    pub fn dispose_textures(&mut self, textures: &mut TextureHandleMap<Texture>) {
        self.wait_for_idle();

        let old_textures = std::mem::take(textures);
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(_) => drop(old_textures),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(_) => {
                drop(old_textures);
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => {
                for tex in old_textures.into_values() {
                    if let Texture::OpenGLPreview(texture) = tex {
                        state.delete_texture(texture);
                    }
                }
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => {
                for tex in old_textures.into_values() {
                    if let Texture::DirectXPreview(texture) = tex {
                        state.delete_texture(texture);
                    }
                }
            }
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => {
                for tex in old_textures.into_values() {
                    if let Texture::MetalPreview(texture) = tex {
                        state.delete_texture(texture);
                    }
                }
            }
            BackendImpl::OpenGL(state) => {
                for tex in old_textures.values() {
                    if let Texture::OpenGL(texture) = tex {
                        opengl::delete_texture(state, texture);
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
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::wait_for_idle(state),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state.wait_for_idle(),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => state.wait_for_idle(),
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state.wait_for_idle(),
            BackendImpl::OpenGL(_) => {
                // This is a no-op for OpenGL.
            }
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
    let BackendOptions {
        vsync_enabled,
        present_mode_policy,
        gfx_debug_enabled,
        high_dpi_enabled,
        ..
    } = options;
    #[cfg(all(
        not(target_os = "macos"),
        any(target_pointer_width = "32", target_vendor = "win7")
    ))]
    let _ = present_mode_policy;
    let backend_impl = match backend_type {
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        BackendType::Vulkan => {
            BackendImpl::Vulkan(Box::new(vulkan::State::new_with_instance_names(
                window,
                projection,
                vsync_enabled,
                present_mode_policy,
                gfx_debug_enabled,
                options.vulkan_instance_names,
            )?))
        }
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        BackendType::VulkanPreview => BackendImpl::Vulkan(Box::new(vulkan::State::new_preview(
            window,
            projection,
            vsync_enabled,
            present_mode_policy,
            gfx_debug_enabled,
            options.vulkan_instance_names,
        )?)),
        #[cfg(target_os = "macos")]
        BackendType::Metal => BackendImpl::Metal(Box::new(metal::init(
            window,
            projection,
            vsync_enabled,
            present_mode_policy,
            gfx_debug_enabled,
        )?)),
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        BackendType::OpenGLPreview => BackendImpl::OpenGLPreview(Box::new(
            opengl_preview::State::new(window, projection, options)?,
        )),
        #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
        BackendType::DirectXPreview => BackendImpl::DirectXPreview(Box::new(
            directx_preview::State::new(window, projection, options)?,
        )),
        #[cfg(target_os = "macos")]
        BackendType::MetalPreview => BackendImpl::MetalPreview(Box::new(
            metal_preview::State::new(window, projection, options)?,
        )),
        BackendType::OpenGL => BackendImpl::OpenGL(Box::new(opengl::init(
            window,
            projection,
            vsync_enabled,
            gfx_debug_enabled,
            high_dpi_enabled,
        )?)),
        BackendType::Software => {
            BackendImpl::Software(Box::new(software::init(window, projection, vsync_enabled)?))
        }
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
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => {
                metal::set_present_config(state, vsync_enabled, present_mode_policy)
            }
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::OpenGLPreview(state) => state.set_vsync(vsync_enabled),
            #[cfg(all(target_os = "windows", not(target_vendor = "win7")))]
            BackendImpl::DirectXPreview(state) => {
                state.set_present_config(vsync_enabled, present_mode_policy)
            }
            #[cfg(target_os = "macos")]
            BackendImpl::MetalPreview(state) => state.set_vsync(vsync_enabled),
            BackendImpl::OpenGL(state) => opengl::set_vsync_enabled(state, vsync_enabled),
            BackendImpl::Software(_) => {}
        }
    }
}
