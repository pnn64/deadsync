// Wayland client. Keep protocol traffic on the application thread; the
// renderer uses its own queue on the same display. No generated client crate.
#define _GNU_SOURCE
#include "key_text.h"
#include "native.h"
#include <dlfcn.h>
#include <errno.h>
#include <math.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client-core.h>

typedef struct wl_proxy P;
typedef struct wl_display Display;
typedef struct wl_interface Interface;

#define WAYLAND(F)                                                             \
  F(wl_display_connect)                                                        \
  F(wl_display_disconnect)                                                     \
  F(wl_display_roundtrip)                                                      \
  F(wl_display_get_fd)                                                         \
  F(wl_display_flush)                                                          \
  F(wl_display_prepare_read)                                                   \
  F(wl_display_cancel_read)                                                    \
  F(wl_display_read_events)                                                    \
  F(wl_display_dispatch_pending) F(wl_proxy_get_version)                       \
      F(wl_proxy_marshal_flags) F(wl_proxy_add_listener) F(wl_proxy_destroy)
#define DECLARE(n) static __typeof__(&n) p##n;
WAYLAND(DECLARE)
#define INTERFACES(F)                                                          \
  F(registry)                                                                  \
  F(surface)                                                                   \
  F(compositor)                                                                \
  F(output)                                                                    \
  F(seat)                                                                      \
  F(pointer)                                                                   \
  F(keyboard)                                                                  \
  F(region) F(subcompositor) F(subsurface) F(shm) F(shm_pool) F(buffer)
