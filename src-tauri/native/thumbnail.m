#import "thumbnail.h"

#import <CoreGraphics/CoreGraphics.h>
#import <CoreImage/CoreImage.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>

static NSMutableDictionary<NSNumber *, QLThumbnailGenerationRequest *> *gRequests;
static NSMutableDictionary<NSNumber *, NSNumber *> *gRequestGeneration;
static NSMutableSet<NSNumber *> *gCancelledIds;
static NSLock *gLock;
static uint64_t gGeneration = 1;

__attribute__((constructor)) static void ql_init(void) {
    gRequests = [NSMutableDictionary dictionary];
    gRequestGeneration = [NSMutableDictionary dictionary];
    gCancelledIds = [NSMutableSet set];
    gLock = [[NSLock alloc] init];
}

static void ql_cancel_locked_requests(NSArray<QLThumbnailGenerationRequest *> *requests) {
    QLThumbnailGenerator *generator = [QLThumbnailGenerator sharedGenerator];
    for (QLThumbnailGenerationRequest *request in requests) {
        [generator cancelRequest:request];
    }
}

static BOOL tfm_orientation_swaps_axes(int orientation) {
    return orientation >= 5 && orientation <= 8;
}

static int tfm_read_orientation(NSURL *url, size_t *pixelWidth, size_t *pixelHeight) {
    if (pixelWidth) {
        *pixelWidth = 0;
    }
    if (pixelHeight) {
        *pixelHeight = 0;
    }
    CGImageSourceRef source = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
    if (source == NULL) {
        return 1;
    }
    int orientation = 1;
    CFDictionaryRef props = CGImageSourceCopyPropertiesAtIndex(source, 0, NULL);
    if (props != NULL) {
        CFNumberRef orientRef = CFDictionaryGetValue(props, kCGImagePropertyOrientation);
        if (orientRef != NULL) {
            CFNumberGetValue(orientRef, kCFNumberIntType, &orientation);
        }
        CFNumberRef widthRef = CFDictionaryGetValue(props, kCGImagePropertyPixelWidth);
        CFNumberRef heightRef = CFDictionaryGetValue(props, kCGImagePropertyPixelHeight);
        if (pixelWidth && widthRef != NULL) {
            int width = 0;
            CFNumberGetValue(widthRef, kCFNumberIntType, &width);
            *pixelWidth = width > 0 ? (size_t)width : 0;
        }
        if (pixelHeight && heightRef != NULL) {
            int height = 0;
            CFNumberGetValue(heightRef, kCFNumberIntType, &height);
            *pixelHeight = height > 0 ? (size_t)height : 0;
        }
        CFRelease(props);
    }
    CFRelease(source);
    if (orientation < 1 || orientation > 8) {
        return 1;
    }
    return orientation;
}

static CGImageRef tfm_crop_content(CGImageRef image, CGRect contentRect) {
    if (image == NULL) {
        return NULL;
    }
    size_t width = CGImageGetWidth(image);
    size_t height = CGImageGetHeight(image);
    if (width == 0 || height == 0) {
        return CGImageRetain(image);
    }
    CGRect bounds = CGRectMake(0, 0, (CGFloat)width, (CGFloat)height);
    CGRect normalized = contentRect;
    CGFloat maxX = CGRectGetMaxX(contentRect);
    CGFloat maxY = CGRectGetMaxY(contentRect);
    // contentRect may be reported in points while CGImage is in pixels.
    if (maxX > 1.0 && maxY > 1.0 && maxX < (CGFloat)width * 0.7 && maxY < (CGFloat)height * 0.7) {
        CGFloat scaleX = (CGFloat)width / MAX(maxX, 1.0);
        CGFloat scaleY = (CGFloat)height / MAX(maxY, 1.0);
        CGFloat scale = MIN(scaleX, scaleY);
        if (scale > 1.4 && scale < 3.1) {
            normalized = CGRectApplyAffineTransform(
                contentRect, CGAffineTransformMakeScale(scale, scale));
        }
    }
    CGRect crop = CGRectIntersection(normalized, bounds);
    if (CGRectIsEmpty(crop) || CGRectIsNull(crop)) {
        return CGImageRetain(image);
    }
    // Ignore tiny insets that are just antialiasing, but crop letterboxed Quick Look output.
    if (crop.size.width >= (CGFloat)width - 1.0 && crop.size.height >= (CGFloat)height - 1.0) {
        return CGImageRetain(image);
    }
    if (crop.size.width < 2.0 || crop.size.height < 2.0) {
        return CGImageRetain(image);
    }
    CGImageRef cropped = CGImageCreateWithImageInRect(image, crop);
    return cropped != NULL ? cropped : CGImageRetain(image);
}

