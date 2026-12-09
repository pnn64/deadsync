//! The same A/B workload through DeadSync's real public facade.
use super::*;
use deadlib_render::{Backend, Texture, create_backend};
pub(super) struct Host {
    backend: Backend,
    textures: TextureHandleMap<Texture>,
}
impl Host {
    pub fn new(
        window: Arc<Window>,
        projection: ProjectionMatrix,
        kind: &str,
        image: &RgbaImage,
        video: Yuv420Upload<'_>,
        fixed: &RgbaImage,
    ) -> Self {
        let backend = if kind == "facade-preview" {
            BackendType::preferred_directx_preview()
        } else {
            BackendType::OpenGL
        };
        let mut backend = create_backend(
            backend,
            window,
            projection,
            false,
            PresentModePolicy::Immediate,
            false,
            true,
        )
        .unwrap();
        let mut textures = TextureHandleMap::default();
        textures.insert(7, backend.create_texture(image, sampler(0)).unwrap());
        textures.insert(8, backend.create_yuv420_texture(video, sampler(1)).unwrap());
        textures.insert(9, backend.create_texture(fixed, sampler(2)).unwrap());
        Self { backend, textures }
    }
    pub fn draw(
        &mut self,
        frame: &RenderFrame,
        update: bool,
        capture: bool,
        pressure: bool,
        image: &RgbaImage,
        video: Yuv420Upload<'_>,
    ) -> (bool, u64, u64, Option<Vec<u8>>) {
        if capture {
            self.backend.request_screenshot();
        }
        let start = Instant::now();
        if update {
            self.backend
                .update_texture(self.textures.get_mut(&7).unwrap(), image)
                .unwrap();
            self.backend
                .update_yuv420_texture(self.textures.get_mut(&8).unwrap(), video)
                .unwrap();
        }
        let mut stats = self.backend.draw(frame, &self.textures, pressure).unwrap();
        while capture && stats.present_deferred {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "capture never submitted"
            );
            stats = self.backend.draw(frame, &self.textures, pressure).unwrap();
        }
        let elapsed = ns(start.elapsed());
        (
            !stats.present_deferred,
            elapsed,
            u64::from(stats.present_us) * 1000,
            capture.then(|| self.backend.capture_frame().unwrap().into_raw()),
        )
    }
    pub fn lifecycle(
        &mut self,
        frame: &RenderFrame,
        image: &RgbaImage,
        video: Yuv420Upload<'_>,
        w: u32,
        h: u32,
    ) {
        let original = self
            .draw(frame, false, true, false, image, video)
            .3
            .unwrap();
        // Force the actual default arena and GPU slot high-water marks to
        // grow; never invalidate existing textures, geometry or VAO offsets.
        let pixel = RgbaImage::from_raw(1, 1, vec![255, 30, 90, 255]).unwrap();
        for i in 10..1040 {
            self.textures
                .insert(i, self.backend.create_texture(&pixel, sampler(0)).unwrap());
        }
        for i in 10..1040 {
            self.backend
                .retire_texture(self.textures.remove(&i).unwrap());
        }
        let mut grown = frame.clone();
        grown
            .sprite_instances
            .resize(17000, frame.sprite_instances[0]);
        grown.mesh_vertices.resize(9000, MeshVertex::default());
        grown.tmesh_instances.resize(
            4200,
            TexturedMeshInstanceRaw::new(
                ProjectionMatrix::IDENTITY,
                [1.; 4],
                [1.; 2],
                [0.; 2],
                [0.; 2],
                false,
            ),
        );
        grown.tmesh_geometries.push(TexturedMeshGeometry {
            cache_key: 0,
            vertices: TexturedMeshVertices::Transient(vec![TexturedMeshVertex::default(); 33000]),
        });
        assert_eq!(
            self.draw(&grown, false, true, false, image, video)
                .3
                .unwrap(),
            original,
            "growth changed pixels"
        );
        let mut replacement = self.backend.create_texture(image, sampler(0)).unwrap();
        self.backend
            .update_texture(&mut replacement, image)
            .unwrap();
        self.backend
            .retire_texture(self.textures.insert(7, replacement).unwrap());
        let expected = self
            .draw(frame, false, true, false, image, video)
            .3
            .unwrap();
        self.backend.resize(0, 0);
        self.backend.request_screenshot();
        assert!(
            self.backend
                .draw(frame, &self.textures, false)
                .unwrap()
                .present_deferred
        );
        assert!(self.backend.capture_frame().is_err());
        self.backend.resize(w, h);
        let start = Instant::now();
        while self
            .backend
            .draw(frame, &self.textures, false)
            .unwrap()
            .present_deferred
        {
            assert!(start.elapsed() < Duration::from_secs(2));
        }
        assert_eq!(
            self.backend.capture_frame().unwrap().into_raw(),
            expected,
            "deferred screenshot was lost"
        );
        self.backend
            .set_present_config(true, PresentModePolicy::Mailbox);
        assert_eq!(
            self.draw(frame, false, true, false, image, video)
                .3
                .unwrap(),
            expected
        );
        self.backend
            .set_present_config(false, PresentModePolicy::Immediate);
        assert_eq!(
            self.draw(frame, false, true, false, image, video)
                .3
                .unwrap(),
            expected
        );
        self.backend
            .set_present_config(false, PresentModePolicy::Mailbox);
        assert_eq!(
            self.draw(frame, false, true, false, image, video)
                .3
                .unwrap(),
            expected
        );
        self.backend
            .set_present_config(false, PresentModePolicy::Immediate);
        // A distinct resized surface must publish its own capture dimensions.
        self.backend.resize(w + 16, h + 8);
        let new = self
            .draw(frame, false, true, false, image, video)
            .3
            .unwrap();
        assert_eq!(new.len(), ((w + 16) * (h + 8) * 4) as usize);
        self.backend.resize(w, h);
        assert_eq!(
            self.draw(frame, false, true, false, image, video)
                .3
                .unwrap(),
            expected
        );
        println!(
            "facade lifecycle: dynamic arena and stores, retire/replace, suspension, retained screenshot, VSync passed"
        );
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.backend.dispose_textures(&mut self.textures);
        self.backend.cleanup();
    }
}
