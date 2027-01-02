//! Client decorations each have a separate subsurface. Only the title
//! strip is painted. The other three are transparent input margins.
use super::*;
use std::fs::File;

pub(super) const HEADER: i32 = 35;
const EDGE: i32 = 5;
const BUTTON: i32 = 32;
unsafe extern "C" {
    fn memfd_create(name: Name, flags: u32) -> i32;
}

pub(super) struct Buffer {
    proxy: Ptr,
    map: Ptr,
    width: i32,
    height: i32,
}
impl Buffer {
    pub(super) fn new(s: &Server, width: i32, height: i32) -> Option<Self> {
        if s.shm.is_null() || !(1..=65535).contains(&width) || !(1..=65535).contains(&height) {
            return None;
        }
        let bytes = (width * 4).checked_mul(height)?;
        unsafe {
            let fd = memfd_create(c"deadlib-window".as_ptr(), 1);
            if fd < 0 {
                return None;
            }
            let file = File::from_raw_fd(fd);
            file.set_len(bytes as u64).ok()?;
            let map = mmap(null_mut(), bytes as usize, 3, 1, fd, 0);
            if map as isize == -1 {
                return None;
            }
            let mut buffer = Self {
                proxy: null_mut(),
                map,
                width,
                height,
            };
            let pool = new_proxy!(s.shm, 0, wl().pool, fd, bytes);
            if pool.is_null() {
                return None;
            }
            buffer.proxy = new_proxy!(pool, 0, wl().buffer, 0, width, height, width * 4, 0u32);
            (wl().marshal)(pool, 1, null(), (wl().version)(pool), 1);
            if buffer.proxy.is_null() {
                return None;
            }
            Some(buffer)
        }
    }
    fn pixels(&mut self) -> &mut [u32] {
        // Newly extended memfd pages start zeroed. No reader until commit.
        unsafe {
            std::slice::from_raw_parts_mut(self.map.cast(), (self.width * self.height) as usize)
        }
    }
    pub(super) fn attach(self, surface: Ptr) {
        unsafe {
            send!(surface, 1, self.proxy, 0, 0);
            send!(surface, 2, 0, 0, self.width, self.height);
            send!(surface, 6);
        }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        // After commit the compositor retains its own reference to the storage.
        unsafe {
            munmap(self.map, (4 * self.width * self.height) as usize);
            release(self.proxy);
        }
    }
}

pub(super) fn arrow(s: &mut Server) {
    unsafe {
        if s.arrow.is_null() {
            let Some(mut buf) = Buffer::new(s, 24, 24) else {
                return;
            };
            s.arrow = new_proxy!(s.compositor, 0, wl().surface);
            if s.arrow.is_null() {
                return;
            }
            let pixels = buf.pixels();
            for y in 0i32..20 {
                for x in 0..16 {
                    let head = x <= y && (x <= 5 || y <= 13);
                    let tail = y >= 11 && x >= y / 2 - 2 && x <= y / 2 + 1;
                    if head || tail {
                        let edge = x == 0
                            || x == y
                            || (x > 5 && y == 13 && !tail)
                            || (y > 13 && (x == y / 2 - 2 || x == y / 2 + 1 || y == 19));
                        pixels[(24 * y + x) as usize] = if edge { 0xff111111 } else { 0xffffffff };
                    }
                }
            }
            buf.attach(s.arrow);
        }
        send!(s.pointer, 0, s.serial, s.arrow, 0, 0);
    }
}

fn header(w: &Window, pixels: &mut [u32], width: usize) {
    const INK: u32 = 0xffeeeeee;
    const LETTERS: [[u8; 7]; 8] = [
        [30, 17, 17, 17, 17, 17, 30],
        [31, 16, 16, 30, 16, 16, 31],
        [14, 17, 17, 31, 17, 17, 17],
        [30, 17, 17, 17, 17, 17, 30],
        [15, 16, 16, 14, 1, 1, 30],
        [17, 17, 10, 4, 4, 4, 4],
        [17, 25, 25, 21, 19, 19, 17],
        [15, 16, 16, 16, 16, 16, 15],
    ];
    pixels.fill(0xff303030);
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        let y = y as i32;
        let dy = (y - HEADER / 2).abs();
        if dy > 11 {
            continue;
        }
        for (x, pixel) in row.iter_mut().rev().take((3 * BUTTON) as usize).enumerate() {
            let n = x as i32 / BUTTON;
            if w.fixed && n == 1 {
                continue;
            }
            let dx = (x as i32 % BUTTON - BUTTON / 2).abs();
            if dx * dx + dy * dy <= 121 {
                *pixel = 0xff484848;
            }
            if dx <= 5
                && dy <= 5
                && ((n == 0 && dx == dy)
                    || (n == 1 && (dx == 5 || dy == 5))
                    || (n == 2 && y == HEADER / 2 + 4))
            {
                *pixel = INK;
            }
        }
    }
    if w.game_title && width >= 252 {
        for y in 0..14 {
            let start = (y + 10) * width + (width - 96) / 2;
            for x in 0..96 {
                if LETTERS[x / 12][y / 2] & (32 >> (x % 12 / 2)) != 0 {
                    pixels[start + x] = INK;
                }
            }
        }
    }
}

