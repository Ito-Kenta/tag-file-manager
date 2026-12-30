#import "fileinfo.h"

#import <Foundation/Foundation.h>
#include <sys/stat.h>

#ifndef SF_DATALESS
#define SF_DATALESS 0x40000000
#endif

int tfm_is_cloud_only(const char *path) {
    if (path == NULL) {
        return 0;
    }

    struct stat st;
    if (lstat(path, &st) == 0 && (st.st_flags & SF_DATALESS) != 0) {
        return 1;
    }

    @autoreleasepool {
        NSString *nsPath = [NSString stringWithUTF8String:path];
        if (nsPath == nil) {
            return 0;
        }
        NSURL *url = [NSURL fileURLWithPath:nsPath isDirectory:NO];

        NSNumber *ubiquitous = nil;
        if ([url getResourceValue:&ubiquitous forKey:NSURLIsUbiquitousItemKey error:nil] &&
            ubiquitous.boolValue) {
            NSString *status = nil;
            if ([url getResourceValue:&status
                               forKey:NSURLUbiquitousItemDownloadingStatusKey
                                error:nil]) {
                if ([status isEqualToString:NSURLUbiquitousItemDownloadingStatusNotDownloaded]) {
                    return 1;
                }
            }
        }

        // File Provider domains expose the same downloading status keys without reading content.
        NSString *status = nil;
        if ([url getResourceValue:&status
                           forKey:NSURLUbiquitousItemDownloadingStatusKey
                            error:nil]) {
            if ([status isEqualToString:NSURLUbiquitousItemDownloadingStatusNotDownloaded]) {
                return 1;
            }
        }
    }

    return 0;
}
