//! Application-facing native Vulkan backend.
use super::{
    assets::{Texture, TextureLookup},
    clear::{NativeClear, Stats},
    context::{Context, Result},
    textures::PixelData,
};
use crate::vk;
use deadlib_image::RgbaImage;
use deadlib_render_core::{
    DrawStats, PresentModePolicy, ProjectionMatrix, RenderFrame, SamplerDesc, VulkanInstanceNames,
    Yuv420Upload,
};
use deadlib_window::window::Window;
use std::sync::Arc;

#[cfg(feature = "offline-screenshot")]
#[path = "backend/offline_screenshot.rs"]
mod offline_screenshot;

pub struct State {
    renderer: NativeClear,
    size: vk::Extent2D,
    vsync: bool,
    policy: PresentModePolicy,
    projection: ProjectionMatrix,
    requested: bool,
    configuration_error: Option<String>,
}
impl State {
    pub fn new(
        window: Arc<Window>,
        projection: ProjectionMatrix,
        vsync: bool,
        policy: PresentModePolicy,
        debug: bool,
    ) -> Result<Self> {
        Self::new_with_instance_names(
            window,
            projection,
            vsync,
            policy,
            debug,
            VulkanInstanceNames::default(),
        )
    }

    pub fn new_with_instance_names(
        window: Arc<Window>,
        projection: ProjectionMatrix,
        vsync: bool,
        policy: PresentModePolicy,
        debug: bool,
        names: VulkanInstanceNames<'_>,
    ) -> Result<Self> {
        let size = window.inner_size();
        let size = vk::Extent2D {
            width: size.width,
            height: size.height,
        };
        let force_fences =
            cfg!(test) && std::env::var_os("DEADLIB_NATIVE_WSI_FORCE_FENCES").is_some();
        let ctx = Context::new_with_instance_names(window, force_fences, debug, names)?;
        let mut renderer = NativeClear::new(ctx)?;
        renderer.configure_scene(
            vk::Extent2D {
                width: size.width.max(1),
                height: size.height.max(1),
            },
            vsync,
            policy,
            &[],
        )?;
        if !renderer.has_scene() {
            return Err("Vulkan requires a drawable at initialization".into());
        }
        renderer.set_projection(projection);
        if size.width == 0 || size.height == 0 {
            renderer.configure_scene(size, vsync, policy, &[])?;
        }
        Ok(Self {
            renderer,
            size,
            vsync,
            policy,
            projection,
            requested: false,
            configuration_error: None,
        })
    }
    fn reconfigure(&mut self, lost: bool) -> Result<()> {
        let mut result = if lost {
            self.renderer
                .recover_surface(self.size, self.vsync, self.policy)
        } else {
            self.renderer
                .configure_scene(self.size, self.vsync, self.policy, &[])
        };
        if !lost
            && result
                .as_ref()
                .err()
                .and_then(|error| error.downcast_ref::<vk::Result>())
                .is_some_and(|&e| e == vk::Result::ERROR_SURFACE_LOST_KHR)
        {
            result = self
                .renderer
                .recover_surface(self.size, self.vsync, self.policy);
        }
        match result {
            Ok(()) => {
                self.configuration_error = None;
                self.renderer.set_projection(self.projection);
                Ok(())
            }
            Err(error) => {
                self.configuration_error = Some(error.to_string());
                Err(error)
            }
        }
    }
    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = vk::Extent2D { width, height };
        if let Err(error) = self.reconfigure(false) {
            deadlib_log::warn!("Vulkan resize: {error}");
        }
    }
    pub fn set_present_config(&mut self, vsync: bool, policy: PresentModePolicy) {
        if self.vsync == vsync && self.policy == policy {
            return;
        }
        self.vsync = vsync;
        self.policy = policy;
        if let Err(error) = self.reconfigure(false) {
            deadlib_log::warn!("Vulkan present config: {error}");
        }
    }
    pub fn set_default_projection(&mut self, projection: ProjectionMatrix) {
        self.projection = projection;
        self.renderer.set_projection(projection);
    }
    pub fn create_texture(&mut self, image: &RgbaImage, sampler: SamplerDesc) -> Result<Texture> {
        self.renderer.create_asset(sampler, rgba_data(image))
    }
    pub fn create_yuv420_texture(
        &mut self,
        upload: Yuv420Upload<'_>,
        sampler: SamplerDesc,
    ) -> Result<Texture> {
        self.renderer.create_asset(sampler, PixelData::Yuv(upload))
    }
    pub fn update_texture(&mut self, texture: &mut Texture, image: &RgbaImage) -> Result<()> {
        self.renderer.update_asset(texture, rgba_data(image))
    }
    pub fn update_yuv420_texture(
        &mut self,
        texture: &mut Texture,
        upload: Yuv420Upload<'_>,
    ) -> Result<()> {
        self.renderer.update_asset(texture, PixelData::Yuv(upload))
    }
    pub fn retire_texture(&mut self, texture: Texture) {
        drop(texture);
    }
    pub fn request_screenshot(&mut self) {
        self.requested = true;
    }
    pub fn capture_frame(&mut self) -> Result<RgbaImage> {
        self.renderer
            .take_capture()
            .ok_or_else(|| std::io::Error::other("no native Vulkan screenshot captured").into())
    }
    pub fn prepare_frame(&mut self) {
        if self.configuration_error.is_some() {
            return;
        }
        if self.renderer.is_suspended() && self.size.width != 0 && self.size.height != 0 {
            let _ = self.reconfigure(false);
        } else if !self.renderer.is_suspended() && self.renderer.wayland_fullscreen_changed() {
            self.size = self.renderer.window_extent();
            let _ = self.reconfigure(false);
        }
        match self.renderer.prepare_frame() {
            Ok((outdated, lost)) if outdated || lost => {
                self.size = self.renderer.window_extent();
                let _ = self.reconfigure(lost);
            }
            Ok(_) => {}
            Err(error) => {
                self.configuration_error = Some(error.to_string());
            }
        }
    }
    pub fn draw(
        &mut self,
        frame: &RenderFrame,
        textures: &(impl TextureLookup + ?Sized),
        pressure: bool,
    ) -> Result<DrawStats> {
        if let Some(error) = &self.configuration_error {
            return Err(std::io::Error::other(error.clone()).into());
        }
        if self.renderer.is_suspended() && self.size.width != 0 && self.size.height != 0 {
            self.reconfigure(false)?;
        } else if !self.renderer.is_suspended() && self.renderer.wayland_fullscreen_changed() {
            self.size = self.renderer.window_extent();
            self.reconfigure(false)?;
        }
        let capture = self.requested && self.renderer.can_capture();
        let stats = self.renderer.draw_app(frame, textures, pressure, capture)?;
        if stats.submission != 0 && self.requested {
            self.requested = false;
            if !capture {
                self.renderer.take_capture();
                deadlib_log::warn!("Vulkan surface does not support screenshots");
            }
        }
        if stats.lost || stats.outdated || stats.suboptimal {
            self.size = self.renderer.window_extent();
            self.reconfigure(stats.lost)?;
        }
        Ok(draw_stats(stats))
    }
    pub fn wait_for_idle(&mut self) {
        if let Err(error) = self.renderer.wait_idle() {
            deadlib_log::warn!("Vulkan idle: {error}");
        }
    }
    pub fn cleanup(&mut self) {
        self.wait_for_idle();
    }
    #[cfg(test)]
    pub(super) fn asset_counts(&self) -> (usize, usize, usize) {
        self.renderer.asset_counts()
    }
    #[cfg(test)]
    pub(super) fn max_staging_bytes(&self) -> usize {
        self.renderer.max_staging_bytes()
    }
    #[cfg(test)]
    pub(super) fn allocator_stats(&self) -> (super::memory::MemoryStats, usize) {
        self.renderer.allocator_stats()
    }
    #[cfg(test)]
    pub(super) fn force_surface_recovery(&mut self) -> Result<()> {
        self.reconfigure(true)
    }
}
fn rgba_data(image: &RgbaImage) -> PixelData<'_> {
    PixelData::Rgba {
        extent: vk::Extent2D {
            width: image.width(),
            height: image.height(),
        },
        pixels: image.as_raw(),
    }
}
fn draw_stats(s: Stats) -> DrawStats {
    let us = |ns: u64| (ns / 1000).min(u32::MAX as u64) as u32;
    DrawStats {
        present_deferred: s.present_deferred,
        vertices: s.vertices,
        acquire_us: us(s.acquire_ns),
        submit_us: us(s.submit_ns),
        present_us: us(s.present_ns),
        present_returned_at: s.present_returned_at,
        gpu_wait_us: us(s.wait_ns),
        backend_setup_us: us(s.setup_ns),
        backend_prepare_us: us(s.prepare_ns),
        backend_upload_us: us(s.upload_ns),
        backend_record_us: us(s.record_ns),
        storage: s.storage,
        present_stats: s.present_stats,
    }
}
