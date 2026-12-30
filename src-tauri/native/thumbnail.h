#ifndef TAG_FILE_MANAGER_THUMBNAIL_H
#define TAG_FILE_MANAGER_THUMBNAIL_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Generate a Quick Look thumbnail without reading the source file in this process.
/// Returns 0 on success, 1 if cancelled, 2 on failure.
int ql_generate_thumbnail(
    const char *src_path,
    const char *dst_path,
    double size,
    double scale,
    uint64_t request_id
);

void ql_cancel_thumbnail(uint64_t request_id);
void ql_cancel_all_thumbnails(void);

#ifdef __cplusplus
}
#endif

#endif
