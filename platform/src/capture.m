// ScreenCaptureKit only runs for the lifetime of an explicitly approved session.
#import <Foundation/Foundation.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <CoreImage/CoreImage.h>
#import <ImageIO/ImageIO.h>

API_AVAILABLE(macos(12.3))
@interface RemoteDisplay : NSObject <SCStreamOutput, SCStreamDelegate> {
    id _latest;
    BOOL _ended;
    CGEventSourceRef _source;
    CGColorSpaceRef _space;
    NSTimeInterval _clickTime;
    CGPoint _clickLocation;
    CGMouseButton _clickButton;
    int _clicks;
}
@property (nonatomic) SCStream *stream;
@property (nonatomic) CIContext *encoder;
@property (nonatomic) NSData *encodedFrame;
@property (nonatomic) CGDirectDisplayID display;
@property (nonatomic) CGRect bounds;
@property (nonatomic) BOOL control;
- (BOOL)nextFrame;
- (void)processSample:(CMSampleBufferRef)sample;
- (BOOL)post:(CGEventRef)event;
@end

@implementation RemoteDisplay
- (instancetype)init {
    self = [super init];
    if (self) {
        _encoder = [CIContext contextWithOptions:@{ kCIContextCacheIntermediates: @NO }];
        _space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        if (!_space || !_encoder) return nil;
    }
    return self;
}

- (void)dealloc {
    if (_source) CFRelease(_source);
    if (_space) CGColorSpaceRelease(_space);
}

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    @synchronized (self) { _ended = YES; _latest = nil; }
}

- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sample
        ofType:(SCStreamOutputType)type {
    if (type == SCStreamOutputTypeScreen) [self processSample:sample];
}

- (void)processSample:(CMSampleBufferRef)sample {
    if (!CMSampleBufferIsValid(sample)) return;
    NSArray *entries = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample, false);
    NSNumber *status = entries.firstObject[SCStreamFrameInfoStatus];
    if (!status || status.integerValue == SCFrameStatusIdle) return;

    @synchronized (self) {
        if (_ended) return;
        if (status.integerValue == SCFrameStatusComplete) {
            // Keep only the newest surface. Encoding is paced by the Rust worker.
            _latest = (__bridge id)CMSampleBufferGetImageBuffer(sample);
        } else if (status.integerValue == SCFrameStatusStopped ||
                   status.integerValue == SCFrameStatusBlank ||
                   status.integerValue == SCFrameStatusSuspended) {
            _ended = YES;
            _latest = nil;
        }
    }
}

- (BOOL)nextFrame {
    id buffer;
    @synchronized (self) {
        if (_ended) return NO;
        buffer = _latest;
        _latest = nil;
    }
    _encodedFrame = nil;
    if (!buffer) return YES;
    CIImage *image = [CIImage imageWithCVPixelBuffer:(__bridge CVPixelBufferRef)buffer];
    _encodedFrame = [_encoder JPEGRepresentationOfImage:image colorSpace:_space
        options:@{(__bridge NSString *)kCGImageDestinationLossyCompressionQuality: @0.68}];
    return _encodedFrame.length != 0;
}

- (BOOL)start:(size_t)maxEdge control:(BOOL)control {
    if (control) {
        _source = CGEventSourceCreate(kCGEventSourceStatePrivate);
        if (!_source) return NO;
        _control = YES;
    }

    __block SCDisplay *target = nil;
    __block BOOL started = NO;
    dispatch_semaphore_t found = dispatch_semaphore_create(0);
    CGDirectDisplayID main = CGMainDisplayID();
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, NSError *err) {
            for (SCDisplay *d in err ? nil : content.displays) {
                if (d.displayID == main) { target = d; break; }
            }
            dispatch_semaphore_signal(found);
        }];
    if (dispatch_semaphore_wait(found, dispatch_time(DISPATCH_TIME_NOW, 6 * NSEC_PER_SEC)) ||
        !target || target.width <= 0 || target.height <= 0) return NO;
    _display = target.displayID;
    _bounds = CGDisplayBounds(_display);

    SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:target excludingWindows:@[]];
    SCStreamConfiguration *config = [SCStreamConfiguration new];
    double scale = MIN(1.0, (double)maxEdge / MAX(target.width, target.height));
    config.width = MAX(1, floor(target.width * scale));
    config.height = MAX(1, floor(target.height * scale));
    config.pixelFormat = kCVPixelFormatType_32BGRA;
    config.showsCursor = YES;
    config.minimumFrameInterval = CMTimeMake(1, 20);
    config.queueDepth = 4;
    _stream = [[SCStream alloc] initWithFilter:filter configuration:config delegate:self];
    dispatch_queue_t queue = dispatch_queue_create("remote.capture", DISPATCH_QUEUE_SERIAL);
    if (![_stream addStreamOutput:self type:SCStreamOutputTypeScreen sampleHandlerQueue:queue
            error:NULL]) return NO;
    dispatch_semaphore_t ready = dispatch_semaphore_create(0);
    [_stream startCaptureWithCompletionHandler:^(NSError *err) {
        started = err == nil;
        dispatch_semaphore_signal(ready);
    }];
    return dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 6 * NSEC_PER_SEC)) == 0
        && started;
}

