// Xlib owns the event queue. Only use XCB replies addressed to this surface.
// The MIT-SHM requests use X protocol headers and libxcb's descriptor API,
// so the wire path also works without a separate libxcb-shm installation.
#include <X11/Xmd.h>
#include <X11/extensions/shmproto.h>
#include <dlfcn.h>
#include <errno.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/uio.h>
#include <unistd.h>
#include <xcb/xcb.h>
#include <xcb/xcbext.h>

#define XCB(F)                                                                 \
  F(xcb_connect)                                                               \
  F(xcb_disconnect)                                                            \
  F(xcb_connection_has_error)                                                  \
  F(xcb_generate_id)                                                           \
  F(xcb_get_setup)                                                             \
  F(xcb_setup_pixmap_formats_iterator)                                         \
  F(xcb_format_next)                                                           \
  F(xcb_setup_roots_iterator)                                                  \
  F(xcb_screen_next)                                                           \
  F(xcb_screen_allowed_depths_iterator)                                        \
  F(xcb_depth_next)                                                            \
  F(xcb_depth_visuals_iterator)                                                \
  F(xcb_visualtype_next)                                                       \
  F(xcb_get_geometry)                                                          \
  F(xcb_get_geometry_reply)                                                    \
  F(xcb_get_window_attributes)                                                 \
  F(xcb_get_window_attributes_reply)                                           \
  F(xcb_create_gc_checked)                                                     \
  F(xcb_free_gc_checked)                                                       \
  F(xcb_request_check)                                                         \
  F(xcb_discard_reply)                                                         \
  F(xcb_get_extension_data)                                                    \
  F(xcb_prefetch_extension_data)                                               \
  F(xcb_send_request)                                                          \
  F(xcb_put_image_checked)                                                     \
  F(xcb_get_maximum_request_length)                                            \
  F(xcb_get_input_focus)                                                       \
  F(xcb_get_input_focus_reply)
#define DECLARE(n) static __typeof__(&n) p##n;
XCB(DECLARE)
DECLARE(xcb_send_request_with_fds)
static xcb_connection_t *(*connection_for_display)(void *);
static pthread_once_t once = PTHREAD_ONCE_INIT;
static bool loaded;
static xcb_extension_t shm = {SHMNAME, 0};

