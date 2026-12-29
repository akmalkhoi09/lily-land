use std::path::PathBuf;

fn main() {
    let manifest_rel = "packaging/lily-land.exe.manifest";
    let rc_rel = "packaging/lily-land.rc";
    let ico_rel = "packaging/assets/lily-land.ico";
    println!("cargo:rerun-if-changed={manifest_rel}");
    println!("cargo:rerun-if-changed={rc_rel}");
    println!("cargo:rerun-if-changed={ico_rel}");
    println!("cargo:rerun-if-env-changed=LILY_LAND_VERSION");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
        let manifest_abs = dir.join(manifest_rel);
        println!("cargo:rustc-link-arg-bin=lily-land=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=lily-land=/MANIFESTINPUT:{}",
            manifest_abs.display()
        );

        let rc_abs = dir.join(rc_rel);
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
        let res_abs = out_dir.join("lily-land.res");
        let status = std::process::Command::new("rc.exe")
            .args([
                "/nologo",
                &format!("/fo{}", res_abs.display()),
                &rc_abs.to_string_lossy(),
            ])
            .status()
            .expect("failed to execute rc.exe (run inside VS Build Tools shell)");
        assert!(status.success(), "rc.exe failed compiling {rc_rel}");
        println!("cargo:rustc-link-arg-bin=lily-land={}", res_abs.display());
    }
}