- (void)stop {
    @synchronized (self) { _ended = YES; _latest = nil; }
    [_stream removeStreamOutput:self type:SCStreamOutputTypeScreen error:NULL];
    [_stream stopCaptureWithCompletionHandler:nil];
    _stream = nil;
}

- (BOOL)post:(CGEventRef)event {
    if (!event) return NO;
    CGEventPost(kCGHIDEventTap, event);
    CFRelease(event);
    return YES;
}

- (BOOL)pointer:(int)action x:(double)x y:(double)y button:(uint8_t)button {
    static const CGEventType left[] = {kCGEventLeftMouseDragged, kCGEventLeftMouseDown, kCGEventLeftMouseUp};
    static const CGEventType right[] = {kCGEventRightMouseDragged, kCGEventRightMouseDown, kCGEventRightMouseUp};
    CGEventType type = (button == UINT8_MAX) ? kCGEventMouseMoved :
        (button == 2 ? right[action] : left[action]);
    CGMouseButton which = button == 2 ? kCGMouseButtonRight : kCGMouseButtonLeft;
    CGPoint pos = CGPointMake(_bounds.origin.x + round(x * (_bounds.size.width - 1)),
                              _bounds.origin.y + round(y * (_bounds.size.height - 1)));
    CGEventRef e = CGEventCreateMouseEvent(_source, type, pos, which);
    if (!e) return NO;
    if (action == 1) {
        NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
        BOOL repeat = which == _clickButton && now - _clickTime < 0.45 &&
            hypot(pos.x - _clickLocation.x, pos.y - _clickLocation.y) < 4;
        _clicks = repeat ? MIN(3, _clicks + 1) : 1;
        _clickLocation = pos;
        _clickTime = now;
        _clickButton = which;
    }
    if (action != 0) CGEventSetIntegerValueField(e, kCGMouseEventClickState, _clicks);
    return [self post:e];
}

- (BOOL)scroll:(int)dx dy:(int)dy {
    return [self post:CGEventCreateScrollWheelEvent2(_source, kCGScrollEventUnitPixel, 2, -dy, -dx, 0)];
}

- (BOOL)key:(CGKeyCode)code down:(BOOL)down string:(const UniChar *)text length:(size_t)length {
    CGEventRef e = CGEventCreateKeyboardEvent(_source, code, down);
    if (e && length) CGEventKeyboardSetUnicodeString(e, length, text);
    return [self post:e];
}
@end

// The Rust worker owns the retained object and calls no entry points concurrently.
// A failing constructor never leaves a live stream behind.
void *remote_mac_start(bool control, uint32_t maxEdge, int *failure) {
    @autoreleasepool {
        *failure = 1;
        if (@available(macOS 12.3, *)) {
            if (!CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess()) {
                *failure = 2;
                return NULL;
            }
            if (control && !CGPreflightPostEventAccess() && !CGRequestPostEventAccess()) {
                *failure = 3;
                return NULL;
            }
            RemoteDisplay *d = [RemoteDisplay new];
            if (![d start:maxEdge control:control]) {
                *failure = 4;
                [d stop];
                return NULL;
            }
            return (__bridge_retained void *)d;
        }
        return NULL;
    }
}

API_AVAILABLE(macos(12.3))
void remote_mac_stop(void *handle) {
    @autoreleasepool {
        RemoteDisplay *d = (__bridge_transfer RemoteDisplay *)handle;
        [d stop];
    }
}

API_AVAILABLE(macos(12.3))
bool remote_mac_capture(void *handle, const uint8_t **data, size_t *len) {
    @autoreleasepool {
        RemoteDisplay *d = (__bridge RemoteDisplay *)handle;
        if (d.display != CGMainDisplayID() || !CGRectEqualToRect(d.bounds, CGDisplayBounds(d.display)) ||
            ![d nextFrame]) return false;
        // The only writer of encodedFrame is this worker, not the SC callback.
        *data = d.encodedFrame.bytes;
        *len = d.encodedFrame.length;
        return true;
    }
}

API_AVAILABLE(macos(12.3))
bool remote_mac_pointer(void *handle, int action, double x, double y, uint8_t button) {
    @autoreleasepool {
        RemoteDisplay *d = (__bridge RemoteDisplay *)handle;
        return d.control && [d pointer:action x:x y:y button:button];
    }
}

API_AVAILABLE(macos(12.3))
bool remote_mac_scroll(void *handle, int dx, int dy) {
    @autoreleasepool {
        RemoteDisplay *d = (__bridge RemoteDisplay *)handle;
        return d.control && [d scroll:dx dy:dy];
    }
}

API_AVAILABLE(macos(12.3))
bool remote_mac_key(void *handle, uint16_t code, bool down, const uint16_t *text, size_t len) {
    @autoreleasepool {
        RemoteDisplay *d = (__bridge RemoteDisplay *)handle;
        return d.control && [d key:code down:down string:text length:len];
    }
}
