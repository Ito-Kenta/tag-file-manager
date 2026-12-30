#import "thumbnail.h"

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>

static NSMutableDictionary<NSNumber *, QLThumbnailGenerationRequest *> *gRequests;
static NSMutableSet<NSNumber *> *gCancelled;
static NSLock *gLock;

__attribute__((constructor)) static void ql_init(void) {
    gRequests = [NSMutableDictionary dictionary];
    gCancelled = [NSMutableSet set];
    gLock = [[NSLock alloc] init];
}

int ql_generate_thumbnail(
    const char *src_path,
    const char *dst_path,
    double size,
    double scale,
    uint64_t request_id
) {
    if (src_path == NULL || dst_path == NULL) {
        return 2;
    }

    @autoreleasepool {
        NSNumber *key = @(request_id);

        [gLock lock];
        [gCancelled removeObject:key];
        [gLock unlock];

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
          representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail |
                              QLThumbnailGenerationRequestRepresentationTypeLowQualityThumbnail];
        request.iconMode = NO;

        [gLock lock];
        gRequests[key] = request;
        BOOL alreadyCancelled = [gCancelled containsObject:key];
        [gLock unlock];

        if (alreadyCancelled) {
            [[QLThumbnailGenerator sharedGenerator] cancelRequest:request];
            [gLock lock];
            [gRequests removeObjectForKey:key];
            [gCancelled removeObject:key];
            [gLock unlock];
            return 1;
        }

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block int result = 2;

        [[QLThumbnailGenerator sharedGenerator]
            generateBestRepresentationForRequest:request
                               completionHandler:^(QLThumbnailRepresentation *representation, NSError *error) {
                                   [gLock lock];
                                   BOOL cancelled = [gCancelled containsObject:key];
                                   [gRequests removeObjectForKey:key];
                                   [gCancelled removeObject:key];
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

                                   NSString *parent = [dst stringByDeletingLastPathComponent];
                                   [[NSFileManager defaultManager] createDirectoryAtPath:parent
                                                            withIntermediateDirectories:YES
                                                                             attributes:nil
                                                                                  error:nil];

                                   NSURL *dstURL = [NSURL fileURLWithPath:dst isDirectory:NO];
                                   CGImageDestinationRef dest = CGImageDestinationCreateWithURL(
                                       (__bridge CFURLRef)dstURL, CFSTR("public.png"), 1, NULL);
                                   if (dest == NULL) {
                                       result = 2;
                                       dispatch_semaphore_signal(sem);
                                       return;
                                   }

                                   CGImageDestinationAddImage(dest, image, NULL);
                                   BOOL ok = CGImageDestinationFinalize(dest);
                                   CFRelease(dest);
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
    [gCancelled addObject:key];
    QLThumbnailGenerationRequest *request = gRequests[key];
    [gLock unlock];
    if (request != nil) {
        [[QLThumbnailGenerator sharedGenerator] cancelRequest:request];
    }
}

void ql_cancel_all_thumbnails(void) {
    [gLock lock];
    NSArray<NSNumber *> *keys = [gRequests allKeys];
    NSArray<QLThumbnailGenerationRequest *> *requests = [gRequests allValues];
    [gCancelled addObjectsFromArray:keys];
    [gLock unlock];

    QLThumbnailGenerator *generator = [QLThumbnailGenerator sharedGenerator];
    for (QLThumbnailGenerationRequest *request in requests) {
        [generator cancelRequest:request];
    }
}
