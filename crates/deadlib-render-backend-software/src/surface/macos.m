// The root layer belongs to the window. Mirror fractional bounds and backing
// scale directly, since the autoresizing mask rounds some fractional bounds.
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#include <stdbool.h>

@interface DeadSyncSoftwareLayerObserver : NSObject {
@public
    CALayer *root;
    CALayer *layer;
    CGColorSpaceRef colorSpace;
}
@end

@implementation DeadSyncSoftwareLayerObserver
- (void)observeValueForKeyPath:(NSString *)keyPath ofObject:(id)object
                       change:(NSDictionary *)change context:(void *)context {
    (void)object;
    (void)context;
    id value = change[NSKeyValueChangeNewKey];
    if (!value)
        return;
    if ([keyPath isEqualToString:@"contentsScale"])
        layer.contentsScale = [value doubleValue];
    else if ([keyPath isEqualToString:@"bounds"])
        layer.frame = [value rectValue];
}

- (void)dealloc {
    if (colorSpace)
        CGColorSpaceRelease(colorSpace);
}
@end

int deadlib_layer_create(void *rawView, void **out) {
    NSView *view = (__bridge NSView *)rawView;
    view.wantsLayer = YES;
    CALayer *root = view.layer;
    if (!root)
        return 0;
    CALayer *layer = [CALayer new];
    [root addSublayer:layer];
    layer.anchorPoint = CGPointZero;
    layer.geometryFlipped = YES;
    layer.contentsGravity = kCAGravityTopLeft;

    DeadSyncSoftwareLayerObserver *state = [DeadSyncSoftwareLayerObserver new];
    state->root = root;
    state->layer = layer;
    state->colorSpace = CGColorSpaceCreateDeviceRGB();
    if (!state->colorSpace) {
        [layer removeFromSuperlayer];
        return -1;
    }
    NSKeyValueObservingOptions options = NSKeyValueObservingOptionNew | NSKeyValueObservingOptionInitial;
    [root addObserver:state forKeyPath:@"contentsScale" options:options context:NULL];
    [root addObserver:state forKeyPath:@"bounds" options:options context:NULL];
    *out = (__bridge_retained void *)state;
    return 1;
}

// The observer owns this layer across the synchronous transaction.
static inline void publish(__unsafe_unretained CALayer *layer, CGImageRef image) {
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    layer.contents = (__bridge id)image;
    [CATransaction commit];
}

int deadlib_layer_present(void *rawState, size_t width, size_t height,
                          const void *pixels, size_t bytes, CGDataProviderReleaseDataCallback release) {
    __unsafe_unretained DeadSyncSoftwareLayerObserver *state =
        (__bridge DeadSyncSoftwareLayerObserver *)rawState;
    CGDataProviderRef data = CGDataProviderCreateWithData(NULL, pixels, bytes, release);
    if (!data)
        return -1;
    CGImageRef image = CGImageCreate(width, height, 8, 32, width * 4, state->colorSpace,
                                    kCGImageAlphaNoneSkipFirst | kCGBitmapByteOrder32Little,
                                    data, NULL, false, kCGRenderingIntentDefault);
    bool created = image != NULL;
    if (image) {
        publish(state->layer, image);
        CGImageRelease(image);
    }
    CGDataProviderRelease(data);
    return created;
}

void deadlib_layer_destroy(void *rawState) {
    DeadSyncSoftwareLayerObserver *state = (__bridge_transfer DeadSyncSoftwareLayerObserver *)rawState;
    [state->root removeObserver:state forKeyPath:@"contentsScale"];
    [state->root removeObserver:state forKeyPath:@"bounds"];
    [state->layer removeFromSuperlayer];
}
