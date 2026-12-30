#ifndef TAG_FILE_MANAGER_THUMB_CROP_H
#define TAG_FILE_MANAGER_THUMB_CROP_H

#ifdef __cplusplus
extern "C" {
#endif

/// Scale that maps a Quick Look contentRect onto CGImage pixels.
/// requested pixel size is `requested_size * requested_scale`.
/// Returns `image_px / (requested_size * requested_scale)`, or 1 when inputs are invalid.
double tfm_content_rect_scale(
    double image_px,
    double requested_size,
    double requested_scale
);

typedef struct TfmPixelRect {
    double x;
    double y;
    double width;
    double height;
    int valid;
} TfmPixelRect;

/// Convert contentRect into a CGImage crop rectangle.
///
/// Origin: both Quick Look contentRect (as used here) and
/// CGImageCreateWithImageInRect treat (0, 0) as the top-left / first pixel of
/// the bitmap, with y increasing downward. This function does not flip Y.
///
/// Scale: each axis is multiplied by
/// `image_px / (requested_size * requested_scale)`.
TfmPixelRect tfm_content_rect_to_pixels(
    double content_x,
    double content_y,
    double content_w,
    double content_h,
    double image_w,
    double image_h,
    double requested_size,
    double requested_scale
);

#ifdef __cplusplus
}
#endif

#endif
