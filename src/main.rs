//! K Player - Native Rust media player with MPV backend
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
    about = "Native K Player with MPV backend"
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

fn main() -> eframe::Result<()> {
    let args = Args::parse();

    // Initialize logging
    let filter = EnvFilter::try_from_default_env().or_else(|_| EnvFilter::try_new(&args.log_level)).unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    // Load settings
    let settings = Settings::load().unwrap_or_else(|err| { tracing::warn!("Configuração inválida: {err}"); Settings::default() });

    // Create MPV player
    let mpv_player = Arc::new(
        match MpvPlayer::new(settings.clone()) { Ok(player) => player, Err(err) => { tracing::error!("Failed to initialize libmpv: {err}"); std::process::exit(1); } },
    );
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

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("K Player")
            .with_icon(window_icon())
            .with_inner_size([args.width as f32, args.height as f32])
            .with_min_inner_size([640.0, 360.0])
            .with_decorations(false)
            .with_fullscreen(fullscreen)
            .with_drag_and_drop(true)
            .with_app_id("org.linuxmediaplayer.Player"),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "K Player",
        native_options,
        Box::new(move |cc| {
            use eframe::glow::{self, HasContext};
            let renderer=cc.gl.as_ref().map(|gl|unsafe{gl.get_parameter_string(glow::RENDERER)}).unwrap_or_default();
            tracing::info!("OpenGL renderer: {renderer}");
            if linux_media_player::gpu_guard::strict() && !linux_media_player::gpu_guard::usable_renderer(&renderer) {
                tracing::error!("GPU_ONLY_RENDERER_REJECTED: {renderer}");
                return Err(format!("K Player exige OpenGL acelerado por GPU. Renderizador recusado: {renderer}").into());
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
    style.visuals.panel_fill = egui::Color32::from_rgb(21, 25, 34);
    style.visuals.window_fill = egui::Color32::from_rgb(27, 32, 43);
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

    style.visuals.selection.bg_fill = egui::Color32::from_rgb(36, 91, 172);
    style.visuals.selection.stroke =
        egui::Stroke::new(1.0_f32, egui::Color32::WHITE);

    // Always maintain readable text on selected, hovered and inactive controls.
    style.visuals.widgets.noninteractive.fg_stroke.color = egui::Color32::from_rgb(224, 230, 240);
    style.visuals.widgets.inactive.fg_stroke.color = egui::Color32::from_rgb(232, 237, 245);
    style.visuals.widgets.hovered.fg_stroke.color = egui::Color32::WHITE;
    style.visuals.widgets.active.fg_stroke.color = egui::Color32::WHITE;
    style.visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(33, 40, 52);
    style.visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(45, 56, 74);
    style.visuals.widgets.active.weak_bg_fill = egui::Color32::from_rgb(36, 91, 172);
    style.visuals.hyperlink_color = egui::Color32::from_rgb(0x60, 0xc0, 0xff);
    style.visuals.warn_fg_color = egui::Color32::from_rgb(0xff, 0xb8, 0x00);
    style.visuals.error_fg_color = egui::Color32::from_rgb(0xff, 0x6b, 0x6b);

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.menu_margin = egui::Margin::same(4);
    style.spacing.scroll = egui::style::ScrollStyle::solid();

    style.interaction.tooltip_delay = 0.35;
    style.spacing.tooltip_width = 300.0;
    ctx.set_style(style);
}

// Same 64-unit artwork as the desktop SVG, rasterized once at startup.
fn window_icon() -> egui::IconData {
    let mut rgba=Vec::with_capacity(64*64*4);
    for y in 0..64 {
        for x in 0..64 {
            let dx=(x as f32-31.5).abs();
            let dy=(y as f32-31.5).abs();
            let px=x as f32+0.5;
            let color=if (dx-15.).max(0.).powi(2)+(dy-15.).max(0.).powi(2)>225. {
                [0,0,0,0]
            } else if dy<18. && px>=14. && (px<22. || (px>=22.+(dy-4.)*13./14. && px<=29.+dy*17./18.)) {
                [255,255,255,255]
            } else if px>=39. && px<53.-dy*1.75 {
                [114,244,237,255]
            } else {[25,81,173,255]};
            rgba.extend_from_slice(&color);
        }
    }
    egui::IconData {rgba,width:64,height:64}
}
#[test]
fn icon_has_transparent_corners_and_solid_center() {
    let i=window_icon();
    assert_eq!(i.rgba.len(),64*64*4);
    assert_eq!(i.rgba[3],0);
    assert_eq!(i.rgba[4*(32*64+32)+3],255);
}
