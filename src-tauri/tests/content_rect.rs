#[repr(C)]
struct TfmPixelRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    valid: i32,
}

#[link(name = "tfm_thumb_crop", kind = "static")]
extern "C" {
    fn tfm_content_rect_scale(image_px: f64, requested_size: f64, requested_scale: f64) -> f64;
    fn tfm_content_rect_to_pixels(
        content_x: f64,
        content_y: f64,
        content_w: f64,
        content_h: f64,
        image_w: f64,
        image_h: f64,
        requested_size: f64,
        requested_scale: f64,
    ) -> TfmPixelRect;
}

#[test]
fn content_rect_scale_uses_image_pixels_over_requested_size_times_scale() {
    let scale = unsafe { tfm_content_rect_scale(512.0, 256.0, 2.0) };
    assert!((scale - 1.0).abs() < 1e-9);

    let half = unsafe { tfm_content_rect_scale(256.0, 256.0, 2.0) };
    assert!((half - 0.5).abs() < 1e-9);

    let fallback = unsafe { tfm_content_rect_scale(512.0, 0.0, 2.0) };
    assert!((fallback - 1.0).abs() < 1e-9);
}

#[test]
fn content_rect_maps_with_top_left_origin_and_no_y_flip() {
    // Requested 256pt @2x => 512px. Image is 512px, so scale is 1.
    // A top-left content box stays at the top of the bitmap.
    let rect =
        unsafe { tfm_content_rect_to_pixels(10.0, 20.0, 100.0, 200.0, 512.0, 512.0, 256.0, 2.0) };
    assert_eq!(rect.valid, 1);
    assert!((rect.x - 10.0).abs() < 1e-9);
    assert!((rect.y - 20.0).abs() < 1e-9);
    assert!((rect.width - 100.0).abs() < 1e-9);
    assert!((rect.height - 200.0).abs() < 1e-9);
}

#[test]
fn content_rect_scales_when_image_pixels_differ_from_request() {
    // Image is 256px for a 256pt @2x request, so contentRect is halved.
    let rect =
        unsafe { tfm_content_rect_to_pixels(20.0, 40.0, 80.0, 160.0, 256.0, 256.0, 256.0, 2.0) };
    assert_eq!(rect.valid, 1);
    assert!((rect.x - 10.0).abs() < 1e-9);
    assert!((rect.y - 20.0).abs() < 1e-9);
    assert!((rect.width - 40.0).abs() < 1e-9);
    assert!((rect.height - 80.0).abs() < 1e-9);
}
