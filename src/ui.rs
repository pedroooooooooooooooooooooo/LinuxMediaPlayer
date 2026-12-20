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

use crate::config::{Settings, SharedSettings, EndAction};
use crate::core::{MediaInfo, MpvPlayer, PlaybackState, PlayerEvent};
use crate::media::{
    classify_media, is_playlist_file, is_subtitle_file, load_playlist,
    MediaItem, MediaKind, Playlist,
};
use crate::util::{format_file_size, format_speed, format_time, get_media_files_in_dir};

const CONTROLS_HEIGHT: f32 = 48.0;
const SEEKBAR_HEIGHT: f32 = 16.0;
const STATUS_HEIGHT: f32 = 25.0;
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
    Shader(PathBuf),
    ImportProfile(PathBuf),
    ExportProfile(PathBuf),
    ExportDiagnostics(PathBuf),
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
    Assistant,
    Decoder { draft: Option<String>, status: Option<(String, bool)> },
    MpvOptions(crate::mpv_config::Editor),
    MediaInfo,
    CodecInfo,
    Statistics,
    Shortcuts,
    About,
    Equalizer,
    CinemaOptions { draft: Settings },
}

pub struct App {
    mpv: Arc<MpvPlayer>,
    settings: SharedSettings,
    gl_state: Arc<Mutex<MpvGlState>>,

