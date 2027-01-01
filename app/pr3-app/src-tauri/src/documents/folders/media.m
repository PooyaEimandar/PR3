// Offline Apple search features. Never follow external media references.
#import <AVFoundation/AVFoundation.h>
#import <ImageIO/ImageIO.h>
#import <NaturalLanguage/NaturalLanguage.h>
#import <Vision/Vision.h>

size_t pr3_sentence(const uint8_t *bytes, size_t size, float *vector, size_t capacity) {
    @autoreleasepool {
        if (@available(macOS 11, iOS 14, *)) {
            static NLEmbedding *model;
            static dispatch_once_t once;
            dispatch_once(&once, ^{
                model = [NLEmbedding sentenceEmbeddingForLanguage:NLLanguageEnglish];
            });
            NSString *text = [[NSString alloc] initWithBytes:bytes length:size encoding:NSUTF8StringEncoding];
            @synchronized(model) {
                if (text && model && model.dimension <= capacity && [model getVector:vector forString:text])
                    return model.dimension;
            }
        }
        return 0;
    }
}

static NSString *describe(CGImageRef frame) {
    if (@available(macOS 10.15, iOS 13, *)) {
        VNRecognizeTextRequest *ocr = [VNRecognizeTextRequest new];
        ocr.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
        VNClassifyImageRequest *labels = [VNClassifyImageRequest new];
        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:frame options:@{}];
        if (![handler performRequests:@[ocr, labels] error:nil]) return @"";
        NSMutableArray *parts = [NSMutableArray array];
        for (VNClassificationObservation *item in labels.results) {
            if (item.confidence >= 0.15 && parts.count < 10)
                [parts addObject:[item.identifier stringByReplacingOccurrencesOfString:@"_" withString:@" "]];
        }
        NSMutableString *output = [NSMutableString string];
        if (parts.count) [output appendFormat:@"Possible subjects: %@\n", [parts componentsJoinedByString:@", "]];
        for (VNRecognizedTextObservation *line in ocr.results) {
            VNRecognizedText *best = [line topCandidates:1].firstObject;
            if (best.string.length && best.confidence >= 0.3) [output appendFormat:@"%@\n", best.string];
            if (output.length >= 8192) break;
        }
        return output;
    }
    return @"";
}

// Re-encode pixels only. No EXIF, GPS, filename or audio crosses a pairing.
static NSString *previewJPEG(CGImageRef image) {
    NSMutableData *data = [NSMutableData data];
    CGImageDestinationRef dest = CGImageDestinationCreateWithData(
        (__bridge CFMutableDataRef)data, CFSTR("public.jpeg"), 1, NULL);
    if (!dest) return @"";
    NSDictionary *options = @{(id)kCGImageDestinationLossyCompressionQuality:@0.8};
    CGImageDestinationAddImage(dest, image, (__bridge CFDictionaryRef)options);
    BOOL ok = CGImageDestinationFinalize(dest);
    CFRelease(dest);
    return ok ? [data base64EncodedStringWithOptions:0] : @"";
}

char *pr3_image_description(const uint8_t *bytes, size_t size, bool preview) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:size freeWhenDone:NO];
        CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
        if (!source) return NULL;
        NSDictionary *options = @{(id)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
                                  (id)kCGImageSourceCreateThumbnailWithTransform:@YES,
                                  (id)kCGImageSourceThumbnailMaxPixelSize:@(preview ? 896 : 2048)};
        CGImageRef frame = CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options);
        CFRelease(source);
        if (!frame) return NULL;
        NSString *result = preview ? previewJPEG(frame) : describe(frame);
        CGImageRelease(frame);
        return strdup(result.UTF8String);
    }
}

// The scan already runs on a blocking worker. The synchronous AVFoundation
// APIs also support older deployment targets.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
char *pr3_video_description(const char *path, void *context, bool (*active)(void *), bool preview) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url options:@{
            AVURLAssetReferenceRestrictionsKey:@(AVAssetReferenceRestrictionForbidAll)
        }];
        double duration = CMTimeGetSeconds(asset.duration);
        if (!isfinite(duration) || duration <= 0 || duration > 86400) return NULL;
        AVAssetImageGenerator *gen = [[AVAssetImageGenerator alloc] initWithAsset:asset];
        gen.appliesPreferredTrackTransform = YES;
        gen.maximumSize = preview ? CGSizeMake(352, 352) : CGSizeMake(1280, 1280);
        gen.requestedTimeToleranceBefore = gen.requestedTimeToleranceAfter = CMTimeMake(1, 2);
        int count = MIN(12, MAX(1, (int)ceil(duration / 3)));
        NSMutableString *output = [NSMutableString string];
        for (int i = 0; i < count && active(context); i++) {
            @autoreleasepool {
                CMTime when = CMTimeMakeWithSeconds(duration * (i + 0.5) / count, 600);
                CMTime actual = kCMTimeInvalid;
                CGImageRef frame = [gen copyCGImageAtTime:when actualTime:&actual error:nil];
                if (!frame) continue;
                NSString *text = preview ? previewJPEG(frame) : describe(frame);
                CGImageRelease(frame);
                if (preview && text.length) [output appendFormat:@"%@\n", text];
                else if (text.length) [output appendFormat:@"Frame at %.1f s\n%@\n", CMTimeGetSeconds(actual), text];
            }
        }
        return strdup(output.UTF8String);
    }
}
#pragma clang diagnostic pop

void pr3_free_description(char *value) { free(value); }
