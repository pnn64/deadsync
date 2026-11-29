# Platforms

`ds` keeps every OS-specific step in a `plat_*` function in `bin/ds`. SKILL.md and `features/` are OS-neutral.

## macOS (status: proven; run ids proof5, proof6)

| Concern | What `ds` does |
|---|---|
| Build deps check | `plat_missing_build_deps`: `cmake` on PATH; a `libvulkan.1.dylib` in the link-search paths from `.cargo/config.toml`, `LIBRARY_PATH`, `pkg-config`, `/usr/local/lib` or `.verify/vulkan/lib`. Install per README.md, or `ds setup --vendor-deps`. |
| Self-contained run dir | `plat_prepare_run_dir`: copies `libvulkan.1.dylib` next to the binary, adds rpath `@executable_path` (`install_name_tool`), ad-hoc `codesign`. Needed because the copied binary no longer sits under `target/` and environment `DYLD_*` variables are stripped for system launchers. |
| Renderer | `plat_ini_overrides` sets `VideoRenderer=Metal`; `doctor` expects `Metal`. |
| Process check | `plat_proc_is_ours`: `lsof -p PID -d txt` names the run dir's binary. (`ps` may be blocked in sandboxed agent shells.) |
| Window screenshot | `plat_screenshot_window`: `screencapture -l <CGWindowID>`; the id comes from `bin/winid.swift` (CGWindowListCopyWindowInfo filtered by pid, compiled once to `.verify/tools/winid`, needs `swiftc`). Window-only: other windows on top do not appear, but see occlusion. |
| Settle thumbnails | `sips -Z 48 -s format bmp`. |
| Input | Real key input on macOS comes from IOHID and needs an Input Monitoring grant for the launching app, so the agent socket is the scripted path; the IOHID backend is not exercised. |
| Occlusion | When another window fully covers the game window the game logs `Window occlusion changed: occluded=true`, uses background frame pacing and stops presenting: transitions can stall and a window capture returns a stale frame. `ds shot` refuses; `ds` does not raise windows (activation is often refused anyway). |
| Crash on missing assets | Without `assets/` next to the binary the game aborts at startup; `ds` always symlinks it. |

## Linux (status: UNVERIFIED; the code path exists but has never been run)

| Concern | What `ds` does |
|---|---|
| Build deps check | `cmake` on PATH and `pkg-config --exists vulkan`. Install per README.md. |
| Self-contained run dir | Nothing extra: the system loader finds shared libraries; portable mode comes from `portable.txt`. |
| Renderer | Left at the game's default; `doctor` prints it as info. |
| Process check | `readlink /proc/PID/exe`. |
| Window screenshot | `xdotool search --pid` for the window id, then ImageMagick `import -window <id>`. If `xdotool` is missing it captures the whole screen and warns (not valid window-only evidence); without `import` it stops. X11 assumed; Wayland capture is not handled. |
| Settle thumbnails | ImageMagick `convert ... -resize 48x48!`. |
| Occlusion | `ds` reads the same `occluded=true` log line if the game emits it on this platform; unknown. |

## Windows (status: not supported by `ds`)

`ds` exits with "unsupported platform". Launch, socket input (unix domain socket) and window capture are not implemented.
