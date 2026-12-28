use std::path::PathBuf;

fn main() {
    let manifest_rel = "packaging/lily-land.exe.manifest";
    println!("cargo:rerun-if-changed={manifest_rel}");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        let manifest_abs = PathBuf::from(dir).join(manifest_rel);
        println!("cargo:rustc-link-arg-bin=lily-land=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=lily-land=/MANIFESTINPUT:{}",
            manifest_abs.display()
        );
    }
}
