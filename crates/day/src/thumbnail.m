// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>

void day_subsample_image(const uint8_t *bytes, size_t len, int side, void *out,
                   void (*accept)(void *,const uint8_t *,size_t)) {
    @autoreleasepool {
        NSData *input = [NSData dataWithBytesNoCopy:(void *)bytes length:len freeWhenDone:NO];
        CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)input, NULL);
        if (!source) return;
        NSDictionary *opts = @{
            (__bridge NSString *)kCGImageSourceCreateThumbnailFromImageAlways: @YES,
            (__bridge NSString *)kCGImageSourceCreateThumbnailWithTransform: @YES,
            (__bridge NSString *)kCGImageSourceThumbnailMaxPixelSize: @(side)
        };
        CGImageRef image = CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)opts);
        CFRelease(source);
        if (!image) return;
        NSMutableData *result = [NSMutableData data];
        CGImageDestinationRef dest = CGImageDestinationCreateWithData(
            (__bridge CFMutableDataRef)result, CFSTR("public.png"), 1, NULL);
        if (dest) {
            CGImageDestinationAddImage(dest, image, NULL);
            if (CGImageDestinationFinalize(dest) && result.length) accept(out, result.bytes, result.length);
            CFRelease(dest);
        }
        CGImageRelease(image);
    }
}