    // Dialog channel
    dialog_ctx: Context,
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
    history: crate::session::History,
    resume_path: Option<PathBuf>,
    resume_saved: Instant,
    playlist_query: String,
    ab_a: Option<f64>,
    ab_b: Option<f64>,
    gpu_wait: Option<Instant>,
    gl_renderer: String,
    monitor: crate::adaptive::Monitor,
    hardware: Option<crate::adaptive::Hardware>,
    extras_key: Option<(i32,i32,bool,bool,bool,bool,String)>,
    shader_active: bool,
    rotation: i32,
    zoom: f64,
    preview_candidate: Option<(crate::thumbnail::Key, Instant)>,
    preview_worker: Option<Receiver<crate::thumbnail::ResultFrame>>,
    preview_result: Option<(crate::thumbnail::Key, Result<egui::TextureHandle,String>)>,
    diagnostics: Vec<(&'static str,String)>,
    diagnostic_updated: Instant,
    playback_errors: std::collections::VecDeque<String>,


    // UI state
    show_playlist: bool,
    show_nav: bool,
    dragging_seek: bool,
    drag_was_playing: bool,
    drag_target: Option<f64>,
    hover_seek: Option<f64>,


    // Animation & OSD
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

        if settings.ui.theme=="light"{cc.egui_ctx.set_theme(egui::Theme::Light);cc.egui_ctx.set_visuals(egui::Visuals::light());}
        let show_playlist = false;
        let shared_settings = Arc::new(Mutex::new(settings));
        let (dialog_tx, dialog_rx) = mpsc::channel();

        Self {
            mpv,
            settings: shared_settings,
            gl_state: Arc::new(Mutex::new(MpvGlState::default())),
            dialog_ctx: cc.egui_ctx.clone(),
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
            history: crate::session::History::load(),
            resume_path: None,
            resume_saved: Instant::now(),
            playlist_query: String::new(),
            ab_a: None, ab_b: None,
            gpu_wait: None,
            gl_renderer: cc.gl.as_ref().map(|gl|unsafe{gl.get_parameter_string(glow::RENDERER)}).unwrap_or_default(),
            monitor: Default::default(),
            hardware: None,
            extras_key: None, shader_active: false, rotation: 0, zoom: 0.0,
            preview_candidate: None, preview_worker: None, preview_result: None,
            diagnostics: Vec::new(), diagnostic_updated: Instant::now()-Duration::from_secs(2),
            playback_errors: std::collections::VecDeque::new(),

            show_playlist,
            show_nav: false,
            dragging_seek: false,
            drag_was_playing: false,
            drag_target: None,
            hover_seek: None,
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
        let wake = self.dialog_ctx.clone();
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
                wake.request_repaint();
            }
        });
    }

    fn spawn_folder_dialog(&self) {
        let tx = self.dialog_tx.clone();
        let wake = self.dialog_ctx.clone();
        std::thread::spawn(move || {
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("Abrir Pasta de Mídia")
                .pick_folder()
            {
                let _ = tx.send(DialogResult::Folder(folder));
                wake.request_repaint();
            }
        });
    }

    fn spawn_subtitle_dialog(&self) {
        let tx = self.dialog_tx.clone();
        let wake = self.dialog_ctx.clone();
        std::thread::spawn(move || {
            if let Some(file) = rfd::FileDialog::new()
                .set_title("Adicionar Legenda")
                .add_filter("Legendas", &["srt", "vtt", "ass", "ssa", "sub"])
                .pick_file()
            {
                let _ = tx.send(DialogResult::Subtitle(file));
                wake.request_repaint();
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
                DialogResult::Shader(path)=>{
                    if let Some(p)=crate::cinema::local_shader(&path.to_string_lossy()){
                        if let Some(ModalDialog::CinemaOptions { draft })=self.modal.as_mut(){draft.video.fsr_path=p;}
                        else {let mut settings=self.settings.lock().unwrap().clone();settings.video.fsr_path=p;
                        match settings.save(){Ok(())=>{*self.settings.lock().unwrap()=settings;self.extras_key=None;self.flash_osd("Shader selecionado");},Err(e)=>self.flash_osd(&e.to_string())}}
                    }else{self.flash_osd("Arquivo GLSL inválido");}
                }
                DialogResult::ImportProfile(path)=>{
                    let mut settings=self.settings.lock().unwrap().clone();
                    let result=crate::profile::CinemaProfile::read(&path).and_then(|p|p.apply(&mut settings)).and_then(|_|settings.save().map_err(|e|e.to_string()));
                    match result{
                        Ok(())=>{self.mpv.apply_settings(&settings); let audio=self.mpv.set_audio_mode(&settings); *self.settings.lock().unwrap()=settings; self.extras_key=None;
                            self.flash_osd(if audio.is_ok(){"Perfil importado"}else{"Perfil salvo; reinicie para aplicar o áudio"});},
                        Err(e)=>self.flash_osd(&format!("Perfil: {e}")),
                    }
                }
                DialogResult::ExportProfile(path)=>{
                    let profile=crate::profile::CinemaProfile::from_settings(&self.settings.lock().unwrap());
                    let result=profile.write(&path);self.flash_osd(&result.map(|_|"Perfil exportado".to_owned()).unwrap_or_else(|e|e));
                }
                DialogResult::ExportDiagnostics(path)=>{
                    let result=crate::session::atomic_write(&path,self.diagnostic_text().as_bytes());
                    self.flash_osd(&result.map(|_|"Diagnóstico exportado".to_owned()).unwrap_or_else(|e|e.to_string()));
                }

            }
        }
    }

    fn persist_resume(&mut self) {
        if !self.settings.lock().unwrap().playback.remember_position { return; }
        if let Some(path)=self.resume_path.as_ref() {
            self.history.remember(path,self.position,self.duration);
            if let Err(err)=self.history.save(){tracing::warn!("Resume: {err}");}
        }
        self.resume_saved=Instant::now();
    }
    fn clear_ab(&mut self) {
        self.ab_a=None; self.ab_b=None;
        let _=self.mpv.command(&["set","ab-loop-a","no"]);
        let _=self.mpv.command(&["set","ab-loop-b","no"]);
    }
    fn toggle_ab(&mut self) {
        if self.duration<=0.0 { return; }
        if self.ab_b.is_some(){self.clear_ab();self.flash_osd("Repetição A–B desativada");}
        else if let Some(a)=self.ab_a{
            if self.position<=a+0.25 { self.flash_osd("Marque B depois de A");return; }
            if self.mpv.command(&["set","ab-loop-b",&self.position.to_string()]).is_ok(){
                self.ab_b=Some(self.position); self.flash_osd("Repetição A–B ligada");
            }
        }else if self.mpv.command(&["set","ab-loop-a",&self.position.to_string()]).is_ok(){
            self.ab_a=Some(self.position);self.flash_osd("Ponto A marcado; marque B");
        }
    }
    fn clear_shader(&mut self) {
        if self.shader_active {
            if self.mpv.apply_config_value("glsl-shaders","").is_ok(){self.shader_active=false;}
            else {tracing::warn!("Could not clear shader");}
        }
        self.extras_key=None;
    }
    fn apply_video_extras(&mut self, ctx:&Context, info:&MediaInfo, layout:&LayoutRects) {
        let settings=self.settings.lock().unwrap();
        let area=layout.video.size()*ctx.pixels_per_point();
        let allowed=!self.monitor.reduced && crate::cinema::allow_shader(settings.video.film_mode,settings.video.fsr_enabled,info.width,info.height,area.x,area.y)
            && self.current_media.is_some();
        let hdr=crate::video_policy::is_hdr(&info.transfer);
        let v=&settings.video;
        if let Some((w,h,a,f,d,t,path))=&self.extras_key {
            if (*w,*h,*a,*f,*d,*t)==(info.width,info.height,allowed,v.film_mode,v.dynamic_hdr,hdr) && path==&v.fsr_path {return;}
        }
        self.extras_key=Some((info.width,info.height,allowed,v.film_mode,v.dynamic_hdr,hdr,v.fsr_path.clone()));
        let snapshot=settings.clone();
        drop(settings);
        let settings=snapshot;
        let dynamic=!self.monitor.reduced && !settings.video.film_mode && settings.video.dynamic_hdr && crate::video_policy::is_hdr(&info.transfer);
        if dynamic {
            for (k,v) in [("target-prim","bt.709"),("target-trc","bt.1886"),("tone-mapping","bt.2390"),("hdr-compute-peak","yes")] {
                if let Err(e)=self.mpv.apply_config_value(k,v){tracing::warn!("HDR {k}: {e}");}
            }
        }else{
            let static_hdr=self.monitor.reduced && settings.video.dynamic_hdr && crate::video_policy::is_hdr(&info.transfer);
            let _=self.mpv.set_film_mode(settings.video.film_mode || static_hdr);
            let _=self.mpv.apply_config_value("hdr-compute-peak","no");
        }
        let wanted=if allowed{crate::cinema::shader_for(&settings,info.width,info.height,area.x,area.y)}else{None};
        if let Some(path)=wanted{
            if self.mpv.apply_config_value("glsl-shaders",&path).is_ok(){self.shader_active=true;}
            else {self.shader_active=false;self.flash_osd("Shader indisponível neste renderizador");}
        }else if self.shader_active {
            if self.mpv.apply_config_value("glsl-shaders","").is_ok(){self.shader_active=false;}
        }
    }
    fn toggle_passthrough(&mut self) {
        let mut settings=self.settings.lock().unwrap().clone();
        settings.audio.audio_passthrough=!settings.audio.audio_passthrough;
        if let Err(err)=self.mpv.set_audio_mode(&settings){
            let previous=self.settings.lock().unwrap().clone();
            let _=self.mpv.set_audio_mode(&previous);
            self.flash_osd(&format!("HDMI não aplicado: {err}"));return;
        }
        if let Err(e)=settings.save(){
            let previous=self.settings.lock().unwrap().clone();let _=self.mpv.set_audio_mode(&previous);
            self.flash_osd(&format!("Falha ao salvar: {e}"));return;
        }
        let enabled=settings.audio.audio_passthrough;
        *self.settings.lock().unwrap()=settings;
        self.flash_osd(if enabled{"HDMI: passthrough solicitado; verifique a saída ativa"}else{"HDMI: áudio PCM"});
    }
    fn profile_dialog(&self, kind:u8) {
        let tx=self.dialog_tx.clone();
        let wake = self.dialog_ctx.clone();
        std::thread::spawn(move||{
            let file=match kind {
                0=>rfd::FileDialog::new().add_filter("GLSL",&["glsl"]).pick_file(),
                1=>rfd::FileDialog::new().add_filter("JSON",&["json"]).pick_file(),
                2=>rfd::FileDialog::new().set_file_name("cinema-profile.json").add_filter("JSON",&["json"]).save_file(),
                _=>rfd::FileDialog::new().set_file_name("diagnostico.txt").add_filter("Texto",&["txt"]).save_file(),
            };
            if let Some(path)=file {let _=tx.send(match kind {0=>DialogResult::Shader(path),1=>DialogResult::ImportProfile(path),2=>DialogResult::ExportProfile(path),_=>DialogResult::ExportDiagnostics(path)});wake.request_repaint();}
        });
    }
    fn diagnostic_text(&self)->String{
        let info=self.mpv.media_info();
        let mut text=format!("K Player - diagnóstico\nResolução: {}x{}\nVídeo: {}\nÁudio: {}\nHWDec: {}\nQuadros perdidos: {} / {}\n",info.width,info.height,info.video_codec,info.audio_codec,info.hwdec_active,info.dropped_frames,info.decoder_drops);
        text.push_str(&format!("Renderizador OpenGL: {}\n",self.gl_renderer));
        let hw=self.mpv.get_hwdec_info();
        text.push_str(&format!("Decodificação solicitada: {}\nDecodificação efetiva: {}\nSaída de vídeo: {}\nBibliotecas VA-API: {}\nDispositivo de renderização visível: {}\n",
            hw.requested,crate::core::decoder_status(&hw.active),hw.vo,
            std::env::var("KPLAYER_VA_STACK").unwrap_or_else(|_|"sistema ou runtime".into()),
            std::fs::read_dir("/dev/dri").into_iter().flatten().flatten().any(|e|e.file_name().to_string_lossy().starts_with("renderD"))));
        for (name,value) in self.mpv.technical_details(){text.push_str(&format!("{name}: {value}\n"));}
        for err in &self.playback_errors{text.push_str(&format!("Erro: {err}\n"));}
        text
    }
    fn update_from_mpv(&mut self, ctx: &Context) -> MediaInfo {
        for event in self.mpv.poll_events() {
            match event {
                PlayerEvent::StartFile => {
                    self.gl_state.lock().unwrap().ready = false;
                    self.playing = true;
                    self.gpu_wait=None;
                    self.flash_osd("▶ Reproduzindo");
                }
                PlayerEvent::EndFile { eof, error } => {
                    self.gl_state.lock().unwrap().ready = false;
                    self.playing = false;
                    if eof {
                        if let Some(path)=self.resume_path.take(){self.history.forget(&path);let _=self.history.save();}
                    } else {self.persist_resume();self.resume_path=None;}
                    self.position = 0.0;
                    self.current_media = None;
                    self.duration = 0.0;
                    self.clear_ab();self.clear_shader();
                    self.preview_result=None;
                    if let Some(err) = error {
                        if self.playback_errors.len()>=32{self.playback_errors.pop_front();}
                        self.playback_errors.push_back(err.clone());
                        self.flash_osd(&format!("Falha na reprodução: {err}"));
                    } else if eof {
                        let (repeat_one, repeat_all, action) = {
                            let settings = self.settings.lock().unwrap();
                            (settings.playback.loop_file, settings.playback.loop_playlist, settings.playback.end_action)
                        };
                        if repeat_one && !self.playlist.entries.is_empty() {
                            self.play_playlist_item(self.playlist.current_index);
                        } else if action==EndAction::Close {ctx.send_viewport_cmd(ViewportCommand::Close);}
                        else if action==EndAction::Next && (self.playlist.current_index + 1 < self.playlist.entries.len()
                            || (repeat_all && !self.playlist.entries.is_empty())) {self.playlist_next();}

                    }
                }
                PlayerEvent::FileLoaded => {
                    self.monitor=Default::default();
                    self.sync_media_info();
                    self.resume_path=self.current_media.as_ref().map(|m|m.path.clone()).filter(|p|p.is_file());
                    if self.settings.lock().unwrap().playback.remember_position {
                        if let Some(pos)=self.resume_path.as_ref().and_then(|p|self.history.position(p,self.mpv.media_info().duration.unwrap_or(0.0))){
                            self.mpv.seek_absolute(pos);
                            tracing::info!("Resume position restored: {pos:.1}");
                        }
                    }
                    self.resume_saved=Instant::now();
                    self.extras_key=None;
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
                PlayerEvent::Seek => self.monitor.interrupt(), PlayerEvent::Shutdown => {}
            }
        }

        let info = self.mpv.media_info();
        self.playing = matches!(self.mpv.state(), PlaybackState::Playing);
        self.position = if self.current_media.is_some() && info.position.is_finite() { info.position.max(0.0) } else { 0.0 };
        self.duration = if self.current_media.is_some() { info.duration.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0) } else { 0.0 };
        self.volume = info.volume;
        self.muted = info.muted;
        self.speed = info.speed;

        if self.resume_saved.elapsed()>=Duration::from_secs(15) && self.resume_path.is_some(){self.persist_resume();}
        let enabled=self.settings.lock().unwrap().video.adaptive;
        if enabled && self.current_media.is_some() {
            let limited=self.hardware.get_or_insert_with(crate::adaptive::Hardware::scan).limited();
            let prior=self.monitor.reduced;
            self.monitor.observe(&info,self.playing,limited);
            if !prior && self.monitor.reduced {
                self.extras_key=None;
                self.flash_osd("Assistente: perfil leve para este vídeo");
            }
        } else if self.monitor.reduced || self.monitor.samples>0 {self.monitor=Default::default();self.extras_key=None;}
        if self.playing {
            ctx.request_repaint_after(Duration::from_millis(200));
        } else {
            ctx.request_repaint_after(Duration::from_millis(750));
        }
        info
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
            layout.seek_strip = layout.seekbar.shrink2(Vec2::new(12.0, 5.0));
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
        self.poll_dialog_results();
        let info=self.update_from_mpv(ctx);
        if crate::gpu_guard::strict() && self.current_media.is_some() &&
            (info.width>0 || info.track_list.iter().any(|t|t.track_type=="video" && t.selected))
            && !crate::gpu_guard::hardware(&info.hwdec_active) && !info.waiting_for_cache {
            let since=self.gpu_wait.get_or_insert_with(Instant::now);
            if since.elapsed()>=Duration::from_millis(1200) {
                let error=format!("GPU obrigatória. O mpv não confirmou aceleração para {}. Tente VAAPI com cópia ou Automático e reabra o vídeo.",info.video_codec);
                tracing::error!("{error}");
                self.stop();
                self.modal=Some(ModalDialog::Decoder{draft:None,status:Some((error,true))});
                self.gpu_wait=None;
            }
        } else {self.gpu_wait=None;}

        let available = ctx.screen_rect();
        let layout = self.layout(available);
        self.apply_video_extras(ctx,&info,&layout);

        if !self.fullscreen {
            self.draw_title_bar(ctx, &layout);
            if layout.menu_bar.height() > 0.0 {
                self.draw_menu_bar(ctx, &layout);
            }
        }

        self.draw_video(ctx, &layout,&info);

        if !self.fullscreen {
            self.draw_seekbar(ctx, &layout,&info);
            self.draw_controls(ctx, &layout);
            self.draw_status_bar(ctx, &layout,&info);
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
        painter.rect_filled(tb, 0.0, chrome(ctx, Color32::from_rgb(0x0d, 0x0d, 0x0d)));
        painter.line_segment(
            [tb.left_bottom(), tb.right_bottom()],
            Stroke::new(1.0_f32, chrome(ctx, Color32::from_rgb(0x1e, 0x1e, 0x1e))),
        );

        let logo=Pos2::new(tb.left()+18.,tb.center().y);
        painter.rect_filled(Rect::from_center_size(logo,Vec2::splat(22.)),5.,Color32::from_rgb(25,81,173));
        let point=|x,y|logo+Vec2::new(x,y);
        for (a,b) in [((-5.,-5.),(-5.,5.)),((-4.,0.),(2.,-5.)),((-4.,0.),(2.,5.))] {
            painter.line_segment([point(a.0,a.1),point(b.0,b.1)],Stroke::new(2.4,Color32::WHITE));
        }
        painter.add(egui::Shape::convex_polygon(vec![point(3.,-3.),point(8.,0.),point(3.,3.)],Color32::from_rgb(114,244,237),Stroke::NONE));

        let title = self
            .current_media
            .as_ref()
            .and_then(|m| m.path.file_name().and_then(|s| s.to_str()))
            .unwrap_or("K Player");

        let title_clip = Rect::from_min_max(Pos2::new(tb.left() + 34.0, tb.top()), Pos2::new(tb.right() - 218.0, tb.bottom()));
        painter.with_clip_rect(title_clip).text(
            Pos2::new(tb.left() + 36.0, tb.center().y),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(13.0),
            chrome(ctx, Color32::from_rgb(0xe0, 0xe0, 0xe0)),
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
        let drag_resp = interact_rect(ctx, Id::new("title_drag"), drag_rect, Sense::click_and_drag()).on_hover_text(format!("{title}\nArraste para mover a janela; clique duas vezes para maximizar."));
        if drag_resp.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        } else if drag_resp.double_clicked() {
            self.window_maximized = !self.window_maximized;
            ctx.send_viewport_cmd(ViewportCommand::Maximized(self.window_maximized));
        }

        let btns = [
            ("menu", menu_btn, false), ("list", pl_btn, false),
            ("min", min_btn, false), (if self.window_maximized {"restore"} else {"max"},max_btn,false),
            ("close",close_btn,true),
        ];

        for (idx, (label, rect, is_close)) in btns.iter().enumerate() {
            let tips = ["Mostrar ou ocultar os menus avançados", "Mostrar ou ocultar a lista de reprodução", "Minimizar a janela", "Maximizar ou restaurar a janela", "Fechar o player"];
            let resp = interact_rect(ctx, Id::new(("tb_btn", idx)), *rect, Sense::click()).on_hover_text(tips[idx]);
            if resp.hovered() {
                let fill = if *is_close {
                    Color32::from_rgb(0xc4, 0x2b, 0x1c)
                } else {
                    chrome(ctx, Color32::from_rgb(0x2a, 0x2a, 0x2a))
                };
                painter.rect_filled(*rect, 0.0, fill);
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            draw_icon(&painter,rect.center(),label,if *is_close && resp.hovered(){Color32::WHITE}else{chrome(ctx, Color32::WHITE)});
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
        painter.rect_filled(layout.menu_bar, 0.0, chrome(ctx, Color32::from_rgb(0x18, 0x18, 0x18)));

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

            let tips = ["Abrir arquivos, pastas e URLs", "Controlar reprodução, capítulos e velocidade", "Selecionar áudio, volume e HDMI", "Ajustar vídeo, decodificador e Modo Filme", "Selecionar e sincronizar legendas", "Mostrar playlist e informações técnicas", "Configurações, perfis e diagnóstico", "Atalhos e informações do programa"];
            let resp = interact_rect(ctx, Id::new(("menu_btn", i)), rect, Sense::click()).on_hover_text(tips[i]);

            if resp.hovered() || self.active_menu == Some(i) {
                painter.rect_filled(rect, 0.0, chrome(ctx, Color32::from_rgb(0x2a, 0x2a, 0x2a)));
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }

            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                *label,
                font.clone(),
                chrome(ctx, Color32::from_rgb(0xf0, 0xf0, 0xf0)),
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
            Ok(()) => {self.extras_key=None; if enabled { self.clear_shader(); let _=self.mpv.apply_config_value("hdr-compute-peak","no"); } self.flash_osd(if enabled { "Modo Filme ativado" } else { "Modo Filme desativado" });},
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
                let label = format!("#{}  {}  {}  {}{}{}", t.id, t.lang, t.codec, title, if t.forced {" [forçada]"}else{""},if t.default_track{" [padrão]"}else{""});
                if ui.selectable_label(t.selected, label.trim()).on_hover_text("Selecionar esta faixa da mídia.").clicked() {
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
                    ui.set_min_width(220.0);
                    ui.visuals_mut().button_frame = false;
                    ui.spacing_mut().item_spacing.y = 3.0;
                    match menu_idx {
                        0 => {
                            if ui.button("Abrir Arquivo... (Ctrl+O)").on_hover_text("Escolher arquivos de vídeo ou áudio do computador.").clicked() {
                                self.spawn_file_dialog();
                                close_menu = true;
                            }
                            if ui.button("Abrir Pasta...").on_hover_text("Adicionar as mídias de uma pasta à playlist.").clicked() {
                                self.spawn_folder_dialog();
                                close_menu = true;
                            }
                            if ui.button("Abrir URL... (Ctrl+U)").on_hover_text("Reproduzir um endereço de mídia ou stream.").clicked() {
                                self.modal = Some(ModalDialog::OpenUrl {
                                    input: String::new(),
                                });
                                close_menu = true;
                            }
                            ui.separator();
                            if ui.button("Sair").on_hover_text("Fechar o aplicativo.").clicked() {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                                close_menu = true;
                            }
                        }
                        1 => {
                            if ui.button("Play / Pausar (Espaço)").on_hover_text("Alternar entre reprodução e pausa.").clicked() {
                                self.toggle_playback();
                                close_menu = true;
                            }
                            if ui.button("Parar").on_hover_text("Parar a mídia atual.").clicked() {
                                self.stop();
                                close_menu = true;
                            }
                            if ui.button("Anterior").on_hover_text("Voltar ao arquivo anterior da playlist.").clicked() {
                                self.playlist_prev();
                                close_menu = true;
                            }
                            if ui.button("Próximo").on_hover_text("Reproduzir o arquivo seguinte.").clicked() {
                                self.playlist_next();
                                close_menu = true;
                            }
                            ui.separator();
                            let label=if self.ab_b.is_some(){"Desativar repetição A–B"}else if self.ab_a.is_some(){"Marcar ponto B"}else{"Marcar ponto A"};
                            if ui.button(label).on_hover_text("Repete somente o trecho entre os pontos A e B.").clicked(){self.toggle_ab();close_menu=true;}
                            ui.menu_button("Capítulos",|ui|{
                                let chapters=self.mpv.chapters();
                                if chapters.is_empty(){ui.weak("Nenhum capítulo");}
                                egui::ScrollArea::vertical().max_height(250.0).show(ui,|ui|{
                                    for (index,title,time) in chapters {
                                        if ui.button(format!("{}  {}",format_time(time),title)).on_hover_text("Ir para este capítulo.").clicked(){self.mpv.set_property_i64("chapter",index);close_menu=true;}
                                    }
                                });
                            });
                            ui.menu_button("Velocidade",|ui|{
                                for rate in [0.5,0.75,1.0,1.25,1.5,2.0] {if ui.button(format!("{rate}×")).on_hover_text("Ajustar a velocidade de reprodução.").clicked(){self.mpv.set_speed(rate);close_menu=true;}}
                            });
                            if ui.button("Avançar um quadro (.)").on_hover_text("Pausa e avança um único quadro de vídeo.").clicked() {
                                self.next_frame(); close_menu = true;
                            }
                            if ui.button("Velocidade 1.0x (Backspace)").on_hover_text("Restaurar a velocidade normal.").clicked() {
                                self.mpv.set_speed(1.0);
                                close_menu = true;
                            }
                        }
                        2 => {
                            let pass=self.settings.lock().unwrap().audio.audio_passthrough;
                            if ui.selectable_label(pass,"HDMI: passthrough").on_hover_text("Envia áudio codificado quando o dispositivo suporta.").clicked(){self.toggle_passthrough();close_menu=true;}
                            ui.menu_button("Faixas de áudio", |ui| {
                                close_menu |= self.draw_tracks(ui, "audio");
                            });
                            if ui.button("Alternar Faixa de Áudio (#)").on_hover_text("Selecionar a próxima faixa de áudio.").clicked() {
                                self.mpv.cycle_audio_track();
                                close_menu = true;
                            }
                            if ui.button("Mudo (M)").on_hover_text("Ativar ou desativar o som.").clicked() {
                                self.toggle_mute();
                                close_menu = true;
                            }
                            if ui.button("Equalizador...").on_hover_text("Ajustar graves, médios e agudos em PCM.").clicked() {
                                self.modal = Some(ModalDialog::Equalizer);
                                close_menu = true;
                            }
                        }
                        3 => {
                            if ui.button("Tela Cheia (F)").on_hover_text("Expandir o vídeo para toda a tela.").clicked() {
                                self.toggle_fullscreen(ctx);
                                close_menu = true;
                            }
                            if ui.button("Decodificação CPU / GPU...").on_hover_text("Escolher o decodificador e conferir qual está em uso.").clicked() {
                                self.modal = Some(ModalDialog::Decoder { draft: None, status: None });
                                close_menu = true;
                            }
                            let film = self.settings.lock().unwrap().video.film_mode;
                            if ui.selectable_label(film, "Modo Filme (HDR para SDR)").on_hover_text("Conversão HDR para SDR leve, sem processamento extra.").clicked() {
                                self.toggle_film_mode();
                                close_menu = true;
                            }
                            ui.menu_button("Rotação / zoom",|ui|{
                                if ui.button("Girar 90°").on_hover_text("Girar a imagem em 90 graus.").clicked(){self.rotation=(self.rotation+90)%360;self.mpv.set_property_i64("video-rotate",self.rotation as i64);close_menu=true;}
                                if ui.button("Zoom +").on_hover_text("Ampliar a imagem.").clicked(){self.zoom=(self.zoom+0.1).min(1.0);self.mpv.set_property_double("video-zoom",self.zoom);close_menu=true;}
                                if ui.button("Zoom −").on_hover_text("Reduzir a ampliação da imagem.").clicked(){self.zoom=(self.zoom-0.1).max(-1.0);self.mpv.set_property_double("video-zoom",self.zoom);close_menu=true;}
                                if ui.button("Restaurar proporção").on_hover_text("Remover rotação, zoom e recorte.").clicked(){self.rotation=0;self.zoom=0.;self.mpv.set_property_i64("video-rotate",0);self.mpv.set_property_double("video-zoom",0.);self.mpv.set_property_double("panscan",0.);close_menu=true;}
                                if ui.button("Preencher tela (Pan & Scan)").on_hover_text("Preencher a tela, cortando parte da imagem se necessário.").clicked(){self.mpv.set_property_double("panscan",1.);close_menu=true;}
                            });
                            ui.menu_button("Faixas de vídeo", |ui| {
                                close_menu |= self.draw_tracks(ui, "video");
                            });
                            if ui.button("Captura de Tela (S)").on_hover_text("Salvar uma imagem do quadro atual.").clicked() {
                                self.screenshot(false);
                                close_menu = true;
                            }
                        }
                        4 => {
                            if ui.button("Adicionar Legenda...").on_hover_text("Carregar um arquivo de legenda externo.").clicked() {
                                self.spawn_subtitle_dialog();
                                close_menu = true;
                            }
                            ui.hyperlink_to("Buscar legendas na web","https://www.opensubtitles.com/pt-BR").on_hover_text("Abrir o site OpenSubtitles no navegador.");
                            ui.menu_button("Sincronização",|ui|{
                                for (label,delta) in [("Adiantar 100 ms",-0.1),("Atrasar 100 ms",0.1)] {
                                    if ui.button(label).on_hover_text("Ajustar a sincronização da legenda em 100 ms.").clicked(){let _=self.mpv.command(&["add","sub-delay",&delta.to_string()]);close_menu=true;}
                                }
                                if ui.button("Restaurar atraso").on_hover_text("Voltar a sincronização de legenda para zero.").clicked(){self.mpv.set_subtitle_delay(0.);close_menu=true;}
                            });
                            ui.menu_button("Faixas de legenda", |ui| {
                                close_menu |= self.draw_tracks(ui, "sub");
                            });
                            if ui.button("Alternar Legenda (V)").on_hover_text("Selecionar a próxima faixa de legenda.").clicked() {
                                self.mpv.cycle_subtitle();
                                close_menu = true;
                            }
                        }
                        5 => {
                            if ui.button("Lista de Reprodução (Ctrl+L)").on_hover_text("Mostrar ou ocultar a lista de mídias.").clicked() {
                                self.show_playlist = !self.show_playlist;
                                close_menu = true;
                            }
                            if ui.button("Informações da Mídia (Ctrl+I)").on_hover_text("Ver resolução, codec, duração e faixas.").clicked() {
                                self.modal = Some(ModalDialog::MediaInfo);
                                close_menu = true;
                            }
                            if ui.button("Informações de Codec (Ctrl+J)").on_hover_text("Ver codecs e aceleração de hardware.").clicked() {
                                self.modal = Some(ModalDialog::CodecInfo);
                                close_menu = true;
                            }
                            if ui.button("Estatísticas (Ctrl+P)").on_hover_text("Ver sincronização e quadros perdidos.").clicked() {
                                self.modal = Some(ModalDialog::Statistics);
                                close_menu = true;
                            }
                        }
                        6 => {
                            if ui.button("Preferências... (Ctrl+,)").on_hover_text("Abrir as preferências de vídeo, áudio e interface.").clicked() {
                                self.modal = Some(ModalDialog::Preferences);
                                close_menu = true;
                            }
                            if ui.button("Cinema e reprodução...").on_hover_text("Ajustar modo cinema, idiomas, áudio e retomada.").clicked(){
                                let draft=self.settings.lock().unwrap().clone();self.modal=Some(ModalDialog::CinemaOptions{draft});close_menu=true;
                            }
                            if ui.button("Exportar diagnóstico...").on_hover_text("Salvar informações técnicas para investigar problemas.").clicked(){self.profile_dialog(3);close_menu=true;}
                            if ui.button("Importar perfil...").on_hover_text("Carregar preferências de um arquivo de perfil.").clicked(){self.profile_dialog(1);close_menu=true;}
                            if ui.button("Exportar perfil...").on_hover_text("Salvar as preferências de cinema em um perfil portátil.").clicked(){self.profile_dialog(2);close_menu=true;}
                            if ui.button("Configurações do MPV...").on_hover_text("Editar opções avançadas do mpv.conf local.").clicked() {
                                self.open_mpv_options();
                                close_menu = true;
                            }
                        }
                        7 => {
                            if ui.button("Atalhos de Teclado").on_hover_text("Consultar as teclas de controle do player.").clicked() {
                                self.modal = Some(ModalDialog::Shortcuts);
                                close_menu = true;
                            }
                            if ui.button("Sobre").on_hover_text("Ver versão e informações do projeto.").clicked() {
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

    fn draw_video(&mut self, ctx: &Context, layout: &LayoutRects, info:&MediaInfo) {
        let vr = layout.video;
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("video")));
        painter.rect_filled(vr, 0.0, Color32::BLACK);

        if vr.width() <= 0.0 || vr.height() <= 0.0 {
            return;
        }

        let is_video_playing = self.mpv.has_render_context()
            && self.current_media.as_ref().map(|m| m.kind == MediaKind::Video || m.kind == MediaKind::Image || m.width > 0).unwrap_or(false);

        if is_video_playing && crate::gpu_guard::strict() && !crate::gpu_guard::hardware(&info.hwdec_active) {
            painter.text(vr.center(),Align2::CENTER_CENTER,"Verificando aceleração da GPU...",FontId::proportional(14.),Color32::WHITE);
            return;
        }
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
                MediaKind::Audio => format!("Áudio: {}", media.path.display()),
                MediaKind::Image => format!("Imagem: {}", media.path.display()),
                _ => format!("Vídeo: {}", media.path.display()),
            };
            self.draw_video_placeholder(&painter, vr, &label, media.kind == MediaKind::Video);
        } else {
            let center = vr.center();
            painter.text(center - Vec2::new(0.0, 62.0), Align2::CENTER_CENTER,
                "K Player", FontId::proportional(24.0), Color32::from_rgb(232, 236, 243));
            painter.text(center - Vec2::new(0.0, 32.0), Align2::CENTER_CENTER,
                "Arraste um arquivo de mídia para começar", FontId::proportional(14.0), Color32::from_rgb(160, 170, 187));
            let open = Rect::from_center_size(center + Vec2::new(0.0, 12.0), Vec2::new(144.0, 38.0));
            let enabled = self.modal.is_none() && self.active_menu.is_none() && self.context_menu_pos.is_none();
            if toolbar_button(ctx, &painter, "welcome_open", open, "Abrir arquivo", "Selecionar um vídeo ou áudio do computador (Ctrl+O)", true, enabled) {
                self.spawn_file_dialog();
            }
            if enabled && ctx.input(|i| i.pointer.secondary_clicked()) {
                if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()).filter(|p| vr.contains(*p)) {
                    self.context_menu_pos = Some(pos);
                }
            }
            painter.text(center + Vec2::new(0.0, 52.0), Align2::CENTER_CENTER,
                "Ctrl+O  ·  Ctrl+U para URL", FontId::proportional(12.0), Color32::from_rgb(128, 140, 159));
        }


        // Video mouse interactions
        if self.current_media.is_some() && self.modal.is_none() && self.active_menu.is_none() && self.context_menu_pos.is_none() {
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
        _is_video: bool,
    ) {
        let center = vr.center();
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

    fn draw_seekbar(&mut self, ctx: &Context, layout: &LayoutRects, info:&MediaInfo) {
        let strip = layout.seek_strip;
        let dur = self.duration.max(0.0);
        let time_from_x = |x: f32| -> f64 {
            let frac = ((x - strip.left()) / strip.width().max(1.0)).clamp(0.0, 1.0);
            frac as f64 * dur
        };

        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("seekbar")));
        painter.rect_filled(layout.seekbar, 0.0, chrome(ctx, Color32::from_rgb(0x0d, 0x0d, 0x0d)));
        painter.rect_filled(strip, 2.0, chrome(ctx, Color32::from_rgb(0x1f, 0x1f, 0x1f)));

        let base_active = self.modal.is_none() && self.active_menu.is_none();
        if base_active && dur > 0.0 {
            let resp = interact_rect(ctx, Id::new("seekbar"), layout.seekbar, Sense::click_and_drag())
                .on_hover_text("Clique ou arraste para ir a outro ponto do vídeo.");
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
                ACCENT,
            );
        }

        if dur>0.0{
            for (time,label) in [(self.ab_a,"A"),(self.ab_b,"B")] {
                if let Some(t)=time {
                    let x=strip.left()+(t/dur).clamp(0.,1.) as f32*strip.width();
                    painter.line_segment([Pos2::new(x,strip.top()),Pos2::new(x,strip.bottom())],Stroke::new(2.,Color32::YELLOW));
                    painter.text(Pos2::new(x,strip.top()-2.),Align2::CENTER_BOTTOM,label,FontId::proportional(10.),Color32::YELLOW);
                }
            }
        }
        if dur > 0.0 {
            painter.circle_filled(Pos2::new(marker_x, strip.center().y), 4.0, ACCENT);
        }
        self.draw_thumbnail(ctx,layout,info);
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

    fn draw_thumbnail(&mut self,ctx:&Context,layout:&LayoutRects,info:&MediaInfo){
        if let Some(worker)=self.preview_worker.as_ref(){
            match worker.try_recv(){
                Ok((key,result))=>{
                    self.preview_result=Some((key,result.map(|rgba|ctx.load_texture("seek-preview",egui::ColorImage::from_rgba_unmultiplied([crate::thumbnail::WIDTH,crate::thumbnail::HEIGHT],&rgba),egui::TextureOptions::LINEAR))));
                    self.preview_worker=None;
                }
                Err(mpsc::TryRecvError::Disconnected)=>{self.preview_worker=None;}
                Err(mpsc::TryRecvError::Empty)=>{}
            }
        }
        let enabled=!crate::gpu_guard::strict() && !self.monitor.reduced && self.settings.lock().unwrap().ui.seek_preview;
        let Some(media)=self.current_media.as_ref() else {self.preview_candidate=None;return;};
        let Some(hover)=self.hover_seek else {self.preview_candidate=None;return;};
        if !enabled || self.dragging_seek || media.kind!=MediaKind::Video || !media.path.is_file() || (self.playing && (info.width>1920 || info.height>1080)){
            self.preview_candidate=None;return;
        }
        let key=(media.path.clone(),(hover.max(0.)/5.).floor() as u64*5);
        if self.preview_candidate.as_ref().map(|(k,_)|k)!=Some(&key){
            self.preview_candidate=Some((key.clone(),Instant::now()));ctx.request_repaint_after(Duration::from_millis(450));
        }
        if self.preview_result.as_ref().map(|(k,_)|k)!=Some(&key) && self.preview_worker.is_none()
            && self.preview_candidate.as_ref().is_some_and(|(_,t)|t.elapsed()>=Duration::from_millis(400)){
            self.preview_worker=Some(crate::thumbnail::start(key.clone(),ctx.clone()));
        }
        if let Some((k,result))=&self.preview_result{
            if k!=&key{return;}
            let x=(layout.seek_strip.left()+(hover/self.duration).clamp(0.,1.) as f32*layout.seek_strip.width()-80.).clamp(layout.screen.left(),(layout.screen.right()-160.).max(layout.screen.left()));
            let r=Rect::from_min_size(Pos2::new(x,layout.seek_strip.top()-119.),Vec2::new(160.,90.));
            let p=ctx.layer_painter(egui::LayerId::new(Order::Foreground,Id::new("seek-preview")));
            match result{
                Ok(tex)=>{p.rect_filled(r.expand(2.),3.,Color32::BLACK);p.image(tex.id(),r,Rect::from_min_max(Pos2::ZERO,Pos2::new(1.,1.)),Color32::WHITE);}
                Err(_)=>{p.rect_filled(r,3.,Color32::from_black_alpha(225));p.text(r.center(),Align2::CENTER_CENTER,"Prévia indisponível",FontId::proportional(11.),Color32::WHITE);}
            }
        }
    }

    fn draw_controls(&mut self, ctx: &Context, layout: &LayoutRects) {
        let rect = layout.controls;
        if rect.height() <= 0.0 { return; }
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("controls")));
        painter.rect_filled(rect, 0.0, chrome(ctx, Color32::from_rgb(21, 25, 34)));
        let slots = toolbar_slots(rect);
        let enabled = self.modal.is_none() && self.active_menu.is_none() && self.context_menu_pos.is_none();
        let (film, hdmi) = { let settings = self.settings.lock().unwrap();
            (settings.video.film_mode, settings.audio.audio_passthrough) };
        let controls = [
            ("open", "Abrir", "Abrir arquivos locais de vídeo ou áudio (Ctrl+O)", false),
            ("prev", "‹", "Reproduzir o arquivo anterior da lista", false),
            ("back", "−10", "Retroceder 10 segundos", false),
            ("play", if self.playing { "pause" } else { "play" }, "Reproduzir ou pausar (Espaço)", true),
            ("forward", "+10", "Avançar 10 segundos", false),
            ("next", "›", "Reproduzir o próximo arquivo da lista", false),
            ("stop", "■", "Parar a reprodução", false),
            ("film", "Filme", "Modo Filme: conversão leve de HDR para SDR; sem filtros extras.", film),
            ("decoder", "CPU/GPU", "Escolher manualmente a decodificação e verificar o método realmente ativo.", false),
            ("hdmi", "HDMI", "Enviar áudio codificado pelo HDMI se o equipamento for compatível.", hdmi),
            ("mute", if self.muted { "Mudo" } else { "Som" }, "Ativar ou desativar o som (M)", false),
        ];
        for (i, (id, label, tip, selected)) in controls.into_iter().enumerate() {
            if toolbar_button(ctx, &painter, id, slots[i], label, tip, selected, enabled) {
                match i {
                    0 => self.spawn_file_dialog(),
                    1 => self.playlist_prev(),
                    2 => self.seek_relative(-10.0),
                    3 => self.toggle_playback(),
                    4 => self.seek_relative(10.0),
                    5 => self.playlist_next(),
                    6 => self.stop(),
                    7 => self.toggle_film_mode(),
                    8 => self.modal = Some(ModalDialog::Decoder { draft: None, status: None }),
                    9 => self.toggle_passthrough(),
                    10 => self.toggle_mute(),
                    _ => {}
                }
            }
        }
        let vol = slots[11];
        let track = Rect::from_center_size(vol.center() - Vec2::new(0.0, 5.0), Vec2::new(vol.width() - 12.0, 4.0));
        let fraction = (self.volume / 100.0).clamp(0.0, 1.0) as f32;
        painter.rect_filled(track, 2.0, chrome(ctx, Color32::from_rgb(63, 73, 89)));
        let marker = egui::lerp(track.left()..=track.right(), fraction);
        painter.rect_filled(Rect::from_min_max(track.min, Pos2::new(marker, track.bottom())), 2.0, ACCENT);
        painter.circle_filled(Pos2::new(marker, track.center().y), 4.0, ACCENT);
        painter.text(vol.center() + Vec2::new(0.0, 9.0), Align2::CENTER_CENTER,
            format!("{:.0}%", self.volume.clamp(0.0, 100.0)), FontId::proportional(11.0),
            chrome(ctx, Color32::from_rgb(201, 211, 226)));
        if enabled {
            let resp = interact_rect(ctx, Id::new("volume_control"), vol, Sense::click_and_drag())
                .on_hover_text("Ajustar o volume: clique, arraste ou use a roda do mouse.");
            if resp.clicked() || resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    self.mpv.set_volume(((p.x-track.left())/track.width().max(1.0)).clamp(0.0,1.0) as f64*100.0);
                }
            }
            if resp.hovered() {
                let scroll = ctx.input(|i| i.raw_scroll_delta.y);
                if scroll.abs() >= 0.5 { self.adjust_volume(scroll * 2.0); }
            }
        }
        if toolbar_button(ctx, &painter, "fullscreen", slots[12], "Tela", "Alternar tela cheia (F ou F11)", false, enabled) {
            self.toggle_fullscreen(ctx);
        }
    }

    fn draw_status_bar(&self, ctx: &Context, layout: &LayoutRects, info:&MediaInfo) {
        if layout.status.height() <= 0.0 {
            return;
        }
        let rect = layout.status;
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Background, Id::new("statusbar")));
        painter.rect_filled(rect, 0.0, chrome(ctx, Color32::from_rgb(0x0d, 0x0d, 0x0d)));

        let cy = rect.center().y;
        let font = FontId::proportional(12.0);
        let col = chrome(ctx, Color32::from_rgb(0xc0, 0xc0, 0xc0));

        let cache_label;
        let state = match self.mpv.state() {
            PlaybackState::Playing | PlaybackState::Buffering if info.waiting_for_cache => {
                cache_label = info.cache_percent.map(|p| format!("Carregando {p}%"))
                    .unwrap_or_else(|| "Carregando".to_owned());
                cache_label.as_str()
            }
            PlaybackState::Playing => "▶ Reproduzindo",
            PlaybackState::Paused => "Pausado",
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
            let mut badges = Vec::new();
            if info.width > 0 {
                let active = !matches!(info.hwdec_active.as_str(), "" | "no" | "false" | "none");
                let decoder = if active { format!("GPU: {}", info.hwdec_active) }
                    else if info.hwdec_active.is_empty() { "DEC: —".to_owned() }
                    else { "DEC: CPU".to_owned() };
                badges.push((decoder, if active { Color32::from_rgb(0x60, 0xc0, 0xff) } else { col }));
                badges.push((format!("{}x{}", info.width, info.height), col));
                if let Some(track) = info.track_list.iter().find(|t| t.track_type == "video" && t.selected) {
                    badges.push((track.codec.to_uppercase(), col));
                }
                if self.settings.lock().unwrap().video.film_mode && crate::video_policy::is_hdr(&info.transfer) {
                    badges.push(("HDR para SDR".to_string(), col));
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
                    .fill(chrome(ctx, Color32::from_rgb(0x16, 0x18, 0x1b)))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0x30, 0x36, 0x3e)))
                    .inner_margin(Margin::same(0))
                    .show(ui, |ui| {
                        let (head_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 36.0),
                            Sense::hover(),
                        );
                        let painter = ui.painter();
                        painter.rect_filled(head_rect, 0.0, chrome(ctx, Color32::from_rgb(0x1e, 0x20, 0x24)));
                        painter.line_segment(
                            [head_rect.left_bottom(), head_rect.right_bottom()],
                            Stroke::new(1.0_f32, Color32::from_rgb(0x30, 0x36, 0x3e)),
                        );
                        painter.text(
                            Pos2::new(head_rect.left() + 12.0, head_rect.center().y),
                            Align2::LEFT_CENTER,
                            "Lista de Reprodução",
                            FontId::proportional(13.0),
                            chrome(ctx, Color32::from_rgb(0xf4, 0xf4, 0xf4)),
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

                        let r_add = ui.interact(add_rect, Id::new("pl_add"), Sense::click()).on_hover_text("Adicionar arquivos à lista de reprodução");
                        let r_clr = ui.interact(clr_rect, Id::new("pl_clr"), Sense::click()).on_hover_text("Parar e limpar a lista, sem apagar os arquivos");
                        let r_close = ui.interact(close_rect, Id::new("pl_close"), Sense::click()).on_hover_text("Ocultar a playlist");

                        for (r, box_r, sym) in [
                            (&r_add, add_rect, "+"),
                            (&r_clr, clr_rect, "trash"),
                            (&r_close, close_rect, "close"),
                        ] {
                            if r.hovered() {
                                ui.painter().rect_filled(
                                    box_r,
                                    4.0,
                                    chrome(ctx, Color32::from_rgb(0x3a, 0x3a, 0x3a)),
                                );
                            }
                            draw_icon(ui.painter(),box_r.center(),sym,chrome(ctx,Color32::WHITE));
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

                        ui.add(egui::TextEdit::singleline(&mut self.playlist_query).hint_text("Buscar na lista...").desired_width(ui.available_width())).on_hover_text("Filtrar arquivos pelo nome.");
                        let query=self.playlist_query.to_lowercase();
                        let list_h = (playlist_rect.height() - 66.0).max(40.0);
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
                                                .color(chrome(ctx, Color32::from_rgb(0x88, 0x88, 0x88))),
                                        );
                                    });
                                } else {
                                    for (i, entry) in self.playlist.entries.iter().enumerate() {
                                        if !query.is_empty() && !entry.file_name().unwrap_or(entry.as_os_str()).to_string_lossy().to_lowercase().contains(&query){continue;}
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
                                                ACCENT,
                                            );
                                        } else if resp.hovered() {
                                            painter.rect_filled(
                                                row_rect,
                                                0.0,
                                                chrome(ctx, Color32::from_rgb(0x22, 0x26, 0x2c)),
                                            );
                                        }

                                        let name = entry
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or_else(|| entry.to_str().unwrap_or("Desconhecido"));
                                        let name_color = if selected {
                                            Color32::from_rgb(0xbe, 0xde, 0xf2)
                                        } else {
                                            chrome(ctx, Color32::from_rgb(0xe2, 0xe8, 0xee))
                                        };
                                        painter.with_clip_rect(row_rect.shrink2(Vec2::new(4.0,0.0))).text(
                                            Pos2::new(row_rect.left() + 12.0, row_rect.center().y),
                                            Align2::LEFT_CENTER,
                                            name,
                                            FontId::proportional(12.5),
                                            name_color,
                                        );

                                        let resp = resp.on_hover_text(format!("Reproduzir: {name}"));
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

        let labels = ["Início", "-20s", "-5s", "+5s", "+20s", "Fim"];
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
                let tips = ["Ir ao início", "Retroceder 20 segundos", "Retroceder 5 segundos", "Avançar 5 segundos", "Avançar 20 segundos", "Ir ao final do vídeo"];
                let resp = interact_rect(ctx, Id::new(("nav_btn", i)), br, Sense::click()).on_hover_text(tips[i]);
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
                    if ui.button(if self.playing { "Pausar" } else { "▶ Reproduzir" }).on_hover_text("Alternar reprodução e pausa.").clicked() {
                        self.toggle_playback();
                        close = true;
                    }
                    if ui.button("Parar").on_hover_text("Parar a mídia atual.").clicked() {
                        self.stop();
                        close = true;
                    }
                    ui.separator();
                    if ui.button("Abrir Arquivo...").on_hover_text("Escolher um arquivo local.").clicked() {
                        self.spawn_file_dialog();
                        close = true;
                    }
                    if ui.button("Abrir Pasta...").on_hover_text("Adicionar mídias de uma pasta.").clicked() {
                        self.spawn_folder_dialog();
                        close = true;
                    }
                    if ui.button("Abrir URL...").on_hover_text("Abrir um stream ou URL.").clicked() {
                        self.modal = Some(ModalDialog::OpenUrl {
                            input: String::new(),
                        });
                        close = true;
                    }
                    ui.separator();
                    if ui.button("Lista de Reprodução").on_hover_text("Mostrar ou ocultar a playlist.").clicked() {
                        self.show_playlist = !self.show_playlist;
                        close = true;
                    }
                    if ui.button("Tela Cheia").on_hover_text("Expandir o vídeo para toda a tela.").clicked() {
                        self.toggle_fullscreen(ctx);
                        close = true;
                    }
                    if ui.button("Decodificação CPU / GPU...").on_hover_text("Escolher o decodificador e conferir qual está em uso.").clicked() {
                        self.modal = Some(ModalDialog::Decoder { draft: None, status: None });
                        close = true;
                    }
                    if ui.button("Preferências").on_hover_text("Abrir as configurações do player.").clicked() {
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
                        let resp = ui.text_edit_singleline(&mut input).on_hover_text("Digite ou cole a URL da mídia.");
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            if !input.trim().is_empty() {
                                self.open_paths_or_urls(&[input.trim().to_string()]);
                                next_modal = None;
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Abrir").on_hover_text("Confirmar o endereço digitado.").clicked() && !input.trim().is_empty() {
                                self.open_paths_or_urls(&[input.trim().to_string()]);
                                next_modal = None;
                            }
                            if ui.button("Cancelar").on_hover_text("Cancelar sem aplicar as alterações.").clicked() {
                                next_modal = None;
                            }
                        });
                    });
                if next_modal.is_some() {
                    next_modal = Some(ModalDialog::OpenUrl { input });
                }
            }
            ModalDialog::Decoder { draft, mut status } => {
                let hw = self.mpv.get_hwdec_info();
                let mut requested = draft.unwrap_or_else(|| hw.requested.clone());
                egui::Window::new("Decodificação CPU / GPU")
                    .open(&mut open)
                    .collapsible(false)
                    .default_width(430.0)
                    .max_height((ctx.screen_rect().height()-40.).max(180.))
                    .vscroll(true)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        ui.label(format!("Solicitado: {}", if hw.requested.is_empty() { "-" } else { &hw.requested }));
                        ui.strong(format!("Em uso: {}", crate::core::decoder_status(&hw.active)));
                        ui.label(format!("OpenGL: {}", self.gl_renderer));
                        ui.separator();
                        for (value, name, tip) in [
                            ("auto", "GPU — Automático (recomendado)", "MPV escolhe a aceleração disponível."),
                            ("auto-safe", "GPU — Automático seguro", "Tenta apenas métodos considerados seguros pelo MPV."),

                            ("vaapi", "VAAPI — Intel / AMD", "Tenta decodificar na GPU sem cópia de volta à RAM."),
                            ("nvdec", "NVDEC — NVIDIA", "Tenta usar o decodificador dedicado da NVIDIA."),
                            ("vdpau", "VDPAU — GPUs compatíveis", "Backend legado, depende do driver e da integração OpenGL."),
                            ("auto-copy", "GPU — Automático com cópia", "Decodifica na GPU e copia os quadros para RAM."),
                            ("vaapi-copy", "VAAPI com cópia", "Usa a GPU e copia quadros para RAM quando a integração direta não funciona."),
                            ("nvdec-copy", "NVDEC com cópia", "Usa a GPU NVIDIA e copia quadros para RAM."),
                            ("vdpau-copy", "VDPAU com cópia", "Usa VDPAU e copia quadros para RAM."),
                        ] {
                            ui.radio_value(&mut requested, value.to_owned(), name).on_hover_text(tip);
                        }
                        ui.separator();
                        if ui.button("Aplicar e salvar").on_hover_text("Aplicar as escolhas e salvar para a próxima utilização.").clicked() {
                            match crate::mpv_config::select_hwdec(&self.mpv, &requested) {
                                Ok(()) => {
                                    self.settings.lock().unwrap().video.hwdec = requested.clone();
                                    status = Some(("Modo solicitado salvo. Verifique o decodificador em uso; se necessário, reabra o vídeo.".into(), false));
                                }
                                Err(err) => status = Some((err, true)),
                            }
                        }
                        ui.small("GPU obrigatória. Se a aceleração falhar, a reprodução de vídeo será interrompida.");
                        if let Some((message, error)) = &status {
                            if *error { ui.colored_label(ui.visuals().error_fg_color, message.as_str()); }
                            else { ui.label(message.as_str()); }
                        }
                        if ui.button("Fechar").on_hover_text("Fechar esta janela.").clicked() { next_modal = None; }
                    });
                if next_modal.is_some() {
                    // Apply immediately when selecting an option? No: the draft
                    // survives repaints so the user explicitly confirms.
                    next_modal = Some(ModalDialog::Decoder { draft: Some(requested), status });
                }
            }
            ModalDialog::Assistant => {
                let info=self.mpv.media_info();
                let hw=self.hardware.get_or_insert_with(crate::adaptive::Hardware::scan).clone();
                let mut settings=self.settings.lock().unwrap().clone();
                egui::Window::new("Assistente de reprodução").open(&mut open).collapsible(false)
                    .default_width(465.).max_height((ctx.screen_rect().height()-70.).max(180.)).vscroll(true)
                    .anchor(Align2::CENTER_CENTER,Vec2::ZERO).show(ctx,|ui|{
                    ui.strong(format!("GPU: {}   |   CPU: {} threads   |   RAM: {} MiB",hw.gpu,hw.threads,hw.ram));
                    ui.label(format!("Decodificação: {}",crate::core::decoder_status(&info.hwdec_active)));
                    if ui.button("Analisar novamente").on_hover_text("Ler os dispositivos locais e reiniciar a medição.").clicked(){
                        self.hardware=Some(crate::adaptive::Hardware::scan()); self.monitor=Default::default();self.extras_key=None;
                    }
                    ui.separator();
                    if ui.checkbox(&mut settings.video.adaptive,"Otimizar automaticamente").on_hover_text("Após duas janelas de 4 segundos com perdas, suspende FSR e miniaturas e usa HDR estático se necessário.").changed(){
                        match settings.save(){
                            Ok(())=>{*self.settings.lock().unwrap()=settings.clone();self.monitor=Default::default();self.extras_key=None;},
                            Err(e)=>self.flash_osd(&format!("Erro ao salvar: {e}")),
                        }
                    }
                    ui.label(if hw.limited() {"Perfil recomendado: econômico"}else{"Perfil recomendado: equilibrado"});
                    ui.label(if !settings.video.adaptive {String::from("Desativado. Mantém os ajustes manuais.")}
                        else if info.waiting_for_cache {"Aguardando dados da rede.".into()}
                        else if self.monitor.reduced {"Perfil leve ativo até trocar de vídeo ou desativar.".into()}
                        else if info.width<=0 || self.monitor.samples==0 {"Reproduza um vídeo para medir as perdas.".into()}
                        else {format!("Última amostra: {} quadros perdidos (maior contador).",self.monitor.losses)});
                    ui.label("Em caso de perdas persistentes, suspende FSR e miniaturas e troca HDR dinâmico por estático. Preserva áudio, resolução e preferências.");
                    if ui.button("Escolher CPU ou GPU").on_hover_text("Use Automático para tentar aceleração. A escolha manual é preservada.").clicked(){next_modal=Some(ModalDialog::Decoder{draft:None,status:None});}
                    if ui.button("Fechar").clicked(){next_modal=None;}
                });
            }
            ModalDialog::Preferences => {
                egui::Window::new("Preferências")
                    .open(&mut open)
                    .collapsible(false)
                    .default_width(440.0).max_height((ctx.screen_rect().height()-70.).max(180.)).vscroll(true)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        if ui.button("Assistente de reprodução").on_hover_text("Analisar o hardware e ajustar efeitos durante o vídeo.").clicked(){next_modal=Some(ModalDialog::Assistant);}
                        if ui.button("Configurações do MPV (avançadas)...").on_hover_text("Abrir o editor visual das opções do MPV.").clicked() {
                            match crate::mpv_config::Editor::open(&self.mpv) {
                                Ok(editor) => next_modal = Some(ModalDialog::MpvOptions(editor)),
                                Err(err) => self.flash_osd(&format!("Erro ao abrir mpv.conf: {err}")),
                            }
                        }
                        ui.small("mpv.conf tem prioridade nas opções comuns. O perfil leve é protegido.");
                        ui.heading("Vídeo");
                        if ui.button("Decodificação CPU / GPU...").on_hover_text("Escolher o decodificador e conferir qual está em uso.").clicked() {
                            next_modal = Some(ModalDialog::Decoder { draft: None, status: None });
                        }
                        let mut settings = self.settings.lock().unwrap();
                        ui.small("Ajuste HDR para SDR pelo botão Modo Filme na barra de reprodução.");
                        ui.small("Sem filtros de ampliação, nitidez ou interpolação.");
                        ui.separator();
                        ui.heading("Áudio");
                        ui.horizontal(|ui| {
                            ui.label("Saída de Áudio:");
                            egui::ComboBox::from_id_salt("ao_combo")
                                .selected_text(&settings.audio.ao)
                                .show_ui(ui, |ui| {
                                    for opt in ["auto", "pipewire", "pulse", "alsa", "jack"] {
                                        ui.selectable_value(&mut settings.audio.ao, opt.to_string(), opt).on_hover_text("Escolher o sistema de saída de áudio.");
                                    }
                                });
                        });
                        ui.checkbox(&mut settings.audio.audio_passthrough, "Passthrough HDMI").on_hover_text("Enviar o áudio codificado ao equipamento compatível.");

                        ui.separator();
                        ui.heading("Interface");
                        ui.checkbox(&mut settings.ui.show_menubar, "Mostrar barra de menus").on_hover_text("Exibir menus avançados. O botão do título também alterna esta barra.");
                        ui.checkbox(&mut settings.ui.show_osc, "Mostrar avisos na tela (OSD)").on_hover_text("Mostrar avisos temporários sobre volume, reprodução e ajustes.");

                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Aplicar e Salvar").on_hover_text("Aplicar as escolhas e salvar.").clicked() {
                                self.mpv.apply_settings(&settings);
                                let _ = settings.save();
                                next_modal = None;
                            }
                            if ui.button("Fechar").on_hover_text("Fechar esta janela.").clicked() {
                                next_modal = None;
                            }
                        });
                    });
            }
            ModalDialog::CinemaOptions { mut draft }=>{
                let mut apply=false;
                let mut clear_history=false;
                let mut cancel=false;
                egui::Window::new("Cinema e reprodução").open(&mut open).collapsible(false).default_width(480.)
                    .max_height((ctx.screen_rect().height()-40.).max(180.)).vscroll(true).anchor(Align2::CENTER_CENTER,Vec2::ZERO).show(ctx,|ui|{
                    ui.heading("Vídeo");
                    ui.checkbox(&mut draft.video.film_mode,"Modo Filme leve").on_hover_text("HDR para SDR estático, sem shaders ou análise dinâmica.");
                    ui.add_enabled_ui(!draft.video.film_mode,|ui|{
                        ui.checkbox(&mut draft.video.dynamic_hdr,"HDR para SDR dinâmico (mais GPU)").on_hover_text("BT.2390 com análise de pico; desativado no Modo Filme.");
                        ui.checkbox(&mut draft.video.fsr_enabled,"FSR apenas abaixo de Full HD").on_hover_text("Só quando o vídeo é menor que 1920×1080 e a tela precisa ampliá-lo.");
                        if ui.button("Selecionar shader FSR.glsl...").on_hover_text("Selecionar um shader local opcional; não atua no Modo Filme.").clicked(){self.profile_dialog(0);}
                        ui.label(if draft.video.fsr_path.is_empty(){"Nenhum shader selecionado"}else{"Shader local selecionado"});
                        ui.hyperlink_to("Obter FSR GLSL (projeto original)","https://gist.github.com/agyild/82219c545228d70c5604f865ce0b0ce5").on_hover_text("Abrir o projeto original do shader no navegador.");
                    });
                    ui.separator();ui.heading("Áudio e idiomas");
                    ui.checkbox(&mut draft.audio.audio_passthrough,"Passthrough HDMI").on_hover_text("Solicita AC3/EAC3/DTS/DTS-HD/TrueHD; a TV ou receiver precisa aceitar o formato.");
                    ui.horizontal(|ui|{ui.label("Dispositivo HDMI");egui::ComboBox::from_id_salt("hdmi_device").selected_text(&draft.audio.audio_passthrough_device).show_ui(ui,|ui|{
                        ui.selectable_value(&mut draft.audio.audio_passthrough_device,"auto".to_owned(),"Auto").on_hover_text("Usar a saída de áudio padrão do sistema.");
                        for (id,label) in self.mpv.audio_devices(){ui.selectable_value(&mut draft.audio.audio_passthrough_device,id,label).on_hover_text("Enviar o áudio a este dispositivo.");}
                    });});
                    ui.add_enabled_ui(!draft.audio.audio_passthrough,|ui|{
                        ui.horizontal(|ui|{ui.label("Canais PCM");egui::ComboBox::from_id_salt("audio_channels_cinema").selected_text(&draft.audio.audio_channels).show_ui(ui,|ui|{for c in ["auto","stereo","5.1","7.1"]{ui.selectable_value(&mut draft.audio.audio_channels,c.to_owned(),c).on_hover_text("Definir a quantidade de canais PCM.");}});});
                        ui.checkbox(&mut draft.audio.audio_normalize,"Normalizar volume").on_hover_text("Só para PCM; desativado no bitstream.");
                    });
                    ui.checkbox(&mut draft.audio.pitch_correction,"Preservar tom da voz").on_hover_text("Evita mudar a altura da voz ao alterar a velocidade.");
                    ui.label("Áudio: prioridade de idiomas (ISO 639, ex.: por,eng,jpn; vazio = automático)");
                    ui.text_edit_singleline(&mut draft.audio.audio_language).on_hover_text("Prioridade de idiomas de áudio separados por vírgula.");
                    ui.label("Legendas: prioridade de idiomas");
                    ui.text_edit_singleline(&mut draft.subtitle.sub_language).on_hover_text("Prioridade de idiomas de legenda separados por vírgula.");
                    ui.checkbox(&mut draft.subtitle.forced_fallback,"Priorizar legenda forçada").on_hover_text("Seleciona uma legenda forçada quando disponível segundo as regras de idioma.");
                    let valid=crate::cinema::language_list_valid(&draft.audio.audio_language)&&crate::cinema::language_list_valid(&draft.subtitle.sub_language);
                    if !valid{ui.colored_label(Color32::LIGHT_RED,"Use códigos separados por vírgula, sem espaços.");}
                    ui.small("A prioridade de idiomas é aplicada ao abrir a próxima mídia.");
                    ui.separator();ui.heading("Reprodução");
                    ui.checkbox(&mut draft.playback.remember_position,"Retomar vídeos locais").on_hover_text("Grava apenas posição e identificação do arquivo local.");
                    if ui.button("Limpar histórico de posições").on_hover_text("Apagar os pontos de retomada dos vídeos locais.").clicked(){clear_history=true;}
                    ui.label("Ao terminar");
                    ui.radio_value(&mut draft.playback.end_action,EndAction::Next,"Próximo arquivo").on_hover_text("Reproduzir automaticamente a próxima mídia.");
                    ui.radio_value(&mut draft.playback.end_action,EndAction::Stop,"Parar").on_hover_text("Parar ao terminar o vídeo.");
                    ui.radio_value(&mut draft.playback.end_action,EndAction::Close,"Fechar player").on_hover_text("Encerrar o aplicativo ao terminar a mídia.");
                    ui.add_enabled(!crate::gpu_guard::strict(),egui::Checkbox::new(&mut draft.ui.seek_preview,"Miniaturas (indisponíveis em GPU obrigatória)")).on_hover_text("Requer FFmpeg CLI local; evita decodificação paralela em 4K enquanto toca.");
                    ui.separator();ui.heading("Interface");ui.horizontal(|ui|{
                        ui.selectable_value(&mut draft.ui.theme,"dark".to_owned(),"Escuro").on_hover_text("Usar a interface escura, ideal em ambientes com pouca luz.");
                        ui.selectable_value(&mut draft.ui.theme,"light".to_owned(),"Claro").on_hover_text("Usar a interface clara.");
                    });
                    ui.label("Atalhos (sem modificadores)");
                    for (id,label,key) in [("ab_key","Repetição A–B",&mut draft.ui.ab_key),("film_key","Modo Filme",&mut draft.ui.film_key),("hdmi_key","HDMI",&mut draft.ui.hdmi_key)]{
                        ui.horizontal(|ui|{ui.label(label);egui::ComboBox::from_id_salt(id).selected_text(key.as_str()).show_ui(ui,|ui|{for choice in ["B","G","H","R","T","Y","F2","F3","F4"]{ui.selectable_value(key,choice.to_owned(),choice).on_hover_text("Definir a tecla de atalho para esta função.");}});});
                    }
                    let shortcuts_valid=draft.ui.ab_key!=draft.ui.film_key&&draft.ui.ab_key!=draft.ui.hdmi_key&&draft.ui.film_key!=draft.ui.hdmi_key;
                    if !shortcuts_valid{ui.colored_label(Color32::LIGHT_RED,"Escolha atalhos distintos.");}
                    ui.separator();ui.horizontal(|ui|{
                        if ui.add_enabled(valid&&shortcuts_valid,egui::Button::new("Aplicar e salvar")).on_hover_text("Salvar preferências de cinema e reprodução.").clicked(){apply=true;}
                        if ui.button("Cancelar").on_hover_text("Cancelar sem aplicar as alterações.").clicked(){cancel=true;}
                    });
                });
                if clear_history{self.history.clear();let _=self.history.save();self.resume_path=None;self.flash_osd("Histórico apagado");}
                if apply{
                    match draft.save(){
                        Ok(())=>{self.mpv.apply_settings(&draft);let audio=self.mpv.set_audio_mode(&draft);
                            ctx.set_theme(if draft.ui.theme=="light"{egui::Theme::Light}else{egui::Theme::Dark});
                            ctx.set_visuals(if draft.ui.theme=="light"{egui::Visuals::light()}else{let mut v=egui::Visuals::dark();v.selection.bg_fill=Color32::from_rgb(36,91,172);v.selection.stroke=Stroke::new(1.,Color32::WHITE);v.window_fill=Color32::from_rgb(27,32,43);v});
                            *self.settings.lock().unwrap()=draft;self.extras_key=None;
                            self.flash_osd(if audio.is_ok(){"Configuração salva"}else{"Configuração salva; reinicie para aplicar áudio"});next_modal=None;},
                        Err(e)=>{self.flash_osd(&format!("Falha ao salvar: {e}"));next_modal=Some(ModalDialog::CinemaOptions{draft});}
                    }
                }else if cancel{next_modal=None;}else{next_modal=Some(ModalDialog::CinemaOptions{draft});}
            }
            ModalDialog::MpvOptions(mut editor) => {
                let width = (ctx.screen_rect().width() - 48.0).clamp(300.0, 580.0);
                let mut close = false;
                egui::Window::new("Configurações avançadas")
                    .open(&mut open)
                    .collapsible(false)
                    .default_width(width)
                    .max_size(Vec2::new(width, (ctx.screen_rect().height() - 24.0).max(180.0)))
                    .resizable(false)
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
                if self.diagnostic_updated.elapsed()>=Duration::from_secs(1){self.diagnostics=self.mpv.technical_details();self.diagnostic_updated=Instant::now();}
                egui::Window::new(title)
                    .open(&mut open)
                    .collapsible(false)
                    .default_width(420.0)
                    .max_height((ctx.screen_rect().height()-40.).max(180.)).vscroll(true)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        ui.label(format!("Arquivo: {}", if info.filename.is_empty() { "-" } else { &info.filename }));
                        ui.label(format!("Resolução: {}x{} @ {:.2} fps", info.width, info.height, info.fps));
                        ui.label(format!("Codec de Vídeo: {}", if info.video_codec.is_empty() { "-" } else { &info.video_codec }));
                        ui.label(format!("Codec de Áudio: {}", if info.audio_codec.is_empty() { "-" } else { &info.audio_codec }));
                        ui.label(format!("Decodificação solicitada: {}", hw.requested));
                        ui.label(format!("Decodificação efetiva: {}", crate::core::decoder_status(&hw.active)));
                        ui.label(format!("VO ativo: {}", if hw.vo.is_empty() { "-" } else { &hw.vo }));
                        ui.label(format!("Transferência: {} | Cores: {}", info.transfer, info.primaries));
                        ui.label(format!("Quadros perdidos: reprodução {} | decodificador {}", info.dropped_frames, info.decoder_drops));
                        if let Some(sync) = info.avsync { ui.label(format!("Diferença áudio/vídeo: {:.1} ms", sync * 1000.0)); }
                        ui.label(format!("Shader: {}",if self.shader_active{"solicitado"}else{"desligado"}));
                        for (key,value) in &self.diagnostics { ui.label(format!("{key}: {value}")); }
                        if ui.button("Exportar diagnóstico").on_hover_text("Salvar um relatório de informações técnicas.").clicked(){self.profile_dialog(3);}


                        if let Some(ref item) = self.current_media {
                            if item.size_bytes > 0 {
                                ui.label(format!("Tamanho: {}", format_file_size(item.size_bytes)));
                            }
                        }
                        if !info.track_list.is_empty() {
                            ui.separator();
                            ui.label("Faixas:");
                            for t in info.track_list.iter() {
                                let mark = if t.selected { "●" } else { "○" };
                                ui.label(format!(
                                    "{} [{}] #{} {} ({}) {}",
                                    mark, t.track_type, t.id, t.codec, t.lang, t.title
                                ));
                            }
                        }
                        ui.separator();
                        if ui.button("Fechar").on_hover_text("Fechar esta janela.").clicked() {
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
                        ui.checkbox(&mut settings.audio.equalizer_enabled, "Ativar Equalizador").on_hover_text("Habilitar os ajustes de frequência para áudio PCM.");
                        if settings.audio.audio_passthrough { ui.label("Desative o passthrough nas preferências para usar o equalizador."); }
                        for (i, freq) in freqs.iter().enumerate() {
                            if let Some(band) = settings.audio.equalizer_bands.get_mut(i) {
                                ui.add(egui::Slider::new(band, -12.0..=12.0).text(*freq)).on_hover_text("Ajustar o ganho em decibéis desta faixa de frequência.");
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Resetar").on_hover_text("Restaurar os ajustes do equalizador.").clicked() {
                                settings.audio.equalizer_bands.fill(0.0);
                            }
                            if ui.button("Fechar").on_hover_text("Fechar esta janela.").clicked() {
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
                        if ui.button("Fechar").on_hover_text("Fechar esta janela.").clicked() {
                            next_modal = None;
                        }
                    });
            }
            ModalDialog::About => {
                egui::Window::new("Sobre — K Player")
                    .open(&mut open)
                    .collapsible(false)
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        ui.heading(concat!("K Player v", env!("CARGO_PKG_VERSION")));
                        ui.label("Player de mídia nativo em Rust com backend libmpv.");
                        ui.label("Renderização OpenGL integrada, decodificação por hardware conforme o suporte do sistema e legendas ASS/SRT/VTT.");
                        ui.separator();
                        if ui.button("Fechar").on_hover_text("Fechar esta janela.").clicked() {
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
        self.persist_resume(); self.resume_path=None; self.clear_ab();self.clear_shader();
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
        if self.playlist.next().is_some(){self.play_playlist_item(self.playlist.current_index);}
    }

    fn playlist_prev(&mut self) {
        if self.playlist.prev().is_some(){self.play_playlist_item(self.playlist.current_index);}
    }

    fn play_playlist_item(&mut self, index: usize) {
        if let Some(path) = self.playlist.entries.get(index).cloned() {
            self.persist_resume(); self.resume_path=None; self.clear_ab();self.clear_shader();
            self.current_media=None;self.position=0.;self.duration=0.;self.rotation=0;self.zoom=0.;
            let _=self.mpv.apply_config_value("video-rotate","0");let _=self.mpv.apply_config_value("video-zoom","0");let _=self.mpv.apply_config_value("panscan","0");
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
        if !modifiers.ctrl && !modifiers.alt && !modifiers.shift && !modifiers.command && !ctx.wants_keyboard_input() && self.modal.is_none() {
            let keys={let s=self.settings.lock().unwrap();(s.ui.ab_key.clone(),s.ui.film_key.clone(),s.ui.hdmi_key.clone())};
            let name=format!("{key:?}");
            if name==keys.0{self.toggle_ab();return;}if name==keys.1{self.toggle_film_mode();return;}if name==keys.2{self.toggle_passthrough();return;}
        }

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
            (Key::F8, false, false, false) => {tracing::debug!("Playback assistant opened");self.modal=Some(ModalDialog::Assistant);},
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
        self.persist_resume();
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

// Fixed geometry keeps the toolbar compact and avoids layout allocations per frame.
const ACCENT: Color32 = Color32::from_rgb(65, 135, 233);
fn toolbar_slots(rect: Rect) -> [Rect; 13] {
    let mut slots = [Rect::ZERO; 13];
    let scale = (rect.width() / 640.0).clamp(0.5, 1.0);
    let height = 34.0 * scale;
    let gap = 4.0 * scale;
    let mut x = rect.left() + 8.0 * scale;
    let y = rect.center().y - height / 2.0;
    for (i, w) in [60.0,28.0,38.0,48.0,38.0,28.0,28.0].into_iter().enumerate() {
        slots[i] = Rect::from_min_size(Pos2::new(x,y), Vec2::new(w*scale,height));
        x += w*scale + gap;
    }
    let mut right = rect.right() - 8.0 * scale;
    for (i, w) in [(12,32.0),(11,84.0),(10,42.0),(9,60.0),(8,65.0),(7,70.0)] {
        if i == 9 && rect.width() < 750.0 { continue; } // still in the Audio menu
        right -= w*scale;
        slots[i] = Rect::from_min_size(Pos2::new(right,y),Vec2::new(w*scale,height));
        right -= gap;
    }
    slots
}
fn toolbar_button(ctx: &Context, painter: &egui::Painter, id: &'static str, rect: Rect,
    label: &str, tip: &str, selected: bool, enabled: bool) -> bool {
    if rect.width() <= 0.0 { return false; }
    let resp = interact_rect(ctx, Id::new(("toolbar",id)),rect,Sense::click());
    let hover = enabled && resp.hovered();
    if selected || hover {
        let fill = if selected { Color32::from_rgb(36, 91, 172) }
            else { chrome(ctx, Color32::from_rgb(45, 54, 70)) };
        painter.rect_filled(rect, 6.0, fill);
    }
    let color = if selected { Color32::WHITE } else { chrome(ctx,Color32::from_rgb(230,236,244)) };
    match id {
        "play" => draw_icon(painter,rect.center(),label,color),
        "prev"|"next"|"stop"|"fullscreen" => draw_icon(painter,rect.center(),id,color),
        "mute" => draw_icon(painter,rect.center(),if label=="Mudo" {"muted"} else {"sound"},color),
        _ => { painter.text(rect.center(),Align2::CENTER_CENTER,label,FontId::proportional(12.5),color); }
    }
    if hover { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
    if enabled {
        let clicked = resp.on_hover_text(tip).clicked();
        if clicked { tracing::debug!("Toolbar action: {id}"); }
        clicked
    } else { false }
}

#[cfg(test)]
mod toolbar_tests {
    use super::*;
    #[test]
    fn controls_fit_without_overlap_on_small_and_large_windows() {
        for width in [640.0, 750.0, 960.0, 1280.0, 1920.0] {
            let bounds = Rect::from_min_size(Pos2::ZERO,Vec2::new(width,CONTROLS_HEIGHT));
            let slots = toolbar_slots(bounds);
            for (i,r) in slots.iter().enumerate() {
                if r.width() <= 0.0 { assert_eq!(i,9); assert!(width<750.0); continue; }
                assert!(bounds.contains(r.min) && bounds.contains(r.max));
                for other in slots.iter().skip(i+1).filter(|r|r.width()>0.0) {
                    assert!(!r.intersects(*other), "buttons overlap at {width}px");
                }
            }
        }
    }
}

// Register a real egui widget rather than accessing private memory internals.
fn chrome(ctx:&Context,color:Color32)->Color32{if ctx.style().visuals.dark_mode{color}else{Color32::from_rgb(255-color.r(),255-color.g(),255-color.b())}}

fn interact_rect(ctx: &Context, id: Id, rect: Rect, sense: Sense) -> egui::Response {
    egui::Area::new(id)
        .order(Order::Background)
        .movable(false)
        .fixed_pos(rect.min)
        .show(ctx, |ui| ui.allocate_exact_size(rect.size(), sense).1)
        .inner
}

// Small native strokes keep control symbols independent of installed fonts.
fn draw_icon(p:&egui::Painter, center:Pos2, name:&str, color:Color32) {
    let at=|x,y|center+Vec2::new(x,y);
    let line=|x,y,a,b|{p.line_segment([at(x,y),at(a,b)],Stroke::new(1.6,color));};
    let fill=|x,y,w,h|{p.rect_filled(Rect::from_min_size(at(x,y),Vec2::new(w,h)),1.,color);};
    let tri=|x,y,w,h|{p.add(egui::Shape::convex_polygon(vec![at(x,y-h),at(x+w,y),at(x,y+h)],color,Stroke::NONE));};
    match name {
        "menu"=>for y in [-5.,0.,5.] {line(-7.,y,7.,y);},
        "list"=>{for y in [-5.,0.,5.] {line(-7.,y,if y<0.{6.}else{0.},y);}tri(3.,3.,5.,4.);}
        "min"=>line(-6.,4.,6.,4.),
        "max"|"restore"=>{
            let a=if name=="max"{6.}else{3.};
            line(-6.,-a,a,-a);line(a,-a,a,6.);line(a,6.,-6.,6.);line(-6.,6.,-6.,-a);
            if name=="restore"{line(-3.,-6.,6.,-6.);line(6.,-6.,6.,3.);}
        }
        "close"=>{line(-5.,-5.,5.,5.);line(-5.,5.,5.,-5.);}
        "+"=>{line(-6.,0.,6.,0.);line(0.,-6.,0.,6.);}
        "trash"=>{line(-6.,-4.,6.,-4.);line(-2.,-6.,2.,-6.);line(-4.,-2.,-3.,6.);line(4.,-2.,3.,6.);line(-3.,6.,3.,6.);}
        "play"=>tri(-5.,0.,13.,8.),
        "pause"=>{fill(-6.,-7.,4.,14.);fill(2.,-7.,4.,14.);}
        "stop"=>fill(-5.,-5.,10.,10.),
        "prev"|"next"=>{let d=if name=="next"{1.}else{-1.};tri(-5.*d,0.,9.*d,6.);line(6.*d,-6.,6.*d,6.);}
        "fullscreen"=>for x in [-7.,7.] {for y in [-6.,6.] {line(x,y,x*0.4,y);line(x,y,x,y*0.3);}},
        "sound"|"muted"=>{fill(-8.,-3.,5.,6.);tri(-1.,0.,-7.,7.);
            if name=="muted"{line(3.,-3.,9.,3.);line(3.,3.,9.,-3.);}
            else {for x in [3.,6.] {line(x,-x,x+2.,0.);line(x+2.,0.,x,x);}}
        }
        _=>{}
    }
}
