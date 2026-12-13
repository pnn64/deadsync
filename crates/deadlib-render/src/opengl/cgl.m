// Own the drawable and view on the AppKit event-loop thread.
#define GL_SILENCE_DEPRECATION
#import <AppKit/AppKit.h>
#include <math.h>
#include <stdbool.h>
#pragma clang diagnostic ignored "-Wdeprecated-declarations"

void *deadlib_cgl_create(void *rawView, bool highDPI, void **ownedView) {
    @autoreleasepool {
        NSView *view = (__bridge NSView *)rawView;
        const NSOpenGLPixelFormatAttribute profiles[] = {
            NSOpenGLProfileVersion4_1Core, NSOpenGLProfileVersionLegacy
        };
        for (size_t i = 0; i < sizeof(profiles) / sizeof(*profiles); ++i) {
            NSOpenGLPixelFormatAttribute attrs[] = {
                NSOpenGLPFAMinimumPolicy, NSOpenGLPFAAllowOfflineRenderers,
                NSOpenGLPFAColorSize, 24, NSOpenGLPFAAlphaSize, 0,
                NSOpenGLPFADepthSize, 24, NSOpenGLPFAStencilSize, 0,
                NSOpenGLPFADoubleBuffer, NSOpenGLPFAOpenGLProfile, profiles[i], 0
            };
            NSOpenGLPixelFormat *format = [[NSOpenGLPixelFormat alloc] initWithAttributes:attrs];
            if (!format)
                continue;
            NSOpenGLContext *context = [[NSOpenGLContext alloc] initWithFormat:format shareContext:nil];
            if (!context)
                continue;
            [view setWantsBestResolutionOpenGLSurface:highDPI];
            // Keep AppKit from converting the layer under an active drawable.
            if (floor(NSAppKitVersionNumber) > NSAppKitVersionNumber10_12)
                view.wantsLayer = YES;
            [context update];
            [context makeCurrentContext];
            [context setView:view];
            *ownedView = (__bridge_retained void *)view;
            return (__bridge_retained void *)context;
        }
        return NULL;
    }
}

void deadlib_cgl_swap(void *context) {
    @autoreleasepool {
        [(__bridge NSOpenGLContext *)context flushBuffer];
    }
}

void deadlib_cgl_interval(void *context, int interval) {
    @autoreleasepool {
        [(__bridge NSOpenGLContext *)context setValues:&interval forParameter:NSOpenGLCPSwapInterval];
    }
}

void deadlib_cgl_update(void *context) {
    [(__bridge NSOpenGLContext *)context update];
}

void deadlib_cgl_destroy(void *rawContext, void *rawView) {
    // Keep the view alive until the context has been released, including
    // while the autorelease pool drains after detaching the drawable.
    __attribute__((objc_precise_lifetime)) NSView *view = (__bridge_transfer NSView *)rawView;
    __attribute__((objc_precise_lifetime)) NSOpenGLContext *context =
        (__bridge_transfer NSOpenGLContext *)rawContext;
    (void)view;
    @autoreleasepool {
        if ([[NSOpenGLContext currentContext] isEqual:context])
            [NSOpenGLContext clearCurrentContext];
        [context clearDrawable];
    }
}