static CGImageRef tfm_apply_orientation(CGImageRef image, int orientation) {
    if (image == NULL) {
        return NULL;
    }
    if (orientation <= 1 || orientation > 8) {
        return CGImageRetain(image);
    }
    CIImage *ciImage = [CIImage imageWithCGImage:image];
    ciImage = [ciImage imageByApplyingOrientation:orientation];
    CIContext *context = [CIContext contextWithOptions:nil];
    CGImageRef oriented = [context createCGImage:ciImage fromRect:ciImage.extent];
    return oriented != NULL ? oriented : CGImageRetain(image);
}

static BOOL tfm_is_portrait(size_t width, size_t height) {
    return height > width;
}

/// Quick Look usually orients thumbnails, but some JPEG/HEIC files still come back
/// in sensor orientation. Apply EXIF only when the thumbnail still matches the raw pixels.
static CGImageRef tfm_correct_thumbnail(CGImageRef image, NSURL *srcURL) {
    if (image == NULL) {
        return NULL;
    }
    size_t pixelWidth = 0;
    size_t pixelHeight = 0;
    int orientation = tfm_read_orientation(srcURL, &pixelWidth, &pixelHeight);
    size_t thumbWidth = CGImageGetWidth(image);
    size_t thumbHeight = CGImageGetHeight(image);
    if (orientation <= 1 || pixelWidth == 0 || pixelHeight == 0) {
        return CGImageRetain(image);
    }

    size_t orientedWidth = tfm_orientation_swaps_axes(orientation) ? pixelHeight : pixelWidth;
    size_t orientedHeight = tfm_orientation_swaps_axes(orientation) ? pixelWidth : pixelHeight;
    BOOL thumbPortrait = tfm_is_portrait(thumbWidth, thumbHeight);
    BOOL rawPortrait = tfm_is_portrait(pixelWidth, pixelHeight);
    BOOL orientedPortrait = tfm_is_portrait(orientedWidth, orientedHeight);

    BOOL shouldApply = NO;
    if (tfm_orientation_swaps_axes(orientation)) {
        shouldApply = (thumbPortrait == rawPortrait) && (thumbPortrait != orientedPortrait);
    }

    if (!shouldApply) {
        return CGImageRetain(image);
    }
    return tfm_apply_orientation(image, orientation);
}

static BOOL tfm_write_png(CGImageRef image, NSString *dst) {
    NSString *parent = [dst stringByDeletingLastPathComponent];
    [[NSFileManager defaultManager] createDirectoryAtPath:parent
                            withIntermediateDirectories:YES
                                             attributes:nil
                                                  error:nil];
    NSURL *dstURL = [NSURL fileURLWithPath:dst isDirectory:NO];
    CGImageDestinationRef dest = CGImageDestinationCreateWithURL(
        (__bridge CFURLRef)dstURL, CFSTR("public.png"), 1, NULL);
    if (dest == NULL) {
        return NO;
    }
    CGImageDestinationAddImage(dest, image, NULL);
    BOOL ok = CGImageDestinationFinalize(dest);
    CFRelease(dest);
    return ok;
}

