//! Build script for Linux Media Player

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=resources/");
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "linux" {
        if pkg_config::Config::new().probe("mpv").is_err() {
            println!("cargo:rustc-link-lib=mpv");
            for dir in [
                "/app/lib",
                "/usr/lib/x86_64-linux-gnu",
                "/usr/lib/aarch64-linux-gnu",
                "/usr/lib64",
                "/usr/lib",
                "/usr/local/lib",
            ] {
                println!("cargo:rustc-link-search=native={dir}");
            }
        }
    } else if target_os == "windows" {
        // Allows linking against mpv import library when building on Windows with MPV_LIB_DIR set
        if let Ok(lib_dir) = env::var("MPV_LIB_DIR") {
            println!("cargo:rustc-link-search=native={lib_dir}");
        }
        println!("cargo:rustc-link-lib=mpv");
    }
}
