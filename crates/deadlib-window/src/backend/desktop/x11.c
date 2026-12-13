// Xlib provides the display and visual that GLX/EGL and Vulkan borrow.
// The event queue has one consumer. Render threads may share this display.
#define _GNU_SOURCE
#include "key_text.h"
#include "native.h"
#include <X11/XKBlib.h>
#include <X11/Xatom.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/extensions/Xrandr.h>
#include <dlfcn.h>
#include <errno.h>
#include <math.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <xcb/xcb.h>

// Resolve the selected desktop API once. A Wayland-only install
// does not need Xlib and a plain X11 server need not expose RandR.
#define XLIB(F)                                                                \
  F(XChangeProperty)                                                           \
  F(XCloseDisplay)                                                             \
  F(XCreateBitmapFromData)                                                     \
  F(XCreateColormap)                                                           \
  F(XCreatePixmapCursor)                                                       \
  F(XCreateWindow)                                                             \
  F(XDefineCursor)                                                             \
  F(XDestroyWindow)                                                            \
  F(XFlush)                                                                    \
  F(XFree)                                                                     \
  F(XFreeColormap)                                                             \
  F(XFreeCursor)                                                               \
  F(XFreePixmap)                                                               \
  F(XGetWindowAttributes)                                                      \
  F(XGetWindowProperty)                                                        \
  F(XIconifyWindow)                                                            \
  F(XInitThreads)                                                              \
  F(XInternAtoms)                                                              \
  F(XMapRaised)                                                                \
  F(XMapWindow)                                                                \
  F(XMatchVisualInfo)                                                          \
  F(XMoveResizeWindow)                                                         \
  F(XMoveWindow)                                                               \
  F(XNextEvent)                                                                \
  F(XOpenDisplay)                                                              \
  F(XPeekEvent)                                                                \
  F(XPending)                                                                  \
  F(XRefreshKeyboardMapping)                                                   \
  F(XResizeWindow)                                                             \
  F(XResourceManagerString)                                                    \
  F(XSendEvent)                                                                \
  F(XSetClassHint)                                                             \
  F(XSetInputFocus)                                                            \
  F(XSetWMNormalHints)                                                         \
  F(XSetWMProtocols)                                                           \
  F(XStoreName)                                                                \
  F(XSync)                                                                     \
  F(XTranslateCoordinates)                                                     \
  F(XUndefineCursor)                                                           \
  F(XUnmapWindow)                                                              \
  F(XVisualIDFromVisual)                                                       \
  F(XkbSetDetectableAutoRepeat)                                                \
  F(XkbLookupKeySym)
#define RANDR(F)                                                               \
  F(XRRFreeCrtcInfo)                                                           \
  F(XRRFreeOutputInfo)                                                         \
  F(XRRFreeScreenResources)                                                    \
  F(XRRGetCrtcInfo)                                                            \
  F(XRRGetOutputInfo)                                                          \
  F(XRRGetOutputPrimary)                                                       \
  F(XRRGetScreenResourcesCurrent)                                              \
  F(XRRQueryExtension)                                                         \
  F(XRRSelectInput)                                                            \
  F(XRRSetCrtcConfig)
// Xlib owns the event queue. Use the same connection for the three
// synchronous queries so they do not pay for Xlib reply translation.
static xcb_connection_t *(*get_connection)(Display *);
#define XCB(F)                                                                 \
  F(xcb_get_geometry)                                                          \
  F(xcb_get_geometry_reply) F(xcb_translate_coordinates)                       \
      F(xcb_translate_coordinates_reply) F(xcb_get_property)                   \
          F(xcb_get_property_reply) F(xcb_get_property_value)
