// Narrow owner-thread interface. No Rust pointers are retained after destroy.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum {
  DW_CLOSE,
  DW_SIZE,
  DW_FOCUS,
  DW_OCCLUDED,
  DW_REDRAW,
  DW_POSITION,
  DW_SCALE,
  DW_KEY,
  DW_SCREEN,
  DW_MINIMIZED,
  DW_OUTPUTS,
  DW_FULLSCREEN
};
enum {
  DW_RESIZE,
  DW_MOVE,
  DW_MINIMIZE,
  DW_VISIBLE,
  DW_TRANSPARENT,
  DW_CURSOR,
  DW_MODE,
  DW_FOCUS_BARE
};
enum { DW_X11 = 1, DW_WAYLAND, DW_APPKIT };
typedef struct {
  const char *title;
  int32_t x, y;
  uint32_t width, height;
  bool positioned, resizable, visible, transparent, low_dpi;
  const uint8_t *icon;
  uint32_t icon_width, icon_height;
  uint64_t monitor, mode;
  int fullscreen;
} DWOptions;
typedef struct {
  void *owner;
  void *display;
  uintptr_t window;
  uintptr_t visual;
  int screen;
} DWHandles;

// Rust consumes all string and array arguments before returning.
extern void dw_event(void *state, int type, int64_t a, int64_t b,
                     const char *text);
extern void dw_output(void *list, uint64_t id, const char *name,
                      const char *label, int x, int y, int width, int height,
                      uint32_t rate, double scale, bool primary);
extern void dw_video(void *list, uint64_t mode, uint32_t width, uint32_t height,
                     uint32_t rate);

typedef struct {
  void *(*open)(void);
  void (*close)(void *);
  void (*outputs)(void *, void *);
  bool (*create)(void *, void *, const DWOptions *, DWHandles *);
  void (*destroy)(void *);
  bool (*command)(void *, int, int64_t, int64_t, int64_t);
  int (*pump)(void *, int, int64_t);
} DWApi;
extern const DWApi dw_x11, dw_wayland, dw_appkit;

uint64_t dw_x11_query(void *owner, int field);
