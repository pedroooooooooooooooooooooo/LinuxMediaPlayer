//! Linux Media Player - Native Rust media player with MPV backend
//! Universal Linux media player: hardware acceleration, HDR, passthrough, subtitles

use linux_media_player::{config, core, ui, util};

use std::path::PathBuf;
use std::sync::Arc;
use clap::Parser;
use config::Settings;
use core::MpvPlayer;
use eframe::egui;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "linux-media-player",
    version,
    about = "Native Linux Media Player with MPV backend"
)]
struct Args {
    /// Files, folders, or URLs to play
    #[arg(value_name = "FILES")]
    files: Vec<String>,

    /// Open a file dialog on startup
    #[arg(long)]
    open_file: bool,

    /// Open a folder (or open folder dialog if no path provided)
    #[arg(long, num_args = 0..=1, default_missing_value = "")]
    open_folder: Option<String>,

    /// Open a URL (or open URL dialog if no URL provided)
    #[arg(long, num_args = 0..=1, default_missing_value = "")]
    open_url: Option<String>,

    /// Experimental Vulkan UI and native MPV Vulkan video window
    #[arg(long, conflicts_with = "opengl")]
    vulkan: bool,

    /// Use the stable embedded OpenGL renderer, overriding saved preferences
    #[arg(long, conflicts_with = "vulkan")]
    opengl: bool,

    /// Allow a software Vulkan adapter for testing (not recommended for films)
    #[arg(long, requires = "vulkan")]
    vulkan_software: bool,

    /// Start in fullscreen
    #[arg(long)]
    fullscreen: bool,

    /// Start paused
    #[arg(long)]
    paused: bool,

    /// Window width
    #[arg(long, default_value = "1280")]
    width: u32,

    /// Window height
    #[arg(long, default_value = "720")]
    height: u32,

    /// Log level
    #[arg(long, default_value = "info")]
    log_level: String,
}

fn collect_initial_media(args: &Args) -> Vec<String> {
    let mut items = Vec::new();

    for entry in &args.files {
        let p = PathBuf::from(entry);
        if p.is_dir() {
            for f in util::get_media_files_in_dir(&p, true) {
                items.push(f.to_string_lossy().into_owned());
            }
        } else {
            items.push(entry.clone());
        }
    }

    if let Some(ref folder) = args.open_folder {
        if !folder.is_empty() {
            let p = PathBuf::from(folder);
            if p.is_dir() {
                for f in util::get_media_files_in_dir(&p, true) {
                    items.push(f.to_string_lossy().into_owned());
                }
            }
        }
    }

    if let Some(ref url) = args.open_url {
        if !url.is_empty() {
            items.push(url.clone());
        }
    }

    items
}

