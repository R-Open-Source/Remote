fn main() {
    println!("cargo:rerun-if-changed=src/capture.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new()
        .file("src/capture.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("remote_mac");
    for name in [
        "Foundation",
        "ScreenCaptureKit",
        "CoreGraphics",
        "CoreVideo",
        "CoreMedia",
        "CoreImage",
        "ImageIO",
    ] {
        println!("cargo:rustc-link-lib=framework={name}");
    }
}