static void load(void) {
  void *lib = dlopen("libxcb.so.1", RTLD_NOW | RTLD_LOCAL);
  if (!lib)
    return;
#define LOAD(n)                                                                \
  if (!(p##n = dlsym(lib, #n)))                                                \
    return;
  XCB(LOAD)
  pxcb_send_request_with_fds = dlsym(lib, "xcb_send_request_with_fds");
  void *bridge = dlopen("libX11-xcb.so.1", RTLD_NOW | RTLD_LOCAL);
  if (bridge)
    connection_for_display = dlsym(bridge, "XGetXCBConnection");
  loaded = true;
}

typedef struct {
  xcb_connection_t *conn;
  xcb_window_t window;
  xcb_gcontext_t gc;
  xcb_get_input_focus_cookie_t pending;
  uint32_t segment, max_words;
  uint8_t depth;
  bool owned, lost;
} Surface;

static bool supported(const xcb_setup_t *setup, uint8_t depth,
                      uint32_t visual) {
  if (depth != 24 && depth != 32)
    return false;
  xcb_format_iterator_t fmt = pxcb_setup_pixmap_formats_iterator(setup);
  for (; fmt.rem; pxcb_format_next(&fmt))
    if (fmt.data->depth == depth && fmt.data->bits_per_pixel == 32)
      break;
  if (!fmt.rem)
    return false;
  const uint16_t one = 1;
  bool native = setup->image_byte_order == (*(const uint8_t *)&one
                                                ? XCB_IMAGE_ORDER_LSB_FIRST
                                                : XCB_IMAGE_ORDER_MSB_FIRST);
  for (xcb_screen_iterator_t s = pxcb_setup_roots_iterator(setup); s.rem;
       pxcb_screen_next(&s)) {
    for (xcb_depth_iterator_t d = pxcb_screen_allowed_depths_iterator(s.data);
         d.rem; pxcb_depth_next(&d)) {
      if (d.data->depth != depth)
        continue;
      for (xcb_visualtype_iterator_t v = pxcb_depth_visuals_iterator(d.data);
           v.rem; pxcb_visualtype_next(&v)) {
        const xcb_visualtype_t *t = v.data;
        if (t->visual_id == visual &&
            (t->_class == XCB_VISUAL_CLASS_TRUE_COLOR ||
             t->_class == XCB_VISUAL_CLASS_DIRECT_COLOR) &&
            t->red_mask == (native ? 0xff0000 : 0xff00) &&
            t->green_mask == (native ? 0xff00 : 0xff0000) &&
            t->blue_mask == (native ? 0xff : 0xff000000))
          return true;
      }
    }
  }
  return false;
}

// All three requests are multiples of four bytes. libxcb reserves the
// preceding two iovecs for its header, and takes ownership of a passed fd.
static unsigned request(Surface *s, uint8_t opcode, void *data, size_t len,
                        int fd, int flags) {
  const xcb_protocol_request_t req = {1, &shm, opcode, 1};
  struct iovec vec[3] = {[2] = {data, len}};
  if (fd >= 0)
    return pxcb_send_request_with_fds(s->conn, flags, vec + 2, &req, 1, &fd);
  return pxcb_send_request(s->conn, flags, vec + 2, &req);
}
static unsigned attach(Surface *s, uint32_t id, int fd, bool probe) {
  xShmAttachFdReq r = {.shmseg = id, .readOnly = !probe};
  return request(s, X_ShmAttachFd, &r, sizeof r, fd,
                 probe ? XCB_REQUEST_CHECKED : XCB_REQUEST_DISCARD_REPLY);
}
static unsigned detach(Surface *s, uint32_t id, bool probe) {
  xShmDetachReq r = {.shmseg = id};
  return request(s, X_ShmDetach, &r, sizeof r, -1,
                 probe ? XCB_REQUEST_CHECKED : XCB_REQUEST_DISCARD_REPLY);
}
static bool check(Surface *s, unsigned seq) {
  if (!seq)
    return false;
  xcb_generic_error_t *error =
      pxcb_request_check(s->conn, (xcb_void_cookie_t){seq});
  if (!error)
    return true;
  free(error);
  return false;
}

bool fb_x11_wait(Surface *s) {
  if (!s->pending.sequence)
    return !s->lost;
  xcb_get_input_focus_reply_t *reply =
      pxcb_get_input_focus_reply(s->conn, s->pending, NULL);
  s->pending.sequence = 0;
  if (!reply)
    s->lost = true;
  free(reply);
  return !s->lost;
}
void fb_x11_destroy(Surface *s) {
  if (s->conn) {
    fb_x11_wait(s);
    if (s->segment)
      detach(s, s->segment, false);
    if (s->gc)
      pxcb_discard_reply(s->conn,
                         pxcb_free_gc_checked(s->conn, s->gc).sequence);
    if (s->owned)
      pxcb_disconnect(s->conn);
  }
  free(s);
}

Surface *fb_x11_new(void *display, bool xlib, uint32_t window, uint32_t *visual,
                    int probe, bool *shared) {
  pthread_once(&once, load);
  Surface *s = loaded ? calloc(1, sizeof *s) : NULL;
  if (!s)
    goto fail;
  s->window = window;
  if (!display) {
    s->conn = pxcb_connect(NULL, NULL);
    s->owned = true;
  } else if (!xlib)
    s->conn = display;
  else if (connection_for_display)
    s->conn = connection_for_display(display);
  xcb_connection_t *c = s->conn;
  if (!c || pxcb_connection_has_error(c))
    goto fail;
  uint32_t gc = pxcb_generate_id(c);
  if (gc == UINT32_MAX)
    goto fail;
  bool try_shm = probe >= 0 && pxcb_send_request_with_fds;
  if (try_shm)
    pxcb_prefetch_extension_data(c, &shm);

  // Batch the visual, graphics context and attachment checks. A successful
  // extension query alone does not imply that this connection passes fds.
  xcb_get_geometry_cookie_t geometry = pxcb_get_geometry(c, window);
  xcb_get_window_attributes_cookie_t attrs = {0};
  if (!*visual)
    attrs = pxcb_get_window_attributes(c, window);
  xcb_void_cookie_t created = pxcb_create_gc_checked(
      c, gc, window, XCB_GC_GRAPHICS_EXPOSURES, &(uint32_t){0});
  unsigned a = 0, d = 0;
  if (try_shm) {
    const xcb_query_extension_reply_t *info = pxcb_get_extension_data(c, &shm);
    if (info && info->present) {
      uint32_t id = pxcb_generate_id(c);
      if (id != UINT32_MAX) {
        a = attach(s, id, probe, true);
        probe = -1;
        d = detach(s, id, true);
      }
    }
  }
  if (probe >= 0) {
    close(probe);
    probe = -1;
  }
  bool detached = check(s, d);
  *shared = check(s, a) && detached;
  bool ok = check(s, created.sequence);
  if (ok)
    s->gc = gc;
  xcb_get_geometry_reply_t *g = pxcb_get_geometry_reply(c, geometry, NULL);
  if (g) {
    s->depth = g->depth;
    free(g);
  }
  if (!*visual) {
    xcb_get_window_attributes_reply_t *r =
        pxcb_get_window_attributes_reply(c, attrs, NULL);
    if (r) {
      *visual = r->visual;
      free(r);
    }
  }
  if (!ok || !s->depth || !*visual || pxcb_connection_has_error(c))
    goto fail;
  if (!supported(pxcb_get_setup(c), s->depth, *visual)) {
    fb_x11_destroy(s);
    errno = ENOTSUP;
    return NULL;
  }
  if (!*shared)
    s->max_words = pxcb_get_maximum_request_length(c);
  return s;
fail:
  if (probe >= 0)
    close(probe);
  if (s)
    fb_x11_destroy(s);
  errno = EIO;
  return NULL;
}

bool fb_x11_replace(Surface *s, int fd) {
  uint32_t id = pxcb_generate_id(s->conn);
  if (id == UINT32_MAX) {
    close(fd);
    return false;
  }
  if (!attach(s, id, fd, false))
    return false;
  if (s->segment)
    detach(s, s->segment, false);
  s->segment = id;
  return true;
}

bool fb_x11_present(Surface *s, uint16_t width, uint16_t height,
                    const uint32_t *pixels) {
  xcb_connection_t *c = s->conn;
  if (pixels) {
    uint64_t count = (uint64_t)width * height;
    uint64_t words = count + sizeof(xcb_put_image_request_t) / 4;
    if (count > UINT32_MAX / 4 || words + (words > UINT16_MAX) > s->max_words)
      return false;
    xcb_void_cookie_t put = pxcb_put_image_checked(
        c, XCB_IMAGE_FORMAT_Z_PIXMAP, s->window, s->gc, width, height, 0, 0, 0,
        s->depth, count * 4, (const uint8_t *)pixels);
    if (!put.sequence)
      return false;
    pxcb_discard_reply(c, put.sequence);
    return true;
  }
  if (!fb_x11_wait(s))
    return false;
  xShmPutImageReq put = {.drawable = s->window,
                         .gc = s->gc,
                         .totalWidth = width,
                         .totalHeight = height,
                         .srcWidth = width,
                         .srcHeight = height,
                         .depth = s->depth,
                         .format = XCB_IMAGE_FORMAT_Z_PIXMAP,
                         .shmseg = s->segment};
  // A reply on this connection fences the preceding shared image read.
  // Once a send fails we cannot safely hand the mapping back to Rust.
  if (!request(s, X_ShmPutImage, &put, sizeof put, -1,
               XCB_REQUEST_DISCARD_REPLY) ||
      !(s->pending = pxcb_get_input_focus(c)).sequence) {
    s->lost = true;
    return false;
  }
  return true;
}
