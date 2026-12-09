use deadlib_render_backend_directx_preview::Sprite;
pub fn atlas() -> Vec<u8> {
    let mut pixels = vec![0; 64 * 64 * 4];
    for y in 0..64 {
        for x in 0..64 {
            let p = &mut pixels[(y * 64 + x) * 4..][..4];
            // Four atlas tiles: white, red, green, a beveled note texture.
            let rgba = match (x >= 32, y >= 32) {
                (false, false) => [255, 255, 255, 255],
                (true, false) => [255, 0, 0, 255],
                (false, true) => [0, 255, 0, 255],
                (true, true) => {
                    let edge = (x % 32).min(31 - x % 32).min((y % 32).min(31 - y % 32));
                    if edge < 2 {
                        [70, 70, 70, 255]
                    } else if edge < 5 {
                        [240, 240, 240, 255]
                    } else {
                        [180, 180, 180, 255]
                    }
                }
            };
            p.copy_from_slice(&rgba);
        }
    }
    pixels
}
pub fn scene(sprites: &mut [Sprite], elapsed: f32) {
    // This is an intentionally original synthetic rhythm workload. Animation
    // is computed from elapsed time, independent of successful presentations.
    for (i, s) in sprites.iter_mut().enumerate() {
        let lane = (i & 3) as f32;
        let row = (i / 4) as f32;
        let band = (i / 64) as f32;
        let color = match i & 3 {
            0 => [1., 0.3, 0.5, 0.92],
            1 => [0.3, 0.95, 1., 0.92],
            2 => [0.75, 0.9, 0.3, 0.92],
            _ => [0.9, 0.6, 1., 0.92],
        };
        *s = Sprite {
            center: [
                -0.75 + lane * 0.5 + ((band % 3.) - 1.) * 0.075,
                ((row * 0.13 - elapsed * 0.8).rem_euclid(2.2)) - 1.1,
            ],
            size: [0.12, 0.033],
            uv: [0.51, 0.51, 0.99, 0.99],
            tint: color,
        };
    }
}
