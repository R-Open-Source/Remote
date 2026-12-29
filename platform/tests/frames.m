// In-memory ScreenCaptureKit-shaped buffers only. No live screen or event source.
#import "../src/capture.m"

static void push(RemoteDisplay *d, SCFrameStatus status, int width) {
    CVPixelBufferRef pixels = NULL;
    assert(!CVPixelBufferCreate(NULL, width, 216, kCVPixelFormatType_32BGRA, NULL, &pixels));
    CVPixelBufferLockBaseAddress(pixels, 0);
    memset(CVPixelBufferGetBaseAddress(pixels), 255, CVPixelBufferGetDataSize(pixels));
    CVPixelBufferUnlockBaseAddress(pixels, 0);
    CMVideoFormatDescriptionRef format = NULL;
    CMSampleBufferRef sample = NULL;
    CMSampleTimingInfo timing = { CMTimeMake(1, 20), kCMTimeZero, kCMTimeInvalid };
    assert(!CMVideoFormatDescriptionCreateForImageBuffer(NULL, pixels, &format));
    assert(!CMSampleBufferCreateReadyWithImageBuffer(NULL, pixels, format, &timing, &sample));
    NSArray *attachments = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample, true);
    NSMutableDictionary *info = attachments.firstObject;
    info[SCStreamFrameInfoStatus] = @(status);
    [d processSample:sample];
    CFRelease(sample);
    CFRelease(format);
    CVPixelBufferRelease(pixels);
}

int main(void) {
    @autoreleasepool {
        RemoteDisplay *d = [RemoteDisplay new];
        assert(d && [d nextFrame] && d.encodedFrame.length == 0);
        push(d, SCFrameStatusComplete, 192);
        push(d, SCFrameStatusComplete, 384);
        push(d, SCFrameStatusIdle, 384);
        assert([d nextFrame] && d.encodedFrame.length != 0);
        CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)d.encodedFrame, NULL);
        assert(source);
        CGImageRef image = CGImageSourceCreateImageAtIndex(source, 0, NULL);
        assert(image && CGImageGetWidth(image) == 384 && CGImageGetHeight(image) == 216);
        CGImageRelease(image);
        CFRelease(source);
        assert([d nextFrame] && d.encodedFrame.length == 0);
        push(d, SCFrameStatusComplete, 384);
        push(d, SCFrameStatusStopped, 384);
        assert(![d nextFrame]);
        [d stop];
        puts("Synthetic display, frame selection, JPEG round-trip and stop passed.");
    }
}
