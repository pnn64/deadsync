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

Linux and FreeBSD builds need a C compiler and Xlib, XCB, RandR, Wayland
client and xkbcommon headers. Only the active desktop libraries are loaded
at runtime. X11 shares one connection through libX11-xcb.
macOS builds use Clang with the Apple SDK. For cross builds, set
the target-specific CC and AR variables as in Cargo's native toolchain
configuration. A cross check without the SDK validates Rust only.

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
