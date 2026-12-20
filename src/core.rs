//! MPV Player Core - libmpv C-ABI wrapper with event handling and OpenGL render context

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::config::Settings;
use crate::mpv_ffi::*;
use tracing::{debug, error, info, warn};

pub type GlGetProcAddress<'a> = &'a dyn Fn(&CStr) -> *const c_void;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
    Buffering,
    Error,
}

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    StartFile,
    EndFile { eof: bool, error: Option<String> },
    FileLoaded,
    TracksChanged,
    Pause,
    Unpause,
    Seek,
    Shutdown,
}

#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub filename: String,
    pub path: String,
    pub duration: Option<f64>,
    pub position: f64,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub width: i32,
    pub height: i32,
    pub fps: f64,
    pub video_codec: String,
    pub audio_codec: String,
    pub hwdec_active: String,
    pub transfer: String,
    pub primaries: String,
    pub dropped_frames: i64,
    pub decoder_drops: i64,
    pub waiting_for_cache: bool,
    pub cache_percent: Option<i64>,
    pub avsync: Option<f64>,
    pub vo_active: String,
    pub track_list: Arc<[TrackInfo]>,
}

#[derive(Debug, Clone)]
pub struct TrackInfo {
    pub id: i64,
    pub track_type: String, // video, audio, sub
    pub codec: String,
    pub lang: String,
    pub title: String,
    pub selected: bool,
    pub external: bool,
    pub forced: bool,
    pub default_track: bool,
    pub width: i32,
    pub height: i32,
    pub channels: String,
    pub sample_rate: i64,
}

#[derive(Debug, Clone)]
pub struct HwdecInfo {
    pub requested: String,
    pub active: String,
    pub available: Vec<String>,
    pub vo: String,
    pub gpu_api: String,
}

/// hwdec-current is unavailable until a decoder is loaded. An empty
/// value is not evidence of CPU decoding.
pub fn decoder_status(active: &str) -> String {
    match active {
        "" => "Aguardando vídeo / indisponível".to_owned(),
        "no" | "false" | "none" => "CPU (software)".to_owned(),
        method => format!("GPU ({method})"),
    }
}

#[cfg(test)]
mod decoder_status_tests {
    use super::decoder_status;
    #[test]
    fn reports_actual_decoder_without_guessing_on_unavailable_property() {
        assert_eq!(decoder_status(""), "Aguardando vídeo / indisponível");
        assert_eq!(decoder_status("no"), "CPU (software)");
        assert_eq!(decoder_status("false"), "CPU (software)");
        assert_eq!(decoder_status("vaapi"), "GPU (vaapi)");
        assert_eq!(decoder_status("nvdec-copy"), "GPU (nvdec-copy)");
    }
}

impl Default for MediaInfo {
    fn default() -> Self {
        Self {
            filename: String::new(),
            path: String::new(),
            duration: None,
            position: 0.0,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            width: 0,
            height: 0,
            fps: 0.0,
            video_codec: String::new(),
            audio_codec: String::new(),
            hwdec_active: String::new(),
            transfer: String::new(),
            primaries: String::new(),
            dropped_frames: 0,
            decoder_drops: 0,
            waiting_for_cache: false,
            cache_percent: None,
            avsync: None,
            vo_active: String::new(),
            track_list: Arc::from([]),
        }
    }
}

struct MpvHandle(*mut mpv_handle);
unsafe impl Send for MpvHandle {}
unsafe impl Sync for MpvHandle {}

struct RenderContextState {
    ctx: *mut mpv_render_context,
    _wakeup_box: *mut Arc<RenderWakeup>,
}
unsafe impl Send for RenderContextState {}
unsafe impl Sync for RenderContextState {}

impl Drop for RenderContextState {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx.is_null() {
                mpv_render_context_set_update_callback(self.ctx, None, std::ptr::null_mut());
                mpv_render_context_free(self.ctx);
                self.ctx = std::ptr::null_mut();
            }
            if !self._wakeup_box.is_null() {
                drop(Box::from_raw(self._wakeup_box));
                self._wakeup_box = std::ptr::null_mut();
            }
        }
    }
}

struct RenderWakeup {
    needs_render: Arc<AtomicBool>,
    egui_ctx: egui::Context,
}

struct EventWakeup {
    egui_ctx: egui::Context,
}

pub struct MpvPlayer {
    handle: Mutex<MpvHandle>,
    render_ctx: Mutex<Option<RenderContextState>>,
    event_wakeup_box: Mutex<Option<*mut EventWakeup>>,
    needs_render: Arc<AtomicBool>,
    state: Arc<Mutex<PlaybackState>>,
    media_info: Arc<Mutex<MediaInfo>>,
}

unsafe impl Send for MpvPlayer {}
unsafe impl Sync for MpvPlayer {}

