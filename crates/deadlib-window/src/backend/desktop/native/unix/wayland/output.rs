//! wl_output geometry is provisional until xdg-output supplies a logical
//! position. Without fractional scale, use the largest entered output scale.
use super::*;

pub(super) unsafe extern "C" fn outputs(ptr: usize, list: Ptr) {
    unsafe {
        let mut p = (*(ptr as *const Server)).outputs;
        while let Some(o) = p.as_ref() {
            let m = o.current;
            let name = o.name.as_ref().map_or(null(), |n| n.as_ptr());
            dw_output(
                list.cast(),
                o.id.into(),
                name,
                null(),
                o.x.wrapping_mul(o.scale),
                o.y.wrapping_mul(o.scale),
                m.width,
                m.height,
                m.rate as u32,
                o.scale.into(),
                false,
            );
            for (i, m) in o.modes.iter().enumerate() {
                dw_video(
                    list.cast(),
                    i as u64 + 1,
                    m.width as u32,
                    m.height as u32,
                    m.rate as u32,
                );
            }
            p = o.next;
        }
    }
}

unsafe extern "C" fn geometry(
    o: *mut Output,
    _: Ptr,
    x: i32,
    y: i32,
    _: i32,
    _: i32,
    _: i32,
    _: Name,
    _: Name,
    _: i32,
) {
    unsafe {
        if !(*o).has_position {
            (*o).x = x;
            (*o).y = y;
        }
    }
}
unsafe extern "C" fn mode(o: *mut Output, _: Ptr, flags: u32, width: i32, height: i32, rate: i32) {
    let o = unsafe { &mut *o };
    let m = Mode {
        width,
        height,
        rate,
    };
    if flags & 1 != 0 {
        o.current = m;
    }
    if !o.modes.contains(&m) && o.modes.try_reserve_exact(1).is_ok() {
        o.modes.push(m);
    }
}
unsafe fn changed(s: *mut Server) {
    unsafe {
        if !(*s).head.is_null() {
            dw_event((*(*s).head).rust, OUTPUTS, 0, 0, null());
        }
    }
}
unsafe extern "C" fn done(o: *mut Output, _: Ptr) {
    unsafe {
        changed((*o).server);
    }
}
unsafe extern "C" fn scale(o: *mut Output, _: Ptr, factor: i32) {
    unsafe {
        (*o).scale = factor;
        let mut p = (*(*o).server).head;
        while let Some(w) = p.as_mut() {
            if !w.entered.is_empty() && w.fraction.is_null() {
                update(w);
            }
            p = w.next;
        }
    }
}
unsafe extern "C" fn name(o: *mut Output, _: Ptr, n: Name) {
    unsafe {
        (*o).name = Some(CStr::from_ptr(n).to_owned());
    }
}
pub(super) unsafe extern "C" fn description(_: Ptr, _: Ptr, _: Name) {}
unsafe extern "C" fn position(o: *mut Output, _: Ptr, x: i32, y: i32) {
    unsafe {
        (*o).has_position = true;
        (*o).x = x;
        (*o).y = y;
    }
}
static EVENTS: Listener<6> = Listener([
    geometry as _,
    mode as _,
    done as _,
    scale as _,
    name as _,
    description as _,
]);
static LOGICAL_EVENTS: Listener<5> = Listener([
    position as _,
    bounds as _,
    done as _,
    name as _,
    description as _,
]);
pub(super) unsafe fn logical(o: *mut Output) {
    unsafe {
        let manager = (*(*o).server).logical_manager;
        if !manager.is_null() && (*o).logical.is_null() {
            (*o).logical = new_proxy!(manager, 1, LOGICAL.ptr(), (*o).proxy);
            listen((*o).logical, &LOGICAL_EVENTS, o);
        }
    }
}
pub(super) unsafe fn add(s: *mut Server, id: u32, proxy: Ptr) {
    if proxy.is_null() {
        return;
    }
    unsafe {
        let o = Box::into_raw(Box::new(Output {
            server: s,
            id,
            scale: 1,
            proxy,
            ..Output::default()
        }));
        let mut link = &mut (*s).outputs;
        while !link.is_null() {
            link = &mut (**link).next;
        }
        *link = o;
        listen(proxy, &EVENTS, o);
        logical(o);
    }
}
pub(super) unsafe fn free(o: *mut Output) {
    unsafe {
        let o = Box::from_raw(o);
        release(o.logical);
        (wl().destroy)(o.proxy);
    }
}
pub(super) unsafe extern "C" fn remove(s: *mut Server, _: Ptr, id: u32) {
    unsafe {
        let mut link = &raw mut (*s).outputs;
        while !(*link).is_null() {
            let o = *link;
            if (*o).id == id {
                let mut p = (*s).head;
                while !p.is_null() {
                    leave(p, null_mut(), (*o).proxy);
                    p = (*p).next;
                }
                *link = (*o).next;
                free(o);
                changed(s);
                return;
            }
            link = &raw mut (*o).next;
        }
    }
}

fn set_scale(w: &mut Window, factor: i32) {
    if factor <= 0 || factor == w.scale {
        return;
    }
    w.scale = factor;
    unsafe {
        dw_event(w.rust, SCALE, factor.into(), 0, null());
    }
    if w.configured {
        resize(w, w.width, w.height);
    }
}
unsafe extern "C" fn preferred(w: *mut Window, _: Ptr, factor: u32) {
    unsafe {
        set_scale(&mut *w, factor as i32);
    }
}
fn active_output<T: Copy>(entered: &[T]) -> Option<T> {
    entered.last().copied()
}
fn update(w: &mut Window) {
    // Output removal detaches it from every window before freeing the node.
    unsafe {
        let current = active_output(&w.entered).map_or(0, |o| (*o).id);
        dw_event(w.rust, SCREEN, current.into(), 0, null());
        if w.fraction.is_null() && !w.entered.is_empty() {
            let scale = w.entered.iter().map(|&o| (*o).scale).fold(1, i32::max);
            set_scale(w, scale.saturating_mul(120));
        }
    }
}
unsafe extern "C" fn enter(w: *mut Window, _: Ptr, proxy: Ptr) {
    unsafe {
        let w = &mut *w;
        let mut o = (*w.server).outputs;
        while !o.is_null() {
            if (*o).proxy == proxy {
                if w.entered.contains(&o) {
                    return;
                }
                let cap = w.entered.capacity();
                if w.entered.len() == cap && w.entered.try_reserve_exact(cap.max(2)).is_err() {
                    return;
                }
                w.entered.push(o);
                update(w);
                return;
            }
            o = (*o).next;
        }
    }
}
unsafe extern "C" fn leave(w: *mut Window, _: Ptr, proxy: Ptr) {
    unsafe {
        let w = &mut *w;
        if let Some(i) = w.entered.iter().position(|&o| (*o).proxy == proxy) {
            w.entered.remove(i);
            update(w);
        }
    }
}
pub(super) static SURFACE_EVENTS: Listener<2> = Listener([enter as _, leave as _]);
pub(super) static FRACTION_EVENTS: Listener<1> = Listener([preferred as _]);

#[cfg(test)]
mod tests {
    use super::active_output;

    #[test]
    fn active_output_prefers_most_recently_entered_monitor() {
        assert_eq!(active_output::<u32>(&[]), None);
        assert_eq!(active_output(&[10u32]), Some(10));
        assert_eq!(active_output(&[10u32, 20]), Some(20));
        assert_eq!(active_output(&[10u32, 20, 30]), Some(30));
    }
}
