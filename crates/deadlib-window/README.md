# deadlib-window

Owns the desktop window contract shared by the application shell and render
backends: window and monitor discovery, window sizing and fullscreen state,
event-loop dispatch, keyboard text from the window system, and native handle
lifetimes.

Windows uses the existing Win32 backend. On Linux and FreeBSD the desktop
backend selects Wayland when a Wayland display or socket is configured and
X11 otherwise. macOS uses AppKit and Core Graphics. The event loop owns
dispatch, worker wakeups and redraw coalescing. Renderers keep the window
and its connection alive while using borrowed handles from
`deadlib_window::raw_window_handle`. This module owns its Rust types.
Code that explicitly requires the upstream crate's traits needs an adapter.

The Linux and FreeBSD backends are Rust. They load libxkbcommon and the
active display libraries at runtime. Wayland uses libwayland-client. X11
uses Xlib and XCB on one connection through libX11-xcb, with optional RandR.
The window and software surface crates build without desktop C headers.
The macOS backend registers its window, view and delegate classes from Rust
and uses the Objective-C runtime to call AppKit. Linking a macOS executable
still requires the Apple SDK. A cross check without it validates Rust only.

Physical gameplay input uses `deadlib-platform` types. Linux keyboard controls
use focused window events, while controllers and the other platforms' native
input paths continue to use `deadlib-input-native`.
The platform's pure display preferences remain independent of the window backend
so non-window code does not acquire its dependencies.

Backend changes must preserve application callback order, redraw scheduling,
cross-thread event delivery, text input and repeat behavior, native handle
ownership, and the existing display-mode restoration semantics. Validate them
with the window's unit tests, the renderer pixel regressions, and equivalent
release-build gameplay captures using `--perf-case` before accepting a replacement.
