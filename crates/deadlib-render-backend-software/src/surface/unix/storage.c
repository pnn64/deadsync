// Unix shared framebuffer storage for both wl_shm and MIT-SHM.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/mman.h>
#include <unistd.h>

static int fail(int fd) {
  int error = errno;
  close(fd);
  errno = error;
  return -1;
}

int fb_shared_file(void) {
#if defined(__linux__) || defined(__FreeBSD__)
  int fd =
      memfd_create("deadsync-framebuffer", MFD_CLOEXEC | MFD_ALLOW_SEALING);
  if (fd >= 0) {
    if (fcntl(fd, F_ADD_SEALS, F_SEAL_SHRINK | F_SEAL_SEAL) < 0)
      return fail(fd);
    return fd;
  }
#endif
  // Exclusive creation followed by immediate unlink also works on hosts
  // that disallow memfd_create. Keep the name off the heap.
  static _Atomic unsigned long next;
  for (int i = 0; i < 16; i++) {
    char name[64];
    snprintf(name, sizeof name, "/deadsync-fb-%ld-%lu", (long)getpid(),
             atomic_fetch_add_explicit(&next, 1, memory_order_relaxed));
    int shared = shm_open(name, O_RDWR | O_CREAT | O_EXCL, 0600);
    if (shared >= 0) {
      if (shm_unlink(name) < 0)
        return fail(shared);
      return shared;
    }
    if (errno != EEXIST)
      return -1;
  }
  return -1;
}
uint32_t *fb_map(int fd, size_t bytes) {
  void *p = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
  return p == MAP_FAILED ? NULL : p;
}
void fb_unmap(uint32_t *ptr, size_t bytes) { munmap(ptr, bytes); }
