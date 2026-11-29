// FluxMusic.saver: a ScreenSaverView whose CAMetalLayer the Rust side (libflux_saver_mac.a) draws Flux Music into.
#import <ScreenSaver/ScreenSaver.h>
#import <QuartzCore/CAMetalLayer.h>

typedef struct Saver Saver;
extern Saver *fxm_new(void *layer, uint32_t width, uint32_t height, double scale);
extern int32_t fxm_frame(Saver *s, uint32_t width, uint32_t height, double scale);
extern void fxm_free(Saver *s);

@interface FluxMusicView : ScreenSaverView
@end

@implementation FluxMusicView {
    Saver *_saver;
    BOOL _music;
}

- (instancetype)initWithFrame:(NSRect)frame isPreview:(BOOL)isPreview {
    if ((self = [super initWithFrame:frame isPreview:isPreview])) {
        self.wantsLayer = YES;
        [self setAnimationTimeInterval:1.0 / 60.0];
        // Monterey's legacyScreenSaver keeps running after the saver ends and never calls stopAnimation:
        // leave when the system says the screensaver stops, so no hidden Flux keeps the GPU busy.
        [[NSDistributedNotificationCenter defaultCenter] addObserverForName:@"com.apple.screensaver.willstop"
                                                                     object:nil
                                                                      queue:nil
                                                                 usingBlock:^(NSNotification *n) { exit(0); }];
    }
    return self;
}

- (CALayer *)makeBackingLayer {
    CAMetalLayer *layer = [CAMetalLayer layer];
    layer.backgroundColor = NSColor.blackColor.CGColor;
    return layer;
}

- (CGFloat)scale {
    return self.window ? self.window.backingScaleFactor : NSScreen.mainScreen.backingScaleFactor;
}

- (NSSize)pixels {
    CGFloat s = [self scale];
    return NSMakeSize(self.bounds.size.width * s, self.bounds.size.height * s);
}

- (void)startAnimation {
    [super startAnimation];
    if (_saver) return;
    CAMetalLayer *layer = (CAMetalLayer *)self.layer;
    layer.contentsScale = [self scale];
    NSSize px = [self pixels];
    layer.drawableSize = px;
    _saver = fxm_new((__bridge void *)layer, (uint32_t)px.width, (uint32_t)px.height, [self scale]);
    if (!_saver) NSLog(@"FluxMusic: no Metal GPU");
}

- (void)stopAnimation {
    [super stopAnimation];
    fxm_free(_saver);
    _saver = NULL;
}

- (void)animateOneFrame {
    if (!_saver) return;
    NSSize px = [self pixels];
    ((CAMetalLayer *)self.layer).drawableSize = px;
    BOOL music = fxm_frame(_saver, (uint32_t)px.width, (uint32_t)px.height, [self scale]) != 0;
    if (music != _music) {
        _music = music;
        NSLog(@"FluxMusic: music %@", music ? @"on" : @"off"); // the network test reads this from the system log
    }
}

- (BOOL)hasConfigureSheet {
    return NO;
}

@end
