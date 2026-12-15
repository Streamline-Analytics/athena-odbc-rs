use std::env;
use std::path::PathBuf;

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    println!("cargo:rerun-if-changed=exports.def");

    if target_os == "windows" && target_env == "msvc" {
        let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
        let def_path = manifest_dir.join("exports.def");
        // Apply /DEF only when linking the cdylib target (not the odbc-smoke binary).
        println!("cargo:rustc-cdylib-link-arg=/DEF:{}", def_path.display());
    }
}
