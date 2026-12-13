// AppKit callbacks only publish owned events. Rust dispatches after sendEvent:
// returns, so an application callback may create or release another window.
#include "native.h"
#import <AppKit/AppKit.h>
#import <CoreVideo/CoreVideo.h>
#import <dispatch/dispatch.h>
#include <math.h>

static CGDirectDisplayID screenID(NSScreen *screen) {
  return [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
}
static NSScreen *findScreen(CGDirectDisplayID display) {
  for (NSScreen *s in NSScreen.screens)
    if (display == screenID(s))
      return s;
  return NSScreen.mainScreen;
}
static uint32_t refresh(CGDirectDisplayID display) {
  CGDisplayModeRef mode = CGDisplayCopyDisplayMode(display);
  double hz = mode ? CGDisplayModeGetRefreshRate(mode) : 0;
  if (mode)
    CGDisplayModeRelease(mode);
  if (!hz) {
    CVDisplayLinkRef link = NULL;
    if (CVDisplayLinkCreateWithCGDisplay(display, &link) == kCVReturnSuccess) {
      CVTime period = CVDisplayLinkGetNominalOutputVideoRefreshPeriod(link);
      if (period.timeValue > 0)
        hz = (double)period.timeScale / period.timeValue;
      CVDisplayLinkRelease(link);
    }
  }
  return lround(hz * 1000);
}
static void outputs(void *server, void *list) {
  (void)server;
  @autoreleasepool {
    for (NSScreen *screen in NSScreen.screens) {
      CGDirectDisplayID display = screenID(screen);
      CGRect rect = CGDisplayBounds(display);
      CGFloat scale = screen.backingScaleFactor;
      NSString *name = [NSString
          stringWithFormat:@"Monitor #%u", CGDisplayModelNumber(display)];
      NSString *label = nil;
      if (@available(macOS 10.15, *))
        label = screen.localizedName;
      uint32_t rate = refresh(display);
      dw_output(list, display, name.UTF8String, label.UTF8String,
                lround(rect.origin.x * scale), lround(rect.origin.y * scale),
                lround(CGDisplayPixelsWide(display) * scale),
                lround(CGDisplayPixelsHigh(display) * scale), rate, scale,
                display == CGMainDisplayID());
      CFArrayRef modes = CGDisplayCopyAllDisplayModes(display, NULL);
      if (!modes)
        continue;
      for (CFIndex i = 0; i < CFArrayGetCount(modes); i++) {
        CGDisplayModeRef mode =
            (CGDisplayModeRef)CFArrayGetValueAtIndex(modes, i);
        double hz = CGDisplayModeGetRefreshRate(mode);
        dw_video(list, CGDisplayModeGetIODisplayModeID(mode),
                 CGDisplayModeGetPixelWidth(mode),
                 CGDisplayModeGetPixelHeight(mode),
                 hz > 0 ? lround(hz * 1000) : rate);
      }
      CFRelease(modes);
    }
  }
}

@interface DWWindow : NSWindow <NSWindowDelegate> {
  void *_state;
  BOOL _cursorHidden;
  CGDirectDisplayID _captured;
  CGDisplayModeRef _previous;
  NSSize _lastSize;
  BOOL _transition;
  BOOL _wantFull;
}
@property(nonatomic) BOOL lowDpi;
@property(nonatomic) BOOL hideCursor;
- (void)attach:(void *)state;
- (void)emit:(int)type a:(int64_t)a b:(int64_t)b text:(const char *)text;
- (void)geometry;
- (void)updateCursor;
- (void)setMode:(int)kind
        display:(CGDirectDisplayID)display
           mode:(uint32_t)identifier;
- (void)restoreMode;
- (CGFloat)scale;
@end

@interface DWView : NSView
@end
@implementation DWView
- (BOOL)acceptsFirstResponder {
  return YES;
}
- (void)drawRect:(NSRect)rect {
  (void)rect;
  [(DWWindow *)self.window emit:DW_REDRAW a:0 b:0 text:NULL];
}
@end

@implementation DWWindow
- (void)attach:(void *)state {
  @synchronized(self) {
    _state = state;
  }
}
- (void)emit:(int)type a:(int64_t)a b:(int64_t)b text:(const char *)text {
  @synchronized(self) {
    if (_state)
      dw_event(_state, type, a, b, text);
  }
}
- (CGFloat)scale {
  return self.lowDpi ? 1 : self.backingScaleFactor;
}
- (void)geometry {
  CGFloat scale = self.scale;
  [self emit:DW_SCREEN a:screenID(self.screen) b:0 text:NULL];
  [self emit:DW_SCALE a:lround(120 * scale) b:0 text:NULL];
  [self emit:DW_POSITION
           a:lround(NSMinX(self.frame) * scale)
           b:lround((NSMaxY(NSScreen.screens.firstObject.frame) -
                     NSMaxY(self.frame)) *
                    scale)
        text:NULL];
  NSSize points = self.contentView.bounds.size;
  NSSize pixels =
      NSMakeSize(round(points.width * scale), round(points.height * scale));
  if (!NSEqualSizes(pixels, _lastSize)) {
    _lastSize = pixels;
    [self emit:DW_SIZE a:pixels.width b:pixels.height text:NULL];
    [self emit:DW_REDRAW a:0 b:0 text:NULL];
  }
}
- (void)updateCursor {
  BOOL hide = self.hideCursor && self.isKeyWindow;
  if (hide == _cursorHidden)
    return;
  _cursorHidden = hide;
  if (hide)
    [NSCursor hide];
  else
    [NSCursor unhide];
}
- (void)windowDidResize:(NSNotification *)note {
  [self geometry];
}
- (void)windowDidMove:(NSNotification *)note {
  [self geometry];
}
- (void)windowDidChangeScreen:(NSNotification *)note {
  [self geometry];
}
- (void)windowDidChangeBackingProperties:(NSNotification *)note {
  [self geometry];
}
- (void)windowDidBecomeKey:(NSNotification *)note {
  [self updateCursor];
  [self emit:DW_FOCUS a:1 b:0 text:NULL];
}
- (void)windowDidResignKey:(NSNotification *)note {
  [self updateCursor];
  [self emit:DW_FOCUS a:0 b:0 text:NULL];
}
- (void)windowDidMiniaturize:(NSNotification *)note {
  [self emit:DW_MINIMIZED a:1 b:0 text:NULL];
}
- (void)windowDidDeminiaturize:(NSNotification *)note {
  [self emit:DW_MINIMIZED a:0 b:0 text:NULL];
}
- (void)windowDidChangeOcclusionState:(NSNotification *)note {
  [self emit:DW_OCCLUDED
           a:!(self.occlusionState & NSWindowOcclusionStateVisible)
           b:0
        text:NULL];
}
- (BOOL)windowShouldClose:(NSWindow *)sender {
  [self emit:DW_CLOSE a:0 b:0 text:NULL];
  return NO;
}
- (void)sendEvent:(NSEvent *)e {
  if (e.type == NSEventTypeKeyDown || e.type == NSEventTypeKeyUp) {
    BOOL down = e.type == NSEventTypeKeyDown;
    unsigned key = e.keyCode;
    NSString *text = e.characters;
    unichar c = text.length ? [text characterAtIndex:0] : 0;
    if (c >= 0xf718 && c <= 0xf71b)
      key = 128 + c - 0xf718;
    if (!down || !c || (c >= 0xf700 && c <= 0xf8ff))
      text = nil;
    else if (e.modifierFlags &
             (NSEventModifierFlagCommand | NSEventModifierFlagControl))
      text = e.charactersIgnoringModifiers;
    else if (key == 51)
      text = @"\b";
    else if (key == 117)
      text = @"\x7f";
    [self emit:DW_KEY
             a:key
             b:down ? (e.isARepeat ? 3 : 1) : 0
          text:text.UTF8String];
    return;
  }
  if (e.type == NSEventTypeFlagsChanged) {
    // Device-dependent bits distinguish the left and right modifiers.
    static const NSUInteger mask[] = {
        0x10, 0x08, 0x02,   NSEventModifierFlagCapsLock, 0x20, 0x01,
        0x04, 0x40, 0x2000, NSEventModifierFlagFunction};
    if (e.keyCode >= 54 && e.keyCode <= 63)
      [self emit:DW_KEY
               a:e.keyCode
               b:!!(e.modifierFlags & mask[e.keyCode - 54])
            text:NULL];
    return;
  }
  [super sendEvent:e];
}
- (void)restoreMode {
  if (!_previous)
    return;
  CGDisplaySetDisplayMode(_captured, _previous, NULL);
  CGDisplayModeRelease(_previous);
  CGDisplayRelease(_captured);
  _previous = NULL;
}
- (void)applyFull {
  if (!_transition &&
      _wantFull != !!(self.styleMask & NSWindowStyleMaskFullScreen)) {
    _transition = YES;
    [self toggleFullScreen:nil];
  }
}
- (void)setMode:(int)kind
        display:(CGDirectDisplayID)display
           mode:(uint32_t)identifier {
  [self restoreMode];
  if (kind && display && screenID(self.screen) != display) {
    NSScreen *screen = findScreen(display);
    [self setFrameOrigin:screen.frame.origin];
  }
  if (kind == 2) {
    CFArrayRef modes = CGDisplayCopyAllDisplayModes(display, NULL);
    if (modes) {
      for (CFIndex i = 0; i < CFArrayGetCount(modes); i++) {
        CGDisplayModeRef mode =
            (CGDisplayModeRef)CFArrayGetValueAtIndex(modes, i);
        if ((uint32_t)CGDisplayModeGetIODisplayModeID(mode) != identifier)
          continue;
        CGDisplayModeRef prev = CGDisplayCopyDisplayMode(display);
        if (prev && CGDisplayCapture(display) == kCGErrorSuccess) {
          _previous = prev;
          _captured = display;
          if (CGDisplaySetDisplayMode(display, mode, NULL) != kCGErrorSuccess)
            [self restoreMode];
        } else if (prev)
          CGDisplayModeRelease(prev);
        break;
      }
      CFRelease(modes);
    }
  }
  _wantFull = kind != 0;
  [self applyFull];
}
- (void)windowWillEnterFullScreen:(NSNotification *)note {
  if (!_transition)
    _wantFull = YES;
  _transition = YES;
}
- (void)windowWillExitFullScreen:(NSNotification *)note {
  if (!_transition)
    _wantFull = NO;
  _transition = YES;
}
- (void)windowDidEnterFullScreen:(NSNotification *)note {
  _transition = NO;
  if (_wantFull)
    [self emit:DW_FULLSCREEN a:1 b:0 text:NULL];
  [self applyFull];
}
- (void)windowDidExitFullScreen:(NSNotification *)note {
  _transition = NO;
  if (!_wantFull) {
    [self restoreMode];
    [self emit:DW_FULLSCREEN a:0 b:0 text:NULL];
  }
  [self applyFull];
}
- (void)windowDidFailToEnterFullScreen:(NSWindow *)window {
  _transition = _wantFull = NO;
  [self restoreMode];
  [self emit:DW_FULLSCREEN a:0 b:0 text:NULL];
}
- (void)windowDidFailToExitFullScreen:(NSWindow *)window {
  _transition = NO;
  _wantFull = YES;
  [self emit:DW_FULLSCREEN a:1 b:0 text:NULL];
}
@end

@interface DWApplicationDelegate : NSObject <NSApplicationDelegate>
@end
@implementation DWApplicationDelegate
- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)app {
  for (NSWindow *w in app.windows)
    if ([w isKindOfClass:DWWindow.class])
      [(DWWindow *)w emit:DW_CLOSE a:0 b:0 text:NULL];
  return NSTerminateCancel;
}
- (void)applicationDidChangeScreenParameters:(NSNotification *)notification {
  for (NSWindow *w in NSApp.windows)
    if ([w isKindOfClass:DWWindow.class]) {
      [(DWWindow *)w emit:DW_OUTPUTS a:0 b:0 text:NULL];
      break;
    }
}
@end

