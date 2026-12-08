use deadlib_render_backend_gl as opengl;
#[cfg(target_os = "macos")]
use deadlib_render_backend_metal as metal;
use deadlib_render_backend_software as software;
#[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
use deadlib_render_backend_vulkan as vulkan;
use deadlib_render_core::TextureBackend;
#[cfg(all(
    any(target_os = "windows", target_os = "linux"),
    not(target_pointer_width = "32"),
    not(target_vendor = "win7")
))]
use vulkan::paced;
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
    #[cfg(all(
        any(target_os = "windows", target_os = "linux"),
        not(target_pointer_width = "32"),
        not(target_vendor = "win7")
    ))]
    VulkanPaced(paced::Texture),
    #[cfg(target_os = "macos")]
    Metal(metal::Texture),
    OpenGL(opengl::Texture),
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
    fn vulkan_texture(&self, handle: TextureHandle) -> Option<&vulkan::Texture> {
        match self.0.get(&handle)? {
            Texture::Vulkan(texture) => Some(texture),
            _ => None,
        }
    }
}

#[cfg(all(
    any(target_os = "windows", target_os = "linux"),
    not(target_pointer_width = "32"),
    not(target_vendor = "win7")
))]
struct PacedTextureLookup<'a>(&'a TextureHandleMap<Texture>);
#[cfg(all(
    any(target_os = "windows", target_os = "linux"),
    not(target_pointer_width = "32"),
    not(target_vendor = "win7")
))]
impl paced::TextureLookup for PacedTextureLookup<'_> {
    fn native_texture(&self, handle: TextureHandle) -> Option<&paced::Texture> {
        match self.0.get(&handle)? {
            Texture::VulkanPaced(texture) => Some(texture),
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
    #[cfg(all(
        any(target_os = "windows", target_os = "linux"),
        not(target_pointer_width = "32"),
        not(target_vendor = "win7")
    ))]
    VulkanPaced(Box<paced::State>),
    #[cfg(target_os = "macos")]
    Metal(Box<metal::State>),
    OpenGL(Box<opengl::State>),
    Software(Box<software::State>),
}

/// A public, opaque wrapper around the active rendering backend.
/// This hides platform-specific variants from the rest of the application.
pub struct Backend(BackendImpl);

impl Backend {
    pub fn draw(
        &mut self,
        frame: &RenderFrame,
        textures: &TextureHandleMap<Texture>,
        apply_present_back_pressure: bool,
    ) -> Result<DrawStats, Box<dyn Error>> {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => vulkan::draw(
                state,
                frame,
                &VulkanTextureLookup(textures),
                apply_present_back_pressure,
            ),
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state.draw(
                frame,
                &PacedTextureLookup(textures),
                apply_present_back_pressure,
            ),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::draw(
                state,
                frame,
                &MetalTextureLookup(textures),
                apply_present_back_pressure,
            ),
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
            BackendImpl::Vulkan(state) => vulkan::request_screenshot(state),
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state.request_screenshot(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::request_screenshot(state),
            BackendImpl::OpenGL(state) => opengl::request_screenshot(state),
            BackendImpl::Software(state) => software::request_screenshot(state),
        }
    }

    pub fn capture_frame(&mut self) -> Result<RgbaImage, Box<dyn Error>> {
        match &mut self.0 {
            BackendImpl::OpenGL(state) => opengl::capture_frame(state),
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => vulkan::capture_frame(state),
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state.capture_frame(),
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
            BackendImpl::Vulkan(state) => vulkan::resize(state, width, height),
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state.resize(width, height),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::resize(state, width, height),
            BackendImpl::OpenGL(state) => opengl::resize(state, width, height),
            BackendImpl::Software(state) => software::resize(state, width, height),
        }
    }

