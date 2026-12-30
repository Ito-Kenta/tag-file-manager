fn main() {
    tauri_build::build();

    println!("cargo:rerun-if-changed=native/thumb_crop.c");
    println!("cargo:rerun-if-changed=native/thumb_crop.h");
    cc::Build::new()
        .file("native/thumb_crop.c")
        .include("native")
        .compile("tfm_thumb_crop");

    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target == "macos" {
        println!("cargo:rerun-if-changed=native/thumbnail.m");
        println!("cargo:rerun-if-changed=native/thumbnail.h");
        println!("cargo:rerun-if-changed=native/fileinfo.m");
        println!("cargo:rerun-if-changed=native/fileinfo.h");
        cc::Build::new()
            .file("native/thumbnail.m")
            .file("native/fileinfo.m")
            .include("native")
            .flag("-fobjc-arc")
            .compile("qlthumb");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=QuickLookThumbnailing");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        println!("cargo:rustc-link-lib=framework=ImageIO");
        println!("cargo:rustc-link-lib=framework=CoreImage");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
}
