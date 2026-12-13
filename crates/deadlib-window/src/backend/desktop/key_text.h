// Shared XKB translation. Resolve text from the layout keysym on both
// edges. Control shortcuts must keep their unmodified printable character.
#pragma once
#include "native.h"
#include <dlfcn.h>
#include <stdlib.h>
#include <xkbcommon/xkbcommon-compose.h>
#include <xkbcommon/xkbcommon.h>
#define XKB(F)                                                                 \
  F(xkb_context_new)                                                           \
  F(xkb_context_unref)                                                         \
  F(xkb_state_new)                                                             \
  F(xkb_state_unref)                                                           \
  F(xkb_state_update_mask)                                                     \
  F(xkb_keysym_to_utf8)                                                        \
  F(xkb_state_key_get_one_sym)                                                 \
  F(xkb_keymap_key_repeats)                                                    \
  F(xkb_keymap_new_from_string) F(xkb_keymap_unref)                            \
      F(xkb_compose_table_new_from_locale) F(xkb_compose_table_unref)          \
          F(xkb_compose_state_new) F(xkb_compose_state_unref)                  \
              F(xkb_compose_state_feed) F(xkb_compose_state_get_status)        \
                  F(xkb_compose_state_get_utf8) F(xkb_compose_state_reset)

#define KEY_DECLARE(n) static __typeof__(&n) p##n;
XKB(KEY_DECLARE)
static bool load_xkb(void) {
  void *lib = dlopen("libxkbcommon.so.0", RTLD_NOW | RTLD_LOCAL);
  if (!lib)
    return false;
#define KEY_LOAD(n)                                                            \
  if (!(p##n = dlsym(lib, #n)))                                                \
    return false;
  XKB(KEY_LOAD)
  return true;
}
static struct xkb_compose_state *new_compose(struct xkb_context *context) {
  struct xkb_compose_state *state = NULL;
  const char *locale = getenv("LC_ALL");
  if (!locale || !*locale)
    locale = getenv("LC_CTYPE");
  if (!locale || !*locale)
    locale = getenv("LANG");
  struct xkb_compose_table *t = pxkb_compose_table_new_from_locale(
      context, locale && *locale ? locale : "C", 0);
  if (t) {
    state = pxkb_compose_state_new(t, 0);
    pxkb_compose_table_unref(t);
  }

  return state;
}
static void keyboard_event(void *rust, struct xkb_compose_state *compose,
                           xkb_keysym_t sym, uint32_t key, int flags) {
  int status = XKB_COMPOSE_NOTHING;
  if (compose && flags == 1) {
    pxkb_compose_state_feed(compose, sym);
    status = pxkb_compose_state_get_status(compose);
  }
  char buf[64] = {0};
  char *text = buf;
  if (status == XKB_COMPOSE_COMPOSED) {
    int n = pxkb_compose_state_get_utf8(compose, buf, sizeof buf);
    if (n >= (int)sizeof buf) {
      text = malloc((size_t)n + 1);
      if (text)
        pxkb_compose_state_get_utf8(compose, text, (size_t)n + 1);
    }
  } else if (status == XKB_COMPOSE_NOTHING)
    pxkb_keysym_to_utf8(sym, buf, sizeof buf);
  if (status == XKB_COMPOSE_COMPOSED || status == XKB_COMPOSE_CANCELLED)
    pxkb_compose_state_reset(compose);
  dw_event(rust, DW_KEY, key, flags, text && *text ? text : NULL);
  if (text != buf)
    free(text);
}