#define INTERFACE(n) static const Interface *i_##n;
INTERFACES(INTERFACE)
static bool load(void) {
  void *lib = dlopen("libwayland-client.so.0", RTLD_NOW | RTLD_LOCAL);
  if (!lib)
    return false;
#define LOAD(n)                                                                \
  if (!(p##n = dlsym(lib, #n)))                                                \
    return false;
  WAYLAND(LOAD)
#define GET(n)                                                                 \
  if (!(i_##n = dlsym(lib, "wl_" #n "_interface")))                            \
    return false;
  INTERFACES(GET)
  return load_xkb();
}

// The wire opcodes are the positions in the stable xdg-shell request tables.
// Empty entries are requests the application never sends.
static const Interface *types[6];
#define M(n, s) {#n, s, types}
#define PROTOCOL(n, v, req, ev)                                                \
  static const Interface n = {                                                 \
      #n, v, sizeof(req) / sizeof(*req), req, sizeof(ev) / sizeof(*ev), ev}
static const struct wl_message wm_req[] =
    {[0] = M(destroy, ""), [2] = M(get_xdg_surface, "no"), [3] = M(pong, "u")},
                               wm_ev[] = {M(ping, "u")};
PROTOCOL(xdg_wm_base, 5, wm_req, wm_ev);
static const struct wl_message surface_req[] = {[0] = M(destroy, ""),
                                                [1] = M(get_toplevel, "n"),
                                                [3] = M(set_window_geometry,
                                                        "iiii"),
                                                [4] = M(ack_configure, "u")},
                               surface_ev[] = {M(configure, "u")};
PROTOCOL(xdg_surface, 5, surface_req, surface_ev);
static const struct wl_message top_req[] = {[0] = M(destroy, ""),
                                            [2] = M(set_title, "s"),
                                            [3] = M(set_app_id, "s"),
                                            [4] = M(show_window_menu, "ouii"),
                                            [5] = M(move, "ou"),
                                            [6] = M(resize, "ouu"),
                                            [9] = M(set_maximized, ""),
                                            [10] = M(unset_maximized, ""),
                                            [7] = M(set_max_size, "ii"),
                                            [8] = M(set_min_size, "ii"),
                                            [11] = M(set_fullscreen, "?o"),
                                            [12] = M(unset_fullscreen, ""),
                                            [13] = M(set_minimized, "")};
static const struct wl_message top_ev[] = {M(configure, "iia"), M(close, ""),
                                           M(configure_bounds, "4ii"),
                                           M(wm_capabilities, "5a")};
PROTOCOL(xdg_toplevel, 5, top_req, top_ev);
static const struct wl_message manager_req[] = {
    M(destroy, ""), M(get_toplevel_decoration, "no")};
static const Interface zxdg_decoration_manager_v1 = {
    "zxdg_decoration_manager_v1", 1, 2, manager_req, 0, NULL};
static const struct wl_message deco_req[] = {M(destroy, ""), M(set_mode, "u")},
                               deco_ev[] = {M(configure, "u")};
PROTOCOL(zxdg_toplevel_decoration_v1, 1, deco_req, deco_ev);
static const struct wl_message frac_req[] = {M(destroy, ""),
                                             M(get_fractional_scale, "no")};
static const Interface wp_fractional_scale_manager_v1 = {
    "wp_fractional_scale_manager_v1", 1, 2, frac_req, 0, NULL};
static const struct wl_message destroy_req[] = {M(destroy, "")},
                               frac_ev[] = {M(preferred_scale, "u")};
PROTOCOL(wp_fractional_scale_v1, 1, destroy_req, frac_ev);
static const struct wl_message vp_req[] = {M(destroy, ""),
                                           M(get_viewport, "no")};
static const Interface wp_viewporter = {"wp_viewporter", 1, 2, vp_req, 0, NULL};
static const struct wl_message view_req[] = {
    [0] = M(destroy, ""), [2] = M(set_destination, "ii")};
static const Interface wp_viewport = {"wp_viewport", 1, 3, view_req, 0, NULL};
static const struct wl_message shape_req[] = {M(destroy, ""),
                                              M(get_pointer, "no")};
static const Interface wp_cursor_shape_manager_v1 = {
    "wp_cursor_shape_manager_v1", 1, 2, shape_req, 0, NULL};
static const struct wl_message cursor_req[] = {M(destroy, ""),
                                               M(set_shape, "uu")};
static const Interface wp_cursor_shape_device_v1 = {
    "wp_cursor_shape_device_v1", 1, 2, cursor_req, 0, NULL};

// Logical output positions can differ from wl_output geometry on mixed-DPI
// desktops.
static const struct wl_message manager_output_req[] = {M(destroy, ""),
                                                       M(get_xdg_output, "no")};
static const Interface zxdg_output_manager_v1 = {
    "zxdg_output_manager_v1", 3, 2, manager_output_req, 0, NULL};
static const struct wl_message logical_ev[] = {
    M(logical_position, "ii"), M(logical_size, "ii"), M(done, ""),
    M(name, "2s"), M(description, "2s")};
PROTOCOL(zxdg_output_v1, 3, destroy_req, logical_ev);
#define SEND(p, op, ...)                                                       \
  pwl_proxy_marshal_flags(p, op, NULL, pwl_proxy_get_version(p), 0,            \
                          ##__VA_ARGS__)
#define NEW(p, op, iface, ...)                                                 \
  pwl_proxy_marshal_flags(p, op, iface, pwl_proxy_get_version(p), 0, NULL,     \
                          ##__VA_ARGS__)
#define DROP(p)                                                                \
  do {                                                                         \
    if (p)                                                                     \
      pwl_proxy_marshal_flags(p, 0, NULL, pwl_proxy_get_version(p), 1);        \
  } while (0)
#define LISTEN(p, list, state)                                                 \
  pwl_proxy_add_listener(p, (void (**)(void))list, state)
#define IGNORE __attribute__((unused))
static void ping(void *data IGNORE, P *p, uint32_t serial) {
  SEND(p, 3, serial);
}
static void (*wm_events[])(void) = {(void (*)(void))ping};

typedef struct Window Window;
typedef struct Output Output;
typedef struct Server Server;
typedef struct {
  int width, height, rate;
} Mode;
struct Output {
  Output *next;
  Server *s;
  P *proxy, *logical;
  bool has_position;
  uint32_t id;
  int x, y, scale;
  Mode current;
  Mode *modes;
  size_t count;
  char *name;
};
struct Window {
  Window *next;
  Server *s;
  void *rust;
  P *surface, *xdg, *top, *deco, *fraction, *view;
  Output **entered;
  size_t count, capacity;
  P *strips[4], *roles[4];
  bool client, maximized, game_title;
  uint32_t last_click;
  int width, height, pending_w, pending_h, normal_w, normal_h, scale;
  bool configured, fixed, fullscreen, constrained, transparent, cursor;
};
struct Server {
  Display *d;
  P *registry, *wm, *compositor, *seat, *keyboard, *pointer, *decoration,
      *fractional, *viewporter, *shapes, *shape;
  P *logical_manager;
  P *shm, *subcompositor, *arrow;
  int mouse_x, mouse_y, strip;
  Output *outputs;
  Window *head, *focus, *hover;
  struct xkb_context *context;
  struct xkb_keymap *keymap;
  struct xkb_state *keys;
  struct xkb_compose_state *compose;
  uint32_t serial, repeat;
  int delay, rate;
  int64_t next;
};
static int64_t now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (int64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}
static Window *lookup(Server *s, P *surface) {
  for (Window *w = s->head; w; w = w->next)
    if (w->surface == surface)
      return w;
  return NULL;
}
static void outputs(void *ptr, void *list) {
  Server *s = ptr;
  for (Output *o = s->outputs; o; o = o->next) {
    dw_output(list, o->id, o->name, NULL, o->x * o->scale, o->y * o->scale,
              o->current.width, o->current.height, o->current.rate, o->scale,
              false);
    for (size_t i = 0; i < o->count; i++)
      dw_video(list, i + 1, o->modes[i].width, o->modes[i].height,
               o->modes[i].rate);
  }
}
static void geometry(Output *o, P *p IGNORE, int x, int y, int mw IGNORE,
                     int mh IGNORE, int sub IGNORE, const char *make IGNORE,
                     const char *model IGNORE, int tr IGNORE) {
  if (!o->has_position) {
    o->x = x;
    o->y = y;
  }
}
static void mode(Output *o, P *p IGNORE, unsigned flags, int w, int h,
                 int rate) {
  Mode m = {w, h, rate};
  if (flags & 1)
    o->current = m;
  for (size_t i = 0; i < o->count; i++)
    if (o->modes[i].width == w && o->modes[i].height == h &&
        o->modes[i].rate == rate)
      return;
  Mode *buf = realloc(o->modes, (o->count + 1) * sizeof(Mode));
  if (buf) {
    o->modes = buf;
    o->modes[o->count++] = m;
  }
}
static void changed(Server *s) {
  if (s->head)
    dw_event(s->head->rust, DW_OUTPUTS, 0, 0, NULL);
}
static void done(Output *o, P *p IGNORE) { changed(o->s); }
static void preferred(Window *, P *, uint32_t);
static void update_screen(Window *);
static void scale_output(Output *o, P *p IGNORE, int scale) {
  o->scale = scale;
  for (Window *w = o->s->head; w; w = w->next)
    if (w->count && !w->fraction)
      update_screen(w);
}
static void naming(Output *o, P *p IGNORE, const char *name) {
  free(o->name);
  o->name = strdup(name);
}
static void description(void *o IGNORE, P *p IGNORE, const char *name IGNORE) {}
#define FN(f) (void (*)(void)) f
static void (*output_events[])(void) = {FN(geometry), FN(mode),
                                        FN(done),     FN(scale_output),
                                        FN(naming),   FN(description)};

static void logical_position(Output *o, P *p IGNORE, int x, int y) {
  o->has_position = true;
  o->x = x;
  o->y = y;
}
static void logical_size(Output *o IGNORE, P *p IGNORE, int width IGNORE,
                         int height IGNORE) {}
static void (*logical_events[])(void) = {FN(logical_position), FN(logical_size),
                                         FN(done), FN(naming), FN(description)};
static void logical_output(Output *o) {
  if (!o->s->logical_manager || o->logical)
    return;
  o->logical = NEW(o->s->logical_manager, 1, &zxdg_output_v1, o->proxy);
  if (o->logical)
    LISTEN(o->logical, logical_events, o);
}
static void keymap(Server *s, P *p IGNORE, uint32_t format, int fd,
                   uint32_t size) {
  if (format == 1 && size) {
    char *buf = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
    if (buf != MAP_FAILED) {
      struct xkb_keymap *k =
          buf[size - 1] ? NULL
                        : pxkb_keymap_new_from_string(
                              s->context, buf, XKB_KEYMAP_FORMAT_TEXT_V1, 0);
      munmap(buf, size);
      if (k) {
        if (s->keys)
          pxkb_state_unref(s->keys);
        if (s->keymap)
          pxkb_keymap_unref(s->keymap);
        s->keymap = k;
        s->keys = pxkb_state_new(k);
      }
    }
  }
  close(fd);
}
static void enter_keys(Server *s, P *p IGNORE, uint32_t serial IGNORE,
                       P *surface, struct wl_array *keys IGNORE) {
  s->focus = lookup(s, surface);
  if (s->focus)
    dw_event(s->focus->rust, DW_FOCUS, 1, 0, NULL);
}
static void leave_keys(Server *s, P *p IGNORE, uint32_t serial IGNORE,
                       P *surface IGNORE) {
  if (s->focus)
    dw_event(s->focus->rust, DW_FOCUS, 0, 0, NULL);
  s->focus = NULL;
  s->repeat = 0;
  if (s->compose)
    pxkb_compose_state_reset(s->compose);
}
static void emit_key(Server *s, uint32_t key, int flags) {
  if (!s->focus)
    return;
  xkb_keysym_t sym =
      s->keys ? pxkb_state_key_get_one_sym(s->keys, key + 8) : XKB_KEY_NoSymbol;
  keyboard_event(s->focus->rust, s->compose, sym, key, flags);
}
static void key(Server *s, P *p IGNORE, uint32_t serial IGNORE,
                uint32_t time IGNORE, uint32_t key, uint32_t down) {
  emit_key(s, key, down ? 1 : 0);
  if (down && s->rate > 0 && s->keymap &&
      pxkb_keymap_key_repeats(s->keymap, key + 8)) {
    s->repeat = key;
    s->next = now() + s->delay * 1000000LL;
  } else if (!down && key == s->repeat)
    s->repeat = 0;
}
static void mods(Server *s, P *p IGNORE, uint32_t serial IGNORE, uint32_t down,
                 uint32_t latched, uint32_t locked, uint32_t group) {
  if (s->keys)
    pxkb_state_update_mask(s->keys, down, latched, locked, 0, 0, group);
}
static void repeat(Server *s, P *p IGNORE, int rate, int delay) {
  s->rate = rate;
  s->delay = delay;
  if (rate <= 0)
    s->repeat = 0;
}
static void (*keyboard_events[])(void) = {
    FN(keymap), FN(enter_keys), FN(leave_keys), FN(key), FN(mods), FN(repeat)};

#include "wayland_frame.h"
static void cursor(Server *s) {
  if (!s->hover || !s->pointer)
    return;
  if (!s->hover->cursor && !s->strip)
    SEND(s->pointer, 0, s->serial, NULL, 0, 0);
  else if (s->shape)
    SEND(s->shape, 1, s->serial, 1u);
  else
    arrow(s);
}
static void enter_mouse(Server *s, P *p IGNORE, uint32_t serial, P *surface,
                        int x IGNORE, int y IGNORE) {
  s->serial = serial;
  s->mouse_x = x / 256;
  s->mouse_y = y / 256;
  s->strip = 0;
  s->hover = lookup(s, surface);
  if (!s->hover)
    for (Window *w = s->head; w; w = w->next)
      for (int i = 0; i < 4; i++)
        if (surface && w->strips[i] == surface) {
          s->hover = w;
          s->strip = i + 1;
        }
  cursor(s);
}
static void leave_mouse(Server *s, P *p IGNORE, uint32_t serial IGNORE,
                        P *surface IGNORE) {
  s->hover = NULL;
}
static void motion(Server *s, P *p IGNORE, uint32_t time IGNORE, int x, int y) {
  s->mouse_x = x / 256;
  s->mouse_y = y / 256;
}
static void button(Server *s, P *p IGNORE, uint32_t serial, uint32_t t,
                   uint32_t b, uint32_t state) {
  if (state)
    click(s, serial, t, b);
}
static void axis(void *a IGNORE, P *p IGNORE, uint32_t t IGNORE,
                 uint32_t axis IGNORE, int value IGNORE) {}
static void (*pointer_events[])(void) = {FN(enter_mouse), FN(leave_mouse),
                                         FN(motion), FN(button), FN(axis)};
static void capabilities(Server *s, P *p, uint32_t caps) {
  if ((caps & 2) && !s->keyboard) {
    s->keyboard = NEW(p, 1, i_keyboard);
    LISTEN(s->keyboard, keyboard_events, s);
  }
  if (!(caps & 2) && s->keyboard) {
    leave_keys(s, NULL, 0, NULL);
    pwl_proxy_destroy(s->keyboard);
    s->keyboard = NULL;
  }
  if ((caps & 1) && !s->pointer) {
    s->pointer = NEW(p, 0, i_pointer);
    LISTEN(s->pointer, pointer_events, s);
    if (s->shapes)
      s->shape = NEW(s->shapes, 1, &wp_cursor_shape_device_v1, s->pointer);
  }
  if (!(caps & 1) && s->pointer) {
    DROP(s->shape);
    s->shape = NULL;
    pwl_proxy_destroy(s->pointer);
    s->pointer = NULL;
    s->hover = NULL;
  }
}
static void (*seat_events[])(void) = {FN(capabilities), FN(description)};

static void global(Server *s, P *reg, uint32_t id, const char *name,
                   uint32_t v) {
#define BIND(i, ver)                                                           \
  pwl_proxy_marshal_flags(reg, 0, i, v < (ver) ? v : (ver), 0, id, name,       \
                          v < (ver) ? v : (ver), NULL)
  if (!strcmp(name, "wl_compositor"))
    s->compositor = BIND(i_compositor, 4u);
  else if (!strcmp(name, "wl_shm"))
    s->shm = BIND(i_shm, 1u);
  else if (!strcmp(name, "wl_subcompositor"))
    s->subcompositor = BIND(i_subcompositor, 1u);
  else if (!strcmp(name, "xdg_wm_base")) {
    s->wm = BIND(&xdg_wm_base, 5u);
    LISTEN(s->wm, wm_events, s);
  } else if (!strcmp(name, "wl_seat") && !s->seat) {
    s->seat = BIND(i_seat, 4u);
    LISTEN(s->seat, seat_events, s);
  } else if (!strcmp(name, "wl_output")) {
    Output *o = calloc(1, sizeof *o);
    if (!o)
      return;
    o->s = s;
    o->id = id;
    o->scale = 1;
    o->proxy = BIND(i_output, 4u);
    Output **link = &s->outputs;
    while (*link)
      link = &(*link)->next;
    *link = o;
    LISTEN(o->proxy, output_events, o);
    logical_output(o);
  } else if (!strcmp(name, "zxdg_output_manager_v1")) {
    s->logical_manager = BIND(&zxdg_output_manager_v1, 3u);
    for (Output *o = s->outputs; o; o = o->next)
      logical_output(o);
  } else if (!strcmp(name, "zxdg_decoration_manager_v1"))
    s->decoration = BIND(&zxdg_decoration_manager_v1, 1u);
  else if (!strcmp(name, "wp_fractional_scale_manager_v1"))
    s->fractional = BIND(&wp_fractional_scale_manager_v1, 1u);
  else if (!strcmp(name, "wp_viewporter"))
    s->viewporter = BIND(&wp_viewporter, 1u);
  else if (!strcmp(name, "wp_cursor_shape_manager_v1"))
    s->shapes = BIND(&wp_cursor_shape_manager_v1, 1u);
}
static void free_output(Output *o) {
  DROP(o->logical);
  pwl_proxy_destroy(o->proxy);
  free(o->name);
  free(o->modes);
  free(o);
}
static void surface_leave(Window *, P *, P *);
static void remove_global(Server *s, P *reg IGNORE, uint32_t id) {
  Output **link = &s->outputs;
  while (*link) {
    Output *o = *link;
    if (o->id == id) {
      for (Window *w = s->head; w; w = w->next)
        surface_leave(w, NULL, o->proxy);
      *link = o->next;
      free_output(o);
      changed(s);
      return;
    }
    link = &o->next;
  }
}
static void (*registry_events[])(void) = {FN(global), FN(remove_global)};

static void close_server(void *ptr) {
  Server *s = ptr;
  while (s->outputs) {
    Output *o = s->outputs;
    s->outputs = o->next;
    free_output(o);
  }
  DROP(s->logical_manager);
  P *objects[] = {s->arrow,      s->shm,        s->subcompositor, s->shape,
                  s->keyboard,   s->pointer,    s->seat,          s->shapes,
                  s->fractional, s->viewporter, s->decoration,    s->wm,
                  s->compositor, s->registry};
  for (size_t i = 0; i < sizeof objects / sizeof *objects; i++)
    if (objects[i])
      pwl_proxy_destroy(objects[i]);
  if (s->compose)
    pxkb_compose_state_unref(s->compose);
  if (s->keys)
    pxkb_state_unref(s->keys);
  if (s->keymap)
    pxkb_keymap_unref(s->keymap);
  if (s->context)
    pxkb_context_unref(s->context);
  if (s->d)
    pwl_display_disconnect(s->d);
  free(s);
}

static void *open_server(void) {
  if (!load())
    return NULL;
  Server *s = calloc(1, sizeof *s);
  if (!s)
    return NULL;
  s->d = pwl_display_connect(NULL);
  s->context = pxkb_context_new(0);
  if (!s->d || !s->context)
    goto fail;
  s->compose = new_compose(s->context);
  s->registry = pwl_proxy_marshal_flags((P *)s->d, 1, i_registry, 1, 0, NULL);
  if (!s->registry)
    goto fail;
  LISTEN(s->registry, registry_events, s);
  if (pwl_display_roundtrip(s->d) < 0 || !s->wm || !s->compositor ||
      pwl_display_roundtrip(s->d) < 0)
    goto fail;
  return s;
fail:
  close_server(s);
  return NULL;
}

static void opaque(Window *w) {
  P *r = NULL;
  if (!w->transparent) {
    r = NEW(w->s->compositor, 1, i_region);
    if (r)
      SEND(r, 1, 0, 0, w->width, w->height);
  }
  SEND(w->surface, 4, r);
  DROP(r);
}
static void resize(Window *w, int width, int height) {
  w->width = width > 0 ? width : 1;
  w->height = height > 0 ? height : 1;
  if (!w->constrained) {
    w->normal_w = w->width;
    w->normal_h = w->height;
  }
  if (w->view)
    SEND(w->view, 2, w->width, w->height);
  else if (pwl_proxy_get_version(w->surface) >= 3)
    SEND(w->surface, 8, w->scale / 120);
  int bar = frame(w);
  SEND(w->xdg, 3, 0, -bar, w->width, w->height + bar);
  if (w->fixed && !w->constrained) {
    SEND(w->top, 7, w->width, w->height + bar);
    SEND(w->top, 8, w->width, w->height + bar);
  }
  opaque(w);
  dw_event(w->rust, DW_SIZE, ((int64_t)w->width * w->scale + 60) / 120,
           ((int64_t)w->height * w->scale + 60) / 120, NULL);
  dw_event(w->rust, DW_REDRAW, 0, 0, NULL);
}
static void preferred(Window *w, P *p IGNORE, uint32_t scale) {
  if (!scale || scale == (uint32_t)w->scale)
    return;
  w->scale = scale;
  dw_event(w->rust, DW_SCALE, scale, 0, NULL);
  if (w->configured)
    resize(w, w->width, w->height);
}
static void update_screen(Window *w) {
  Output *current = w->count ? w->entered[0] : NULL;
  dw_event(w->rust, DW_SCREEN, current ? current->id : 0, 0, NULL);
  if (!w->fraction && current) {
    int scale = 1;
    for (size_t i = 0; i < w->count; i++)
      if (w->entered[i]->scale > scale)
        scale = w->entered[i]->scale;
    preferred(w, NULL, 120 * scale);
  }
}
static void surface_enter(Window *w, P *p IGNORE, P *output) {
  for (Output *o = w->s->outputs; o; o = o->next)
    if (o->proxy == output) {
      for (size_t i = 0; i < w->count; i++)
        if (w->entered[i] == o)
          return;
      if (w->count == w->capacity) {
        size_t cap = w->capacity ? 2 * w->capacity : 2;
        Output **next = realloc(w->entered, cap * sizeof(*next));
        if (!next)
          return;
        w->entered = next;
        w->capacity = cap;
      }
      w->entered[w->count++] = o;
      update_screen(w);
      return;
    }
}
static void surface_leave(Window *w, P *p IGNORE, P *output) {
  for (size_t i = 0; i < w->count; i++)
    if (w->entered[i]->proxy == output) {
      memmove(w->entered + i, w->entered + i + 1,
              (--w->count - i) * sizeof(*w->entered));
      update_screen(w);
      return;
    }
}
static void configure(Window *w, P *surface, uint32_t serial) {
  SEND(surface, 4, serial);
  int width = w->pending_w > 0 ? w->pending_w
              : w->constrained ? w->width
                               : w->normal_w;
  int height = w->pending_h > 0 ? w->pending_h
               : w->constrained ? w->height
                                : w->normal_h;
  if (w->pending_h > 0 && client_frame(w))
    height = height > HEADER ? height - HEADER : 1;
  w->pending_w = w->pending_h = 0;
  if (!w->configured || width != w->width || height != w->height ||
      client_frame(w) != (w->strips[0] != NULL))
    resize(w, width, height);
  w->configured = true;
}
static void top_configure(Window *w, P *p IGNORE, int width, int height,
                          struct wl_array *states) {
  bool full = false, fixed = false;
  w->maximized = false;
  for (size_t i = 0; i < states->size / 4; i++) {
    uint32_t state = ((uint32_t *)states->data)[i];
    if (state == 1)
      w->maximized = true;
    if (state == 2)
      full = true;
    if (state == 1 || state == 2 || (state >= 5 && state <= 8))
      fixed = true;
  }
  w->fullscreen = full;
  w->constrained = fixed;
  dw_event(w->rust, DW_FULLSCREEN, full, 0, NULL);
  w->pending_w = width;
  w->pending_h = height;
}
static void top_close(Window *w, P *p IGNORE) {
  dw_event(w->rust, DW_CLOSE, 0, 0, NULL);
}
static void bounds(Window *w IGNORE, P *p IGNORE, int x IGNORE, int y IGNORE) {}
static void wm_caps(Window *w IGNORE, P *p IGNORE, struct wl_array *a IGNORE) {}
static void decoration(Window *w, P *p IGNORE, uint32_t mode) {
  w->client = mode == 1;
}
static void (*surface_events[])(void) = {FN(surface_enter), FN(surface_leave)};
static void (*xdg_events[])(void) = {FN(configure)};
static void (*top_events[])(void) = {FN(top_configure), FN(top_close),
                                     FN(bounds), FN(wm_caps)};
static void (*fraction_events[])(void) = {FN(preferred)};
static void (*deco_events[])(void) = {FN(decoration)};
static bool command(void *ptr, int cmd, int64_t a, int64_t b,
                    int64_t c IGNORE) {
  Window *w = ptr;
  Server *s = w->s;
  switch (cmd) {
  case DW_RESIZE:
    if (!w->constrained)
      resize(w, (a * 120 + w->scale / 2) / w->scale,
             (b * 120 + w->scale / 2) / w->scale);
    return true;
  case DW_MINIMIZE:
    if (a)
      SEND(w->top, 13);
    break;
  case DW_MODE:
    if (!a)
      SEND(w->top, 12);
    if (a == 1) {
      Output *o = s->outputs;
      while (o && o->id != b)
        o = o->next;
      SEND(w->top, 11, o ? o->proxy : NULL);
    }
    break;
  case DW_TRANSPARENT:
    w->transparent = a;
    opaque(w);
    break;
  case DW_CURSOR:
    w->cursor = a;
    if (s->hover == w)
      cursor(s);
    break;
  default:
    break;
  }
  return false;
}
static void destroy(void *ptr) {
  Window *w = ptr;
  Server *s = w->s;
  Window **link = &s->head;
  while (*link != w)
    link = &(*link)->next;
  *link = w->next;
  if (s->focus == w) {
    s->focus = NULL;
    s->repeat = 0;
  }
  if (s->hover == w)
    s->hover = NULL;
  clear_frame(w);
  DROP(w->deco);
  DROP(w->fraction);
  DROP(w->view);
  DROP(w->top);
  DROP(w->xdg);
  DROP(w->surface);
  pwl_display_flush(s->d);
  free(w->entered);
  free(w);
}
static bool create(void *ptr, void *rust, const DWOptions *o, DWHandles *out) {
  Server *s = ptr;
  Window *w = calloc(1, sizeof *w);
  if (!w)
    return false;
  w->s = s;
  w->rust = rust;
  w->next = s->head;
  s->head = w;
  w->fixed = !o->resizable;
  w->transparent = o->transparent;
  w->client = !s->decoration;
  w->game_title = !strcmp(o->title, "DeadSync");
  w->cursor = true;
  w->width = w->normal_w = o->width;
  w->height = w->normal_h = o->height;
  w->scale = 120;
  w->surface = NEW(s->compositor, 0, i_surface);
  if (!w->surface)
    goto fail;
  LISTEN(w->surface, surface_events, w);
  if (s->fractional && s->viewporter) {
    w->fraction = NEW(s->fractional, 1, &wp_fractional_scale_v1, w->surface);
    w->view = NEW(s->viewporter, 1, &wp_viewport, w->surface);
    if (!w->view || !w->fraction)
      goto fail;
    LISTEN(w->fraction, fraction_events, w);
  }
  w->xdg = NEW(s->wm, 2, &xdg_surface, w->surface);
  if (!w->xdg)
    goto fail;
  LISTEN(w->xdg, xdg_events, w);
  w->top = NEW(w->xdg, 1, &xdg_toplevel);
  if (!w->top)
    goto fail;
  LISTEN(w->top, top_events, w);
  SEND(w->top, 2, o->title);
  SEND(w->top, 3, "deadsync");
  if (s->decoration) {
    w->deco = NEW(s->decoration, 1, &zxdg_toplevel_decoration_v1, w->top);
    if (w->deco) {
      LISTEN(w->deco, deco_events, w);
      SEND(w->deco, 1, 2u);
    }
  }
  if (o->fullscreen)
    command(w, DW_MODE, o->fullscreen, o->monitor, o->mode);
  SEND(w->surface, 6);
  while (!w->configured)
    if (pwl_display_roundtrip(s->d) < 0)
      goto fail;
  *out = (DWHandles){w, s->d, (uintptr_t)w->surface, 0, 0};
  return true;
fail:
  destroy(w);
  return false;
}
static int pump(void *ptr, int wake, int64_t ns) {
  Server *s = ptr;
  while (pwl_display_prepare_read(s->d) != 0) {
    if (pwl_display_dispatch_pending(s->d) < 0)
      return -1;
    ns = 0;
  }
  struct pollfd fds[] = {{pwl_display_get_fd(s->d), POLLIN, 0},
                         {wake, POLLIN, 0}};
  if (pwl_display_flush(s->d) < 0) {
    if (errno != EAGAIN) {
      pwl_display_cancel_read(s->d);
      return -1;
    }
    fds[0].events |= POLLOUT;
  }
  if (s->repeat) {
    int64_t delay = s->next - now();
    if (ns < 0 || ns > delay)
      ns = delay > 0 ? delay : 0;
  }
  struct timespec ts = {ns / 1000000000, ns % 1000000000};
  int ready = ppoll(fds, 2, ns < 0 ? NULL : &ts, NULL);
  if (ready < 0) {
    int e = errno;
    pwl_display_cancel_read(s->d);
    return e == EINTR ? 0 : -1;
  }
  if (fds[0].revents & (POLLIN | POLLERR | POLLHUP)) {
    if (pwl_display_read_events(s->d) < 0)
      return -1;
  } else
    pwl_display_cancel_read(s->d);
  if (pwl_display_dispatch_pending(s->d) < 0)
    return -1;
  if (s->repeat && now() >= s->next) {
    emit_key(s, s->repeat, 3);
    s->next = now() + 1000000000 / s->rate;
  }
  return (fds[1].revents & POLLIN) != 0;
}
const DWApi dw_wayland = {open_server, close_server, outputs, create,
                          destroy,     command,      pump};