#define DECLARE(name) static __typeof__(&name) p##name;
XLIB(DECLARE)
XCB(DECLARE)
RANDR(DECLARE)
static bool have_randr;
static bool load_api(void) {
  void *x = dlopen("libX11.so.6", RTLD_NOW | RTLD_LOCAL);
  if (!x)
    return false;
#define LOAD(name)                                                             \
  if (!(p##name = dlsym(x, #name)))                                            \
    return false;
  XLIB(LOAD)
  void *bridge = dlopen("libX11-xcb.so.1", RTLD_NOW | RTLD_LOCAL);
  if (!bridge || !(get_connection = dlsym(bridge, "XGetXCBConnection")))
    return false;
  x = dlopen("libxcb.so.1", RTLD_NOW | RTLD_LOCAL);
  if (!x)
    return false;
  XCB(LOAD)
  void *r = dlopen("libXrandr.so.2", RTLD_NOW | RTLD_LOCAL);
  if (r) {
    have_randr = true;
#define OPTIONAL(name)                                                         \
  if (!(p##name = dlsym(r, #name)))                                            \
    have_randr = false;
    RANDR(OPTIONAL)
  }
  return true;
}

enum {
  PROTOCOLS,
  DELETE,
  PING,
  NET_STATE,
  FULL,
  HIDDEN,
  NET_NAME,
  UTF8,
  ICON,
  PID,
  TYPE,
  NORMAL,
  FRAME,
  BYPASS,
  COUNT
};
static char *names[] = {"WM_PROTOCOLS",
                        "WM_DELETE_WINDOW",
                        "_NET_WM_PING",
                        "_NET_WM_STATE",
                        "_NET_WM_STATE_FULLSCREEN",
                        "_NET_WM_STATE_HIDDEN",
                        "_NET_WM_NAME",
                        "UTF8_STRING",
                        "_NET_WM_ICON",
                        "_NET_WM_PID",
                        "_NET_WM_WINDOW_TYPE",
                        "_NET_WM_WINDOW_TYPE_NORMAL",
                        "_NET_FRAME_EXTENTS",
                        "_NET_WM_BYPASS_COMPOSITOR"};
typedef struct XWin XWin;
typedef struct {
  RRCrtc id;
  int x, y, w, h;
  double scale;
} ScreenInfo;
typedef struct {
  Display *d;
  xcb_connection_t *connection;
  Window root;
  int screen, randr_event;
  Atom atom[COUNT];
  struct xkb_compose_state *compose;
  Cursor blank;
  XWin *head;
  ScreenInfo *outputs;
  int count;
  bool detectable;
} Server;
struct XWin {
  XWin *next;
  Server *s;
  void *rust;
  Window id;
  _Atomic int left, top;
  Colormap map;
  int x, y, w, h;
  bool resizable, fullscreen, visible, focused;
  bool down[256];
  RRCrtc crtc, restore_crtc;
  RRMode previous;
  int saved_x, saved_y, saved_w, saved_h;
};
static unsigned rate(const XRRModeInfo *m) {
  return m->hTotal && m->vTotal
             ? (uint64_t)m->dotClock * 1000 / (m->hTotal * m->vTotal)
             : 0;
}
static double scale(Server *s, int width, int height, int mmw, int mmh) {
  const char *env = getenv("WINIT_X11_SCALE_FACTOR");
  if (env && atof(env) > 0 && isfinite(atof(env)))
    return atof(env);
  if (!env || strcasecmp(env, "randr") != 0) {
    const char *db = pXResourceManagerString(s->d);
    if (db && (db = strstr(db, "Xft.dpi:")) && atof(db + 8) > 0)
      return atof(db + 8) / 96.;
    return 1.;
  }
  if (!mmw || !mmh)
    return 1.;
  double dpi = sqrt(((double)width * width + (double)height * height) /
                    ((double)mmw * mmw + (double)mmh * mmh)) *
               25.4;
  return fmax(1., round(dpi / 96. * 12) / 12.);
}
static ScreenInfo *lookup(Server *s, RRCrtc id) {
  for (int i = 0; i < s->count; i++)
    if (s->outputs[i].id == id)
      return &s->outputs[i];
  return s->count ? s->outputs : NULL;
}
static void locate(XWin *w) {
  Server *s = w->s;
  long best = -1;
  for (int i = 0; i < s->count; i++) {
    ScreenInfo *o = s->outputs + i;
    long width = fmin(w->x + w->w, o->x + o->w) - fmax(w->x, o->x);
    long height = fmin(w->y + w->h, o->y + o->h) - fmax(w->y, o->y);
    long area = width > 0 && height > 0 ? width * height : 0;
    if (area > best) {
      best = area;
      w->crtc = o->id;
    }
  }
  ScreenInfo *o = lookup(s, w->crtc);
  if (o) {
    dw_event(w->rust, DW_SCREEN, o->id, 0, NULL);
    dw_event(w->rust, DW_SCALE, llround(o->scale * 120), 0, NULL);
  }
}
static void enumerate(void *ptr, void *list) {
  Server *s = ptr;
  Display *d = s->d;
  XRRScreenResources *r =
      s->randr_event ? pXRRGetScreenResourcesCurrent(d, s->root) : NULL;
  free(s->outputs);
  s->outputs = calloc(r ? r->ncrtc + 1 : 1, sizeof(ScreenInfo));
  s->count = 0;
  if (!s->outputs) {
    if (r)
      pXRRFreeScreenResources(r);
    return;
  }
  if (r) {
    RROutput primary = pXRRGetOutputPrimary(d, s->root);
    for (int i = 0; i < r->ncrtc; i++) {
      XRRCrtcInfo *c = pXRRGetCrtcInfo(d, r, r->crtcs[i]);
      if (!c)
        continue;
      XRROutputInfo *o =
          c->noutput ? pXRRGetOutputInfo(d, r, c->outputs[0]) : NULL;
      if (o && c->width && c->height) {
        unsigned hz = 0;
        for (int j = 0; j < r->nmode; j++)
          if (r->modes[j].id == c->mode)
            hz = rate(&r->modes[j]);
        double sc = scale(s, c->width, c->height, o->mm_width, o->mm_height);
        ScreenInfo *screen = &s->outputs[s->count++];
        *screen =
            (ScreenInfo){r->crtcs[i], c->x, c->y, c->width, c->height, sc};
        char *name = strndup(o->name, o->nameLen);
        dw_output(list, screen->id, name, NULL, c->x, c->y, c->width, c->height,
                  hz, sc, primary ? primary == c->outputs[0] : s->count == 1);
        free(name);
        for (int j = 0; j < o->nmode; j++)
          for (int k = 0; k < r->nmode; k++) {
            XRRModeInfo *m = &r->modes[k];
            if (m->id == o->modes[j]) {
              dw_video(list, m->id, m->width, m->height, rate(m));
              break;
            }
          }
      }
      if (o)
        pXRRFreeOutputInfo(o);
      pXRRFreeCrtcInfo(c);
    }
    pXRRFreeScreenResources(r);
  }
  if (!s->count) {
    int width = DisplayWidth(d, s->screen),
        height = DisplayHeight(d, s->screen);
    double sc = scale(s, width, height, 0, 0);
    *s->outputs = (ScreenInfo){0, 0, 0, width, height, sc};
    s->count = 1;
    dw_output(list, 0, "screen", NULL, 0, 0, width, height, 0, sc, true);
    dw_video(list, 0, width, height, 0);
  }
  for (XWin *w = s->head; w; w = w->next)
    locate(w);
}
static void *open_server(void) {
  if (!load_api() || !load_xkb())
    return NULL;
  pXInitThreads();
  Display *d = pXOpenDisplay(NULL);
  if (!d)
    return NULL;
  Server *s = calloc(1, sizeof *s);
  if (!s) {
    pXCloseDisplay(d);
    return NULL;
  }
  s->d = d;
  s->connection = get_connection(d);
  if (!s->connection) {
    pXCloseDisplay(d);
    free(s);
    return NULL;
  }
  s->screen = DefaultScreen(d);
  s->root = DefaultRootWindow(d);
  pXInternAtoms(d, names, COUNT, False, s->atom);
  int err;
  if (have_randr && pXRRQueryExtension(d, &s->randr_event, &err)) {
    pXRRSelectInput(d, s->root,
                    RRScreenChangeNotifyMask | RRCrtcChangeNotifyMask |
                        RROutputChangeNotifyMask);
  }
  Bool detected = False;
  pXkbSetDetectableAutoRepeat(d, True, &detected);
  s->detectable = detected;
  struct xkb_context *context = pxkb_context_new(0);
  if (context) {
    s->compose = new_compose(context);
    pxkb_context_unref(context);
  }
  XColor black = {0};
  Pixmap mask = pXCreateBitmapFromData(d, s->root, "\0", 1, 1);
  s->blank = pXCreatePixmapCursor(d, mask, mask, &black, &black, 0, 0);
  pXFreePixmap(d, mask);
  return s;
}
static void close_server(void *ptr) {
  Server *s = ptr;
  if (s->compose)
    pxkb_compose_state_unref(s->compose);
  pXFreeCursor(s->d, s->blank);
  pXCloseDisplay(s->d);
  free(s->outputs);
  free(s);
}
static bool change_mode(XWin *w, RRCrtc crtc, RRMode mode, bool save) {
  Server *s = w->s;
  if (!s->randr_event || !crtc || !mode)
    return false;
  XRRScreenResources *r = pXRRGetScreenResourcesCurrent(s->d, s->root);
  if (!r)
    return false;
  XRRCrtcInfo *c = pXRRGetCrtcInfo(s->d, r, crtc);
  bool ok = false;
  if (c) {
    ok = pXRRSetCrtcConfig(s->d, r, crtc, CurrentTime, c->x, c->y, mode,
                           c->rotation, c->outputs, c->noutput) == Success;
    if (ok && save) {
      w->previous = c->mode;
      w->restore_crtc = crtc;
    }
    pXRRFreeCrtcInfo(c);
  }
  pXRRFreeScreenResources(r);
  return ok;
}
static void restore(XWin *w) {
  if (w->previous) {
    change_mode(w, w->restore_crtc, w->previous, false);
    w->previous = 0;
  }
}
static void hints(XWin *w, int width, int height, bool positioned) {
  XSizeHints h = {0};
  if (!w->resizable) {
    h.flags = PMinSize | PMaxSize;
    h.min_width = h.max_width = width;
    h.min_height = h.max_height = height;
  }
  if (positioned) {
    h.flags |= PPosition;
    h.x = w->x;
    h.y = w->y;
  }
  pXSetWMNormalHints(w->s->d, w->id, &h);
}
static void prop(XWin *w, int index, Atom type, int format, const void *data,
                 int count) {
  pXChangeProperty(w->s->d, w->id, w->s->atom[index], type, format,
                   PropModeReplace, data, count);
}
static bool bare(Server *s) {
  XWindowAttributes attr;
  return pXGetWindowAttributes(s->d, s->root, &attr) &&
         !(attr.all_event_masks & SubstructureRedirectMask);
}
static void fullscreen(XWin *w, int kind, uint64_t monitor, uint64_t mode) {
  Server *s = w->s;
  Display *d = s->d;
  restore(w);
  ScreenInfo *o = lookup(s, monitor ? monitor : w->crtc);
  if (kind && !w->fullscreen) {
    w->saved_x = w->x;
    w->saved_y = w->y;
    w->saved_w = w->w;
    w->saved_h = w->h;
  }
  if (kind == 2 && o)
    change_mode(w, o->id, mode, true);
  if (kind && o)
    pXMoveWindow(d, w->id, o->x, o->y);
  if (!w->visible) {
    prop(w, NET_STATE, XA_ATOM, 32, &s->atom[FULL], kind != 0);
  } else {
    XEvent e = {0};
    e.xclient.type = ClientMessage;
    e.xclient.window = w->id;
    e.xclient.message_type = s->atom[NET_STATE];
    e.xclient.format = 32;
    e.xclient.data.l[0] = kind != 0;
    e.xclient.data.l[1] = s->atom[FULL];
    e.xclient.data.l[3] = 1;
    pXSendEvent(d, s->root, False,
                SubstructureNotifyMask | SubstructureRedirectMask, &e);
  }
  if (bare(s) && o && kind)
    pXMoveResizeWindow(d, w->id, o->x, o->y, o->w, o->h);
  if (!kind && w->fullscreen)
    pXMoveResizeWindow(d, w->id, w->saved_x, w->saved_y, w->saved_w,
                       w->saved_h);
  w->fullscreen = kind != 0;
}
static bool create(void *ptr, void *state, const DWOptions *o, DWHandles *out) {
  Server *s = ptr;
  Display *d = s->d;
  XWin *w = calloc(1, sizeof *w);
  if (!w)
    return false;
  w->s = s;
  w->rust = state;
  w->x = o->x;
  w->y = o->y;
  w->w = o->width;
  w->h = o->height;
  w->resizable = o->resizable;
  Visual *visual = DefaultVisual(d, s->screen);
  int depth = DefaultDepth(d, s->screen);
  XVisualInfo info;
  if (o->transparent && pXMatchVisualInfo(d, s->screen, 32, TrueColor, &info)) {
    visual = info.visual;
    depth = info.depth;
  }
  w->map = pXCreateColormap(d, s->root, visual, AllocNone);
  XSetWindowAttributes a = {.colormap = w->map,
                            .border_pixel = 0,
                            .background_pixel = 0,
                            .event_mask =
                                ExposureMask | KeyPressMask | KeyReleaseMask |
                                FocusChangeMask | StructureNotifyMask |
                                VisibilityChangeMask | PropertyChangeMask};
  w->id = pXCreateWindow(
      d, s->root, w->x, w->y, w->w, w->h, 0, depth, InputOutput, visual,
      CWColormap | CWBorderPixel | CWBackPixel | CWEventMask, &a);
  if (!w->id) {
    pXFreeColormap(d, w->map);
    free(w);
    return false;
  }
  w->next = s->head;
  s->head = w;
  pXStoreName(d, w->id, o->title);
  prop(w, NET_NAME, s->atom[UTF8], 8, o->title, strlen(o->title));
  XClassHint cls = {.res_name = getenv("RESOURCE_NAME"),
                    .res_class = "deadsync"};
  if (!cls.res_name)
    cls.res_name = cls.res_class;
  pXSetClassHint(d, w->id, &cls);
  unsigned long pid = getpid(), one = 1;
  prop(w, PID, XA_CARDINAL, 32, &pid, 1);
  prop(w, TYPE, XA_ATOM, 32, &s->atom[NORMAL], 1);
  prop(w, BYPASS, XA_CARDINAL, 32, &one, 1);
  pXSetWMProtocols(d, w->id, &s->atom[DELETE], 2);
  hints(w, w->w, w->h, o->positioned);
  if (o->icon && o->icon_width && o->icon_height) {
    size_t n = (size_t)o->icon_width * o->icon_height;
    unsigned long *image = calloc(n + 2, sizeof(*image));
    if (image) {
      image[0] = o->icon_width;
      image[1] = o->icon_height;
      for (size_t i = 0; i < n; i++) {
        const unsigned char *p = o->icon + 4 * i;
        image[i + 2] =
            ((unsigned long)p[3] << 24) | (p[0] << 16) | (p[1] << 8) | p[2];
      }
      prop(w, ICON, XA_CARDINAL, 32, image, n + 2);
      free(image);
    }
  }
  locate(w);
  if (o->fullscreen)
    fullscreen(w, o->fullscreen, o->monitor, o->mode);
  if (o->visible) {
    w->visible = true;
    pXMapWindow(d, w->id);
  }
  pXSync(d, False);
  *out = (DWHandles){w, d, w->id, pXVisualIDFromVisual(visual), s->screen};
  return true;
}
static void destroy(void *ptr) {
  XWin *w = ptr;
  Server *s = w->s;
  XWin **link = &s->head;
  while (*link && *link != w)
    link = &(*link)->next;
  if (*link)
    *link = w->next;
  restore(w);
  pXDestroyWindow(s->d, w->id);
  pXFreeColormap(s->d, w->map);
  pXFlush(s->d);
  free(w);
}
static bool command(void *ptr, int cmd, int64_t a, int64_t b, int64_t c) {
  XWin *w = ptr;
  Server *s = w->s;
  Display *d = s->d;
  switch (cmd) {
  case DW_RESIZE:
    if (!w->resizable)
      hints(w, a, b, false);
    pXResizeWindow(d, w->id, a, b);
    break;
  case DW_MOVE:
    pXMoveWindow(d, w->id, a, b);
    break;
  case DW_MINIMIZE:
    if (a)
      pXIconifyWindow(d, w->id, s->screen);
    else
      pXMapRaised(d, w->id);
    break;
  case DW_VISIBLE:
    w->visible = a;
    if (a)
      pXMapRaised(d, w->id);
    else
      pXUnmapWindow(d, w->id);
    break;
  case DW_CURSOR:
    if (a)
      pXUndefineCursor(d, w->id);
    else
      pXDefineCursor(d, w->id, s->blank);
    break;
  case DW_MODE:
    fullscreen(w, a, b, c);
    break;
  case DW_FOCUS_BARE:
    if (!w->visible || !bare(s))
      return false;
    pXSetInputFocus(d, w->id, RevertToPointerRoot, CurrentTime);
    pXSync(d, False);
    return true;
  }
  pXFlush(d);
  return false;
}
static void key(XWin *w, XKeyEvent *e, bool pressed) {
  Server *s = w->s;
  unsigned k = e->keycode;
  if (k < 8 || k >= 256)
    return;
  if (!pressed && !s->detectable && pXPending(s->d)) {
    XEvent next;
    pXPeekEvent(s->d, &next);
    if (next.type == KeyPress && next.xkey.keycode == k &&
        next.xkey.time == e->time)
      return;
  }
  int flags = pressed ? (w->down[k] ? 3 : 1) : 0;
  w->down[k] = pressed;
  KeySym sym = NoSymbol;
  unsigned consumed;
  pXkbLookupKeySym(s->d, k, e->state, &consumed, &sym);
  keyboard_event(w->rust, s->compose, sym, k - 8, flags);
}
static void process(Server *s, XEvent *e) {
  Display *d = s->d;
  if (e->type == MappingNotify) {
    pXRefreshKeyboardMapping(&e->xmapping);
    return;
  }
  if (s->randr_event && (e->type == s->randr_event + RRScreenChangeNotify ||
                         e->type == s->randr_event + RRNotify)) {
    if (s->head)
      dw_event(s->head->rust, DW_OUTPUTS, 0, 0, NULL);
    return;
  }
  XWin *w = s->head;
  while (w && w->id != e->xany.window)
    w = w->next;
  if (!w)
    return;
  void *state = w->rust;
  switch (e->type) {
  case ClientMessage:
    if (e->xclient.message_type == s->atom[PROTOCOLS]) {
      Atom item = e->xclient.data.l[0];
      if (item == s->atom[DELETE])
        dw_event(state, DW_CLOSE, 0, 0, NULL);
      if (item == s->atom[PING]) {
        e->xclient.window = s->root;
        pXSendEvent(d, s->root, False,
                    SubstructureNotifyMask | SubstructureRedirectMask, e);
      }
    }
    break;
  case Expose:
    if (!e->xexpose.count)
      dw_event(state, DW_REDRAW, 0, 0, NULL);
    break;
  case ConfigureNotify: {
    XConfigureEvent *c = &e->xconfigure;
    int x = c->x, y = c->y;
    Window child;
    if (!c->send_event)
      pXTranslateCoordinates(d, w->id, s->root, 0, 0, &x, &y, &child);
    w->x = x;
    w->y = y;
    dw_event(state, DW_POSITION, x - w->left, y - w->top, NULL);
    bool changed = w->w != c->width || w->h != c->height;
    w->w = c->width;
    w->h = c->height;
    locate(w);
    if (changed)
      dw_event(state, DW_SIZE, w->w, w->h, NULL);
    break;
  }
  case FocusIn:
  case FocusOut: {
    bool focused = e->type == FocusIn;
    if (e->xfocus.detail == NotifyInferior || w->focused == focused)
      break;
    w->focused = focused;
    if (!focused)
      memset(w->down, 0, sizeof w->down);
    if (!focused && s->compose)
      pxkb_compose_state_reset(s->compose);
    dw_event(state, DW_FOCUS, focused, 0, NULL);
    break;
  }
  case KeyPress:
  case KeyRelease:
    key(w, &e->xkey, e->type == KeyPress);
    break;
  case VisibilityNotify:
    dw_event(state, DW_OCCLUDED,
             e->xvisibility.state == VisibilityFullyObscured, 0, NULL);
    break;
  case PropertyNotify:
    if (e->xproperty.atom == s->atom[FRAME]) {
      Atom type;
      int format;
      unsigned long n, after;
      unsigned char *buf = NULL;
      if (pXGetWindowProperty(d, w->id, s->atom[FRAME], 0, 4, False,
                              XA_CARDINAL, &type, &format, &n, &after,
                              &buf) == Success &&
          format == 32 && n == 4) {
        w->left = ((long *)buf)[0];
        w->top = ((long *)buf)[2];
      } else
        w->left = w->top = 0;
      if (buf)
        pXFree(buf);
      dw_event(state, DW_POSITION, w->x - w->left, w->y - w->top, NULL);
    }
    break;
  }
}
// Query the live server even between a request and ConfigureNotify.
// XCB serializes access. Frame extents are shared with the event pump.
uint64_t dw_x11_query(void *ptr, int field) {
  XWin *w = ptr;
  Server *s = w->s;
  xcb_connection_t *c = s->connection;
  uint64_t value = 0;
  switch (field) {
  case DW_SIZE: {
    xcb_get_geometry_reply_t *r =
        pxcb_get_geometry_reply(c, pxcb_get_geometry(c, w->id), NULL);
    if (r) {
      value = ((uint64_t)r->width << 32) | r->height;
      free(r);
    }
    break;
  }
  case DW_POSITION: {
    xcb_translate_coordinates_reply_t *r = pxcb_translate_coordinates_reply(
        c, pxcb_translate_coordinates(c, w->id, s->root, 0, 0), NULL);
    if (r) {
      value = ((uint64_t)(uint32_t)(r->dst_x - w->left) << 32) |
              (uint32_t)(r->dst_y - w->top);
      free(r);
    }
    break;
  }
  case DW_MINIMIZED: {
    xcb_get_property_reply_t *r = pxcb_get_property_reply(
        c,
        pxcb_get_property(c, 0, w->id, s->atom[NET_STATE], XA_ATOM, 0,
                          UINT32_MAX),
        NULL);
    if (r) {
      if (r->format == 32) {
        xcb_atom_t *items = pxcb_get_property_value(r);
        for (uint32_t i = 0; i < r->value_len; i++)
          if (items[i] == s->atom[HIDDEN]) {
            value = 1;
            break;
          }
      }
      free(r);
    }
    break;
  }
  }
  return value;
}
static int pump(void *ptr, int wake, int64_t ns) {
  Server *s = ptr;
  Display *d = s->d;
  struct pollfd fds[] = {{ConnectionNumber(d), POLLIN, 0}, {wake, POLLIN, 0}};
  if (!pXPending(d) && ns != 0) {
    struct timespec ts = {ns / 1000000000, ns % 1000000000};
    int rc = ppoll(fds, 2, ns < 0 ? NULL : &ts, NULL);
    if ((rc < 0 && errno != EINTR) || (fds[0].revents & (POLLERR | POLLHUP)))
      return -1;
  }
  while (pXPending(d)) {
    XEvent e;
    pXNextEvent(d, &e);
    process(s, &e);
  }
  return fds[1].revents & POLLIN;
}
const DWApi dw_x11 = {open_server, close_server, enumerate, create,
                      destroy,     command,      pump};