unsafe extern "C" fn mpv_get_proc_address(
    ctx: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    if ctx.is_null() || name.is_null() {
        return std::ptr::null_mut();
    }
    let gpa = &*(ctx as *const GlGetProcAddress<'_>);
    let c_name = CStr::from_ptr(name);
    gpa(c_name) as *mut c_void
}

unsafe extern "C" fn on_mpv_render_update(cb_ctx: *mut c_void) {
    if cb_ctx.is_null() {
        return;
    }
    let wakeup = &*(cb_ctx as *const Arc<RenderWakeup>);
    wakeup.needs_render.store(true, Ordering::Release);
    wakeup.egui_ctx.request_repaint();
}

unsafe extern "C" fn on_mpv_event_wakeup(d: *mut c_void) {
    if d.is_null() {
        return;
    }
    let wakeup = &*(d as *const EventWakeup);
    wakeup.egui_ctx.request_repaint();
}

fn mpv_err_str(code: c_int) -> String {
    unsafe {
        let ptr = mpv_error_string(code);
        if ptr.is_null() {
            format!("error {code}")
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }
}

impl MpvPlayer {
    pub fn new(settings: Settings) -> Result<Self, Box<dyn std::error::Error>> {
        // libmpv requires LC_NUMERIC="C" before mpv_create()
        unsafe {
            let c_locale = CString::new("C")?;
            libc::setlocale(libc::LC_NUMERIC, c_locale.as_ptr());
        }

        let raw_handle = unsafe { mpv_create() };
        if raw_handle.is_null() {
            return Err("mpv_create() returned null".into());
        }

        let player = Self {
            handle: Mutex::new(MpvHandle(raw_handle)),
            render_ctx: Mutex::new(None),
            event_wakeup_box: Mutex::new(None),
            needs_render: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(PlaybackState::Stopped)),
            media_info: Arc::new(Mutex::new(MediaInfo::default())),
        };

        // Pre-init options
        player.set_option_str("terminal", "no");
        player.set_option_str("config", "no");
        player.set_option_str("idle", "yes");
        player.set_option_str("keep-open", "no");
        player.set_option_str("osc", "no");
        player.set_option_str("input-default-bindings", "no");
        player.set_option_str("input-vo-keyboard", "no");
        player.set_option_str("vo", "libmpv");
        player.set_option_str("hwdec", &settings.video.hwdec);
        player.set_option_str("background", &settings.video.background_color);

        // Apply settings flags best-effort before init
        for arg in settings.mpv_args() {
            if let Some(stripped) = arg.strip_prefix("--") {
                if let Some((k, v)) = stripped.split_once('=') {
                    // Keep embedded vo=libmpv regardless of config string
                    if matches!(k, "vo" | "gpu-context" | "gpu-api" | "shuffle" | "loop-file" | "loop-playlist") {
                        continue;
                    }
                    player.set_option_str(k, v);
                }
            }
        }

        // App-local mpv.conf overrides ordinary settings for supported global options.
        match crate::mpv_config::load_overrides() {
            Ok(options) => for (key, value) in options {
                if settings.audio.audio_passthrough && matches!(key.as_str(),"audio-channels"|"audio-samplerate") { continue; }
                match player.try_set_option_str(&key, &value) {
                    Ok(()) => info!("mpv.conf: accepted {key}={value}"),
                    Err(err) => warn!("mpv.conf: {key}={value} not accepted: {err}"),
                }
            },
            Err(err) => warn!("Unable to read mpv.conf: {err}"),
        }

        if crate::gpu_guard::strict() {
            let local=crate::mpv_config::load_overrides().unwrap_or_default();
            let requested=local.get("hwdec").unwrap_or(&settings.video.hwdec);
            player.try_set_option_str("hwdec",crate::gpu_guard::method(requested))?;
        }
        // Keep hardware preference across files. Let mpv recover per stream.
        player.try_set_option_str("hwdec-software-fallback","3")
            .or_else(|_|player.try_set_option_str("vd-lavc-software-fallback","3"))?;
        info!("GPU_FIRST_DECODER_ENABLED");
        let init_rc = unsafe { mpv_initialize(raw_handle) };
        if init_rc < 0 {
            return Err(format!("mpv_initialize failed: {}", mpv_err_str(init_rc)).into());
        }

        for (key, _) in crate::video_policy::options(settings.video.film_mode) {
            if let Some(value) = player.config_value(key) { info!("Video policy: {key}={value}"); }
        }

        if tracing::enabled!(tracing::Level::DEBUG) {
            unsafe { mpv_request_log_messages(raw_handle, c"v".as_ptr()); }
        }

        // Observe properties for reactive UI updates
        player.observe_property("pause", MPV_FORMAT_FLAG, 1);
        player.observe_property("time-pos", MPV_FORMAT_DOUBLE, 2);
        player.observe_property("duration", MPV_FORMAT_DOUBLE, 3);
        player.observe_property("volume", MPV_FORMAT_DOUBLE, 4);
        player.observe_property("mute", MPV_FORMAT_FLAG, 5);
        player.observe_property("speed", MPV_FORMAT_DOUBLE, 6);
        player.observe_property("width", MPV_FORMAT_INT64, 7);
        player.observe_property("height", MPV_FORMAT_INT64, 8);
        player.observe_property("estimated-vf-fps", MPV_FORMAT_DOUBLE, 9);
        player.observe_property("video-codec", MPV_FORMAT_STRING, 10);
        player.observe_property("audio-codec-name", MPV_FORMAT_STRING, 11);
        player.observe_property("hwdec-current", MPV_FORMAT_STRING, 12);
        player.observe_property("current-vo", MPV_FORMAT_STRING, 13);
        player.observe_property("track-list", MPV_FORMAT_NONE, 14);
        player.observe_property("aid", MPV_FORMAT_NONE, 15);
        player.observe_property("sid", MPV_FORMAT_NONE, 16);
        player.observe_property("vid", MPV_FORMAT_NONE, 17);
        player.observe_property("video-params/gamma", MPV_FORMAT_STRING, 18);
        player.observe_property("video-params/primaries", MPV_FORMAT_STRING, 19);
        player.observe_property("frame-drop-count", MPV_FORMAT_INT64, 20);
        player.observe_property("decoder-frame-drop-count", MPV_FORMAT_INT64, 21);
        player.observe_property("avsync", MPV_FORMAT_DOUBLE, 22);
        player.observe_property("paused-for-cache", MPV_FORMAT_FLAG, 23);
        player.observe_property("cache-buffering-state", MPV_FORMAT_INT64, 24);

        info!("libmpv initialized successfully (embedded vo=libmpv)");
        Ok(player)
    }

    pub fn init_render(
        &self,
        egui_ctx: &egui::Context,
        get_proc_address: GlGetProcAddress<'_>,
        display: Option<raw_window_handle::RawDisplayHandle>,
    ) -> Result<(), String> {
        // Setup event wakeup callback so UI repaints immediately on mpv events
        {
            let mut wakeup_slot = self.event_wakeup_box.lock().unwrap();
            if wakeup_slot.is_none() {
                let boxed = Box::into_raw(Box::new(EventWakeup {
                    egui_ctx: egui_ctx.clone(),
                }));
                let guard = self.handle.lock().unwrap();
                unsafe {
                    mpv_set_wakeup_callback(
                        guard.0,
                        Some(on_mpv_event_wakeup),
                        boxed as *mut c_void,
                    );
                }
                *wakeup_slot = Some(boxed);
            }
        }

        let mut render_guard = self.render_ctx.lock().unwrap();
        if render_guard.is_some() {
            return Ok(());
        }

        // The loader is consumed synchronously by mpv_render_context_create.
        let mut loader = get_proc_address;
        let api_type = CString::new("opengl").unwrap();
        let mut init_params = mpv_opengl_init_params {
            get_proc_address: Some(mpv_get_proc_address),
            get_proc_address_ctx: &mut loader as *mut _ as *mut c_void,
            extra_exts: std::ptr::null(),
        };

        let mut params = vec![
            mpv_render_param {
                type_: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: &mut init_params as *mut _ as *mut c_void,
            },
        ];
        // Let libmpv interoperate with the real display/GPU. Never cast an
        // XCB connection to an Xlib Display*. If unavailable, auto hwdec still
        // has its built-in copy/software fallback.
        use raw_window_handle::RawDisplayHandle;
        match display {
            Some(RawDisplayHandle::Xlib(handle)) => {
                if let Some(pointer) = handle.display {
                    params.push(mpv_render_param { type_: MPV_RENDER_PARAM_X11_DISPLAY, data: pointer.as_ptr() });
                    info!("libmpv native X11 display supplied for hardware decoding");
                }
            }
            Some(RawDisplayHandle::Wayland(handle)) => {
                params.push(mpv_render_param { type_: MPV_RENDER_PARAM_WL_DISPLAY, data: handle.display.as_ptr() });
                info!("libmpv native Wayland display supplied for hardware decoding");
            }
            _ => {}
        }
        params.push(mpv_render_param { type_: MPV_RENDER_PARAM_INVALID, data: std::ptr::null_mut() });

        let mut raw_render: *mut mpv_render_context = std::ptr::null_mut();
        let rc = {
            let guard = self.handle.lock().unwrap();
            unsafe { mpv_render_context_create(&mut raw_render, guard.0, params.as_mut_ptr()) }
        };

        if rc < 0 || raw_render.is_null() {
            return Err(format!("mpv_render_context_create failed: {}", mpv_err_str(rc)));
        }

        let wakeup_arc = Arc::new(RenderWakeup {
            needs_render: self.needs_render.clone(),
            egui_ctx: egui_ctx.clone(),
        });
        let wakeup_box = Box::into_raw(Box::new(wakeup_arc));
        unsafe {
            mpv_render_context_set_update_callback(
                raw_render,
                Some(on_mpv_render_update),
                wakeup_box as *mut c_void,
            );
        }

        *render_guard = Some(RenderContextState {
            ctx: raw_render,
            _wakeup_box: wakeup_box,
        });

        info!("libmpv OpenGL render context initialized");
        Ok(())
    }

    pub fn has_render_context(&self) -> bool {
        self.render_ctx.lock().unwrap().is_some()
    }

    pub fn render_to_fbo(&self, fbo: c_int, width: c_int, height: c_int, force: bool) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        let guard = self.render_ctx.lock().unwrap();
        let Some(ref state) = *guard else {
            return false;
        };

        // Consume only pending updates. A concurrent callback stays set for the next paint.
        if !self.needs_render.swap(false, Ordering::AcqRel) && !force { return false; }
        unsafe {
            let flags = mpv_render_context_update(state.ctx);
            // Retain and blit the existing FBO when the UI redraws without a
            // video update. Force redraw only on a fresh/resized target.
            if !force && flags & MPV_RENDER_UPDATE_FRAME == 0 {
                return false;
            }

            let mut fbo_param = mpv_opengl_fbo {
                fbo,
                w: width,
                h: height,
                internal_format: 0,
            };
            // This offscreen FBO is copied to the native framebuffer without
            // a second Y inversion. Render in native framebuffer orientation.
            let mut flip: c_int = 1;

            let mut params = [
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_OPENGL_FBO,
                    data: &mut fbo_param as *mut _ as *mut c_void,
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_FLIP_Y,
                    data: &mut flip as *mut _ as *mut c_void,
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];

            let rc = mpv_render_context_render(state.ctx, params.as_mut_ptr());
            if rc < 0 {
                debug!("mpv_render_context_render failed: {}", mpv_err_str(rc));
                return false;
            }
            debug!("libmpv rendered frame");
            true
        }
    }

    pub fn destroy_render(&self) {
        let mut guard = self.render_ctx.lock().unwrap();
        *guard = None;
    }

    pub fn poll_events(&self) -> Vec<PlayerEvent> {
        let mut events = Vec::new();
        let mut need_refresh_info = false;
        let mut need_refresh_tracks = false;
        {
            let guard = self.handle.lock().unwrap();
            let handle = guard.0;

            loop {
                let ev_ptr = unsafe { mpv_wait_event(handle, 0.0) };
                if ev_ptr.is_null() {
                    break;
                }
                let ev = unsafe { &*ev_ptr };
                if ev.event_id == MPV_EVENT_NONE {
                    break;
                }

                match ev.event_id {
                    MPV_EVENT_SHUTDOWN => {
                        *self.state.lock().unwrap() = PlaybackState::Stopped;
                        events.push(PlayerEvent::Shutdown);
                    }
                    MPV_EVENT_START_FILE => {
                        let mut media = self.media_info.lock().unwrap();
                        media.hwdec_active.clear();
                        media.transfer.clear();
                        media.primaries.clear();
                        media.dropped_frames = 0;
                        media.decoder_drops = 0;
                        media.avsync = None;
                        media.waiting_for_cache = false;
                        media.cache_percent = None;
                        drop(media);
                        *self.state.lock().unwrap() = PlaybackState::Playing;
                        events.push(PlayerEvent::StartFile);
                    }
                    MPV_EVENT_END_FILE => {
                        *self.state.lock().unwrap() = PlaybackState::Stopped;
                        let end = unsafe { (ev.data as *const mpv_event_end_file).as_ref() };
                        let eof = end.map(|e| e.reason == MPV_END_FILE_REASON_EOF).unwrap_or(false);
                        let error = end.filter(|e| e.reason == MPV_END_FILE_REASON_ERROR)
                            .map(|e| mpv_err_str(e.error));
                        if let Some(ref message) = error {
                            error!("libmpv playback failed: {message}");
                            *self.state.lock().unwrap() = PlaybackState::Error;
                        }
                        events.push(PlayerEvent::EndFile { eof, error });
                    }
                    MPV_EVENT_FILE_LOADED => {
                        info!("libmpv file-loaded event");
                        need_refresh_info = true;
                        events.push(PlayerEvent::FileLoaded);
                    }
                    MPV_EVENT_TRACKS_CHANGED => {
                        need_refresh_tracks = true;
                        events.push(PlayerEvent::TracksChanged);
                    }
                    MPV_EVENT_PAUSE => {
                        *self.state.lock().unwrap() = PlaybackState::Paused;
                        events.push(PlayerEvent::Pause);
                    }
                    MPV_EVENT_UNPAUSE => {
                        *self.state.lock().unwrap() = PlaybackState::Playing;
                        events.push(PlayerEvent::Unpause);
                    }
                    MPV_EVENT_SEEK => {
                        *self.state.lock().unwrap() = PlaybackState::Buffering;
                        events.push(PlayerEvent::Seek);
                    }
                    MPV_EVENT_PLAYBACK_RESTART => {
                        let paused = unsafe { Self::get_flag_raw(handle, "pause") }.unwrap_or(false);
                        *self.state.lock().unwrap() = if paused {
                            PlaybackState::Paused
                        } else {
                            PlaybackState::Playing
                        };
                    }
                    MPV_EVENT_PROPERTY_CHANGE => {
                        if !ev.data.is_null() {
                            let prop = unsafe { &*(ev.data as *const mpv_event_property) };
                            if !prop.name.is_null() {
                                let name = unsafe { CStr::from_ptr(prop.name) }.to_string_lossy();
                                if matches!(name.as_ref(), "track-list" | "aid" | "sid" | "vid") {
                                    need_refresh_tracks = true;
                                    events.push(PlayerEvent::TracksChanged);
                                } else {
                                    self.handle_property_change(&name, prop);
                                }
                            }
                        }
                    }
                    MPV_EVENT_LOG_MESSAGE => {
                        if !ev.data.is_null() {
                            let msg = unsafe { &*(ev.data as *const mpv_event_log_message) };
                            if !msg.prefix.is_null() && !msg.text.is_null() {
                                let prefix = unsafe { CStr::from_ptr(msg.prefix) }.to_string_lossy();
                                let text = unsafe { CStr::from_ptr(msg.text) }.to_string_lossy();
                                debug!("[MPV:{}] {}", prefix, text.trim_end());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        if need_refresh_info {
            self.refresh_media_info();
        } else if need_refresh_tracks {
            self.refresh_tracks();
        }

        events
    }

    fn handle_property_change(&self, name: &str, prop: &mpv_event_property) {
        if prop.data.is_null() {
            let mut info = self.media_info.lock().unwrap();
            match name {
                "duration" => info.duration = None,
                "time-pos" => info.position = 0.0,
                "width" => info.width = 0,
                "height" => info.height = 0,
                "estimated-vf-fps" => info.fps = 0.0,
                "hwdec-current" => info.hwdec_active.clear(),
                "video-params/gamma" => info.transfer.clear(),
                "video-params/primaries" => info.primaries.clear(),
                "frame-drop-count" => info.dropped_frames = 0,
                "decoder-frame-drop-count" => info.decoder_drops = 0,
                "paused-for-cache" => info.waiting_for_cache = false,
                "cache-buffering-state" => info.cache_percent = None,
                "avsync" => info.avsync = None,
                _ => {}
            }
            return;
        }
        let mut info = self.media_info.lock().unwrap();
        match name {
            "pause" if prop.format == MPV_FORMAT_FLAG => {
                let paused = unsafe { *(prop.data as *const c_int) } != 0;
                let mut st = self.state.lock().unwrap();
                if !matches!(*st, PlaybackState::Stopped | PlaybackState::Error) {
                    *st = if paused {
                        PlaybackState::Paused
                    } else {
                        PlaybackState::Playing
                    };
                }
            }
            "time-pos" if prop.format == MPV_FORMAT_DOUBLE => {
                info.position = unsafe { *(prop.data as *const f64) };
            }
            "duration" if prop.format == MPV_FORMAT_DOUBLE => {
                info.duration = Some(unsafe { *(prop.data as *const f64) });
            }
            "volume" if prop.format == MPV_FORMAT_DOUBLE => {
                info.volume = unsafe { *(prop.data as *const f64) };
            }
            "mute" if prop.format == MPV_FORMAT_FLAG => {
                info.muted = unsafe { *(prop.data as *const c_int) } != 0;
            }
            "speed" if prop.format == MPV_FORMAT_DOUBLE => {
                info.speed = unsafe { *(prop.data as *const f64) };
            }
            "width" if prop.format == MPV_FORMAT_INT64 => {
                info.width = unsafe { *(prop.data as *const i64) } as i32;
            }
            "height" if prop.format == MPV_FORMAT_INT64 => {
                info.height = unsafe { *(prop.data as *const i64) } as i32;
            }
            "estimated-vf-fps" if prop.format == MPV_FORMAT_DOUBLE => {
                info.fps = unsafe { *(prop.data as *const f64) };
            }
            "video-codec" if prop.format == MPV_FORMAT_STRING => {
                let ptr = unsafe { *(prop.data as *const *const c_char) };
                if !ptr.is_null() {
                    info.video_codec = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
                }
            }
            "audio-codec-name" if prop.format == MPV_FORMAT_STRING => {
                let ptr = unsafe { *(prop.data as *const *const c_char) };
                if !ptr.is_null() {
                    info.audio_codec = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
                }
            }
            "hwdec-current" if prop.format == MPV_FORMAT_STRING => {
                let ptr = unsafe { *(prop.data as *const *const c_char) };
                if !ptr.is_null() {
                    info.hwdec_active = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
                }
            }
            "video-params/gamma" | "video-params/primaries" if prop.format == MPV_FORMAT_STRING => {
                let ptr = unsafe { *(prop.data as *const *const c_char) };
                if !ptr.is_null() {
                    let value = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
                    if name == "video-params/gamma" { info.transfer = value; }
                    else { info.primaries = value; }
                }
            }
            "frame-drop-count" if prop.format == MPV_FORMAT_INT64 => {
                info.dropped_frames = unsafe { *(prop.data as *const i64) };
            }
            "decoder-frame-drop-count" if prop.format == MPV_FORMAT_INT64 => {
                info.decoder_drops = unsafe { *(prop.data as *const i64) };
            }
            "paused-for-cache" if prop.format == MPV_FORMAT_FLAG => {
                info.waiting_for_cache = unsafe { *(prop.data as *const c_int) } != 0;
            }
            "cache-buffering-state" if prop.format == MPV_FORMAT_INT64 => {
                info.cache_percent = Some(unsafe { *(prop.data as *const i64) }.clamp(0, 100));
            }
            "avsync" if prop.format == MPV_FORMAT_DOUBLE => {
                let v = unsafe { *(prop.data as *const f64) };
                info.avsync = v.is_finite().then_some(v);
            }
            "current-vo" if prop.format == MPV_FORMAT_STRING => {
                let ptr = unsafe { *(prop.data as *const *const c_char) };
                if !ptr.is_null() {
                    info.vo_active = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
                }
            }
            _ => {}
        }
    }

    fn refresh_media_info(&self) {
        let guard = self.handle.lock().unwrap();
        let h = guard.0;
        let mut info = self.media_info.lock().unwrap();
        info.filename = unsafe { Self::get_string_raw(h, "filename") }.unwrap_or_default();
        info.path = unsafe { Self::get_string_raw(h, "path") }.unwrap_or_default();
        info.duration = unsafe { Self::get_double_raw(h, "duration") };
        info.position = unsafe { Self::get_double_raw(h, "time-pos") }.unwrap_or(0.0);
        info.volume = unsafe { Self::get_double_raw(h, "volume") }.unwrap_or(100.0);
        info.muted = unsafe { Self::get_flag_raw(h, "mute") }.unwrap_or(false);
        info.speed = unsafe { Self::get_double_raw(h, "speed") }.unwrap_or(1.0);
        info.width = unsafe { Self::get_i64_raw(h, "width") }.unwrap_or(0) as i32;
        info.height = unsafe { Self::get_i64_raw(h, "height") }.unwrap_or(0) as i32;
        info.fps = unsafe { Self::get_double_raw(h, "estimated-vf-fps") }.unwrap_or(0.0);
        info.video_codec = unsafe { Self::get_string_raw(h, "video-codec") }.unwrap_or_default();
        info.audio_codec = unsafe { Self::get_string_raw(h, "audio-codec-name") }.unwrap_or_default();
        info.hwdec_active = unsafe { Self::get_string_raw(h, "hwdec-current") }.unwrap_or_default();
        info.vo_active = unsafe { Self::get_string_raw(h, "current-vo") }.unwrap_or_default();
        info.transfer = unsafe { Self::get_string_raw(h, "video-params/gamma") }.unwrap_or_default();
        info.primaries = unsafe { Self::get_string_raw(h, "video-params/primaries") }.unwrap_or_default();
        info.dropped_frames = unsafe { Self::get_i64_raw(h, "frame-drop-count") }.unwrap_or(0);
        info.decoder_drops = unsafe { Self::get_i64_raw(h, "decoder-frame-drop-count") }.unwrap_or(0);
        info.avsync = unsafe { Self::get_double_raw(h, "avsync") };
        if info.width > 0 { info!("Video source: {}x{} transfer={} primaries={}", info.width, info.height, info.transfer, info.primaries); }
        drop(info);
        drop(guard);
        self.refresh_tracks();
    }

    fn refresh_tracks(&self) {
        let guard = self.handle.lock().unwrap();
        let h = guard.0;
        let count = unsafe { Self::get_i64_raw(h, "track-list/count") }.unwrap_or(0).clamp(0, 2048);
        let mut tracks = Vec::new();
        for i in 0..count {
            let id = unsafe { Self::get_i64_raw(h, &format!("track-list/{i}/id")) }.unwrap_or(0);
            let track_type =
                unsafe { Self::get_string_raw(h, &format!("track-list/{i}/type")) }.unwrap_or_default();
            let codec =
                unsafe { Self::get_string_raw(h, &format!("track-list/{i}/codec")) }.unwrap_or_default();
            let lang =
                unsafe { Self::get_string_raw(h, &format!("track-list/{i}/lang")) }.unwrap_or_default();
            let title =
                unsafe { Self::get_string_raw(h, &format!("track-list/{i}/title")) }.unwrap_or_default();
            let selected =
                unsafe { Self::get_flag_raw(h, &format!("track-list/{i}/selected")) }.unwrap_or(false);
            let external =
                unsafe { Self::get_flag_raw(h, &format!("track-list/{i}/external")) }.unwrap_or(false);
            let width =
                unsafe { Self::get_i64_raw(h, &format!("track-list/{i}/demux-w")) }.unwrap_or(0) as i32;
            let height =
                unsafe { Self::get_i64_raw(h, &format!("track-list/{i}/demux-h")) }.unwrap_or(0) as i32;
            let channels =
                unsafe { Self::get_string_raw(h, &format!("track-list/{i}/demux-channel-count")) }
                    .unwrap_or_default();
            let sample_rate =
                unsafe { Self::get_i64_raw(h, &format!("track-list/{i}/demux-samplerate")) }
                    .unwrap_or(0);
            tracks.push(TrackInfo {
                id,
                track_type,
                codec,
                lang,
                title,
                selected,
                external,
                forced: unsafe { Self::get_flag_raw(h, &format!("track-list/{i}/forced")) }.unwrap_or(false),
                default_track: unsafe { Self::get_flag_raw(h, &format!("track-list/{i}/default")) }.unwrap_or(false),
                width,
                height,
                channels,
                sample_rate,
            });
        }
        self.media_info.lock().unwrap().track_list = tracks.into();
    }

    // --- Low-level property & command helpers ---

    fn set_option_str(&self, name: &str, val: &str) {
        if let Err(err) = self.try_set_option_str(name, val) {
            debug!("mpv_set_option_string({name}={val}) skipped: {err}");
        }
    }

    fn try_set_option_str(&self, name: &str, val: &str) -> Result<(), String> {
        let c_name = CString::new(name).map_err(|err| err.to_string())?;
        let c_val = CString::new(val).map_err(|err| err.to_string())?;
        let guard = self.handle.lock().unwrap();
        let rc = unsafe { mpv_set_option_string(guard.0, c_name.as_ptr(), c_val.as_ptr()) };
        if rc < 0 { Err(mpv_err_str(rc)) } else { Ok(()) }
    }

    pub(crate) fn config_value(&self, name: &str) -> Option<String> {
        let guard = self.handle.lock().unwrap();
        unsafe { Self::get_string_raw(guard.0, &format!("options/{name}")) }
    }

    pub(crate) fn apply_config_value(&self, name: &str, value: &str) -> Result<(), String> {
        if name=="hwdec" && crate::gpu_guard::strict() && crate::gpu_guard::method(value)!=value {
            return Err("Este modo exige decodificação por GPU.".into());
        }
        let name = CString::new(format!("options/{name}")).map_err(|err| err.to_string())?;
        let value = CString::new(value).map_err(|err| err.to_string())?;
        let guard = self.handle.lock().unwrap();
        let rc = unsafe { mpv_set_property_string(guard.0, name.as_ptr(), value.as_ptr()) };
        if rc < 0 { Err(mpv_err_str(rc)) } else { Ok(()) }
    }

    fn observe_property(&self, name: &str, format: c_int, id: u64) {
        let Ok(c_name) = CString::new(name) else { return };
        let guard = self.handle.lock().unwrap();
        let rc = unsafe { mpv_observe_property(guard.0, id, c_name.as_ptr(), format) };
        if rc < 0 {
            warn!("mpv_observe_property({}) failed: {}", name, mpv_err_str(rc));
        }
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let c_args: Vec<CString> = args
            .iter()
            .map(|a| CString::new(*a).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());

        let guard = self.handle.lock().unwrap();
        let rc = unsafe { mpv_command(guard.0, ptrs.as_mut_ptr()) };
        if rc < 0 {
            Err(mpv_err_str(rc))
        } else {
            Ok(())
        }
    }

    pub fn set_property_str(&self, name: &str, value: &str) {
        let Ok(c_name) = CString::new(name) else { return };
        let Ok(c_val) = CString::new(value) else { return };
        let guard = self.handle.lock().unwrap();
        let rc = unsafe { mpv_set_property_string(guard.0, c_name.as_ptr(), c_val.as_ptr()) };
        if rc < 0 {
            warn!("set_property_str({}={}) failed: {}", name, value, mpv_err_str(rc));
        }
    }

    pub fn set_property_flag(&self, name: &str, value: bool) {
        let Ok(c_name) = CString::new(name) else { return };
        let mut v: c_int = if value { 1 } else { 0 };
        let guard = self.handle.lock().unwrap();
        let rc = unsafe {
            mpv_set_property(
                guard.0,
                c_name.as_ptr(),
                MPV_FORMAT_FLAG,
                &mut v as *mut _ as *mut c_void,
            )
        };
        if rc < 0 {
            debug!("set_property_flag({}={}) failed: {}", name, value, mpv_err_str(rc));
        }
    }

    pub fn set_property_double(&self, name: &str, value: f64) {
        let Ok(c_name) = CString::new(name) else { return };
        let mut v = value;
        let guard = self.handle.lock().unwrap();
        let rc = unsafe {
            mpv_set_property(
                guard.0,
                c_name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                &mut v as *mut _ as *mut c_void,
            )
        };
        if rc < 0 {
            debug!("set_property_double({}={}) failed: {}", name, value, mpv_err_str(rc));
        }
    }

    pub fn set_property_i64(&self, name: &str, value: i64) {
        let Ok(c_name) = CString::new(name) else { return };
        let mut v = value;
        let guard = self.handle.lock().unwrap();
        let rc = unsafe {
            mpv_set_property(
                guard.0,
                c_name.as_ptr(),
                MPV_FORMAT_INT64,
                &mut v as *mut _ as *mut c_void,
            )
        };
        if rc < 0 {
            debug!("set_property_i64({}={}) failed: {}", name, value, mpv_err_str(rc));
        }
    }

    unsafe fn get_string_raw(h: *mut mpv_handle, name: &str) -> Option<String> {
        let c_name = CString::new(name).ok()?;
        let ptr = mpv_get_property_string(h, c_name.as_ptr());
        if ptr.is_null() {
            return None;
        }
        let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        mpv_free(ptr as *mut c_void);
        Some(s)
    }

    unsafe fn get_flag_raw(h: *mut mpv_handle, name: &str) -> Option<bool> {
        let c_name = CString::new(name).ok()?;
        let mut v: c_int = 0;
        let rc = mpv_get_property(
            h,
            c_name.as_ptr(),
            MPV_FORMAT_FLAG,
            &mut v as *mut _ as *mut c_void,
        );
        if rc >= 0 { Some(v != 0) } else { None }
    }

    unsafe fn get_double_raw(h: *mut mpv_handle, name: &str) -> Option<f64> {
        let c_name = CString::new(name).ok()?;
        let mut v: f64 = 0.0;
        let rc = mpv_get_property(
            h,
            c_name.as_ptr(),
            MPV_FORMAT_DOUBLE,
            &mut v as *mut _ as *mut c_void,
        );
        if rc >= 0 { Some(v) } else { None }
    }

    unsafe fn get_i64_raw(h: *mut mpv_handle, name: &str) -> Option<i64> {
        let c_name = CString::new(name).ok()?;
        let mut v: i64 = 0;
        let rc = mpv_get_property(
            h,
            c_name.as_ptr(),
            MPV_FORMAT_INT64,
            &mut v as *mut _ as *mut c_void,
        );
        if rc >= 0 { Some(v) } else { None }
    }

    // --- Public API ---

    pub fn load_file(&self, path: &str) -> bool {
        match self.command(&["loadfile", path, "replace"]) {
            Ok(_) => {
                info!("Loaded media");
                true
            }
            Err(e) => {
                error!("Failed to load media: {}", e);
                false
            }
        }
    }

    pub fn load_files(&self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        self.load_file(&paths[0]);
        for path in &paths[1..] {
            self.append_file(path);
        }
    }

    pub fn append_file(&self, path: &str) -> bool {
        self.command(&["loadfile", path, "append"]).is_ok()
    }

    pub fn play(&self) {
        self.set_property_flag("pause", false);
    }

    pub fn pause(&self) {
        self.set_property_flag("pause", true);
    }

    pub fn toggle_pause(&self) {
        let guard = self.handle.lock().unwrap();
        let paused = unsafe { Self::get_flag_raw(guard.0, "pause") }.unwrap_or(false);
        drop(guard);
        self.set_property_flag("pause", !paused);
    }

    pub fn stop(&self) {
        let _ = self.command(&["stop"]);
        *self.state.lock().unwrap() = PlaybackState::Stopped;
    }

    pub fn seek(&self, seconds: f64) {
        let s = seconds.to_string();
        let _ = self.command(&["seek", &s, "relative"]);
    }

    pub fn seek_absolute(&self, seconds: f64) {
        let s = seconds.max(0.0).to_string();
        let _ = self.command(&["seek", &s, "absolute"]);
    }

    pub fn set_position(&self, pos: f64) {
        self.set_property_double("time-pos", pos.max(0.0));
    }

    pub fn set_speed(&self, speed: f64) {
        self.set_property_double("speed", speed.clamp(0.01, 100.0));
    }

    pub fn next_frame(&self) {
        let _ = self.command(&["frame-step"]);
    }

    pub fn previous_frame(&self) {
        let _ = self.command(&["frame-back-step"]);
    }

    pub fn set_volume(&self, volume: f64) {
        self.set_property_double("volume", volume.clamp(0.0, 100.0));
    }

    pub fn toggle_mute(&self) {
        let guard = self.handle.lock().unwrap();
        let muted = unsafe { Self::get_flag_raw(guard.0, "mute") }.unwrap_or(false);
        drop(guard);
        self.set_property_flag("mute", !muted);
    }

    pub fn set_audio_delay(&self, delay: f64) {
        self.set_property_double("audio-delay", delay);
    }

    pub fn cycle_audio_track(&self) {
        let _ = self.command(&["cycle", "aid"]);
    }

    pub fn set_audio_track(&self, track_id: i64) {
        self.set_property_i64("aid", track_id);
    }

    pub fn cycle_subtitle(&self) {
        let _ = self.command(&["cycle", "sid"]);
    }

    pub fn set_subtitle_track(&self, track_id: i64) {
        self.set_property_i64("sid", track_id);
    }

    pub fn set_subtitle_delay(&self, delay: f64) {
        self.set_property_double("sub-delay", delay);
    }

    pub fn set_subtitle_visibility(&self, visible: bool) {
        self.set_property_flag("sub-visibility", visible);
    }

    pub fn add_subtitle_file(&self, path: &str) -> Result<(), String> {
        self.command(&["sub-add", path])
    }

    pub fn cycle_video_track(&self) {
        let _ = self.command(&["cycle", "vid"]);
    }

    pub fn set_video_track(&self, track_id: i64) {
        self.set_property_i64("vid", track_id);
    }

    pub fn set_video_eq(&self, brightness: f32, contrast: f32, saturation: f32, hue: f32) {
        // MPV video equalizer properties use -100..100 range
        self.set_property_double("brightness", brightness as f64);
        self.set_property_double("contrast", ((contrast - 1.0) * 100.0) as f64);
        self.set_property_double("saturation", ((saturation - 1.0) * 100.0) as f64);
        self.set_property_double("hue", hue as f64);
    }

    pub fn set_fullscreen(&self, fullscreen: bool) {
        self.set_property_flag("fullscreen", fullscreen);
    }

    pub fn take_screenshot(&self, subtitles: bool) -> Result<(), String> {
        let mode = if subtitles { "subtitles" } else { "video" };
        self.command(&["screenshot", mode])
    }

    pub fn playlist_next(&self) {
        let _ = self.command(&["playlist-next"]);
    }

    pub fn playlist_prev(&self) {
        let _ = self.command(&["playlist-prev"]);
    }

    pub fn apply_settings(&self, settings: &Settings) {
        // Preserve explicit app-local mpv.conf overrides when normal preferences
        // are applied, including the call immediately after startup.
        let overrides = crate::mpv_config::load_overrides().unwrap_or_default();
        // Keep the embedded renderer and application-managed playlist intact.
        for arg in settings.mpv_args() {
            if let Some((key, value)) = arg.strip_prefix("--").and_then(|s| s.split_once('=')) {
                if matches!(key, "vo" | "gpu-api" | "gpu-context" | "shuffle" | "loop-file" | "loop-playlist" | "speed") {
                    continue;
                }
                if key=="hwdec" && crate::gpu_guard::strict() {
                    if !overrides.contains_key(key) {self.set_property_str(key, crate::gpu_guard::method(value));}
                    continue;
                }
                if crate::video_policy::manages(key) {
                    // Set at startup; only the film color settings change live
                    // via set_film_mode. Avoid re-initializing filters on EQ edits.
                    continue;
                }
                if !overrides.contains_key(key) || (settings.audio.audio_passthrough && matches!(key,"audio-channels"|"audio-samplerate"|"af")) { self.set_property_str(key, value); }
            }
        }
    }

    pub fn property(&self, name: &str) -> Option<String> {
        let guard = self.handle.lock().unwrap();
        unsafe { Self::get_string_raw(guard.0, name) }
    }

    pub fn chapters(&self) -> Vec<(i64, String, f64)> {
        let guard = self.handle.lock().unwrap();
        let h = guard.0;
        let count = unsafe { Self::get_i64_raw(h, "chapter-list/count") }.unwrap_or(0).clamp(0, 1000);
        (0..count).filter_map(|i| {
            let time=unsafe { Self::get_double_raw(h, &format!("chapter-list/{i}/time")) }?;
            let title=unsafe { Self::get_string_raw(h, &format!("chapter-list/{i}/title")) }.unwrap_or_else(||format!("Capítulo {}",i+1));
            Some((i,title,time))
        }).collect()
    }
    pub fn audio_devices(&self) -> Vec<(String,String)> {
        let guard=self.handle.lock().unwrap(); let h=guard.0;
        let n=unsafe{Self::get_i64_raw(h,"audio-device-list/count")}.unwrap_or(0).clamp(0,128);
        (0..n).filter_map(|i| {
            let name=unsafe{Self::get_string_raw(h,&format!("audio-device-list/{i}/name"))}?;
            let desc=unsafe{Self::get_string_raw(h,&format!("audio-device-list/{i}/description"))}.unwrap_or_else(||name.clone());
            Some((name,desc))
        }).collect()
    }
    pub fn technical_details(&self) -> Vec<(&'static str,String)> {
        let fields=[
            ("Contêiner","file-format"),("Bitrate vídeo","video-bitrate"),("Bitrate áudio","audio-bitrate"),
            ("FPS do contêiner","container-fps"),("Formato dos pixels","video-params/pixelformat"),
            ("Formato GPU","video-params/hw-pixelformat"),("Matriz de cor","video-params/colormatrix"),
            ("Faixa de cor","video-params/colorlevels"),("Aspecto","video-params/aspect"),
            ("Formato de áudio de saída","audio-out-params/format"),("Canais de saída","audio-out-params/channel-count"),
            ("Taxa de áudio (Hz)","audio-out-params/samplerate"),("Saída de áudio","current-ao"),
            ("Versão MPV","mpv-version"),("Versão FFmpeg","ffmpeg-version"),("Perfil de cor","video-params/primaries")
        ];
        let guard=self.handle.lock().unwrap(); let h=guard.0;
        fields.into_iter().filter_map(|(label,key)|unsafe{Self::get_string_raw(h,key)}.map(|v|(label,v))).collect()
    }
    pub fn set_audio_mode(&self, settings: &Settings) -> Result<(), String> {
        let args=settings.mpv_args();
        let value=|key:&str| args.iter().find_map(|a|a.strip_prefix("--").and_then(|s|s.split_once('=')).filter(|(k,_)|*k==key).map(|(_,v)|v));
        // Clear PCM processing before enabling encoded audio and undo encoded audio before re-enabling PCM.
        if settings.audio.audio_passthrough { self.apply_config_value("af","")?; }
        else { self.apply_config_value("audio-spdif","")?; }
        for key in ["audio-device","audio-channels","audio-samplerate","audio-spdif","af"] {
            if let Some(v)=value(key) { self.apply_config_value(key,v).map_err(|e|format!("{key}: {e}"))?; }
        }
        Ok(())
    }
    pub fn set_film_mode(&self, enabled: bool) -> Result<(), String> {
        let errors: Vec<_> = crate::video_policy::color_options(enabled)
            .filter_map(|(key, value)| self.apply_config_value(key, value)
                .err().map(|err| format!("{key}: {err}"))).collect();
        if errors.is_empty() { Ok(()) } else { Err(errors.join(", ")) }
    }

    pub fn state(&self) -> PlaybackState {
        *self.state.lock().unwrap()
    }

    pub fn media_info(&self) -> MediaInfo {
        self.media_info.lock().unwrap().clone()
    }

    pub fn get_hwdec_info(&self) -> HwdecInfo {
        let guard = self.handle.lock().unwrap();
        let h = guard.0;
        let requested = unsafe { Self::get_string_raw(h, "hwdec") }.unwrap_or_default();
        let active = unsafe { Self::get_string_raw(h, "hwdec-current") }.unwrap_or_default();
        let vo = unsafe { Self::get_string_raw(h, "current-vo") }.unwrap_or_default();
        let gpu_api = unsafe { Self::get_string_raw(h, "gpu-api") }.unwrap_or_default();
        HwdecInfo {
            requested,
            active,
            available: Vec::new(),
            vo,
            gpu_api,
        }
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        // Always destroy render context BEFORE terminating mpv core!
        self.destroy_render();

        if let Ok(mut wakeup_slot) = self.event_wakeup_box.lock() {
            if let Some(ptr) = wakeup_slot.take() {
                unsafe {
                    if let Ok(guard) = self.handle.lock() {
                        mpv_set_wakeup_callback(guard.0, None, std::ptr::null_mut());
                    }
                    drop(Box::from_raw(ptr));
                }
            }
        }

        if let Ok(mut guard) = self.handle.lock() {
            if !guard.0.is_null() {
                unsafe { mpv_terminate_destroy(guard.0) };
                guard.0 = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    #[test]
    fn media_snapshots_share_immutable_tracks() {
        let info=MediaInfo::default();
        let snapshot=info.clone();
        assert!(Arc::ptr_eq(&info.track_list,&snapshot.track_list));
    }
}
