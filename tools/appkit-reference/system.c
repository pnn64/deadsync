// Opaque system operations. Dispatch executes the callback synchronously.
// No framework work, queue wait, scheduling or compositor time is simulated.
#include <stddef.h>

static int main_thread;
void set_main(int main) { main_thread = main; }
int _pthread_main_np(void) { return main_thread; }
void *__dispatch_main_q;
void _dispatch_sync_f(void *q, void *ctx, void (*f)(void *)) { f(ctx); }
long _panel(const void *title, size_t length) { return length; }
void *_objc_autoreleasePoolPush(void) { return &main_thread; }
void _objc_autoreleasePoolPop(void *pool) {}
void _objc_msgSend(void *obj, void *sel, ...) {}
