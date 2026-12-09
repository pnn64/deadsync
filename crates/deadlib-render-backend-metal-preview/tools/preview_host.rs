#[path = "presentation_report.rs"]
mod presentation_report;
use super::*;
use deadlib_render_backend_metal_preview as preview;
use deadlib_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use presentation_report::Trace;
use preview::{
    Atlas, Blend, Config, Frame, FrameOutcome, Geometry, Renderer, Run, Sprite, WaitMode,
};

// Both are repr(C), with identical types and offsets, no padding.
const _: () = {
    assert!(size_of::<Sprite>() == size_of::<SpriteInstanceRaw>());
    assert!(align_of::<Sprite>() == align_of::<SpriteInstanceRaw>());
    macro_rules! field { ($($f:ident),*) => { $(assert!(std::mem::offset_of!(Sprite, $f) == std::mem::offset_of!(SpriteInstanceRaw, $f));)* }; }
    field!(
        center,
        size,
        rot_sin_cos,
        tint,
        uv_scale,
        uv_offset,
        local_offset,
        local_offset_rot_sin_cos,
        edge_fade,
        texture_mask
    );
};
pub struct Host {
    trace: Trace,
    renderer: Renderer,
    runs: Vec<Run>,
    cameras: Vec<preview::Matrix>,
    projection: preview::Matrix,
}
impl Host {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        window: &Window,
        atlas: &RgbaImage,
        projection: ProjectionMatrix,
        w: u32,
        h: u32,
        slots: usize,
        indexed: bool,
        vsync: bool,
        capture: bool,
    ) -> Self {
        let RawWindowHandle::AppKit(raw) = window.window_handle().unwrap().as_raw() else {
            panic!("AppKit window required");
        };
        let renderer = unsafe {
            Renderer::new_view(
                raw.ns_view.as_ptr(),
                window.scale_factor(),
                Config {
                    acquire: presentation_report::acquire_mode(),
                    present_feedback: presentation_report::feedback(),
                    width: w,
                    height: h,
                    slots,
                    vsync,
                    capture: capture || std::env::var_os("DEADLIB_METAL_READABLE").is_some(),
                    drawables: std::env::var("DEADLIB_METAL_DRAWABLES")
                        .ok()
                        .and_then(|x| x.parse().ok())
                        .unwrap_or(3),
                    geometry: if indexed {
                        Geometry::Indexed
                    } else {
                        Geometry::NonIndexed
                    },
                    wait: if std::env::var_os("DEADLIB_METAL_SPIN").is_some() {
                        WaitMode::Spin
                    } else {
                        WaitMode::Adaptive
                    },
                    ..Config::default()
                },
                &Atlas {
                    width: atlas.width(),
                    height: atlas.height(),
                    rgba: atlas.as_raw(),
                },
            )
        }
        .unwrap();
        eprintln!("preview device={}", renderer.device());
        println!(
            "acquire={:?} feedback={} drawables={}",
            presentation_report::acquire_mode(),
            presentation_report::feedback(),
            presentation_report::drawable_count()
        );
        Self {
            trace: Trace::new(),
            renderer,
            runs: Vec::with_capacity(256),
            cameras: Vec::with_capacity(256),
            projection: projection.to_cols_array(),
        }
    }
    pub fn draw(
        &mut self,
        f: &RenderFrame,
        capture: bool,
        deadline: Instant,
    ) -> (bool, u64, u64, u64, Option<Vec<u8>>) {
        let start = Instant::now();
        self.runs.clear();
        self.cameras.clear();
        self.cameras
            .extend(f.cameras.iter().map(|m| m.to_cols_array()));
        for op in &f.ops {
            let DrawOp::Sprite(r) = op else {
                panic!("sprite-only A/B workload");
            };
            assert_eq!(r.texture_handle, 7);
            self.runs.push(Run {
                first: r.instance_start,
                count: r.instance_count,
                blend: match r.blend {
                    BlendMode::Alpha => Blend::Alpha,
                    BlendMode::Add => Blend::Add,
                    BlendMode::Multiply => Blend::Multiply,
                    BlendMode::Subtract => Blend::Subtract,
                    BlendMode::NoEffect => Blend::NoEffect,
                },
                camera: r.camera,
            });
        }
        let sprites = unsafe {
            std::slice::from_raw_parts(
                f.sprite_instances.as_ptr().cast::<Sprite>(),
                f.sprite_instances.len(),
            )
        };
        let frame = Frame {
            sprites,
            runs: &self.runs,
            cameras: &self.cameras,
            projection: self.projection,
            clear: f.clear_color,
        };
        loop {
            match self.renderer.draw(&frame, deadline, capture).unwrap() {
                FrameOutcome::Submitted(r) => {
                    self.trace.submitted(r);
                    self.trace.collect(|out| self.renderer.poll_presented(out));
                    let d = ns(start.elapsed());
                    let image = capture.then(|| self.renderer.take_capture().unwrap().2);
                    return (true, d, r.acquire_ns, r.wait_ns, image);
                }
                FrameOutcome::Deferred {
                    reason,
                    wait_ns,
                    acquire_ns,
                    ..
                } => {
                    self.trace.deferred(reason);
                    if !capture || Instant::now() >= deadline {
                        return (false, ns(start.elapsed()), acquire_ns, wait_ns, None);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.renderer.wait_idle();
        self.trace.finish(self.renderer.acquire_stats(), |out| {
            self.renderer.poll_presented(out)
        });
    }
}
