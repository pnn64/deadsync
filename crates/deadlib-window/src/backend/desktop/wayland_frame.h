// Client decorations for compositors without server-side frames. Each strip
// has its own subsurface, so no frame pixels touch the renderer's swapchain.
// After commit the compositor owns the storage until its final release.
enum { HEADER = 35, EDGE = 5, BUTTON = 32 };
static P *buffer(Server *s, int width, int height, uint32_t **pixels) {
  if (!s->shm || width < 1 || height < 1 || width > 65535 || height > 65535 ||
      width > INT32_MAX / height / 4)
    return NULL;
  int bytes = 4 * width * height;
  int fd = memfd_create("deadlib-window", MFD_CLOEXEC);
  if (fd < 0)
    return NULL;
  if (ftruncate(fd, bytes)) {
    close(fd);
    return NULL;
  }
  void *map = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
  if (map == MAP_FAILED) {
    close(fd);
    return NULL;
  }
  P *pool = NEW(s->shm, 0, i_shm_pool, fd, bytes);
  close(fd);
  P *buf = NULL;
  if (pool) {
    buf = NEW(pool, 0, i_buffer, 0, width, height, width * 4, 0u);
    pwl_proxy_marshal_flags(pool, 1, NULL, pwl_proxy_get_version(pool),
                            WL_MARSHAL_FLAG_DESTROY);
  }
  if (!buf) {
    munmap(map, bytes);
    return NULL;
  }
  *pixels = map;
  return buf;
}
static void attach(P *surface, P *buf, int width, int height,
                   uint32_t *pixels) {
  munmap(pixels, 4 * width * height);
  SEND(surface, 1, buf, 0, 0);
  SEND(surface, 2, 0, 0, width, height);
  SEND(surface, 6);
  DROP(buf);
}
static void arrow(Server *s) {
  if (!s->arrow) {
    uint32_t *pixels;
    P *buf = buffer(s, 24, 24, &pixels);
    if (!buf)
      return;
    s->arrow = NEW(s->compositor, 0, i_surface);
    for (int y = 0; y < 20; y++)
      for (int x = 0; x < 16; x++) {
        bool head = x <= y && (x <= 5 || y <= 13);
        bool tail = y >= 11 && x >= y / 2 - 2 && x <= y / 2 + 1;
        if (head || tail) {
          bool edge = x == 0 || x == y || (x > 5 && y == 13 && !tail) ||
                      (y > 13 && (x == y / 2 - 2 || x == y / 2 + 1 || y == 19));
          pixels[24 * y + x] = edge ? 0xff111111 : 0xffffffff;
        }
      }
    attach(s->arrow, buf, 24, 24, pixels);
  }
  SEND(s->pointer, 0, s->serial, s->arrow, 0, 0);
}
static void header(Window *w, uint32_t *pixels, int width) {
  const uint32_t ink = 0xffeeeeee;
  // The title is supplied to the shell via set_title. Keep header controls
  // large enough to hit even when the game is running at a small size.
  for (int y = 0; y < HEADER; y++)
    for (int x = 0; x < width; x++) {
      int n = (width - 1 - x) / BUTTON;
      if (n > 2 || (w->fixed && n == 1))
        continue;
      int dx = abs((width - 1 - x) % BUTTON - BUTTON / 2),
          dy = abs(y - HEADER / 2);
      if (dx * dx + dy * dy <= 121)
        pixels[y * width + x] = 0xff484848;
      if (dx <= 5 && dy <= 5 &&
          ((n == 0 && dx == dy) || (n == 1 && (dx == 5 || dy == 5)) ||
           (n == 2 && y == HEADER / 2 + 4)))
        pixels[y * width + x] = ink;
    }
  // A compact bitmap title for the desktop shell.
  static const uint8_t letters[][7] = {
      {30, 17, 17, 17, 17, 17, 30}, {31, 16, 16, 30, 16, 16, 31},
      {14, 17, 17, 31, 17, 17, 17}, {30, 17, 17, 17, 17, 17, 30},
      {15, 16, 16, 14, 1, 1, 30},   {17, 17, 10, 4, 4, 4, 4},
      {17, 25, 25, 21, 19, 19, 17}, {15, 16, 16, 16, 16, 16, 15}};
  if (w->game_title && width >= 252) {
    for (int y = 0; y < 14; y++)
      for (int x = 0; x < 96; x++) {
        if (letters[x / 12][y / 2] & (32 >> (x % 12 / 2)))
          pixels[(y + 10) * width + (width - 96) / 2 + x] = ink;
      }
  }
}
static void clear_frame(Window *w) {
  for (int i = 0; i < 4; i++) {
    DROP(w->roles[i]);
    DROP(w->strips[i]);
    w->roles[i] = NULL;
    w->strips[i] = NULL;
  }
  if (w->s->hover == w && w->s->strip)
    w->s->hover = NULL;
}
static bool client_frame(Window *w) {
  return w->client && !w->fullscreen && w->s->shm && w->s->subcompositor;
}
static int frame(Window *w) {
  if (!client_frame(w)) {
    clear_frame(w);
    return 0;
  }
  Server *s = w->s;
  const int width = w->width, height = w->height;
  int strips[][4] = {{0, -HEADER, width, HEADER},
                     {-EDGE, -HEADER, EDGE, height + HEADER + EDGE},
                     {width, -HEADER, EDGE, height + HEADER + EDGE},
                     {0, height, width, EDGE}};
  for (int i = 0; i < 4; i++) {
    int *rect = strips[i];
    int dx = rect[2], dy = rect[3];
    uint32_t *pixels;
    P *buf = buffer(s, dx, dy, &pixels);
    if (!buf) {
      clear_frame(w);
      return 0;
    }
    if (!w->strips[i]) {
      w->strips[i] = NEW(s->compositor, 0, i_surface);
      w->roles[i] =
          NEW(s->subcompositor, 1, i_subsurface, w->strips[i], w->surface);
    }
    SEND(w->roles[i], 1, rect[0], rect[1]);
    // A transparent input margin outside the window geometry.
    if (!i) {
      for (int j = 0; j < dx * dy; j++)
        pixels[j] = 0xff303030;
      header(w, pixels, dx);
    }
    attach(w->strips[i], buf, dx, dy, pixels);
  }
  return HEADER;
}
static void click(Server *s, uint32_t serial, uint32_t time, uint32_t button) {
  Window *w = s->hover;
  if (!w || !s->strip)
    return;
  int x = s->mouse_x, y = s->mouse_y;
  if (button == 0x111) {
    SEND(w->top, 4, s->seat, serial, x, y - HEADER);
    return;
  }
  if (button != 0x110)
    return;
  int edge = 0;
  switch (s->strip) {
  case 1:
    if (y < EDGE)
      edge = 1;
    break;
  case 2:
    edge = 4 | (y < EDGE ? 1 : y >= w->height + HEADER ? 2 : 0);
    break;
  case 3:
    edge = 8 | (y < EDGE ? 1 : y >= w->height + HEADER ? 2 : 0);
    break;
  case 4:
    edge = 2;
    break;
  }
  if (edge) {
    if (!w->fixed)
      SEND(w->top, 6, s->seat, serial, (uint32_t)edge);
    return;
  }
  if (x >= w->width - BUTTON) {
    dw_event(w->rust, DW_CLOSE, 0, 0, NULL);
    return;
  }
  if (x >= w->width - 2 * BUTTON ||
      (!w->fixed && w->last_click && time - w->last_click <= 400)) {
    if (!w->fixed)
      SEND(w->top, w->maximized ? 10 : 9);
    w->last_click = 0;
    return;
  }
  if (x >= w->width - 3 * BUTTON) {
    SEND(w->top, 13);
    return;
  }
  w->last_click = time;
  SEND(w->top, 5, s->seat, serial);
}
