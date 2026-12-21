use super::{Result, State, TextureLookup, draw_stats};
use deadlib_image::RgbaImage;
use deadlib_render_core::{DrawStats, RenderFrame};

impl State {
    pub fn draw_screenshot_offline(
        &mut self,
        frame: &RenderFrame,
        textures: &(impl TextureLookup + ?Sized),
    ) -> Result<DrawStats> {
        if let Some(error) = &self.configuration_error {
            return Err(std::io::Error::other(error.clone()).into());
        }
        if self.renderer.is_suspended() && self.size.width != 0 && self.size.height != 0 {
            self.reconfigure(false)?;
        }
        let stats = self.renderer.draw_offline_app(frame, textures)?;
        Ok(draw_stats(stats))
    }

    pub fn capture_screenshot_offline(&mut self) -> Result<RgbaImage> {
        self.renderer.take_offline_capture()
    }
}
