//! Linux Media Player - Library crate

pub mod config;
pub mod core;
pub mod media;
pub mod mpv_ffi;
pub mod mpv_config;
pub mod subtitle;
pub mod ui;
pub mod util;
pub mod video_policy;

pub mod cinema;
pub mod session;
pub mod profile;
pub mod thumbnail;

mod adaptive;

pub mod gpu_guard;
