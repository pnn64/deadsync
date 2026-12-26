#![cfg(all(
    any(target_os = "windows", target_os = "linux"),
    not(target_pointer_width = "32"),
    not(target_vendor = "win7")
))]

use deadlib_render::{BackendOptions, VulkanInstanceNames, create_backend_with_options};
use deadlib_render_core::{
    BackendType, BlendMode, DrawOp, MeshRun, MeshVertex, PresentModePolicy, ProjectionMatrix,
    RenderFrame, TextureHandleMap,
};
use deadlib_window::{dpi::PhysicalSize, event_loop::EventLoop, window::Window};
use std::sync::Arc;

/// White quad covering the screen left of and below `edge` pixels.
fn quad(edge: [f32; 2], size: [f32; 2]) -> RenderFrame {
    let x = edge[0] / size[0] * 2.0 - 1.0;
    let y = 1.0 - edge[1] / size[1] * 2.0;
    RenderFrame {
        clear_color: [0.0, 0.0, 0.0, 1.0],
        render_targets: Vec::new(),
        cameras: Vec::new(),
        sprite_instances: Vec::new(),
        mesh_vertices: [
            (-1.0, -1.0),
            (x, -1.0),
            (x, y),
            (-1.0, -1.0),
            (x, y),
            (-1.0, y),
        ]
        .map(|(x, y)| MeshVertex {
            pos: [x, y],
            color: [1.0; 4],
        })
        .to_vec(),
        tmesh_instances: Vec::new(),
        tmesh_geometries: Vec::new(),
        ops: vec![DrawOp::Mesh(MeshRun {
            vertex_start: 0,
            vertex_count: 6,
            blend: BlendMode::Alpha,
            camera: 0,
        })],
    }
}

/// A rotated grid gives four distinct coverage steps to edges along BOTH
/// axes. An ordered 2x2 grid would give only two.
#[test]
#[ignore = "requires a native Vulkan device and a window system"]
fn four_samples_resolve_on_a_rotated_grid() {
    let event_loop = EventLoop::builder()
        .with_any_thread(true)
        .build()
        .expect("event loop");
    for (samples, expected) in [(1, [0, 0, 255]), (4, [64, 128, 191])] {
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_visible(false)
                        .with_inner_size(PhysicalSize::new(80, 60)),
                )
                .expect("hidden window"),
        );
        let mut backend = create_backend_with_options(
            BackendType::Vulkan,
            window,
            ProjectionMatrix::from_cols_array(&[
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]),
            BackendOptions {
                vsync_enabled: false,
                present_mode_policy: PresentModePolicy::Immediate,
                gfx_debug_enabled: std::env::var_os("DEADLIB_VULKAN_VALIDATE").is_some(),
                high_dpi_enabled: true,
                msaa_samples: samples,
                vulkan_instance_names: VulkanInstanceNames::default(),
            },
        )
        .expect("Vulkan backend");
        let mut capture = |edge, size| {
            backend.request_screenshot();
            backend
                .draw(&quad(edge, size), &TextureHandleMap::default(), false)
                .expect("draw frame");
            backend.capture_frame().expect("capture frame")
        };
        let (width, height) = capture([0.0; 2], [80.0, 60.0]).dimensions();
        let size = [width as f32, height as f32];
        let (px, py) = (width / 2, height / 2);
        for (i, expected) in expected.into_iter().enumerate() {
            // Avoid placing the single-sample edge exactly on a pixel center.
            let fraction = [0.25, 0.49, 0.75][i];
            let vertical = capture([px as f32 + fraction, 0.0], size);
            let horizontal = capture([size[0], py as f32 + 1.0 - fraction], size);
            for (axis, value) in [
                ("vertical", vertical.get_pixel(px, py).0[0]),
                ("horizontal", horizontal.get_pixel(px, py).0[0]),
            ] {
                assert!(
                    value.abs_diff(expected) <= 1,
                    "{samples}x {axis} edge at {fraction}: got {value}, expected {expected}"
                );
            }
        }
        backend.cleanup();
    }
}
