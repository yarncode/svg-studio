use std::path::Path;

fn main() {
    // Trên Windows GNU, MinGW chèn `default-manifest.o` (manifest longPathAware)
    // qua specs của gcc, trùng với manifest Common-Controls/DPI mà crate `gpui`
    // nhúng sẵn -> ld báo `.rsrc merge failure: multiple non-default manifests`.
    // Ghi đè spec *endfile để bỏ default-manifest.o, giữ lại manifest của gpui.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
    {
        let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        let specs = Path::new(&manifest_dir)
            .join(".cargo")
            .join("mingw-no-default-manifest.specs");
        println!("cargo:rerun-if-changed={}", specs.display());
        println!("cargo:rustc-link-arg-bins=-specs={}", specs.display());
    }
}
