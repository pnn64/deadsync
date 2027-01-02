//! The indices in each array are wire opcodes. Only requests actually
//! sent need a signature. Constructors supply their new interface explicitly.
use super::{CStr, Interface, Name, null};

#[repr(C)]
struct Message {
    name: Name,
    signature: Name,
    types: *const Interface,
}
#[repr(C)]
pub(super) struct Descriptor {
    name: Name,
    version: i32,
    requests: i32,
    methods: *const Message,
    events: i32,
    listeners: *const Message,
}
// SAFETY: all pointers in the static descriptors refer to immutable static
// strings, interface slots or message arrays.
unsafe impl Sync for Message {}
unsafe impl Sync for Descriptor {}
impl Descriptor {
    const fn new(
        name: &'static CStr,
        version: i32,
        requests: &'static [Message],
        events: &'static [Message],
    ) -> Self {
        Self {
            name: name.as_ptr(),
            version,
            requests: requests.len() as i32,
            methods: if requests.is_empty() {
                null()
            } else {
                requests.as_ptr()
            },
            events: events.len() as i32,
            listeners: if events.is_empty() {
                null()
            } else {
                events.as_ptr()
            },
        }
    }
    pub fn ptr(&'static self) -> Interface {
        std::ptr::from_ref(self).cast()
    }
}
const TYPES: &[Interface; 8] = &[null(); 8];
const fn msg(name: &'static CStr, sig: &'static CStr) -> Message {
    Message {
        name: name.as_ptr(),
        signature: sig.as_ptr(),
        types: TYPES.as_ptr(),
    }
}
const SKIP: Message = Message {
    name: null(),
    signature: null(),
    types: null(),
};
const DESTROY: Message = msg(c"destroy", c"");
pub(super) static WM: Descriptor = Descriptor::new(
    c"xdg_wm_base",
    6,
    &[
        DESTROY,
        SKIP,
        msg(c"get_xdg_surface", c"no"),
        msg(c"pong", c"u"),
    ],
    &[msg(c"ping", c"u")],
);
pub(super) static SURFACE: Descriptor = Descriptor::new(
    c"xdg_surface",
    6,
    &[
        DESTROY,
        msg(c"get_toplevel", c"n"),
        SKIP,
        msg(c"set_window_geometry", c"iiii"),
        msg(c"ack_configure", c"u"),
    ],
    &[msg(c"configure", c"u")],
);
pub(super) static TOP: Descriptor = Descriptor::new(
    c"xdg_toplevel",
    6,
    &[
        DESTROY,
        SKIP,
        msg(c"set_title", c"s"),
        msg(c"set_app_id", c"s"),
        msg(c"show_window_menu", c"ouii"),
        msg(c"move", c"ou"),
        msg(c"resize", c"ouu"),
        msg(c"set_max_size", c"ii"),
        msg(c"set_min_size", c"ii"),
        msg(c"set_maximized", c""),
        msg(c"unset_maximized", c""),
        msg(c"set_fullscreen", c"?o"),
        msg(c"unset_fullscreen", c""),
        msg(c"set_minimized", c""),
    ],
    &[
        msg(c"configure", c"iia"),
        msg(c"close", c""),
        msg(c"configure_bounds", c"4ii"),
        msg(c"wm_capabilities", c"5a"),
    ],
);
pub(super) static DECORATIONS: Descriptor = Descriptor::new(
    c"zxdg_decoration_manager_v1",
    1,
    &[DESTROY, msg(c"get_toplevel_decoration", c"no")],
    &[],
);
pub(super) static DECORATION: Descriptor = Descriptor::new(
    c"zxdg_toplevel_decoration_v1",
    1,
    &[DESTROY, msg(c"set_mode", c"u")],
    &[msg(c"configure", c"u")],
);
pub(super) static FRACTIONS: Descriptor = Descriptor::new(
    c"wp_fractional_scale_manager_v1",
    1,
    &[DESTROY, msg(c"get_fractional_scale", c"no")],
    &[],
);
pub(super) static FRACTION: Descriptor = Descriptor::new(
    c"wp_fractional_scale_v1",
    1,
    &[DESTROY],
    &[msg(c"preferred_scale", c"u")],
);
pub(super) static VIEWPORTER: Descriptor = Descriptor::new(
    c"wp_viewporter",
    1,
    &[DESTROY, msg(c"get_viewport", c"no")],
    &[],
);
pub(super) static VIEW: Descriptor = Descriptor::new(
    c"wp_viewport",
    1,
    &[DESTROY, SKIP, msg(c"set_destination", c"ii")],
    &[],
);
pub(super) static SHAPES: Descriptor = Descriptor::new(
    c"wp_cursor_shape_manager_v1",
    1,
    &[DESTROY, msg(c"get_pointer", c"no")],
    &[],
);
pub(super) static SHAPE: Descriptor = Descriptor::new(
    c"wp_cursor_shape_device_v1",
    1,
    &[DESTROY, msg(c"set_shape", c"uu")],
    &[],
);
pub(super) static OUTPUT_MANAGER: Descriptor = Descriptor::new(
    c"zxdg_output_manager_v1",
    3,
    &[DESTROY, msg(c"get_xdg_output", c"no")],
    &[],
);
pub(super) static LOGICAL: Descriptor = Descriptor::new(
    c"zxdg_output_v1",
    3,
    &[DESTROY],
    &[
        msg(c"logical_position", c"ii"),
        msg(c"logical_size", c"ii"),
        msg(c"done", c""),
        msg(c"name", c"2s"),
        msg(c"description", c"2s"),
    ],
);
pub(super) static CONTENT_TYPES: Descriptor = Descriptor::new(
    c"wp_content_type_manager_v1",
    1,
    &[DESTROY, msg(c"get_surface_content_type", c"no")],
    &[],
);
pub(super) static CONTENT_TYPE: Descriptor = Descriptor::new(
    c"wp_content_type_v1",
    1,
    &[DESTROY, msg(c"set_content_type", c"u")],
    &[],
);
pub(super) static IDLE_INHIBIT: Descriptor = Descriptor::new(
    c"zwp_idle_inhibit_manager_v1",
    1,
    &[DESTROY, msg(c"create_inhibitor", c"no")],
    &[],
);
pub(super) static IDLE_INHIBITOR: Descriptor = Descriptor::new(
    c"zwp_idle_inhibitor_v1",
    1,
    &[DESTROY],
    &[],
);
pub(super) static PRESENTATION: Descriptor = Descriptor::new(
    c"wp_presentation",
    3,
    &[DESTROY, msg(c"feedback", c"on")],
    &[msg(c"clock_id", c"u")],
);
pub(super) static PRESENTATION_FEEDBACK: Descriptor = Descriptor::new(
    c"wp_presentation_feedback",
    3,
    &[],
    &[
        msg(c"sync_output", c"o"),
        msg(c"presented", c"uuuuuuu"),
        msg(c"discarded", c""),
    ],
);
