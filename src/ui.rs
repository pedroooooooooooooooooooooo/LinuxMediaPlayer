//! Main UI Application with embedded libmpv OpenGL rendering

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, Context, FontId, Id, Key, Margin, Modifiers, Order, Pos2, Rect, Sense,
    Stroke, StrokeKind, Vec2, ViewportCommand,
};
use eframe::egui_glow;
use eframe::glow::{self, HasContext as _};
use raw_window_handle::HasDisplayHandle as _;

use crate::config::{Settings, SharedSettings};
use crate::core::{MediaInfo, MpvPlayer, PlaybackState, PlayerEvent};
use crate::media::{
    classify_media, is_playlist_file, is_subtitle_file, load_playlist,
    MediaItem, MediaKind, Playlist,
};
use crate::util::{format_file_size, format_speed, format_time, get_media_files_in_dir};

const CONTROLS_HEIGHT: f32 = 42.0;
const SEEKBAR_HEIGHT: f32 = 12.0;
const STATUS_HEIGHT: f32 = 24.0;
const PLAYLIST_WIDTH: f32 = 320.0;
const OSD_FADE_TIME: f32 = 2.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupAction {
    None,
    OpenFile,
    OpenFolder,
    OpenUrl,
}

#[derive(Debug, Clone)]
struct OsdMessage {
    text: String,
    start_time: Instant,
}

enum DialogResult {
    Files(Vec<PathBuf>),
    Folder(PathBuf),
    Subtitle(PathBuf),
}

struct MpvGlState {
    fbo: Option<glow::Framebuffer>,
    tex: Option<glow::Texture>,
    width: i32,
    height: i32,
    ready: bool,
}

impl Default for MpvGlState {
    fn default() -> Self {
        Self {
            fbo: None,
            tex: None,
            width: 0,
            height: 0,
            ready: false,
        }
    }
}

impl MpvGlState {
    unsafe fn ensure_target(&mut self, gl: &glow::Context, w: i32, h: i32) -> Option<glow::Framebuffer> {
        if w <= 0 || h <= 0 {
            return None;
        }
        if self.fbo.is_some() && self.width == w && self.height == h {
            return self.fbo;
        }

        self.ready = false;
        if let Some(old_fbo) = self.fbo.take() {
            gl.delete_framebuffer(old_fbo);
        }
        if let Some(old_tex) = self.tex.take() {
            gl.delete_texture(old_tex);
        }

        let tex = gl.create_texture().ok()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            w,
            h,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);

        let fbo = match gl.create_framebuffer() {
            Ok(fbo) => fbo,
            Err(_) => { gl.delete_texture(tex); return None; }
        };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(tex),
            0,
        );

        let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        if status != glow::FRAMEBUFFER_COMPLETE {
            gl.delete_framebuffer(fbo);
            gl.delete_texture(tex);
            return None;
        }

        self.fbo = Some(fbo);
        self.tex = Some(tex);
        self.width = w;
        self.height = h;
        Some(fbo)
    }

    unsafe fn destroy(&mut self, gl: &glow::Context) {
        if let Some(fbo) = self.fbo.take() {
            gl.delete_framebuffer(fbo);
        }
        if let Some(tex) = self.tex.take() {
            gl.delete_texture(tex);
        }
        self.width = 0;
        self.height = 0;
        self.ready = false;
    }
}

struct LayoutRects {
    screen: Rect,
    title_bar: Rect,
    menu_bar: Rect,
    video: Rect,
    seekbar: Rect,
    seek_strip: Rect,
    controls: Rect,
    status: Rect,
    playlist: Option<Rect>,
    nav_overlay: Option<Rect>,
}

#[derive(Debug, Clone)]
enum ModalDialog {
    OpenUrl { input: String },
    Preferences,
    MpvOptions(crate::mpv_config::Editor),
    MediaInfo,
    CodecInfo,
    Statistics,
    Shortcuts,
    About,
    Equalizer,
}

pub struct App {
    mpv: Arc<MpvPlayer>,
    settings: SharedSettings,
    gl_state: Arc<Mutex<MpvGlState>>,

    // Dialog channel
    dialog_tx: Sender<DialogResult>,
    dialog_rx: Receiver<DialogResult>,

    // Playback state
    playing: bool,
    position: f64,
    duration: f64,
    volume: f64,
    muted: bool,
    speed: f64,
    fullscreen: bool,

    // Media
    current_media: Option<MediaItem>,
    playlist: Playlist,
    pending_subtitles: Vec<PathBuf>,

    // UI state
    show_playlist: bool,
    show_nav: bool,
    dragging_seek: bool,
    drag_was_playing: bool,
    drag_target: Option<f64>,
    hover_seek: Option<f64>,


    // Animation & OSD
    anim_time: f32,
    last_frame: Instant,
    osd_message: Option<OsdMessage>,
    osd_queue: Vec<String>,

