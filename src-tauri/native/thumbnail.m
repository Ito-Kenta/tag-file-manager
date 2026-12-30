#import "thumbnail.h"

#import <CoreGraphics/CoreGraphics.h>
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
          representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail |
                              QLThumbnailGenerationRequestRepresentationTypeLowQualityThumbnail];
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
