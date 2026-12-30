#include "thumb_crop.h"

#include <math.h>

double tfm_content_rect_scale(
    double image_px,
    double requested_size,
    double requested_scale
) {
    double requested_px = requested_size * requested_scale;
    if (!isfinite(image_px) || !isfinite(requested_px) || image_px <= 0.0 || requested_px <= 0.0) {
        return 1.0;
    }
    return image_px / requested_px;
}

TfmPixelRect tfm_content_rect_to_pixels(
    double content_x,
    double content_y,
    double content_w,
    double content_h,
    double image_w,
    double image_h,
    double requested_size,
    double requested_scale
) {
    TfmPixelRect out = {0, 0, 0, 0, 0};
    if (image_w <= 0.0 || image_h <= 0.0 || content_w <= 0.0 || content_h <= 0.0) {
        return out;
    }

    double scale_x = tfm_content_rect_scale(image_w, requested_size, requested_scale);
    double scale_y = tfm_content_rect_scale(image_h, requested_size, requested_scale);

    // Top-left origin, y grows downward. No flip: CGImageCreateWithImageInRect
    // uses the same origin as the first pixel of the image data.
    double x = content_x * scale_x;
    double y = content_y * scale_y;
    double w = content_w * scale_x;
    double h = content_h * scale_y;

    if (x < 0.0) {
        w += x;
        x = 0.0;
    }
    if (y < 0.0) {
        h += y;
        y = 0.0;
    }
    if (x + w > image_w) {
        w = image_w - x;
    }
    if (y + h > image_h) {
        h = image_h - y;
    }
    if (w < 2.0 || h < 2.0) {
        return out;
    }

    out.x = x;
    out.y = y;
    out.width = w;
    out.height = h;
    out.valid = 1;
    return out;
}