    /// Sets the fallback camera used by draws with no matching frame camera.
    pub fn set_default_projection(&mut self, projection: ProjectionMatrix) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => vulkan::set_default_projection(state, projection),
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state.set_default_projection(projection),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::set_default_projection(state, projection),
            BackendImpl::OpenGL(state) => opengl::set_default_projection(state, projection),
            BackendImpl::Software(state) => software::set_default_projection(state, projection),
        }
    }

    pub fn cleanup(&mut self) {
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => vulkan::cleanup(state),
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state.cleanup(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::cleanup(state),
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
            BackendImpl::Vulkan(state) => {
                let tex = vulkan::create_texture(state, image, sampler)?;
                Ok(Texture::Vulkan(tex))
            }
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state
                .create_texture(image, sampler)
                .map(Texture::VulkanPaced),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => {
                let tex = metal::create_texture(state, image, sampler)?;
                Ok(Texture::Metal(tex))
            }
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
                vulkan::update_texture(state, texture, image)
            }
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            (BackendImpl::VulkanPaced(state), Texture::VulkanPaced(texture)) => {
                state.update_texture(texture, image)
            }
            #[cfg(target_os = "macos")]
            (BackendImpl::Metal(state), Texture::Metal(texture)) => {
                metal::update_texture(state, texture, image)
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
            BackendImpl::Vulkan(state) => {
                vulkan::create_yuv420_texture(state, upload, sampler).map(Texture::Vulkan)
            }
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state
                .create_yuv420_texture(upload, sampler)
                .map(Texture::VulkanPaced),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => {
                metal::create_yuv420_texture(state, upload, sampler).map(Texture::Metal)
            }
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
                vulkan::update_yuv420_texture(state, texture, upload)
            }
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            (BackendImpl::VulkanPaced(state), Texture::VulkanPaced(texture)) => {
                state.update_yuv420_texture(texture, upload)
            }
            #[cfg(target_os = "macos")]
            (BackendImpl::Metal(state), Texture::Metal(texture)) => {
                metal::update_yuv420_texture(state, texture, upload)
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
            Texture::Vulkan(texture) => vulkan::texture_is_yuv420(texture),
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            Texture::VulkanPaced(texture) => texture.is_yuv420(),
            #[cfg(target_os = "macos")]
            Texture::Metal(texture) => metal::texture_is_yuv420(texture),
            Texture::OpenGL(texture) => opengl::texture_is_yuv420(texture),
            Texture::Software(texture) => software::texture_is_yuv420(texture),
        }
    }

    pub fn retire_texture(&mut self, texture: Texture) {
        match (&mut self.0, texture) {
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            (BackendImpl::VulkanPaced(state), Texture::VulkanPaced(texture)) => {
                state.retire_texture(texture)
            }
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            (BackendImpl::Vulkan(state), Texture::Vulkan(texture)) => {
                vulkan::retire_texture(state, texture);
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
            BackendImpl::Vulkan(_) => {
                // Vulkan textures are cleaned up by their Drop implementation.
                drop(old_textures);
            }
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(_) => drop(old_textures),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(_) => {
                drop(old_textures);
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
            BackendImpl::Vulkan(state) => vulkan::wait_for_idle(state),
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => state.wait_for_idle(),
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => metal::wait_for_idle(state),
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
    let backend_impl = match backend_type {
        #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
        BackendType::Vulkan => BackendImpl::Vulkan(Box::new(vulkan::init_with_instance_names(
            &window,
            projection,
            vsync_enabled,
            present_mode_policy,
            gfx_debug_enabled,
            options.vulkan_instance_names,
        )?)),
        #[cfg(all(
            any(target_os = "windows", target_os = "linux"),
            not(target_pointer_width = "32"),
            not(target_vendor = "win7")
        ))]
        BackendType::VulkanPaced => BackendImpl::VulkanPaced(Box::new(paced::State::new(
            window,
            projection,
            vsync_enabled,
            present_mode_policy,
            gfx_debug_enabled,
        )?)),
        #[cfg(target_os = "macos")]
        BackendType::Metal => BackendImpl::Metal(Box::new(metal::init(
            window,
            projection,
            vsync_enabled,
            present_mode_policy,
            gfx_debug_enabled,
        )?)),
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
        match &mut self.0 {
            #[cfg(all(not(target_pointer_width = "32"), not(target_vendor = "win7")))]
            BackendImpl::Vulkan(state) => {
                vulkan::set_present_config(state, vsync_enabled, present_mode_policy);
            }
            #[cfg(all(
                any(target_os = "windows", target_os = "linux"),
                not(target_pointer_width = "32"),
                not(target_vendor = "win7")
            ))]
            BackendImpl::VulkanPaced(state) => {
                state.set_present_config(vsync_enabled, present_mode_policy)
            }
            #[cfg(target_os = "macos")]
            BackendImpl::Metal(state) => {
                metal::set_present_config(state, vsync_enabled, present_mode_policy)
            }
            BackendImpl::OpenGL(state) => opengl::set_vsync_enabled(state, vsync_enabled),
            BackendImpl::Software(_) => {}
        }
    }
}
