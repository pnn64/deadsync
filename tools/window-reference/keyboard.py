"""Compare focused X11 key delivery on a private Xvfb server."""
import ctypes as c
import os
from pathlib import Path
import subprocess
import sys
import time


def trace(exe, side):
    # This child runs only under xvfb-run. Never inject into the desktop.
    x = c.CDLL("libX11.so.6")
    test = c.CDLL("libXtst.so.6")
    x.XOpenDisplay.restype = c.c_void_p
    display = c.c_void_p(x.XOpenDisplay(None))
    assert display and os.environ.get("DW_PRIVATE_XVFB") == "1"
    with subprocess.Popen([exe, "1", side], stdout=subprocess.PIPE,
                          env=dict(os.environ, DEADLIB_KEY_TRACE="1")) as process:
        try:
            for _ in range(150):
                root, parent, count = c.c_ulong(), c.c_ulong(), c.c_uint()
                children = c.POINTER(c.c_ulong)()
                assert x.XQueryTree(display, x.XDefaultRootWindow(display), c.byref(root),
                                    c.byref(parent), c.byref(children), c.byref(count))
                window = None
                for candidate in children[:count.value] if count.value else ():
                    title = c.c_char_p()
                    if x.XFetchName(display, candidate, c.byref(title)):
                        if title.value == b"deadlib-window test":
                            window = candidate
                        x.XFree(title)
                if children:
                    x.XFree(children)
                if window:
                    break
                time.sleep(.01)
            assert window
            time.sleep(.1)
            x.XSetInputFocus(display, window, 2, 0)
            for key in [38, -38, 50, 38, -38, -50, 37, 38, -38, -37, 36, -36,
                        22, -22, 23, -23, 65, -65, 113, -113, 9, -9]:
                assert test.XTestFakeKeyEvent(display, abs(key), int(key > 0), 0)
            event = (c.c_long * 24)()
            event[0] = 33  # ClientMessage, Xlib LP64
            event[3] = display.value
            event[4] = window
            event[5] = x.XInternAtom(display, b"WM_PROTOCOLS", 0)
            event[6] = 32
            event[7] = x.XInternAtom(display, b"WM_DELETE_WINDOW", 0)
            assert x.XSendEvent(display, window, 0, 0, event)
            x.XSync(display, 0)
            stdout, _ = process.communicate(timeout=6)
            assert process.returncode == 0
            return [line for line in stdout.decode().splitlines() if line.startswith("KeyEvent")]
        finally:
            process.kill()
            x.XCloseDisplay(display)


if __name__ == "__main__":
    if len(sys.argv) == 1:
        target = Path(os.environ.get("CARGO_TARGET_DIR", Path(__file__).resolve().parents[2] / "target/window-reference/target"))
        env = dict(os.environ, DW_PRIVATE_XVFB="1")
        env.pop("WAYLAND_DISPLAY", None)
        env.pop("WAYLAND_SOCKET", None)
        subprocess.run(["xvfb-run", "-a", sys.executable, __file__,
                        str(target / "release/window-reference")], check=True,
                       env=env)
    else:
        old, new = (trace(sys.argv[1], side) for side in ["old", "new"])
        assert len(old) == 22 and old == new, (old, new)
        print(f"Matched {len(old)} X11 key events including text, modifiers and releases")
