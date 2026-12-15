use super::*;

fn lookup(s: &Server, surface: Ptr) -> *mut Window {
    let mut w = s.head;
    unsafe {
        while !w.is_null() && (*w).surface != surface {
            w = (*w).next;
        }
    }
    w
}
unsafe extern "C" fn keymap(s: *mut Server, _: Ptr, format: u32, fd: i32, size: u32) {
    if fd < 0 {
        return;
    }
    unsafe {
        let _owned = OwnedFd::from_raw_fd(fd);
        if format != 1 || size == 0 {
            return;
        }
        let len = size as usize;
        let buf = mmap(null_mut(), len, 1, 2, fd, 0);
        if buf as isize == -1 {
            return;
        }
        let s = &mut *s;
        let kb = Keyboard::load().unwrap();
        let map = if *buf.cast::<u8>().add(len - 1) == 0 {
            (kb.keymap)(s.context, buf.cast(), 1, 0)
        } else {
            null_mut()
        };
        munmap(buf, len);
        if !map.is_null() {
            if !s.keys.is_null() {
                (kb.drop_state)(s.keys);
            }
            if !s.keymap.is_null() {
                (kb.drop_keymap)(s.keymap);
            }
            s.keymap = map;
            s.keys = (kb.state)(map);
        }
    }
}
unsafe extern "C" fn enter_keys(s: *mut Server, _: Ptr, _: u32, surface: Ptr, _: *const Array) {
    unsafe {
        let s = &mut *s;
        s.focus = lookup(s, surface);
        if !s.focus.is_null() {
            dw_event((*s.focus).rust, FOCUS, 1, 0, null());
        }
    }
}
fn unfocus(s: &mut Server) {
    unsafe {
        if !s.focus.is_null() {
            dw_event((*s.focus).rust, FOCUS, 0, 0, null());
        }
        s.focus = null_mut();
        s.repeat = 0;
        if !s.compose.is_null() {
            (Keyboard::load().unwrap().reset)(s.compose);
        }
    }
}
unsafe extern "C" fn leave_keys(s: *mut Server, _: Ptr, _: u32, _: Ptr) {
    unsafe {
        unfocus(&mut *s);
    }
}
pub(super) fn emit(s: &Server, key: u32, flags: i64) {
    if s.focus.is_null() {
        return;
    }
    unsafe {
        let kb = Keyboard::load().unwrap();
        let sym = if s.keys.is_null() {
            0
        } else {
            (kb.symbol)(s.keys, key.wrapping_add(8))
        };
        kb.emit((*s.focus).rust, s.compose, sym, key, flags);
    }
}
unsafe extern "C" fn key(s: *mut Server, _: Ptr, _: u32, _: u32, key: u32, down: u32) {
    unsafe {
        let s = &mut *s;
        emit(s, key, (down != 0).into());
        if down != 0
            && s.rate > 0
            && !s.keymap.is_null()
            && (Keyboard::load().unwrap().repeats)(s.keymap, key.wrapping_add(8)) != 0
        {
            s.repeat = key;
            s.next = Some(Instant::now() + Duration::from_millis(s.delay.max(0) as u64));
        } else if down == 0 && key == s.repeat {
            s.repeat = 0;
        }
    }
}
unsafe extern "C" fn modifiers(
    s: *mut Server,
    _: Ptr,
    _: u32,
    down: u32,
    latched: u32,
    locked: u32,
    group: u32,
) {
    unsafe {
        if !(*s).keys.is_null() {
            (Keyboard::load().unwrap().mask)((*s).keys, down, latched, locked, 0, 0, group);
        }
    }
}
unsafe extern "C" fn repeat(s: *mut Server, _: Ptr, rate: i32, delay: i32) {
    unsafe {
        (*s).rate = rate;
        (*s).delay = delay;
        if rate <= 0 {
            (*s).repeat = 0;
        }
    }
}
static KEYS: Listener<6> = Listener([
    keymap as _,
    enter_keys as _,
    leave_keys as _,
    key as _,
    modifiers as _,
    repeat as _,
]);

pub(super) fn cursor(s: &mut Server) {
    if s.hover.is_null() || s.pointer.is_null() {
        return;
    }
    unsafe {
        if !(*s.hover).cursor && s.strip == 0 {
            send!(s.pointer, 0, s.serial, null::<c_void>(), 0, 0);
        } else if !s.shape.is_null() {
            send!(s.shape, 1, s.serial, 1u32);
        } else {
            frame::arrow(s);
        }
    }
}
unsafe extern "C" fn enter(s: *mut Server, _: Ptr, serial: u32, surface: Ptr, x: i32, y: i32) {
    unsafe {
        let s = &mut *s;
        s.serial = serial;
        s.mouse_x = x / 256;
        s.mouse_y = y / 256;
        s.strip = 0;
        s.hover = lookup(s, surface);
        if s.hover.is_null() && !surface.is_null() {
            let mut p = s.head;
            while let Some(w) = p.as_ref() {
                if let Some(i) = w.strips.iter().position(|&strip| strip == surface) {
                    s.hover = p;
                    s.strip = i + 1;
                    break;
                }
                p = w.next;
            }
        }
        cursor(s);
    }
}
unsafe extern "C" fn leave(s: *mut Server, _: Ptr, _: u32, _: Ptr) {
    unsafe {
        (*s).hover = null_mut();
    }
}
unsafe extern "C" fn motion(s: *mut Server, _: Ptr, _: u32, x: i32, y: i32) {
    unsafe {
        (*s).mouse_x = x / 256;
        (*s).mouse_y = y / 256;
    }
}
unsafe extern "C" fn button(s: *mut Server, _: Ptr, serial: u32, time: u32, b: u32, state: u32) {
    if state != 0 {
        unsafe {
            frame::click(&*s, serial, time, b);
        }
    }
}
unsafe extern "C" fn axis(_: Ptr, _: Ptr, _: u32, _: u32, _: i32) {}
static POINTER: Listener<5> =
    Listener([enter as _, leave as _, motion as _, button as _, axis as _]);
unsafe extern "C" fn capabilities(ptr: *mut Server, p: Ptr, caps: u32) {
    unsafe {
        let s = &mut *ptr;
        let api = wl();
        if caps & 2 != 0 && s.keyboard.is_null() {
            s.keyboard = new_proxy!(p, 1, api.keyboard);
            listen(s.keyboard, &KEYS, ptr);
        } else if caps & 2 == 0 && !s.keyboard.is_null() {
            unfocus(s);
            (api.destroy)(s.keyboard);
            s.keyboard = null_mut();
        }
        if caps & 1 != 0 && s.pointer.is_null() {
            s.pointer = new_proxy!(p, 0, api.pointer);
            listen(s.pointer, &POINTER, ptr);
            if !s.shapes.is_null() {
                s.shape = new_proxy!(s.shapes, 1, SHAPE.ptr(), s.pointer);
            }
        } else if caps & 1 == 0 && !s.pointer.is_null() {
            release(s.shape);
            s.shape = null_mut();
            (api.destroy)(s.pointer);
            s.pointer = null_mut();
            s.hover = null_mut();
        }
    }
}
pub(super) static SEAT: Listener<2> = Listener([capabilities as _, output::description as _]);