    // Menus & modals
    active_menu: Option<usize>,
    context_menu_pos: Option<Pos2>,
    modal: Option<ModalDialog>,
    window_maximized: bool,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mpv: Arc<MpvPlayer>,
        settings: Settings,
    ) -> Self {
        if let Some(gpa) = cc.get_proc_address {
            if let Err(err) = mpv.init_render(&cc.egui_ctx, gpa, cc.display_handle().ok().map(|h| h.as_raw())) {
                tracing::warn!("Could not initialize MPV OpenGL render context: {err}");
            }
        } else {
            tracing::warn!("CreationContext::get_proc_address unavailable; video rendering disabled");
        }

        let show_playlist = false;
        let shared_settings = Arc::new(Mutex::new(settings));
        let (dialog_tx, dialog_rx) = mpsc::channel();

        Self {
            mpv,
            settings: shared_settings,
            gl_state: Arc::new(Mutex::new(MpvGlState::default())),
            dialog_tx,
            dialog_rx,
            playing: false,
            position: 0.0,
            duration: 0.0,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            fullscreen: false,
            current_media: None,
            playlist: Playlist::new(),
            pending_subtitles: Vec::new(),
            show_playlist,
            show_nav: false,
            dragging_seek: false,
            drag_was_playing: false,
            drag_target: None,
            hover_seek: None,
            anim_time: 0.0,
            last_frame: Instant::now(),
            osd_message: None,
            osd_queue: Vec::new(),
            active_menu: None,
            context_menu_pos: None,
            modal: None,
            window_maximized: false,
        }
    }

    pub fn set_initial_fullscreen(&mut self, fullscreen: bool) { self.fullscreen = fullscreen; }

    pub fn trigger_startup_action(&mut self, action: StartupAction, _ctx: &Context) {
        match action {
            StartupAction::None => {}
            StartupAction::OpenFile => self.spawn_file_dialog(),
            StartupAction::OpenFolder => self.spawn_folder_dialog(),
            StartupAction::OpenUrl => {
                self.modal = Some(ModalDialog::OpenUrl {
                    input: String::new(),
                });
            }
        }
    }

    pub fn open_paths_or_urls(&mut self, items: &[String]) {
        let mut to_add = Vec::new();
        let mut subtitles = Vec::new();
        for raw in items {
            let p = PathBuf::from(raw);
            if raw.contains("://") {
                to_add.push(p);
            } else if p.is_dir() {
                to_add.extend(get_media_files_in_dir(&p, true));
            } else if is_playlist_file(&p) {
                match load_playlist(&p) {
                    Ok(entries) => to_add.extend(entries),
                    Err(err) => self.flash_osd(&err),
                }
            } else if is_subtitle_file(&p) {
                subtitles.push(p);
            } else {
                to_add.push(p);
            }
        }
        let opening_media = !to_add.is_empty();
        if opening_media {
            let start_idx = self.playlist.entries.len();
            self.playlist.add_multiple(to_add);
            self.play_playlist_item(start_idx);
        }
        if !subtitles.is_empty() {
            if opening_media || self.mpv.state() == PlaybackState::Stopped || self.current_media.is_none() {
                self.pending_subtitles.extend(subtitles);
            } else {
                for sub in subtitles {
                    self.add_subtitle(&sub);
                }
            }
        }
    }

    fn add_subtitle(&mut self, path: &std::path::Path) {
        match self.mpv.add_subtitle_file(&path.to_string_lossy()) {
            Ok(()) => self.flash_osd("Legenda carregada"),
            Err(err) => self.flash_osd(&format!("Erro na legenda: {err}")),
        }
    }

    fn spawn_file_dialog(&self) {
        let tx = self.dialog_tx.clone();
        std::thread::spawn(move || {
            if let Some(files) = rfd::FileDialog::new()
                .set_title("Abrir Arquivos de Mídia")
                .add_filter(
                    "Mídia",
                    &[
                        "mp4", "mkv", "avi", "mov", "webm", "flv", "wmv", "ts", "m2ts", "mp3",
                        "flac", "ogg", "opus", "wav", "aac", "m4a", "m3u", "m3u8",
                    ],
                )
                .pick_files()
            {
                let _ = tx.send(DialogResult::Files(files));
            }
        });
    }

    fn spawn_folder_dialog(&self) {
        let tx = self.dialog_tx.clone();
        std::thread::spawn(move || {
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("Abrir Pasta de Mídia")
                .pick_folder()
            {
                let _ = tx.send(DialogResult::Folder(folder));
            }
        });
    }

    fn spawn_subtitle_dialog(&self) {
        let tx = self.dialog_tx.clone();
        std::thread::spawn(move || {
            if let Some(file) = rfd::FileDialog::new()
                .set_title("Adicionar Legenda")
                .add_filter("Legendas", &["srt", "vtt", "ass", "ssa", "sub"])
                .pick_file()
            {
                let _ = tx.send(DialogResult::Subtitle(file));
            }
        });
    }

    fn poll_dialog_results(&mut self) {
        while let Ok(res) = self.dialog_rx.try_recv() {
            match res {
                DialogResult::Files(files) => {
                    let list: Vec<String> = files
                        .into_iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect();
                    self.open_paths_or_urls(&list);
                }
                DialogResult::Folder(folder) => {
                    let list = vec![folder.to_string_lossy().into_owned()];
                    self.open_paths_or_urls(&list);
                }
                DialogResult::Subtitle(sub) => {
                    if self.current_media.is_some() {
                        self.add_subtitle(&sub);
                    } else {
                        self.pending_subtitles.push(sub);
                    }
                }
            }
        }
    }

    fn update_from_mpv(&mut self, ctx: &Context) {
        for event in self.mpv.poll_events() {
            match event {
                PlayerEvent::StartFile => {
                    self.gl_state.lock().unwrap().ready = false;
                    self.playing = true;
                    self.flash_osd("▶ Reproduzindo");
                }
                PlayerEvent::EndFile { eof, error } => {
                    self.gl_state.lock().unwrap().ready = false;
                    self.playing = false;
                    self.position = 0.0;
                    self.current_media = None;
                    self.duration = 0.0;
                    if let Some(err) = error {
                        self.flash_osd(&format!("Falha na reprodução: {err}"));
                    } else if eof {
                        let (repeat_one, repeat_all) = {
                            let settings = self.settings.lock().unwrap();
                            (settings.playback.loop_file, settings.playback.loop_playlist)
                        };
                        if repeat_one && !self.playlist.entries.is_empty() {
                            self.play_playlist_item(self.playlist.current_index);
                        } else if self.playlist.current_index + 1 < self.playlist.entries.len()
                            || (repeat_all && !self.playlist.entries.is_empty()) {
                            self.playlist_next();
                        }
                    }
                }
                PlayerEvent::FileLoaded => {
                    self.sync_media_info();
                    for sub in std::mem::take(&mut self.pending_subtitles) { self.add_subtitle(&sub); }
                }
                PlayerEvent::TracksChanged => {
                    if self.current_media.is_some() { self.sync_media_info(); }
                }
                PlayerEvent::Pause => {
                    self.playing = false;
                }
                PlayerEvent::Unpause => {
                    self.playing = true;
                }
                PlayerEvent::Seek | PlayerEvent::Shutdown => {}
            }
        }

        let info = self.mpv.media_info();
        self.playing = matches!(self.mpv.state(), PlaybackState::Playing);
        self.position = if self.current_media.is_some() && info.position.is_finite() { info.position.max(0.0) } else { 0.0 };
        self.duration = if self.current_media.is_some() { info.duration.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0) } else { 0.0 };
        self.volume = info.volume;
        self.muted = info.muted;
        self.speed = info.speed;

        if self.playing {
            ctx.request_repaint_after(Duration::from_millis(200));
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn sync_media_info(&mut self) {
        let info: MediaInfo = self.mpv.media_info();
        if info.filename.is_empty() {
            return;
        }
        let path = if info.path.is_empty() {
            PathBuf::from(&info.filename)
        } else {
            PathBuf::from(&info.path)
        };

        // Metadata is already supplied by libmpv; do not block the UI on ffprobe.
        let mut item = Self::media_item_from_info(&path, &info);
        item.size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if item.duration.is_none() {
            item.duration = info.duration;
        }
        if item.width == 0 && info.width > 0 {
            item.width = info.width as u32;
            item.height = info.height as u32;
        }
        if item.video_codec.is_empty() {
            item.video_codec = info.video_codec.clone();
        }
        if item.audio_codec.is_empty() {
            item.audio_codec = info.audio_codec.clone();
        }

        self.current_media = Some(item);
    }

    fn media_item_from_info(path: &PathBuf, info: &MediaInfo) -> MediaItem {
        let kind = if info.width > 0 {
            MediaKind::Video
        } else {
            classify_media(path)
        };
        MediaItem {
            path: path.clone(),
            kind,
            duration: info.duration,
            width: info.width.max(0) as u32,
            height: info.height.max(0) as u32,
            fps: info.fps as f32,
            video_codec: info.video_codec.clone(),
            audio_codec: info.audio_codec.clone(),
            audio_channels: String::new(),
            audio_sample_rate: 0,
            bitrate_kbps: 0,
            size_bytes: 0,
            container: String::new(),
            title: info.filename.clone(),
            artist: String::new(),
            album: String::new(),
            year: String::new(),
            cover_art: None,
        }
    }

    fn layout(&self, available: Rect) -> LayoutRects {
        let mut layout = LayoutRects {
            screen: available,
            title_bar: Rect::ZERO,
            menu_bar: Rect::ZERO,
            video: Rect::ZERO,
            seekbar: Rect::ZERO,
            seek_strip: Rect::ZERO,
            controls: Rect::ZERO,
            status: Rect::ZERO,
            playlist: None,
            nav_overlay: None,
        };

        let show_menubar = !self.fullscreen && self.settings.lock().unwrap().ui.show_menubar;
        let show_chrome = !self.fullscreen;

        let mut y = available.top();

        if show_chrome {
            layout.title_bar = Rect::from_min_size(
                Pos2::new(available.left(), y),
                Vec2::new(available.width(), 34.0),
            );
            y += 34.0;
        }

        if show_menubar {
            layout.menu_bar = Rect::from_min_size(
                Pos2::new(available.left(), y),
                Vec2::new(available.width(), 26.0),
            );
            y += 26.0;
        }

        let bottom_chrome = if show_chrome {
            SEEKBAR_HEIGHT + CONTROLS_HEIGHT + STATUS_HEIGHT
        } else {
            0.0
        };

        let video_height = (available.bottom() - y - bottom_chrome).max(80.0);
        layout.video = Rect::from_min_size(
            Pos2::new(available.left(), y),
            Vec2::new(available.width(), video_height),
        );
        y += video_height;

        if show_chrome {
            layout.seekbar = Rect::from_min_size(
                Pos2::new(available.left(), y),
                Vec2::new(available.width(), SEEKBAR_HEIGHT),
            );
            layout.seek_strip = layout.seekbar.shrink2(Vec2::new(8.0, 2.0));
            y += SEEKBAR_HEIGHT;

            layout.controls = Rect::from_min_size(
                Pos2::new(available.left(), y),
                Vec2::new(available.width(), CONTROLS_HEIGHT),
            );
            y += CONTROLS_HEIGHT;

            layout.status = Rect::from_min_size(
                Pos2::new(available.left(), y),
                Vec2::new(available.width(), STATUS_HEIGHT),
            );
        }

        if self.show_playlist {
            let pl_w = PLAYLIST_WIDTH.min(available.width() * 0.45);
            layout.playlist = Some(Rect::from_min_size(
                Pos2::new(available.right() - pl_w, layout.video.top()),
                Vec2::new(pl_w, layout.video.height()),
            ));
        }

        if let Some(pl) = layout.playlist { layout.video.max.x = pl.left(); }

        if self.show_nav {
            layout.nav_overlay = Some(Rect::from_min_size(
                Pos2::new(available.left() + 40.0, layout.video.bottom() - 62.0),
                Vec2::new((available.width() - 80.0).max(200.0), 46.0),
            ));
        }

        layout
    }

    fn draw(&mut self, ctx: &Context) {
        let now = Instant::now();
        self.anim_time += now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;

        self.poll_dialog_results();
        self.update_from_mpv(ctx);

        let available = ctx.screen_rect();
        let layout = self.layout(available);

        if !self.fullscreen {
            self.draw_title_bar(ctx, &layout);
            if layout.menu_bar.height() > 0.0 {
                self.draw_menu_bar(ctx, &layout);
            }
        }

        self.draw_video(ctx, &layout);

        if !self.fullscreen {
            self.draw_seekbar(ctx, &layout);
            self.draw_controls(ctx, &layout);
            self.draw_status_bar(ctx, &layout);
        }

        if self.show_playlist {
            self.draw_playlist(ctx, &layout);
        }

        if self.show_nav {
            self.draw_nav_overlay(ctx, &layout);
        }

        self.draw_osd(ctx, &layout);

        if self.active_menu.is_some() {
            self.draw_dropdown_menu(ctx, &layout);
        }

        if self.context_menu_pos.is_some() {
            self.draw_context_menu(ctx);
        }

        if self.modal.is_some() {
            self.draw_modal(ctx);
        }
    }

    fn draw_title_bar(&mut self, ctx: &Context, layout: &LayoutRects) {
        let tb = layout.title_bar;
        if tb.height() <= 0.0 {
            return;
        }

        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("title_bar")));
        painter.rect_filled(tb, 0.0, Color32::from_rgb(0x0d, 0x0d, 0x0d));
        painter.line_segment(
            [tb.left_bottom(), tb.right_bottom()],
            Stroke::new(1.0_f32, Color32::from_rgb(0x1e, 0x1e, 0x1e)),
        );

        painter.circle_filled(
            Pos2::new(tb.left() + 18.0, tb.center().y),
            10.0,
            Color32::from_rgb(0x00, 0x78, 0xd7),
        );
        painter.text(
            Pos2::new(tb.left() + 18.0, tb.center().y),
            Align2::CENTER_CENTER,
            "▶",
            FontId::proportional(11.0),
            Color32::WHITE,
        );

        let title = self
            .current_media
            .as_ref()
            .and_then(|m| m.path.file_name().and_then(|s| s.to_str()))
            .unwrap_or("Linux Media Player");

        painter.text(
            Pos2::new(tb.left() + 36.0, tb.center().y),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(13.0),
            Color32::from_rgb(0xe0, 0xe0, 0xe0),
        );

        // Menu toggle button + Playlist toggle button
        let bw = 42.0;
        let menu_btn = Rect::from_min_size(
            Pos2::new(tb.right() - bw * 5.0, tb.top()),
            Vec2::new(bw, tb.height()),
        );
        let pl_btn = Rect::from_min_size(
            Pos2::new(tb.right() - bw * 4.0, tb.top()),
            Vec2::new(bw, tb.height()),
        );
        let min_btn = Rect::from_min_size(
            Pos2::new(tb.right() - bw * 3.0, tb.top()),
            Vec2::new(bw, tb.height()),
        );
        let max_btn = Rect::from_min_size(
            Pos2::new(tb.right() - bw * 2.0, tb.top()),
            Vec2::new(bw, tb.height()),
        );
        let close_btn = Rect::from_min_size(
            Pos2::new(tb.right() - bw, tb.top()),
            Vec2::new(bw, tb.height()),
        );

        // Drag area on title bar
        let drag_rect = Rect::from_min_max(tb.min, Pos2::new(menu_btn.left(), tb.bottom()));
        let drag_resp = interact_rect(ctx, Id::new("title_drag"), drag_rect, Sense::click_and_drag());
        if drag_resp.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        } else if drag_resp.double_clicked() {
            self.window_maximized = !self.window_maximized;
            ctx.send_viewport_cmd(ViewportCommand::Maximized(self.window_maximized));
        }

        let btns = [
            ("☰", menu_btn, false),
            ("📋", pl_btn, false),
            ("—", min_btn, false),
            (if self.window_maximized { "❐" } else { "□" }, max_btn, false),
            ("✕", close_btn, true),
        ];

        for (idx, (label, rect, is_close)) in btns.iter().enumerate() {
            let resp = interact_rect(ctx, Id::new(("tb_btn", idx)), *rect, Sense::click());
            if resp.hovered() {
                let fill = if *is_close {
                    Color32::from_rgb(0xc4, 0x2b, 0x1c)
                } else {
                    Color32::from_rgb(0x2a, 0x2a, 0x2a)
                };
                painter.rect_filled(*rect, 0.0, fill);
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                *label,
                FontId::proportional(13.0),
                Color32::WHITE,
            );
            if resp.clicked() && self.modal.is_none() {
                match idx {
                    0 => {
                        let mut s = self.settings.lock().unwrap();
                        s.ui.show_menubar = !s.ui.show_menubar;
                    }
                    1 => self.show_playlist = !self.show_playlist,
                    2 => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    3 => {
                        self.window_maximized = !self.window_maximized;
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(self.window_maximized));
                    }
                    4 => ctx.send_viewport_cmd(ViewportCommand::Close),
                    _ => {}
                }
            }
        }
    }

    fn draw_menu_bar(&mut self, ctx: &Context, layout: &LayoutRects) {
        if layout.menu_bar.height() <= 0.0 {
            return;
        }

        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("menu_bar")));
        painter.rect_filled(layout.menu_bar, 0.0, Color32::from_rgb(0x18, 0x18, 0x18));

        let menus = [
            "Arquivo",
            "Reprodução",
            "Áudio",
            "Vídeo",
            "Legendas",
            "Exibir",
            "Ferramentas",
            "Ajuda",
        ];
        let font = FontId::proportional(13.0);
        let mut x = layout.menu_bar.left() + 8.0;

        for (i, label) in menus.iter().enumerate() {
            let w = ctx.fonts(|f| {
                f.layout_no_wrap((*label).to_string(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            }) + 20.0;
            let rect = Rect::from_min_size(
                Pos2::new(x, layout.menu_bar.top()),
                Vec2::new(w, layout.menu_bar.height()),
            );

            let resp = interact_rect(ctx, Id::new(("menu_btn", i)), rect, Sense::click());

            if resp.hovered() || self.active_menu == Some(i) {
                painter.rect_filled(rect, 0.0, Color32::from_rgb(0x2a, 0x2a, 0x2a));
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }

            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                *label,
                font.clone(),
                Color32::from_rgb(0xf0, 0xf0, 0xf0),
            );

            if resp.clicked() && self.modal.is_none() {
                if self.active_menu == Some(i) {
                    self.active_menu = None;
                } else {
                    self.active_menu = Some(i);
                }
            }

            x += w;
        }
    }

    fn toggle_film_mode(&mut self) {
        let mut settings = self.settings.lock().unwrap().clone();
        let enabled = !settings.video.film_mode;
        settings.video.film_mode = enabled;
        if let Err(err) = settings.save() {
            self.flash_osd(&format!("Não foi possível salvar: {err}"));
            return;
        }
        *self.settings.lock().unwrap() = settings;
        match self.mpv.set_film_mode(enabled) {
            Ok(()) => self.flash_osd(if enabled { "Modo Filme ativado" } else { "Modo Filme desativado" }),
            Err(err) => {
                tracing::warn!("Modo Filme: {err}");
                self.flash_osd("Modo salvo. Reinicie para aplicar todas as opções.");
            }
        }
    }

    fn draw_tracks(&self, ui: &mut egui::Ui, kind: &str) -> bool {
        let tracks = self.mpv.media_info().track_list;
        let mut clicked = false;
        if kind == "sub" && ui.selectable_label(!tracks.iter().any(|t| t.track_type == kind && t.selected), "Sem legenda").clicked() {
            let _ = self.mpv.command(&["set", "sid", "no"]);
            clicked = true;
        }
        let mut count = 0;
        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            for t in tracks.iter().filter(|t| t.track_type == kind) {
                count += 1;
                let title: String = t.title.chars().take(44).collect();
                let label = format!("#{}  {}  {}  {}", t.id, t.lang, t.codec, title);
                if ui.selectable_label(t.selected, label.trim()).clicked() {
                    match kind {
                        "audio" => self.mpv.set_audio_track(t.id),
                        "video" => self.mpv.set_video_track(t.id),
                        "sub" => self.mpv.set_subtitle_track(t.id),
                        _ => {}
                    }
                    clicked = true;
                }
            }
        });
        if count == 0 { ui.weak("Nenhuma faixa disponível"); }
        clicked
    }

    fn draw_dropdown_menu(&mut self, ctx: &Context, layout: &LayoutRects) {
        let Some(menu_idx) = self.active_menu else {
            return;
        };

        let pos = Pos2::new(
            (layout.menu_bar.left() + 8.0 + menu_idx as f32 * 70.0).min(layout.screen.right() - 220.0),
            layout.menu_bar.bottom(),
        );

        let mut close_menu = false;
        egui::Area::new(Id::new("menu_dropdown"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(210.0);
                    match menu_idx {
                        0 => {
                            if ui.button("Abrir Arquivo... (Ctrl+O)").clicked() {
                                self.spawn_file_dialog();
                                close_menu = true;
                            }
                            if ui.button("Abrir Pasta...").clicked() {
                                self.spawn_folder_dialog();
                                close_menu = true;
                            }
                            if ui.button("Abrir URL... (Ctrl+U)").clicked() {
                                self.modal = Some(ModalDialog::OpenUrl {
                                    input: String::new(),
                                });
                                close_menu = true;
                            }
                            ui.separator();
                            if ui.button("Sair").clicked() {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                                close_menu = true;
                            }
                        }
                        1 => {
                            if ui.button("Play / Pausar (Espaço)").clicked() {
                                self.toggle_playback();
                                close_menu = true;
                            }
                            if ui.button("Parar").clicked() {
                                self.stop();
                                close_menu = true;
                            }
                            if ui.button("Anterior").clicked() {
                                self.playlist_prev();
                                close_menu = true;
                            }
                            if ui.button("Próximo").clicked() {
                                self.playlist_next();
                                close_menu = true;
                            }
                            ui.separator();
                            if ui.button("Velocidade 1.0x (Backspace)").clicked() {
                                self.mpv.set_speed(1.0);
                                close_menu = true;
                            }
                        }
                        2 => {
                            ui.menu_button("Faixas de áudio", |ui| {
                                close_menu |= self.draw_tracks(ui, "audio");
                            });
                            if ui.button("Alternar Faixa de Áudio (#)").clicked() {
                                self.mpv.cycle_audio_track();
                                close_menu = true;
                            }
                            if ui.button("Mudo (M)").clicked() {
                                self.toggle_mute();
                                close_menu = true;
                            }
                            if ui.button("Equalizador...").clicked() {
                                self.modal = Some(ModalDialog::Equalizer);
                                close_menu = true;
                            }
                        }
                        3 => {
                            if ui.button("Tela Cheia (F)").clicked() {
                                self.toggle_fullscreen(ctx);
                                close_menu = true;
                            }
                            let film = self.settings.lock().unwrap().video.film_mode;
                            if ui.selectable_label(film, "Modo Filme (HDR → SDR)").clicked() {
                                self.toggle_film_mode();
                                close_menu = true;
                            }
                            ui.menu_button("Faixas de vídeo", |ui| {
                                close_menu |= self.draw_tracks(ui, "video");
                            });
                            if ui.button("Captura de Tela (S)").clicked() {
                                self.screenshot(false);
                                close_menu = true;
                            }
                        }
                        4 => {
                            if ui.button("Adicionar Legenda...").clicked() {
                                self.spawn_subtitle_dialog();
                                close_menu = true;
                            }
                            ui.menu_button("Faixas de legenda", |ui| {
                                close_menu |= self.draw_tracks(ui, "sub");
                            });
                            if ui.button("Alternar Legenda (V)").clicked() {
                                self.mpv.cycle_subtitle();
                                close_menu = true;
                            }
                        }
                        5 => {
                            if ui.button("Lista de Reprodução (Ctrl+L)").clicked() {
                                self.show_playlist = !self.show_playlist;
                                close_menu = true;
                            }
                            if ui.button("Informações da Mídia (Ctrl+I)").clicked() {
                                self.modal = Some(ModalDialog::MediaInfo);
                                close_menu = true;
                            }
                            if ui.button("Informações de Codec (Ctrl+J)").clicked() {
                                self.modal = Some(ModalDialog::CodecInfo);
                                close_menu = true;
                            }
                            if ui.button("Estatísticas (Ctrl+P)").clicked() {
                                self.modal = Some(ModalDialog::Statistics);
                                close_menu = true;
                            }
                        }
                        6 => {
                            if ui.button("Preferências... (Ctrl+,)").clicked() {
                                self.modal = Some(ModalDialog::Preferences);
                                close_menu = true;
                            }
                            if ui.button("Configurações do MPV...").clicked() {
                                self.open_mpv_options();
                                close_menu = true;
                            }
                        }
                        7 => {
                            if ui.button("Atalhos de Teclado").clicked() {
                                self.modal = Some(ModalDialog::Shortcuts);
                                close_menu = true;
                            }
                            if ui.button("Sobre").clicked() {
                                self.modal = Some(ModalDialog::About);
                                close_menu = true;
                            }
                        }
                        _ => {}
                    }
                });
            });

        if close_menu
            || (ctx.input(|i| i.pointer.any_pressed())
                && !ctx.is_pointer_over_area())
        {
            self.active_menu = None;
        }
    }

    fn draw_video(&mut self, ctx: &Context, layout: &LayoutRects) {
        let vr = layout.video;
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("video")));
        painter.rect_filled(vr, 0.0, Color32::BLACK);

        if vr.width() <= 0.0 || vr.height() <= 0.0 {
            return;
        }

        let is_video_playing = self.mpv.has_render_context()
            && self.current_media.as_ref().map(|m| m.kind == MediaKind::Video || m.kind == MediaKind::Image || m.width > 0).unwrap_or(false);

        if is_video_playing {
            let mpv = self.mpv.clone();
            let gl_state = self.gl_state.clone();
            let callback = egui::PaintCallback {
                rect: vr,
                callback: Arc::new(egui_glow::CallbackFn::new(move |info, glow_painter| {
                    let gl = glow_painter.gl();
                    let ppp = info.pixels_per_point;
                    let screen_w = info.screen_size_px[0] as i32;
                    let screen_h = info.screen_size_px[1] as i32;
                    let left_px = (info.viewport.min.x * ppp).round() as i32;
                    let top_px = (info.viewport.min.y * ppp).round() as i32;
                    let vw = (info.viewport.width() * ppp).round().max(1.0) as i32;
                    let vh = (info.viewport.height() * ppp).round().max(1.0) as i32;
                    let from_bottom_px = screen_h - (top_px + vh);

                    unsafe {
                        let mut state = gl_state.lock().unwrap();
                        if let Some(fbo) = state.ensure_target(gl, vw, vh) {
                            let fbo_id = fbo.0.get() as i32;
                            let target_fbo = glow_painter.intermediate_fbo();
                            let force = !state.ready;
                            if mpv.render_to_fbo(fbo_id, vw, vh, force) { state.ready = true; }
                            if !state.ready {
                                gl.bind_framebuffer(glow::FRAMEBUFFER, target_fbo);
                                return;
                            }
                            gl.disable(glow::SCISSOR_TEST);
                            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
                            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, target_fbo);
                            gl.blit_framebuffer(
                                0,
                                0,
                                vw,
                                vh,
                                left_px,
                                from_bottom_px,
                                left_px + vw,
                                from_bottom_px + vh,
                                glow::COLOR_BUFFER_BIT,
                                glow::NEAREST,
                            );
                            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
                            gl.bind_framebuffer(glow::FRAMEBUFFER, target_fbo);
                            gl.viewport(0, 0, screen_w, screen_h);
                        } else {
                            gl.bind_framebuffer(glow::FRAMEBUFFER, glow_painter.intermediate_fbo());
                        }
                    }
                })),
            };
            painter.add(callback);
        } else if let Some(ref media) = self.current_media {
            let label = match media.kind {
                MediaKind::Audio => format!("🎵 {}", media.path.display()),
                MediaKind::Image => format!("🖼 {}", media.path.display()),
                _ => format!("🎬 {}", media.path.display()),
            };
            self.draw_video_placeholder(&painter, vr, &label, media.kind == MediaKind::Video);
        } else {
            self.draw_video_placeholder(
                &painter,
                vr,
                "Arraste um vídeo aqui ou pressione Ctrl+O",
                false,
            );
        }


        // Video mouse interactions
        if self.modal.is_none() && self.active_menu.is_none() && self.context_menu_pos.is_none() {
            let resp = interact_rect(ctx, Id::new("video_surface"), vr, Sense::click());
            if resp.double_clicked() {
                self.toggle_fullscreen(ctx);
            } else if resp.clicked() {
                self.toggle_playback();
            } else if resp.secondary_clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    self.context_menu_pos = Some(pos);
                }
            }

            let scroll = ctx.input(|i| i.raw_scroll_delta.y);
            let hover_pos = ctx.input(|i| i.pointer.hover_pos());
            if scroll.abs() >= 0.5 && hover_pos.map(|p| vr.contains(p)).unwrap_or(false) {
                let ctrl = ctx.input(|i| i.modifiers.ctrl);
                if ctrl {
                    self.adjust_volume(scroll * 2.0);
                } else {
                    self.seek_relative(-scroll as f64 * 0.5);
                }
            }
        }
    }

    fn draw_video_placeholder(
        &self,
        painter: &egui::Painter,
        vr: Rect,
        text: &str,
        is_video: bool,
    ) {
        let center = vr.center();
        if is_video && self.playing {
            let t = self.anim_time * 2.0;
            let radius = 56.0 + (t.sin() * 5.0);
            painter.circle_stroke(
                center,
                radius,
                Stroke::new(2.0_f32, Color32::from_rgba_unmultiplied(0x00, 0x78, 0xd7, 180)),
            );
        }

        painter.text(
            Pos2::new(center.x, center.y - 14.0),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(18.0),
            Color32::from_rgb(0xaa, 0xaa, 0xaa),
        );

        let hint = if self.current_media.is_some() {
            "Duplo clique para tela cheia • Espaço para play/pause"
        } else {
            "Ctrl+O Arquivo • Ctrl+U URL • Clique direito para opções"
        };
        painter.text(
            Pos2::new(center.x, center.y + 18.0),
            Align2::CENTER_CENTER,
            hint,
            FontId::proportional(13.0),
            Color32::from_rgb(0x66, 0x66, 0x66),
        );
    }

    fn draw_seekbar(&mut self, ctx: &Context, layout: &LayoutRects) {
        let strip = layout.seek_strip;
        let dur = self.duration.max(0.0);
        let time_from_x = |x: f32| -> f64 {
            let frac = ((x - strip.left()) / strip.width().max(1.0)).clamp(0.0, 1.0);
            frac as f64 * dur
        };

        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("seekbar")));
        painter.rect_filled(layout.seekbar, 0.0, Color32::from_rgb(0x0d, 0x0d, 0x0d));
        painter.rect_filled(strip, 2.0, Color32::from_rgb(0x1f, 0x1f, 0x1f));

        let base_active = self.modal.is_none() && self.active_menu.is_none();
        if base_active && dur > 0.0 {
            let resp = interact_rect(ctx, Id::new("seekbar"), layout.seekbar, Sense::click_and_drag());
            let pointer = ctx.input(|i| i.pointer.hover_pos());
            let ptr = resp.interact_pointer_pos().or(pointer);
            let over = resp.hovered() || resp.dragged();

            if over {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }

            self.hover_seek = if over {
                ptr.map(|q| time_from_x(q.x))
            } else {
                None
            };

            if resp.drag_started() {
                self.dragging_seek = true;
                self.drag_was_playing = self.playing;
                self.drag_target = ptr.map(|q| time_from_x(q.x));
            }
            if resp.dragged() && self.dragging_seek {
                self.drag_target = ptr.map(|q| time_from_x(q.x));
            }
            if resp.drag_stopped() && self.dragging_seek {
                if let Some(t) = self.drag_target {
                    self.set_position(t);
                    self.flash_osd(&format_time(t));
                }
                self.dragging_seek = false;
                self.drag_target = None;
                if self.drag_was_playing {
                    self.play();
                }
            } else if resp.clicked() && !self.dragging_seek {
                if let Some(q) = ptr {
                    let t = time_from_x(q.x);
                    self.set_position(t);
                    self.flash_osd(&format_time(t));
                }
            }
        } else {
            self.hover_seek = None;
        }

        let display_pos = if self.dragging_seek {
            self.drag_target.unwrap_or(self.position)
        } else {
            self.position
        };
        let frac = if dur > 0.0 {
            (display_pos / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let marker_x = strip.left() + frac * strip.width();

        if marker_x > strip.left() {
            painter.rect_filled(
                Rect::from_min_max(strip.min, Pos2::new(marker_x, strip.max.y)),
                2.0,
                Color32::from_rgb(0x00, 0x78, 0xd7),
            );
        }

        if let Some(h) = self.hover_seek {
            if !self.dragging_seek && dur > 0.0 {
                let hf = (h / dur).clamp(0.0, 1.0) as f32;
                let hx = strip.left() + hf * strip.width();
                let text = format_time(h);
                let font = FontId::proportional(11.5);
                let tw = ctx.fonts(|f| {
                    f.layout_no_wrap(text.clone(), font.clone(), Color32::WHITE)
                        .size()
                        .x
                });
                let box_w = tw + 14.0;
                let box_rect = Rect::from_min_size(
                    Pos2::new(
                        (hx - box_w * 0.5).clamp(
                            layout.screen.left() + 2.0,
                            layout.screen.right() - box_w - 2.0,
                        ),
                        strip.top() - 25.0,
                    ),
                    Vec2::new(box_w, 20.0),
                );
                painter.rect_filled(
                    box_rect,
                    3.0,
                    Color32::from_rgba_unmultiplied(22, 24, 26, 238),
                );
                painter.rect_stroke(
                    box_rect,
                    3.0,
                    Stroke::new(1.0_f32, Color32::from_rgb(96, 102, 110)),
                    StrokeKind::Inside,
                );
                painter.text(
                    box_rect.center(),
                    Align2::CENTER_CENTER,
                    text,
                    font,
                    Color32::WHITE,
                );
            }
        }
    }

    fn draw_controls(&mut self, ctx: &Context, layout: &LayoutRects) {
        if layout.controls.height() <= 0.0 {
            return;
        }
        let rect = layout.controls;
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("controls")));
        painter.rect_filled(rect, 0.0, Color32::from_rgb(0x12, 0x12, 0x12));
        painter.line_segment(
            [rect.left_top(), rect.right_top()],
            Stroke::new(1.0_f32, Color32::from_rgb(0x1e, 0x1e, 0x1e)),
        );

        let cy = rect.center().y;
        let base_active = self.modal.is_none() && self.active_menu.is_none();

        let button_step = ((rect.width() - 270.0) / 8.0).clamp(24.0, 42.0);
        let buttons = [
            if self.playing { "⏸" } else { "▶" },
            "⏹",
            "⏮",
            "⏪",
            "⏩",
            "⏭",
            "⏭|",
            "📂",
        ];

        for (i, icon) in buttons.iter().enumerate() {
            let br = Rect::from_min_size(
                Pos2::new(rect.left() + 8.0 + i as f32 * button_step, cy - 17.0),
                Vec2::new(button_step - 2.0, 34.0),
            );
            let resp = interact_rect(ctx, Id::new(("ctrl_btn", i)), br, Sense::click());
            if resp.hovered() {
                painter.rect_filled(br, 4.0, Color32::from_rgb(0x2a, 0x2a, 0x2a));
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            painter.text(
                br.center(),
                Align2::CENTER_CENTER,
                *icon,
                FontId::proportional(16.0),
                Color32::WHITE,
            );

            if resp.clicked() && base_active {
                match i {
                    0 => self.toggle_playback(),
                    1 => self.stop(),
                    2 => self.playlist_prev(),
                    3 => self.seek_relative(-10.0),
                    4 => self.seek_relative(10.0),
                    5 => self.playlist_next(),
                    6 => self.next_frame(),
                    7 => self.spawn_file_dialog(),
                    _ => {}
                }
            }
        }

        let film = self.settings.lock().unwrap().video.film_mode;
        let film_left = rect.left() + 12.0 + 8.0 * button_step;
        let film_rect = Rect::from_min_size(Pos2::new(film_left, cy - 12.0), Vec2::new(108.0, 24.0));
        if film_rect.right() <= rect.right() - 160.0 {
            let resp = interact_rect(ctx, Id::new("film_mode"), film_rect, Sense::click());
            painter.rect_filled(film_rect, 3.0, if film { Color32::from_rgb(0x00, 0x68, 0xb9) } else { Color32::from_rgb(0x2b, 0x2b, 0x2b) });
            painter.text(film_rect.center(), Align2::CENTER_CENTER,
                if film { "Filme: ligado" } else { "Filme: desligado" },
                FontId::proportional(11.5), Color32::WHITE);
            if resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
            if resp.on_hover_text("Modo Filme: conversão leve de HDR para SDR, sem filtros de imagem.").clicked() && base_active {
                self.toggle_film_mode();
            }
        }

        // Volume control (right side)
        let vol_box_w = 100.0;
        let vol_box = Rect::from_min_size(
            Pos2::new(rect.right() - 12.0 - vol_box_w, cy - 11.0),
            Vec2::new(vol_box_w, 22.0),
        );
        let speaker_rect = Rect::from_min_size(
            Pos2::new(vol_box.left() - 38.0, cy - 16.0),
            Vec2::new(34.0, 32.0),
        );

        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let over_vol = pointer
            .map(|q| vol_box.contains(q) || speaker_rect.contains(q))
            .unwrap_or(false)
            && base_active;

        let mut speaker_hover = false;
        let mut speaker_click = false;

        if base_active {
            let sr = interact_rect(ctx, Id::new("vol_speaker"), speaker_rect, Sense::click());
            speaker_hover = sr.hovered();
            speaker_click = sr.clicked();

            let br = interact_rect(ctx, Id::new("vol_box"), vol_box, Sense::click_and_drag());
            if br.clicked() || br.dragged() {
                if let Some(p) = br.interact_pointer_pos() {
                    let frac = ((p.x - vol_box.left()) / vol_box.width()).clamp(0.0, 1.0);
                    self.mpv.set_volume(frac as f64 * 100.0);
                }
            }
        }

        let vol_icon = if self.muted || self.volume <= 0.0 {
            "🔇"
        } else if self.volume < 30.0 {
            "🔈"
        } else if self.volume < 70.0 {
            "🔉"
        } else {
            "🔊"
        };
        let icon_color = if self.muted {
            Color32::from_rgb(0xee, 0x6b, 0x6b)
        } else if speaker_hover {
            Color32::WHITE
        } else {
            Color32::from_rgb(0xc0, 0xc0, 0xc0)
        };
        painter.text(
            speaker_rect.center(),
            Align2::CENTER_CENTER,
            vol_icon,
            FontId::proportional(18.0),
            icon_color,
        );

        painter.rect_filled(vol_box, 2.0, Color32::from_rgb(0x1a, 0x1a, 0x1a));
        painter.rect_stroke(
            vol_box,
            2.0,
            Stroke::new(1.0_f32, Color32::from_rgb(0x44, 0x44, 0x44)),
            StrokeKind::Inside,
        );

        let vol_frac = (self.volume / 100.0).clamp(0.0, 1.0) as f32;
        if vol_frac > 0.0 {
            let filled = Rect::from_min_size(
                vol_box.min,
                Vec2::new(vol_box.width() * vol_frac, vol_box.height()),
            );
            painter.rect_filled(filled, 2.0, Color32::from_rgb(0x00, 0x78, 0xd7));
        }

        let vol_text = if self.muted {
            "Mudo".to_string()
        } else {
            format!("{:.0}%", self.volume.clamp(0.0, 100.0))
        };
        painter.text(
            vol_box.center(),
            Align2::CENTER_CENTER,
            vol_text,
            FontId::proportional(11.5),
            Color32::from_rgb(0xf2, 0xf2, 0xf2),
        );

        if speaker_click {
            self.toggle_mute();
        }
        if over_vol {
            let scroll = ctx.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() >= 0.5 {
                self.adjust_volume(scroll * 2.0);
            }
        }
    }

    fn draw_status_bar(&self, ctx: &Context, layout: &LayoutRects) {
        if layout.status.height() <= 0.0 {
            return;
        }
        let rect = layout.status;
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("statusbar")));
        painter.rect_filled(rect, 0.0, Color32::from_rgb(0x0d, 0x0d, 0x0d));

        let cy = rect.center().y;
        let font = FontId::proportional(12.0);
        let col = Color32::from_rgb(0xc0, 0xc0, 0xc0);

        let state = match self.mpv.state() {
            PlaybackState::Playing => "▶ Reproduzindo",
            PlaybackState::Paused => "⏸ Pausado",
            PlaybackState::Buffering => "Carregando",
            PlaybackState::Error => "Erro",
            PlaybackState::Stopped => "■ Parado",
        };
        painter.text(
            Pos2::new(rect.left() + 12.0, cy),
            Align2::LEFT_CENTER,
            state,
            font.clone(),
            col,
        );

        let time_text = format!("{} / {}  ({})", format_time(self.position), format_time(self.duration), format_speed(self.speed));
        let time_width = painter.layout_no_wrap(time_text.clone(), font.clone(), col).size().x;
        let max_x = rect.right() - 24.0 - time_width;
        let mut x = rect.left() + painter.layout_no_wrap(state.to_string(), font.clone(), col).size().x + 28.0;
        if self.current_media.is_some() {
            let info = self.mpv.media_info();
            let mut badges = Vec::new();
            if info.width > 0 {
                let active = !matches!(info.hwdec_active.as_str(), "" | "no" | "none");
                badges.push((if active { format!("GPU: {}", info.hwdec_active) } else { "CPU".to_string() },
                    if active { Color32::from_rgb(0x60, 0xc0, 0xff) } else { col }));
                badges.push((format!("{}x{}", info.width, info.height), col));
                if let Some(track) = info.track_list.iter().find(|t| t.track_type == "video" && t.selected) {
                    badges.push((track.codec.to_uppercase(), col));
                }
                if self.settings.lock().unwrap().video.film_mode && crate::video_policy::is_hdr(&info.transfer) {
                    badges.push(("HDR → SDR".to_string(), col));
                }
            }
            if let Some(track) = info.track_list.iter().find(|t| t.track_type == "audio" && t.selected) {
                badges.push((track.codec.to_uppercase(), col));
            }
            for (badge, color) in badges {
                let g = painter.layout_no_wrap(badge, font.clone(), color);
                let size = g.size();
                if x + size.x > max_x { break; }
                painter.galley(Pos2::new(x, cy - size.y * 0.5), g, color);
                x += size.x + 12.0;
            }
        }

        painter.text(
            Pos2::new(rect.right() - 12.0, cy),
            Align2::RIGHT_CENTER,
            time_text,
            font,
            col,
        );
    }

    fn draw_playlist(&mut self, ctx: &Context, layout: &LayoutRects) {
        let Some(playlist_rect) = layout.playlist else {
            return;
        };

        let mut clicked_item: Option<usize> = None;
        let mut close_clicked = false;
        let mut add_clicked = false;
        let mut clear_clicked = false;

        egui::Area::new(Id::new("playlist_area"))
            .order(Order::Middle)
            .fixed_pos(playlist_rect.min)
            .show(ctx, |ui| {
                ui.set_width(playlist_rect.width());
                ui.set_height(playlist_rect.height());

                egui::Frame::new()
                    .fill(Color32::from_rgb(0x16, 0x18, 0x1b))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0x30, 0x36, 0x3e)))
                    .inner_margin(Margin::same(0))
                    .show(ui, |ui| {
                        let (head_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 36.0),
                            Sense::hover(),
                        );
                        let painter = ui.painter();
                        painter.rect_filled(head_rect, 0.0, Color32::from_rgb(0x1e, 0x20, 0x24));
                        painter.line_segment(
                            [head_rect.left_bottom(), head_rect.right_bottom()],
                            Stroke::new(1.0_f32, Color32::from_rgb(0x30, 0x36, 0x3e)),
                        );
                        painter.text(
                            Pos2::new(head_rect.left() + 12.0, head_rect.center().y),
                            Align2::LEFT_CENTER,
                            "📋 Lista de Reprodução",
                            FontId::proportional(13.0),
                            Color32::from_rgb(0xf4, 0xf4, 0xf4),
                        );

                        let add_rect = Rect::from_center_size(
                            Pos2::new(head_rect.right() - 72.0, head_rect.center().y),
                            Vec2::new(24.0, 24.0),
                        );
                        let clr_rect = Rect::from_center_size(
                            Pos2::new(head_rect.right() - 45.0, head_rect.center().y),
                            Vec2::new(24.0, 24.0),
                        );
                        let close_rect = Rect::from_center_size(
                            Pos2::new(head_rect.right() - 18.0, head_rect.center().y),
                            Vec2::new(24.0, 24.0),
                        );

                        let r_add = ui.interact(add_rect, Id::new("pl_add"), Sense::click());
                        let r_clr = ui.interact(clr_rect, Id::new("pl_clr"), Sense::click());
                        let r_close = ui.interact(close_rect, Id::new("pl_close"), Sense::click());

                        for (r, box_r, sym) in [
                            (&r_add, add_rect, "+"),
                            (&r_clr, clr_rect, "🗑"),
                            (&r_close, close_rect, "✕"),
                        ] {
                            if r.hovered() {
                                ui.painter().rect_filled(
                                    box_r,
                                    4.0,
                                    Color32::from_rgb(0x3a, 0x3a, 0x3a),
                                );
                            }
                            ui.painter().text(
                                box_r.center(),
                                Align2::CENTER_CENTER,
                                sym,
                                FontId::proportional(13.0),
                                Color32::WHITE,
                            );
                        }
                        if r_add.clicked() {
                            add_clicked = true;
                        }
                        if r_clr.clicked() {
                            clear_clicked = true;
                        }
                        if r_close.clicked() {
                            close_clicked = true;
                        }

                        let list_h = (playlist_rect.height() - 36.0).max(40.0);
                        egui::ScrollArea::vertical()
                            .id_salt("playlist_scroll")
                            .max_height(list_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if self.playlist.entries.is_empty() {
                                    ui.add_space(20.0);
                                    ui.centered_and_justified(|ui| {
                                        ui.label(
                                            egui::RichText::new("A lista está vazia")
                                                .font(FontId::proportional(13.0))
                                                .color(Color32::from_rgb(0x88, 0x88, 0x88)),
                                        );
                                    });
                                } else {
                                    for (i, entry) in self.playlist.entries.iter().enumerate() {
                                        let (row_rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(ui.available_width(), 30.0),
                                            Sense::click(),
                                        );
                                        let painter = ui.painter();
                                        let selected = i == self.playlist.current_index;

                                        if selected {
                                            painter.rect_filled(
                                                row_rect,
                                                0.0,
                                                Color32::from_rgb(0x2a, 0x46, 0x5e),
                                            );
                                            painter.rect_filled(
                                                Rect::from_min_max(
                                                    row_rect.min,
                                                    Pos2::new(row_rect.left() + 3.0, row_rect.max.y),
                                                ),
                                                0.0,
                                                Color32::from_rgb(0x00, 0x78, 0xd7),
                                            );
                                        } else if resp.hovered() {
                                            painter.rect_filled(
                                                row_rect,
                                                0.0,
                                                Color32::from_rgb(0x22, 0x26, 0x2c),
                                            );
                                        }

                                        let name = entry
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or_else(|| entry.to_str().unwrap_or("Desconhecido"));
                                        let name_color = if selected {
                                            Color32::from_rgb(0xbe, 0xde, 0xf2)
                                        } else {
                                            Color32::from_rgb(0xe2, 0xe8, 0xee)
                                        };
                                        painter.text(
                                            Pos2::new(row_rect.left() + 12.0, row_rect.center().y),
                                            Align2::LEFT_CENTER,
                                            name,
                                            FontId::proportional(12.5),
                                            name_color,
                                        );

                                        if resp.clicked() || resp.double_clicked() {
                                            clicked_item = Some(i);
                                        }
                                    }
                                }
                            });
                    });
            });

        if close_clicked {
            self.show_playlist = false;
        }
        if add_clicked {
            self.spawn_file_dialog();
        }
        if clear_clicked {
            self.stop();
            self.playlist.clear();
        }
        if let Some(i) = clicked_item {
            self.playlist.set_index(i);
            self.play_playlist_item(i);
        }
    }

    fn draw_nav_overlay(&mut self, ctx: &Context, layout: &LayoutRects) {
        let Some(nav_rect) = layout.nav_overlay else {
            return;
        };

        let painter =
            ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::new("nav_overlay")));
        painter.rect_filled(
            nav_rect,
            4.0,
            Color32::from_rgba_unmultiplied(22, 24, 28, 235),
        );
        painter.rect_stroke(
            nav_rect,
            4.0,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(92, 100, 112, 220)),
            StrokeKind::Inside,
        );

        let labels = ["⏮ Início", "⏪ -20s", "⏪ -5s", "⏩ +5s", "⏩ +20s", "⏭ Fim"];
        let bw = nav_rect.width() / labels.len() as f32;
        let base_active = self.modal.is_none() && self.active_menu.is_none();

        for (i, label) in labels.iter().enumerate() {
            let br = Rect::from_min_size(
                Pos2::new(nav_rect.left() + i as f32 * bw, nav_rect.top()),
                Vec2::new(bw, nav_rect.height()),
            );
            let mut hovered = false;
            let mut clicked = false;

            if base_active {
                let resp = interact_rect(ctx, Id::new(("nav_btn", i)), br, Sense::click());
                hovered = resp.hovered();
                clicked = resp.clicked();
                if hovered {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }

            if hovered {
                painter.rect_filled(br.shrink(2.0), 3.0, Color32::from_rgb(0x3e, 0x46, 0x52));
            }

            painter.text(
                br.center(),
                Align2::CENTER_CENTER,
                *label,
                FontId::proportional(12.0),
                Color32::from_rgb(0xe8, 0xec, 0xf0),
            );

            if clicked {
                match i {
                    0 => self.set_position(0.0),
                    1 => self.seek_relative(-20.0),
                    2 => self.seek_relative(-5.0),
                    3 => self.seek_relative(5.0),
                    4 => self.seek_relative(20.0),
                    5 => self.set_position((self.duration - 0.5).max(0.0)),
                    _ => {}
                }
            }
        }
    }

    fn draw_osd(&mut self, ctx: &Context, layout: &LayoutRects) {
        let show_osc = self.settings.lock().unwrap().ui.show_osc;
        if !show_osc {
            return;
        }

        if let Some(ref osd) = self.osd_message {
            let elapsed = osd.start_time.elapsed().as_secs_f32();
            if elapsed < OSD_FADE_TIME {
                ctx.request_repaint_after(Duration::from_millis(100));
                let fade = (1.0 - ((elapsed - 2.0) / 0.5).clamp(0.0, 1.0)).clamp(0.0, 1.0);
                let alpha = (190.0 * fade) as u8;
                let font_size = self.settings.lock().unwrap().ui.font_size as f32 + 6.0;
                let font = FontId::proportional(font_size);
                let vr = layout.video;

                let lines: Vec<&str> = osd.text.lines().collect();
                let mut width = 0.0f32;
                for line in &lines {
                    width = width.max(ctx.fonts(|f| {
                        f.layout_no_wrap((*line).to_string(), font.clone(), Color32::WHITE)
                            .size()
                            .x
                    }));
                }
                let line_h = font_size * 1.25;
                let pad = 14.0;
                let box_rect = Rect::from_min_size(
                    Pos2::new(vr.left() + 18.0, vr.top() + 18.0),
                    Vec2::new(
                        width + pad * 2.0,
                        lines.len().max(1) as f32 * line_h + pad * 2.0,
                    ),
                );

                let painter =
                    ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::new("osd")));
                painter.rect_filled(box_rect, 4.0, Color32::from_black_alpha(alpha));

                let text_col = Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * fade) as u8);
                for (i, line) in lines.iter().enumerate() {
                    let pos = Pos2::new(
                        box_rect.left() + pad,
                        box_rect.top() + pad + line_h * (i as f32 + 0.5),
                    );
                    painter.text(
                        pos + Vec2::new(1.0, 1.0),
                        Align2::LEFT_CENTER,
                        *line,
                        font.clone(),
                        Color32::from_black_alpha(alpha),
                    );
                    painter.text(pos, Align2::LEFT_CENTER, *line, font.clone(), text_col);
                }
            } else {
                self.osd_message = None;
                if !self.osd_queue.is_empty() {
                    self.osd_message = Some(OsdMessage {
                        text: self.osd_queue.remove(0),
                        start_time: Instant::now(),
                    });
                }
            }
        }
    }

    fn draw_context_menu(&mut self, ctx: &Context) {
        let Some(pos) = self.context_menu_pos else {
            return;
        };
        let mut close = false;

        egui::Area::new(Id::new("video_context_menu"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(195.0);
                    if ui.button(if self.playing { "⏸ Pausar" } else { "▶ Reproduzir" }).clicked() {
                        self.toggle_playback();
                        close = true;
                    }
                    if ui.button("⏹ Parar").clicked() {
                        self.stop();
                        close = true;
                    }
                    ui.separator();
                    if ui.button("📂 Abrir Arquivo...").clicked() {
                        self.spawn_file_dialog();
                        close = true;
                    }
                    if ui.button("📁 Abrir Pasta...").clicked() {
                        self.spawn_folder_dialog();
                        close = true;
                    }
                    if ui.button("🌐 Abrir URL...").clicked() {
                        self.modal = Some(ModalDialog::OpenUrl {
                            input: String::new(),
                        });
                        close = true;
                    }
                    ui.separator();
                    if ui.button("📋 Lista de Reprodução").clicked() {
                        self.show_playlist = !self.show_playlist;
                        close = true;
                    }
                    if ui.button("🖥 Tela Cheia").clicked() {
                        self.toggle_fullscreen(ctx);
                        close = true;
                    }
                    if ui.button("⚙ Preferências").clicked() {
                        self.modal = Some(ModalDialog::Preferences);
                        close = true;
                    }
                });
            });

        if close
            || (ctx.input(|i| i.pointer.any_pressed()) && !ctx.is_pointer_over_area())
        {
            self.context_menu_pos = None;
        }
    }

    fn open_mpv_options(&mut self) {
        match crate::mpv_config::Editor::open(&self.mpv) {
            Ok(editor) => self.modal = Some(ModalDialog::MpvOptions(editor)),
            Err(err) => self.flash_osd(&format!("Erro ao abrir mpv.conf: {err}")),
        }
    }

    fn draw_modal(&mut self, ctx: &Context) {
        let Some(modal) = self.modal.clone() else {
            return;
        };

        let mut open = true;
        let mut next_modal = Some(modal.clone());

        match modal {
            ModalDialog::OpenUrl { mut input } => {
                egui::Window::new("Abrir URL / Stream")
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        ui.label("Informe a URL do vídeo ou stream (HTTP, HLS, RTSP):");
                        let resp = ui.text_edit_singleline(&mut input);
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            if !input.trim().is_empty() {
                                self.open_paths_or_urls(&[input.trim().to_string()]);
                                next_modal = None;
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Abrir").clicked() && !input.trim().is_empty() {
                                self.open_paths_or_urls(&[input.trim().to_string()]);
                                next_modal = None;
                            }
                            if ui.button("Cancelar").clicked() {
                                next_modal = None;
                            }
                        });
                    });
                if next_modal.is_some() {
                    next_modal = Some(ModalDialog::OpenUrl { input });
                }
            }
            ModalDialog::Preferences => {
                egui::Window::new("Preferências")
                    .open(&mut open)
                    .collapsible(false)
                    .default_width(440.0)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        if ui.button("Configurações do MPV (avançadas)...").clicked() {
                            match crate::mpv_config::Editor::open(&self.mpv) {
                                Ok(editor) => next_modal = Some(ModalDialog::MpvOptions(editor)),
                                Err(err) => self.flash_osd(&format!("Erro ao abrir mpv.conf: {err}")),
                            }
                        }
                        ui.small("mpv.conf tem prioridade nas opções comuns. O perfil leve é protegido.");
                        let mut settings = self.settings.lock().unwrap();
                        ui.heading("Vídeo");
                        ui.horizontal(|ui| {
                            ui.label("Decodificador Hardware:");
                            egui::ComboBox::from_id_salt("hwdec_combo")
                                .selected_text(&settings.video.hwdec)
                                .show_ui(ui, |ui| {
                                    for opt in ["auto", "auto-copy", "vaapi", "vaapi-copy", "vdpau", "vdpau-copy", "nvdec", "nvdec-copy", "no"] {
                                        ui.selectable_value(&mut settings.video.hwdec, opt.to_string(), opt);
                                    }
                                });
                        });
                        ui.small("Ajuste HDR → SDR pelo botão Modo Filme na barra de reprodução.");
                        ui.small("Sem filtros de ampliação, nitidez ou interpolação.");
                        ui.separator();
                        ui.heading("Áudio");
                        ui.horizontal(|ui| {
                            ui.label("Saída de Áudio:");
                            egui::ComboBox::from_id_salt("ao_combo")
                                .selected_text(&settings.audio.ao)
                                .show_ui(ui, |ui| {
                                    for opt in ["auto", "pipewire", "pulse", "alsa", "jack"] {
                                        ui.selectable_value(&mut settings.audio.ao, opt.to_string(), opt);
                                    }
                                });
                        });
                        ui.checkbox(&mut settings.audio.audio_passthrough, "Audio Passthrough (AC3/DTS/TrueHD)");

                        ui.separator();
                        ui.heading("Interface");
                        ui.checkbox(&mut settings.ui.show_menubar, "Mostrar barra de menus");
                        ui.checkbox(&mut settings.ui.show_osc, "Mostrar OSD");

                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Aplicar e Salvar").clicked() {
                                self.mpv.apply_settings(&settings);
                                let _ = settings.save();
                                next_modal = None;
                            }
                            if ui.button("Fechar").clicked() {
                                next_modal = None;
                            }
                        });
                    });
            }
            ModalDialog::MpvOptions(mut editor) => {
                let width = (ctx.screen_rect().width() - 48.0).clamp(300.0, 720.0);
                let mut close = false;
                egui::Window::new("Configurações do MPV")
                    .open(&mut open)
                    .collapsible(false)
                    .default_width(width)
                    .max_size(Vec2::new(width, (ctx.screen_rect().height() - 24.0).max(180.0)))
                    .vscroll(true)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| { close = editor.show(ui, &self.mpv); });
                next_modal = if close { None } else { Some(ModalDialog::MpvOptions(editor)) };
            }
            ModalDialog::MediaInfo | ModalDialog::CodecInfo | ModalDialog::Statistics => {
                let title = match modal {
                    ModalDialog::MediaInfo => "Informações da Mídia",
                    ModalDialog::CodecInfo => "Informações de Codec & Hardware",
                    _ => "Estatísticas de Reprodução",
                };
                let info = self.mpv.media_info();
                let hw = self.mpv.get_hwdec_info();
                egui::Window::new(title)
                    .open(&mut open)
                    .collapsible(false)
                    .default_width(420.0)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        ui.label(format!("Arquivo: {}", if info.filename.is_empty() { "-" } else { &info.filename }));
                        ui.label(format!("Resolução: {}x{} @ {:.2} fps", info.width, info.height, info.fps));
                        ui.label(format!("Codec de Vídeo: {}", if info.video_codec.is_empty() { "-" } else { &info.video_codec }));
                        ui.label(format!("Codec de Áudio: {}", if info.audio_codec.is_empty() { "-" } else { &info.audio_codec }));
                        ui.label(format!("HWDec (solicitado / ativo): {} / {}", hw.requested, if hw.active.is_empty() { "nenhum" } else { &hw.active }));
                        ui.label(format!("VO ativo: {}", if hw.vo.is_empty() { "-" } else { &hw.vo }));
                        ui.label(format!("Transferência: {} | Cores: {}", info.transfer, info.primaries));
                        ui.label(format!("Quadros perdidos: reprodução {} | decodificador {}", info.dropped_frames, info.decoder_drops));
                        if let Some(sync) = info.avsync { ui.label(format!("Diferença áudio/vídeo: {:.1} ms", sync * 1000.0)); }

                        if let Some(ref item) = self.current_media {
                            if item.size_bytes > 0 {
                                ui.label(format!("Tamanho: {}", format_file_size(item.size_bytes)));
                            }
                        }
                        if !info.track_list.is_empty() {
                            ui.separator();
                            ui.label("Faixas:");
                            for t in &info.track_list {
                                let mark = if t.selected { "●" } else { "○" };
                                ui.label(format!(
                                    "{} [{}] #{} {} ({}) {}",
                                    mark, t.track_type, t.id, t.codec, t.lang, t.title
                                ));
                            }
                        }
                        ui.separator();
                        if ui.button("Fechar").clicked() {
                            next_modal = None;
                        }
                    });
            }
            ModalDialog::Equalizer => {
                egui::Window::new("Equalizador de Áudio (10 Bandas)")
                    .open(&mut open)
                    .collapsible(false)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        let freqs = ["31Hz", "62Hz", "125Hz", "250Hz", "500Hz", "1kHz", "2kHz", "4kHz", "8kHz", "16kHz"];
                        let mut settings = self.settings.lock().unwrap();
                        ui.checkbox(&mut settings.audio.equalizer_enabled, "Ativar Equalizador");
                        if settings.audio.audio_passthrough { ui.label("Desative o passthrough nas preferências para usar o equalizador."); }
                        for (i, freq) in freqs.iter().enumerate() {
                            if let Some(band) = settings.audio.equalizer_bands.get_mut(i) {
                                ui.add(egui::Slider::new(band, -12.0..=12.0).text(*freq));
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Resetar").clicked() {
                                settings.audio.equalizer_bands.fill(0.0);
                            }
                            if ui.button("Fechar").clicked() {
                                self.mpv.apply_settings(&settings);
                                if let Err(err) = settings.save() { tracing::error!("Falha ao salvar: {err}"); }
                                next_modal = None;
                            }
                        });
                    });
            }
            ModalDialog::Shortcuts => {
                egui::Window::new("Atalhos de Teclado")
                    .open(&mut open)
                    .collapsible(false)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        for (k, desc) in [
                            ("Espaço", "Play / Pausar"),
                            ("← / →", "Avançar / Voltar 10s"),
                            ("Ctrl + ← / →", "Avançar / Voltar 1 min"),
                            ("↑ / ↓", "Volume +5% / -5%"),
                            ("M", "Mudo"),
                            ("[ / ]", "Velocidade -0.1x / +0.1x"),
                            ("Backspace", "Resetar velocidade (1.0x)"),
                            (". / ,", "Próximo / Anterior quadro"),
                            ("F / F11", "Tela cheia"),
                            ("# / V", "Alternar faixa de áudio / legenda"),
                            ("S / Shift+S", "Captura de tela"),
                            ("Ctrl+O / Ctrl+U", "Abrir arquivo / URL"),
                            ("Ctrl+L", "Alternar playlist"),
                            ("Ctrl+P / Ctrl+I / Ctrl+,", "Estatísticas / Info / Preferências"),
                        ] {
                            ui.horizontal(|ui| {
                                ui.strong(k);
                                ui.label(format!("— {desc}"));
                            });
                        }
                        if ui.button("Fechar").clicked() {
                            next_modal = None;
                        }
                    });
            }
            ModalDialog::About => {
                egui::Window::new("Sobre — Linux Media Player")
                    .open(&mut open)
                    .collapsible(false)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        ui.heading("Linux Media Player v1.0.0");
                        ui.label("Player de mídia nativo em Rust com backend libmpv.");
                        ui.label("Renderização OpenGL integrada, decodificação por hardware conforme o suporte do sistema e legendas ASS/SRT/VTT.");
                        ui.separator();
                        if ui.button("Fechar").clicked() {
                            next_modal = None;
                        }
                    });
            }
        }

        if !open {
            self.modal = None;
        } else {
            self.modal = next_modal;
        }
    }

    // --- Actions ---

    fn toggle_playback(&mut self) {
        if matches!(self.mpv.state(), PlaybackState::Stopped | PlaybackState::Error) {
            self.play_playlist_item(self.playlist.current_index);
        } else {
            self.mpv.toggle_pause();
        }
    }

    fn play(&mut self) {
        self.mpv.play();
    }

    fn stop(&mut self) {
        self.mpv.stop();
        self.playing = false;
        self.position = 0.0;
        self.duration = 0.0;
        self.current_media = None;
    }

    fn seek_relative(&mut self, seconds: f64) {
        self.mpv.seek(seconds);
        self.flash_osd(&format_time((self.position + seconds).max(0.0)));
    }

    fn set_position(&mut self, pos: f64) {
        self.mpv.set_position(pos);
    }

    fn next_frame(&mut self) {
        self.mpv.next_frame();
    }

    fn adjust_volume(&mut self, delta: f32) {
        let new_vol = (self.volume + delta as f64).clamp(0.0, 100.0);
        self.mpv.set_volume(new_vol);
        self.flash_osd(&format!("Volume: {:.0}%", new_vol));
    }

    fn toggle_mute(&mut self) {
        self.mpv.toggle_mute();
    }

    fn playlist_next(&mut self) {
        if let Some(next) = self.playlist.next() {
            self.mpv.load_file(&next.to_string_lossy());
        }
    }

    fn playlist_prev(&mut self) {
        if let Some(prev) = self.playlist.prev() {
            self.mpv.load_file(&prev.to_string_lossy());
        }
    }

    fn play_playlist_item(&mut self, index: usize) {
        if let Some(path) = self.playlist.entries.get(index).cloned() {
            self.playlist.set_index(index);
            if !self.mpv.load_file(&path.to_string_lossy()) {
                self.flash_osd("Não foi possível abrir a mídia");
            }
        }
    }

    fn toggle_fullscreen(&mut self, ctx: &Context) {
        self.fullscreen = !self.fullscreen;
        self.mpv.set_fullscreen(self.fullscreen);
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
    }

    fn screenshot(&mut self, subtitles: bool) {
        match self.mpv.take_screenshot(subtitles) {
            Ok(()) => self.flash_osd("Captura salva"),
            Err(err) => self.flash_osd(&format!("Erro na captura: {err}")),
        }
    }

    fn flash_osd(&mut self, text: &str) {
        if self.osd_message.is_some() {
            self.osd_message = Some(OsdMessage { text: text.to_string(), start_time: Instant::now() });
            self.osd_queue.clear();
        } else {
            self.osd_message = Some(OsdMessage {
                text: text.to_string(),
                start_time: Instant::now(),
            });
        }
    }

    fn handle_key(&mut self, ctx: &Context, key: Key, modifiers: Modifiers) {
        let ctrl = modifiers.ctrl;
        let shift = modifiers.shift;
        let alt = modifiers.alt;

        if key == Key::Escape {
            if self.modal.is_some() {
                self.modal = None;
                return;
            }
            if self.active_menu.is_some() {
                self.active_menu = None;
                return;
            }
            if self.context_menu_pos.is_some() {
                self.context_menu_pos = None;
                return;
            }
            if self.fullscreen {
                self.toggle_fullscreen(ctx);
                return;
            }
        }

        if self.modal.is_some() {
            return;
        }

        match (key, ctrl, shift, alt) {
            (Key::Space, false, false, false) => self.toggle_playback(),
            (Key::F, false, false, false) | (Key::F11, false, false, false) => {
                self.toggle_fullscreen(ctx)
            }
            (Key::ArrowLeft, false, false, false) => self.seek_relative(-10.0),
            (Key::ArrowRight, false, false, false) => self.seek_relative(10.0),
            (Key::ArrowLeft, true, false, false) => self.seek_relative(-60.0),
            (Key::ArrowRight, true, false, false) => self.seek_relative(60.0),
            (Key::ArrowLeft, false, true, false) => self.seek_relative(-300.0),
            (Key::ArrowRight, false, true, false) => self.seek_relative(300.0),
            (Key::ArrowUp, false, false, false) => self.adjust_volume(5.0),
            (Key::ArrowDown, false, false, false) => self.adjust_volume(-5.0),
            (Key::M, false, false, false) => self.toggle_mute(),
            (Key::Num3, false, true, false) => self.mpv.cycle_audio_track(),
            (Key::Num3, true, true, false) => self.mpv.cycle_video_track(),
            (Key::V, false, false, false) => {
                self.mpv.cycle_subtitle();
                self.flash_osd("Legenda alternada");
            }
            (Key::OpenBracket, false, false, false) => {
                let new_speed = (self.speed - 0.1).max(0.01);
                self.mpv.set_speed(new_speed);
                self.flash_osd(&format_speed(new_speed));
            }
            (Key::CloseBracket, false, false, false) => {
                let new_speed = (self.speed + 0.1).min(100.0);
                self.mpv.set_speed(new_speed);
                self.flash_osd(&format_speed(new_speed));
            }
            (Key::OpenBracket, false, true, false) => self.mpv.set_speed((self.speed - 0.05).max(0.01)),
            (Key::CloseBracket, false, true, false) => self.mpv.set_speed((self.speed + 0.05).min(100.0)),
            (Key::J, false, false, false) => { let _ = self.mpv.command(&["add", "audio-delay", "-0.1"]); }
            (Key::K, false, false, false) => { let _ = self.mpv.command(&["add", "audio-delay", "0.1"]); }
            (Key::G, false, false, false) => { let _ = self.mpv.command(&["add", "sub-delay", "-0.1"]); }
            (Key::H, false, false, false) => { let _ = self.mpv.command(&["add", "sub-delay", "0.1"]); }
            (Key::Backspace, false, false, false) => {
                self.mpv.set_speed(1.0);
                self.flash_osd("1.00×");
            }
            (Key::Period, false, false, false) => self.next_frame(),
            (Key::Comma, false, false, false) => self.mpv.previous_frame(),
            (Key::S, false, false, false) => {
                self.screenshot(false);
            }
            (Key::S, false, true, false) => {
                self.screenshot(true);
            }
            (Key::N, false, false, false) => self.show_nav = !self.show_nav,
            (Key::I, true, false, false) => self.modal = Some(ModalDialog::MediaInfo),
            (Key::J, true, false, false) => self.modal = Some(ModalDialog::CodecInfo),
            (Key::P, true, false, false) => self.modal = Some(ModalDialog::Statistics),
            (Key::Comma, true, false, false) => self.modal = Some(ModalDialog::Preferences),
            (Key::L, true, false, false) => self.show_playlist = !self.show_playlist,
            (Key::O, true, false, false) => self.spawn_file_dialog(),
            (Key::U, true, false, false) => {
                self.modal = Some(ModalDialog::OpenUrl {
                    input: String::new(),
                });
            }
            _ => {}
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let keys: Vec<(Key, Modifiers)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });

        for (key, modifiers) in keys {
            if key == Key::Escape || !ctx.wants_keyboard_input() { self.handle_key(ctx, key, modifiers); }
        }

        let dropped: Vec<String> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
                .collect()
        });
        if !dropped.is_empty() {
            self.open_paths_or_urls(&dropped);
        }

        self.draw(ctx);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.mpv.destroy_render();
        if let Some(gl) = gl {
            if let Ok(mut state) = self.gl_state.lock() {
                unsafe { state.destroy(gl) };
            }
        }
        if let Err(err) = self.settings.lock().unwrap().save() { tracing::error!("Falha ao salvar: {err}"); }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string("window_maximized", self.window_maximized.to_string());
    }
}

// Register a real egui widget rather than accessing private memory internals.
fn interact_rect(ctx: &Context, id: Id, rect: Rect, sense: Sense) -> egui::Response {
    egui::Area::new(id)
        .order(Order::Background)
        .movable(false)
        .fixed_pos(rect.min)
        .show(ctx, |ui| ui.allocate_exact_size(rect.size(), sense).1)
        .inner
}
