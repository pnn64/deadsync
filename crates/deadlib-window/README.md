# deadlib-window

Owns the desktop window contract shared by the application shell and render
backends: window and monitor discovery, window sizing and fullscreen state,
event-loop dispatch, keyboard text from the window system, and native handle
lifetimes.

Windows uses the private `backend/win32` implementation: native HWND ownership,
message dispatch, waitable frame timers, monitor enumeration, DPI, fullscreen
placement, and translated keyboard text. The remaining desktop platforms use
the transitional `backend/winit` adapter. Consumers use the crate's own event,
geometry, window, monitor, and event-loop types, and renderers receive native
handles through `raw-window-handle`. Replacing another platform backend should
not require migrating those consumers again.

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