pub(super) fn clear(w: &mut Window) {
    unsafe {
        for i in 0..4 {
            release(std::mem::take(&mut w.roles[i]));
            release(std::mem::take(&mut w.strips[i]));
        }
        let s = &mut *w.server;
        if std::ptr::eq(s.hover, w) && s.strip != 0 {
            s.hover = null_mut();
        }
    }
}
pub(super) fn enabled(w: &Window) -> bool {
    unsafe {
        w.client
            && !w.fullscreen
            && !(*w.server).shm.is_null()
            && !(*w.server).subcompositor.is_null()
    }
}
pub(super) fn draw(w: &mut Window) -> i32 {
    if !enabled(w) {
        clear(w);
        return 0;
    }
    let side = w.height.saturating_add(HEADER + EDGE);
    let strips = [
        (0, -HEADER, w.width, HEADER),
        (-EDGE, -HEADER, EDGE, side),
        (w.width, -HEADER, EDGE, side),
        (0, w.height, w.width, EDGE),
    ];
    unsafe {
        let s = &*w.server;
        for (i, (x, y, width, height)) in strips.into_iter().enumerate() {
            let Some(mut buf) = Buffer::new(s, width, height) else {
                clear(w);
                return 0;
            };
            if w.strips[i].is_null() {
                w.strips[i] = new_proxy!(s.compositor, 0, wl().surface);
                if w.strips[i].is_null() {
                    clear(w);
                    return 0;
                }
                w.roles[i] =
                    new_proxy!(s.subcompositor, 1, wl().subsurface, w.strips[i], w.surface);
                if w.roles[i].is_null() {
                    clear(w);
                    return 0;
                }
            }
            send!(w.roles[i], 1, x, y);
            if i == 0 {
                header(w, buf.pixels(), width as usize);
            }
            buf.attach(w.strips[i]);
        }
    }
    HEADER
}

pub(super) fn click(s: &Server, serial: u32, time: u32, button: u32) {
    if s.hover.is_null() || s.strip == 0 {
        return;
    }
    unsafe {
        let w = &mut *s.hover;
        let (x, y) = (s.mouse_x, s.mouse_y);
        if button == 0x111 {
            send!(w.top, 4, s.seat, serial, x, y - HEADER);
            return;
        }
        if button != 0x110 {
            return;
        }
        let vertical = if y < EDGE {
            1
        } else if y >= w.height.saturating_add(HEADER) {
            2
        } else {
            0
        };
        let edge: u32 = match s.strip {
            1 if y < EDGE => 1,
            2 => 4 | vertical,
            3 => 8 | vertical,
            4 => 2,
            _ => 0,
        };
        if edge != 0 {
            if !w.fixed {
                send!(w.top, 6, s.seat, serial, edge);
            }
        } else if x >= w.width - BUTTON {
            dw_event(w.rust, CLOSE, 0, 0, null());
        } else if x >= w.width - 2 * BUTTON
            || (!w.fixed && w.last_click != 0 && time.wrapping_sub(w.last_click) <= 400)
        {
            if !w.fixed {
                send!(w.top, if w.maximized { 10 } else { 9 });
            }
            w.last_click = 0;
        } else if x >= w.width - 3 * BUTTON {
            send!(w.top, 13);
        } else {
            w.last_click = time;
            send!(w.top, 5, s.seat, serial);
        }
    }
}

#[test]
fn title_pixels_match_the_original_frame() {
    // FNV-1a over ARGB words from wayland_frame.h at e326e1e13. Cover
    // clipped controls and both sides of the bitmap title threshold.
    let mut hash = 0xcbf29ce484222325u64;
    for game_title in [false, true] {
        for fixed in [false, true] {
            let w = Window {
                game_title,
                fixed,
                ..Window::default()
            };
            for width in [1, 31, 32, 63, 64, 96, 251, 252, 320, 854] {
                let mut pixels = vec![0; width * HEADER as usize];
                header(&w, &mut pixels, width);
                for pixel in pixels {
                    hash = (hash ^ u64::from(pixel)).wrapping_mul(0x100000001b3);
                }
            }
        }
    }
    assert_eq!(hash, 0x95d2136ebf541965);
}
