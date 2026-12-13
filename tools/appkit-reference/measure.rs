//! Link only the x86-64 wrappers. Both sides see the same external calls.
#[cfg(feature = "cycles")]
#[path = "../serial-reference/cycles.rs"]
mod counter;
#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(feature = "allocations")]
use std::alloc::{Layout, alloc, dealloc};
use std::hint::black_box;

// LTO lowers the boxed worker closure to malloc/free. Route those through
// the same allocator counted by the other reference tools.
#[cfg(feature = "allocations")]
#[unsafe(no_mangle)]
extern "C" fn _malloc(size: usize) -> *mut u8 {
    assert_eq!(size, 24);
    unsafe { alloc(Layout::new::<[usize; 3]>()) }
}
#[cfg(feature = "allocations")]
#[unsafe(no_mangle)]
unsafe extern "C" fn _free(p: *mut u8) {
    unsafe { dealloc(p, Layout::new::<[usize; 3]>()) }
}

unsafe extern "C" {
    fn set_main(main: i32);
    fn _old_swap(context: usize);
    fn _old_update(context: usize);
    fn _old_interval(context: usize, interval: i32);
    fn _old_publish(layer: usize, image: usize);
    fn _old_panel(title: *const u8, len: usize) -> isize;
    fn _deadlib_cgl_swap(context: usize);
    fn _deadlib_cgl_update(context: usize);
    fn _deadlib_cgl_interval(context: usize, interval: i32);
    fn _new_publish(layer: usize, image: usize);
    fn _deadlib_pick_folder(title: *const u8, len: usize, result: usize) -> isize;
}

fn main() {
    let objects = [1usize, 2];
    let obj = black_box(objects.as_ptr() as usize);
    let image = black_box(&objects[1] as *const usize as usize);
    let s = black_box("Choose a folder");
    // Opaque object addresses are passed through to the message stub only.
    unsafe {
        counter::compare("swap", 65536, || _old_swap(obj), || _deadlib_cgl_swap(obj));
        counter::compare(
            "update",
            65536,
            || _old_update(obj),
            || _deadlib_cgl_update(obj),
        );
        counter::compare(
            "interval",
            65536,
            || _old_interval(obj, 1),
            || _deadlib_cgl_interval(obj, 1),
        );
        counter::compare(
            "publish",
            65536,
            || _old_publish(obj, image),
            || _new_publish(obj, image),
        );
        for (case, main) in [("main", 1), ("worker", 0)] {
            set_main(main);
            let old = || _old_panel(s.as_ptr(), s.len());
            let new = || _deadlib_pick_folder(s.as_ptr(), s.len(), 0);
            assert_eq!(old(), s.len() as isize);
            assert_eq!(new(), s.len() as isize);
            counter::compare(
                case,
                65536,
                || {
                    black_box(old());
                },
                || {
                    black_box(new());
                },
            );
        }
    }
}