/// Enumerate Vulkan adapters using the actual graphics library. No vulkaninfo
/// command or bundled driver is required. CPU adapters are opt-in for tests.
fn vulkan_adapter_available(allow_software: bool) -> bool {
    use eframe::wgpu;
    #[cfg(target_os = "linux")]
    unsafe {
        let loader = libc::dlopen(c"libvulkan.so.1".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        if loader.is_null() { return false; }
        libc::dlclose(loader);
    }
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    instance.enumerate_adapters(wgpu::Backends::VULKAN).iter().any(|adapter| {
        let info = adapter.get_info();
        info.backend == wgpu::Backend::Vulkan &&
            (allow_software || !matches!(info.device_type, wgpu::DeviceType::Cpu | wgpu::DeviceType::Other))
    })
}

fn main() -> eframe::Result<()> {
    let args = Args::parse();

    // Initialize logging
    let filter = EnvFilter::try_from_default_env().or_else(|_| EnvFilter::try_new(&args.log_level)).unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    // Load settings
    let settings = Settings::load().unwrap_or_else(|err| { tracing::warn!("Configuração inválida: {err}"); Settings::default() });

    let requested = args.vulkan || (!args.opengl && matches!(settings.video.gpu_api.as_str(), "vulkan" | "auto"));
    let allow_software = args.vulkan_software;
    let mut vulkan = requested && vulkan_adapter_available(allow_software);
    if requested && !vulkan {
        tracing::warn!("Vulkan adapter unavailable; falling back to embedded OpenGL");
    }
    let result = MpvPlayer::new_with_renderer(settings.clone(), vulkan, allow_software);
    let mpv_player = Arc::new(match result {
        Ok(player) => player,
        Err(err) if vulkan => {
            tracing::warn!("Vulkan initialization failed: {err}; falling back to embedded OpenGL");
            vulkan = false;
            match MpvPlayer::new_with_renderer(settings.clone(), false, false) {
                Ok(player) => player,
                Err(err) => { tracing::error!("OpenGL fallback failed: {err}"); std::process::exit(1); }
            }
        }
        Err(err) => { tracing::error!("Failed to initialize libmpv: {err}"); std::process::exit(1); }
    });
    mpv_player.apply_settings(&settings);

    let initial_media = collect_initial_media(&args);
    let startup_action = if args.open_file {
        ui::StartupAction::OpenFile
    } else if matches!(args.open_folder, Some(ref f) if f.is_empty()) {
        ui::StartupAction::OpenFolder
    } else if matches!(args.open_url, Some(ref u) if u.is_empty()) {
        ui::StartupAction::OpenUrl
    } else {
        ui::StartupAction::None
    };

    let fullscreen = args.fullscreen || settings.playback.start_fullscreen;
    if args.paused {
        mpv_player.pause();
    }

    let mut native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Linux Media Player")
            .with_inner_size([args.width as f32, args.height as f32])
            .with_min_inner_size([640.0, 360.0])
            .with_decorations(false)
            .with_fullscreen(fullscreen && !vulkan)
            .with_drag_and_drop(true)
            .with_app_id("org.linuxmediaplayer.Player"),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    if vulkan {
        use eframe::{egui_wgpu::WgpuSetupCreateNew, wgpu};
        let mut setup = WgpuSetupCreateNew::default();
        setup.instance_descriptor.backends = wgpu::Backends::VULKAN;
        setup.power_preference = wgpu::PowerPreference::LowPower;
        native_options.renderer = eframe::Renderer::Wgpu;
        native_options.wgpu_options.wgpu_setup = setup.into();
    }

    eframe::run_native(
        "Linux Media Player",
        native_options,
        Box::new(move |cc| {
            if vulkan {
                let state = cc.wgpu_render_state.as_ref().ok_or("Vulkan GUI device unavailable")?;
                let adapter = state.adapter.get_info();
                if adapter.backend != eframe::wgpu::Backend::Vulkan ||
                    (!allow_software && adapter.device_type == eframe::wgpu::DeviceType::Cpu) {
                    return Err("Vulkan GPU unavailable. Restart with --opengl; use --vulkan-software only for tests.".into());
                }
                tracing::info!("Vulkan GUI initialized: {} ({:?}, {:?})", adapter.name, adapter.backend, adapter.device_type);
            }
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            setup_fonts(&cc.egui_ctx);
            apply_dark_theme(&cc.egui_ctx);

            let mut app = ui::App::new(cc, mpv_player, settings);
            app.set_initial_fullscreen(fullscreen);
            if !initial_media.is_empty() {
                app.open_paths_or_urls(&initial_media);
            }
            app.trigger_startup_action(startup_action, &cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    // Load system Noto Sans at runtime if available (universal fallback without bundling huge TTFs)
    let noto_candidates = [
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/TTF/NotoSans-Regular.ttf",
        "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
        "/app/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    ];

    for path in noto_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("noto_sans".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.insert(0, "noto_sans".to_owned());
            }
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                family.insert(0, "noto_sans".to_owned());
            }
            break;
        }
    }

    ctx.set_fonts(fonts);
}

fn apply_dark_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();

    style.visuals.dark_mode = true;
    style.visuals.panel_fill = egui::Color32::from_rgb(0x12, 0x12, 0x12);
    style.visuals.window_fill = egui::Color32::from_rgb(0x18, 0x18, 0x18);
    style.visuals.faint_bg_color = egui::Color32::from_rgb(0x1a, 0x1a, 0x1a);
    style.visuals.extreme_bg_color = egui::Color32::from_rgb(0x0d, 0x0d, 0x0d);

    style.visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(0x1e, 0x1e, 0x1e);
    style.visuals.widgets.noninteractive.bg_stroke =
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x33, 0x33, 0x33));
    style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(0x2a, 0x2a, 0x2a);
    style.visuals.widgets.inactive.bg_stroke =
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x44, 0x44, 0x44));
    style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(0x3a, 0x3a, 0x3a);
    style.visuals.widgets.hovered.bg_stroke =
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x55, 0x55, 0x55));
    style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(0x4a, 0x4a, 0x4a);
    style.visuals.widgets.active.bg_stroke =
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x66, 0x66, 0x66));

    style.visuals.selection.bg_fill = egui::Color32::from_rgb(0x00, 0x78, 0xd7);
    style.visuals.selection.stroke =
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x00, 0x5a, 0x9e));

    style.visuals.hyperlink_color = egui::Color32::from_rgb(0x60, 0xc0, 0xff);
    style.visuals.warn_fg_color = egui::Color32::from_rgb(0xff, 0xb8, 0x00);
    style.visuals.error_fg_color = egui::Color32::from_rgb(0xff, 0x6b, 0x6b);

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.menu_margin = egui::Margin::same(4);
    style.spacing.scroll = egui::style::ScrollStyle::solid();

    ctx.set_style(style);
}
