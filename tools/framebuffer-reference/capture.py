"""Check both surfaces on a private headless Weston instance with --debug."""
import ctypes as c
import os
from pathlib import Path
import subprocess
import tempfile
import time


class Image(c.Structure):
    _fields_ = [("opaque", c.c_void_p)] + [(n, c.c_uint32) for n in
        ("version", "width", "height", "format", "flags", "entries", "error")] + [
            ("message", c.c_char * 64)]


def screenshot():
    with tempfile.TemporaryDirectory() as d:
        subprocess.run(["weston-screenshooter"], cwd=d, check=True, timeout=5)
        png = c.CDLL("libpng16.so.16")
        image = Image(version=1)
        path = next(Path(d).glob("*.png"))
        if not png.png_image_begin_read_from_file(c.byref(image), os.fsencode(path)):
            raise ValueError(image.message)
        image.format = 2  # RGB
        rgb = (c.c_ubyte * (3 * image.width * image.height))()
        if not png.png_image_finish_read(c.byref(image), None, rgb, 0, None):
            raise ValueError(image.message)
        png.png_image_free(c.byref(image))
        return bytes(rgb), image.width * 3


def check(side):
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target/framebuffer-reference/target"))
    exe = target / "release/framebuffer-reference"
    with subprocess.Popen([exe, "1", "capture-" + side], text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as app:
        seen = []
        try:
            for line in app.stdout:
                if not line.startswith("ready "):
                    continue
                w, h, frame = map(int, line.split()[1:])
                time.sleep(1.6)
                rgb, stride = screenshot()
                pos = None
                for y in range(h):
                    row = bytes(channel & 255 for x in range(w) for channel in
                                (x*17+frame, y*31+frame*3, x+y*7+frame*11))
                    if pos is None:
                        pos = rgb.find(row)
                    if pos < 0 or rgb[pos:pos+len(row)] != row:
                        raise ValueError(f"{side}: {w}x{h} mismatch at row {y}")
                    pos += stride
                seen.append(frame)
                print(f"{side} {w}x{h} frame {frame}: {w*h} RGB pixels matched")
                app.stdin.write("\n")
                app.stdin.flush()
            if app.wait(timeout=5) or seen != [7, 19, 31]:
                raise RuntimeError(f"{side} did not complete")
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    if not os.environ.get("WAYLAND_DISPLAY", "").startswith("test-"):
        raise SystemExit("Use a private headless Weston display named test-*")
    for mode in ("old", "new"):
        check(mode)
