//! Locate the development package for the target platform.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        panic!("Linux Media Player currently supports Linux only");
    }
    pkg_config::Config::new()
        .probe("mpv")
        .expect("libmpv development package not found; install it and configure target pkg-config");
}
