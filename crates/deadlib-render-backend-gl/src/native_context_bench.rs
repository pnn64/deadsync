use super::*;
use deadlib_window::{dpi::PhysicalSize, event_loop::EventLoop};
use std::hint::black_box;

struct NoTextures;
impl TextureLookup for NoTextures {
    fn opengl_texture(&self, _: TextureHandle) -> Option<&Texture> {
        None
    }
}

fn empty_frame() -> RenderFrame {
    RenderFrame {
        clear_color: [0.25, 0.5, 0.75, 1.0],
        render_targets: vec![],
        cameras: vec![],
        sprite_instances: vec![],
        mesh_vertices: vec![],
        tmesh_instances: vec![],
        tmesh_geometries: vec![],
        ops: vec![],
    }
}

#[test]
#[ignore = "requires a working desktop OpenGL driver"]
fn native_context_release_benchmark() {
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = || {
        Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_visible(false)
                        .with_inner_size(PhysicalSize::new(320u32, 240u32)),
                )
                .unwrap(),
        )
    };
    let mut context_times = Vec::new();
    for i in 0..14 {
        let window = window();
        let start = Instant::now();
        let (context, gl, _) =
            create_opengl_context(Arc::clone(&window), false, false, true).unwrap();
        let elapsed = start.elapsed().as_nanos();
        if i == 0 {
            unsafe {
                println!(
                    "driver,{},{}",
                    gl.get_parameter_string(glow::RENDERER),
                    gl.get_parameter_string(glow::VERSION)
                );
            }
        }
        if i >= 2 {
            context_times.push(elapsed);
        }
        drop(gl);
        drop(context);
        drop(window);
    }
    context_times.sort_unstable();
    println!("context-init-ns,{}", context_times[context_times.len() / 2]);
    let window = window();
    let start = Instant::now();
    let mut state = init(Arc::clone(&window), Matrix4::IDENTITY, false, false, true).unwrap();
    println!("renderer-init-ns,{}", start.elapsed().as_nanos());
    let frame = empty_frame();
    request_screenshot(&mut state);
    draw(&mut state, &frame, &NoTextures, false).unwrap();
    let screenshot = state.captured_frame.as_ref().unwrap();
    let pixel = screenshot.get_pixel(100, 100);
    println!("pixel,{pixel:?}");
    assert_eq!(pixel.0[3], 255);
    for (actual, expected) in pixel.0[..3].iter().zip([64u8, 128, 191]) {
        assert!(
            actual.abs_diff(expected) <= 1,
            "unexpected framebuffer color"
        );
    }
    for _ in 0..120 {
        black_box(draw(&mut state, &frame, &NoTextures, false).unwrap());
    }
    let mut times: Vec<u128> = Vec::new();
    let mut present_us: Vec<u32> = Vec::new();
    for _ in 0..2400 {
        let start = Instant::now();
        let stats = black_box(draw(&mut state, &frame, &NoTextures, false).unwrap());
        times.push(start.elapsed().as_nanos());
        present_us.push(stats.present_us);
    }
    times.sort_unstable();
    present_us.sort_unstable();
    println!("frame-ns,{}", times[times.len() / 2]);
    println!("frame-p95-ns,{}", times[times.len() * 95 / 100]);
    println!("present-us,{}", present_us[present_us.len() / 2]);
    cleanup(&mut state);
    drop(state);
}

#[test]
#[ignore = "requires a working desktop OpenGL driver"]
fn context_recreate_resize_and_api_fallback() {
    let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
    let window = Arc::new(
        event_loop
            .create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(PhysicalSize::new(320u32, 240u32)),
            )
            .unwrap(),
    );
    let expect_gles = std::env::var_os("DEADSYNC_EXPECT_GLES").is_some();
    for _ in 0..2 {
        let (context, gl, api) =
            create_opengl_context(Arc::clone(&window), false, false, true).unwrap();
        #[cfg(target_os = "linux")]
        if expect_gles {
            assert_eq!(api, GlApi::Gles);
        }
        #[cfg(windows)]
        {
            assert!(!expect_gles);
            assert_eq!(api, GlApi::Desktop);
        }
        context.resize(320, 240);
        unsafe {
            gl.viewport(0, 0, 320, 240);
            gl.clear_color(0.25, 0.5, 0.75, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            assert_eq!(gl.get_error(), glow::NO_ERROR);
        }
        // No swap here: the Wayland smoke creates a drawable and tests the
        // native wl_egl_window resize without mapping a desktop window.
        if std::env::var_os("DEADSYNC_NO_PRESENT").is_none() {
            context.swap_buffers().unwrap();
        }
        drop(gl);
        drop(context);
    }
}