static void *open_server(void) {
  @autoreleasepool {
    NSApplication *app = [NSApplication sharedApplication];
    [app setActivationPolicy:NSApplicationActivationPolicyRegular];
    DWApplicationDelegate *delegate = [DWApplicationDelegate new];
    app.delegate = delegate;
    if (!app.mainMenu) {
      NSMenu *bar = [NSMenu new];
      NSMenuItem *item = [NSMenuItem new];
      [bar addItem:item];
      NSMenu *menu = [NSMenu new];
      [menu addItemWithTitle:@"Hide Deadsync"
                      action:@selector(hide:)
               keyEquivalent:@"h"];
      [menu addItem:[NSMenuItem separatorItem]];
      [menu addItemWithTitle:@"Quit Deadsync"
                      action:@selector(terminate:)
               keyEquivalent:@"q"];
      item.submenu = menu;
      app.mainMenu = bar;
    }
    [app finishLaunching];
    [app activateIgnoringOtherApps:YES];
    return (__bridge_retained void *)delegate;
  }
}
static void on_main(dispatch_block_t block) {
  if (NSThread.isMainThread)
    block();
  else
    dispatch_async(dispatch_get_main_queue(), block);
}
static void close_server(void *ptr) {
  DWApplicationDelegate *delegate =
      (__bridge_transfer DWApplicationDelegate *)ptr;
  on_main(^{
    if (NSApp.delegate == delegate)
      NSApp.delegate = nil;
  });
}
static bool command(void *ptr, int cmd, int64_t a, int64_t b, int64_t c) {
  @autoreleasepool {
    DWWindow *w = (__bridge DWWindow *)ptr;
    switch (cmd) {
    case DW_RESIZE:
      [w setContentSize:NSMakeSize(a / w.scale, b / w.scale)];
      [w geometry];
      break;
    case DW_MOVE:
      [w setFrameTopLeftPoint:NSMakePoint(
                                  a / w.scale,
                                  NSMaxY(NSScreen.screens.firstObject.frame) -
                                      b / w.scale)];
      [w geometry];
      break;
    case DW_MINIMIZE:
      if (a)
        [w miniaturize:nil];
      else
        [w deminiaturize:nil];
      break;
    case DW_VISIBLE:
      if (a)
        [w makeKeyAndOrderFront:nil];
      else
        [w orderOut:nil];
      break;
    case DW_TRANSPARENT:
      w.opaque = !a;
      w.backgroundColor =
          a ? NSColor.clearColor : NSColor.windowBackgroundColor;
      break;
    case DW_CURSOR:
      w.hideCursor = !a;
      [w updateCursor];
      break;
    case DW_MODE:
      [w setMode:(int)a display:(CGDirectDisplayID)b mode:(uint32_t)c];
      break;
    default:
      break;
    }
  }
  return false;
}
static bool create(void *server, void *state, const DWOptions *o,
                   DWHandles *out) {
  (void)server;
  @autoreleasepool {
    NSScreen *screen = findScreen(o->monitor);
    CGFloat scale = o->low_dpi ? 1 : screen.backingScaleFactor;
    if (scale <= 0)
      return false;
    NSRect rect = NSMakeRect(0, 0, o->width / scale, o->height / scale);
    NSWindowStyleMask style = NSWindowStyleMaskTitled |
                              NSWindowStyleMaskClosable |
                              NSWindowStyleMaskMiniaturizable;
    if (o->resizable)
      style |= NSWindowStyleMaskResizable;
    DWWindow *w = [[DWWindow alloc] initWithContentRect:rect
                                              styleMask:style
                                                backing:NSBackingStoreBuffered
                                                  defer:NO
                                                 screen:screen];
    if (!w)
      return false;
    w.releasedWhenClosed = NO;
    w.lowDpi = o->low_dpi;
    w.title = [NSString stringWithUTF8String:o->title];
    w.collectionBehavior = NSWindowCollectionBehaviorFullScreenPrimary;
    DWView *view = [[DWView alloc] initWithFrame:rect];
    view.wantsBestResolutionOpenGLSurface = !o->low_dpi;
    w.contentView = view;
    [w makeFirstResponder:view];
    [w attach:state];
    w.delegate = w;
    void *handle = (__bridge void *)w;
    if (o->positioned)
      command(handle, DW_MOVE, o->x, o->y, 0);
    else
      [w center];
    if (o->transparent)
      command(handle, DW_TRANSPARENT, 1, 0, 0);
    if (o->visible)
      [w makeKeyAndOrderFront:nil];
    if (o->fullscreen)
      command(handle, DW_MODE, o->fullscreen, o->monitor, o->mode);
    [w geometry];
    *out = (DWHandles){(__bridge_retained void *)w, NULL,
                       (uintptr_t)(__bridge void *)view, 0, 0};
    return true;
  }
}
static void destroy(void *ptr) {
  DWWindow *w = (__bridge_transfer DWWindow *)ptr;
  // The render thread can release the final handle after the event loop exits.
  [w attach:NULL];
  on_main(^{
    @autoreleasepool {
      w.delegate = nil;
      w.hideCursor = NO;
      [w updateCursor];
      [w restoreMode];
      [w close];
    }
  });
}
void dw_wake(void) {
  @autoreleasepool {
    NSEvent *e = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                    location:NSZeroPoint
                               modifierFlags:0
                                   timestamp:0
                                windowNumber:0
                                     context:nil
                                     subtype:0
                                       data1:0
                                       data2:0];
    [NSApp postEvent:e atStart:NO];
  }
}
static int pump(void *ptr, int fd, int64_t ns) {
  (void)ptr;
  (void)fd;
  @autoreleasepool {
    NSDate *until = ns < 0 ? NSDate.distantFuture
                    : ns   ? [NSDate dateWithTimeIntervalSinceNow:ns / 1e9]
                           : NSDate.distantPast;
    for (;;) {
      NSEvent *e = [NSApp nextEventMatchingMask:NSEventMaskAny
                                      untilDate:until
                                         inMode:NSDefaultRunLoopMode
                                        dequeue:YES];
      if (!e)
        break;
      [NSApp sendEvent:e];
      until = NSDate.distantPast;
    }
    [NSApp updateWindows];
  }
  return 0;
}
const DWApi dw_appkit = {open_server, close_server, outputs, create,
                         destroy,     command,      pump};