void ql_set_generation(uint64_t generation) {
    [gLock lock];
    gGeneration = generation;
    NSArray<QLThumbnailGenerationRequest *> *requests = [gRequests allValues];
    [gRequests removeAllObjects];
    [gRequestGeneration removeAllObjects];
    [gLock unlock];
    ql_cancel_locked_requests(requests);
}

int ql_generate_thumbnail(
    const char *src_path,
    const char *dst_path,
    double size,
    double scale,
    uint64_t request_id,
    uint64_t generation
) {
    if (src_path == NULL || dst_path == NULL) {
        return 2;
    }

    @autoreleasepool {
        NSNumber *key = @(request_id);

        [gLock lock];
        BOOL stale = generation != gGeneration || [gCancelledIds containsObject:key];
        [gLock unlock];
        if (stale) {
            return 1;
        }

        NSString *src = [NSString stringWithUTF8String:src_path];
        NSString *dst = [NSString stringWithUTF8String:dst_path];
        if (src == nil || dst == nil) {
            return 2;
        }

        NSURL *srcURL = [NSURL fileURLWithPath:src isDirectory:NO];
        QLThumbnailGenerationRequest *request = [[QLThumbnailGenerationRequest alloc]
            initWithFileAtURL:srcURL
                         size:CGSizeMake(size, size)
                        scale:scale > 0 ? scale : 2.0
          representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail];
        request.iconMode = NO;

        [gLock lock];
        if (generation != gGeneration || [gCancelledIds containsObject:key]) {
            [gCancelledIds removeObject:key];
            [gLock unlock];
            return 1;
        }
        gRequests[key] = request;
        gRequestGeneration[key] = @(generation);
        [gLock unlock];

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block int result = 2;

        [[QLThumbnailGenerator sharedGenerator]
            generateBestRepresentationForRequest:request
                               completionHandler:^(QLThumbnailRepresentation *representation, NSError *error) {
                                   [gLock lock];
                                   NSNumber *registered = gRequestGeneration[key];
                                   BOOL cancelled = registered == nil || registered.unsignedLongLongValue != gGeneration ||
                                                    generation != gGeneration;
                                   [gRequests removeObjectForKey:key];
                                   [gRequestGeneration removeObjectForKey:key];
                                   [gLock unlock];

                                   if (cancelled) {
                                       result = 1;
                                       dispatch_semaphore_signal(sem);
                                       return;
                                   }

                                   if (representation == nil || error != nil) {
                                       result = 2;
                                       dispatch_semaphore_signal(sem);
                                       return;
                                   }

                                   CGImageRef image = representation.CGImage;
                                   if (image == NULL) {
                                       result = 2;
                                       dispatch_semaphore_signal(sem);
                                       return;
                                   }

                                   CGImageRef cropped = tfm_crop_content(image, representation.contentRect);
                                   CGImageRef corrected = tfm_correct_thumbnail(cropped, srcURL);
                                   BOOL ok = corrected != NULL && tfm_write_png(corrected, dst);
                                   if (corrected != NULL) {
                                       CGImageRelease(corrected);
                                   }
                                   if (cropped != NULL) {
                                       CGImageRelease(cropped);
                                   }
                                   result = ok ? 0 : 2;
                                   dispatch_semaphore_signal(sem);
                               }];

        dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
        return result;
    }
}

void ql_cancel_thumbnail(uint64_t request_id) {
    NSNumber *key = @(request_id);
    [gLock lock];
    [gCancelledIds addObject:key];
    QLThumbnailGenerationRequest *request = gRequests[key];
    [gRequests removeObjectForKey:key];
    [gRequestGeneration removeObjectForKey:key];
    [gLock unlock];
    if (request != nil) {
        [[QLThumbnailGenerator sharedGenerator] cancelRequest:request];
    }
}

void ql_cancel_all_thumbnails(void) {
    [gLock lock];
    NSArray<QLThumbnailGenerationRequest *> *requests = [gRequests allValues];
    [gRequests removeAllObjects];
    [gRequestGeneration removeAllObjects];
    [gLock unlock];
    ql_cancel_locked_requests(requests);
}
