// Optional glibc-only probe linked into the isolated benchmark executable.
// Count calls from both Rust's System allocator and dynamically loaded
// Xlib/XCB. The timing executable never links this object.
#include <malloc.h>
#include <stdint.h>
#include <stdlib.h>

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);
extern void *__libc_memalign(size_t, size_t);
struct totals {
  uint64_t calls, bytes, reallocs, growth;
};
static _Thread_local struct totals *current;
void window_count(struct totals *out) { current = out; }
static void *record(void *p, size_t n) {
  if (p && current) {
    current->calls++;
    current->bytes += n;
  }
  return p;
}
void *malloc(size_t n) { return record(__libc_malloc(n), n); }
void *calloc(size_t count, size_t n) {
  return record(__libc_calloc(count, n), count * n);
}
void *aligned_alloc(size_t align, size_t size) {
  return record(__libc_memalign(align, size), size);
}
int posix_memalign(void **out, size_t align, size_t size) {
  if (align < sizeof(void *) || (align & (align - 1)))
    return 22;
  void *p = record(__libc_memalign(align, size), size);
  if (!p)
    return 12;
  *out = p;
  return 0;
}
void *realloc(void *p, size_t n) {
  if (!p)
    return record(__libc_malloc(n), n);
  if (!current)
    return __libc_realloc(p, n);
  size_t before = malloc_usable_size(p);
  void *q = __libc_realloc(p, n);
  if (q) {
    current->reallocs++;
    size_t after = malloc_usable_size(q);
    if (after > before)
      current->growth += after - before;
  }
  return q;
}
