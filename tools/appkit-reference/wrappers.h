// ABI declarations for the isolated code-generation comparison without a Mac SDK.
// Only scalar or pointer arguments, no OS framework implementation.
typedef long NSInteger;
typedef unsigned long size_t;
typedef const struct CGImage *CGImageRef;
#define NSOpenGLCPSwapInterval 222
@interface NSOpenGLContext
- (void)flushBuffer;
- (void)update;
- (void)setValues:(const int *)value forParameter:(long)parameter;
@end
@interface CATransaction
+ (void)begin;
+ (void)setDisableActions:(signed char)value;
+ (void)commit;
@end
@interface CALayer
@property(strong) id contents;
@end
#define YES 1
extern int pthread_main_np(void);
extern void *_dispatch_main_q;
#define dispatch_get_main_queue() (&_dispatch_main_q)
extern void dispatch_sync_f(void *, void *, void (*)(void *));
extern NSInteger panel(const void *, size_t);
