// Private Wayland event queue for compositor releases. Do not dispatch
// application input or change the event queue of the borrowed wl_surface.
#include <dlfcn.h>
#include <errno.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <wayland-client-core.h>

typedef struct wl_proxy Proxy;
typedef struct wl_display Display;
typedef struct wl_interface Interface;

#define WAYLAND(F)                                                             \
  F(wl_display_create_queue)                                                   \
  F(wl_event_queue_destroy)                                                    \
  F(wl_proxy_create_wrapper)                                                   \
  F(wl_proxy_wrapper_destroy)                                                  \
  F(wl_proxy_set_queue)                                                        \
  F(wl_display_roundtrip_queue)                                                \
  F(wl_display_dispatch_queue_pending)                                         \
  F(wl_display_dispatch_queue)                                                 \
  F(wl_display_flush)                                                          \
  F(wl_proxy_get_version)                                                      \
  F(wl_proxy_destroy)                                                          \
  F(wl_proxy_add_listener)                                                     \
  F(wl_proxy_marshal_flags)
#define DECLARE(n) static __typeof__(&n) p##n;
WAYLAND(DECLARE)
static const Interface *registry_interface, *shm_interface, *pool_interface,
    *buffer_interface;
static pthread_once_t once = PTHREAD_ONCE_INIT;
static bool loaded;
static void load(void) {
  void *lib = dlopen("libwayland-client.so.0", RTLD_NOW | RTLD_LOCAL);
  if (!lib)
    return;
#define LOAD(n)                                                                \
  if (!(p##n = dlsym(lib, #n)))                                                \
    return;
  WAYLAND(LOAD)
  registry_interface = dlsym(lib, "wl_registry_interface");
  shm_interface = dlsym(lib, "wl_shm_interface");
  pool_interface = dlsym(lib, "wl_shm_pool_interface");
  buffer_interface = dlsym(lib, "wl_buffer_interface");
  loaded =
      registry_interface && shm_interface && pool_interface && buffer_interface;
}

typedef struct {
  Proxy *pool, *buffer;
  int capacity;
  bool busy;
} Slot;
typedef struct {
  Display *display;
  Proxy *surface, *shm;
  struct wl_event_queue *queue;
  uint32_t version;
  Slot slots[2];
} Surface;

static void global(void *data, Proxy *registry, uint32_t id, const char *name,
                   uint32_t version) {
  Surface *s = data;
  if (!s->shm && version && !strcmp(name, "wl_shm"))
    s->shm = pwl_proxy_marshal_flags(registry, 0, shm_interface, 1, 0, id, name,
                                     1u, NULL);
}
static void removed(void *data, Proxy *registry, uint32_t id) {
  (void)data;
  (void)registry;
  (void)id;
}
static void release(void *data, Proxy *buffer) {
  (void)buffer;
  // Only the owning render thread dispatches the private queue.
  ((Slot *)data)->busy = false;
}
static void (*registry_events[])(void) = {(void (*)(void))global,
                                          (void (*)(void))removed};
static void (*buffer_events[])(void) = {(void (*)(void))release};

// wl_buffer.destroy and wl_shm_pool.destroy are requests 0 and 1 respectively.
static void destroy(Proxy *p, uint32_t opcode) {
  if (p)
    pwl_proxy_marshal_flags(p, opcode, NULL, 1, WL_MARSHAL_FLAG_DESTROY);
}
void fb_wl_clear(Surface *s) {
  for (int i = 0; i < 2; ++i) {
    destroy(s->slots[i].buffer, 0);
    destroy(s->slots[i].pool, 1);
    s->slots[i] = (Slot){0};
  }
}
void fb_wl_destroy(Surface *s) {
  fb_wl_clear(s);
  if (s->shm)
    pwl_proxy_destroy(s->shm);
  if (s->queue)
    pwl_event_queue_destroy(s->queue);
  free(s);
}

Surface *fb_wl_new(Display *display, Proxy *surface) {
  pthread_once(&once, load);
  if (!loaded) {
    errno = ENOSYS;
    return NULL;
  }
  Surface *s = calloc(1, sizeof *s);
  if (!s)
    return NULL;
  s->display = display;
  s->surface = surface;
  s->version = pwl_proxy_get_version(surface);
  s->queue = pwl_display_create_queue(display);
  if (!s->queue)
    goto fail;
  // Children inherit the wrapper's queue at construction. Assigning the
  // registry after construction would race the event loop on another thread.
  Proxy *wrapper = pwl_proxy_create_wrapper(display);
  if (!wrapper)
    goto fail;
  pwl_proxy_set_queue(wrapper, s->queue);
  Proxy *registry =
      pwl_proxy_marshal_flags(wrapper, 1, registry_interface, 1, 0, NULL);
  pwl_proxy_wrapper_destroy(wrapper);
  if (!registry)
    goto fail;
  bool ok = pwl_proxy_add_listener(registry, registry_events, s) == 0 &&
            pwl_display_roundtrip_queue(display, s->queue) >= 0;
  pwl_proxy_destroy(registry);
  if (ok && s->shm)
    return s;
fail:
  fb_wl_destroy(s);
  errno = EIO;
  return NULL;
}
bool fb_wl_wait(Surface *s, unsigned index) {
  while (s->slots[index].busy)
    if (pwl_display_dispatch_queue(s->display, s->queue) < 0)
      return false;
  return true;
}
bool fb_wl_resize(Surface *s, unsigned index, int fd, int capacity, int width,
                  int height, int stride) {
  Slot *slot = &s->slots[index];
  if (slot->busy)
    return false;
  if (!slot->pool) {
    slot->pool = pwl_proxy_marshal_flags(s->shm, 0, pool_interface, 1, 0, NULL,
                                         fd, capacity);
    if (!slot->pool)
      return false;
    slot->capacity = capacity;
  } else if (capacity > slot->capacity) {
    pwl_proxy_marshal_flags(slot->pool, 2, NULL, 1, 0, capacity);
    slot->capacity = capacity;
  }
  // wl_shm_pool.create_buffer, offset zero, WL_SHM_FORMAT_XRGB8888.
  Proxy *next = pwl_proxy_marshal_flags(slot->pool, 0, buffer_interface, 1, 0,
                                        NULL, 0, width, height, stride, 1u);
  if (!next)
    return false;
  if (pwl_proxy_add_listener(next, buffer_events, slot) != 0) {
    destroy(next, 0);
    return false;
  }
  destroy(slot->buffer, 0);
  slot->buffer = next;
  return true;
}

void fb_wl_present(Surface *s, unsigned index, int width, int height) {
  pwl_display_dispatch_queue_pending(s->display, s->queue);
  Slot *slot = &s->slots[index];
  slot->busy = true;
  Proxy *surface = s->surface;
  uint32_t version = s->version;
  pwl_proxy_marshal_flags(surface, 1, NULL, version, 0, slot->buffer, 0, 0);
  if (version >= 4)
    pwl_proxy_marshal_flags(surface, 9, NULL, version, 0, 0, 0, width, height);
  else
    pwl_proxy_marshal_flags(surface, 2, NULL, version, 0, 0, 0, INT32_MAX,
                            INT32_MAX);
  pwl_proxy_marshal_flags(surface, 6, NULL, version, 0);
  // Nonblocking. A full socket is retried by the next event-loop pass.
  pwl_display_flush(s->display);
}
