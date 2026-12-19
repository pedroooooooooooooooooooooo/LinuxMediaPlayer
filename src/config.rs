//! Configuration management

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use serde::{Deserialize, Serialize};
use tracing::info;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub video: VideoSettings,
    pub audio: AudioSettings,
    pub subtitle: SubtitleSettings,
    pub playback: PlaybackSettings,
    pub ui: UiSettings,
    pub advanced: AdvancedSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            video: VideoSettings::default(),
            audio: AudioSettings::default(),
            subtitle: SubtitleSettings::default(),
            playback: PlaybackSettings::default(),
            ui: UiSettings::default(),
            advanced: AdvancedSettings::default(),
        }
    }
}

impl Settings {
    pub fn load() -> Result<Self, Box<dyn std::error::Error>> {
        let config_dir = Self::config_dir()?;
        let config_file = config_dir.join("settings.json");

        if config_file.exists() {
            let content = std::fs::read_to_string(&config_file)?;
            let mut settings: Settings = serde_json::from_str(&content)?;
            settings.audio.equalizer_bands.resize(10, 0.0);
            settings.audio.equalizer_bands.truncate(10);
            info!("Settings loaded from {:?}", config_file);
            Ok(settings)
        } else {
            info!("No config file found, using defaults");
            let settings = Self::default();
            settings.save()?;
            Ok(settings)
        }
    }

    pub fn save(&self) -> Result<(), Box<dyn std::error::Error>> {
        let config_dir = Self::config_dir()?;
        std::fs::create_dir_all(&config_dir)?;
        let config_file = config_dir.join("settings.json");
        let content = serde_json::to_string_pretty(self)?;
        // Keep malformed settings for recovery rather than overwrite them silently.
        if let Ok(old) = std::fs::read(&config_file) {
            if serde_json::from_slice::<Settings>(&old).is_err() {
                let backup = config_dir.join(format!("settings.invalid-{:016x}.json", rand::random::<u64>()));
                std::fs::write(backup, old)?;
            }
        }
        // Write in the same directory so replacement is atomic on Linux.
        let temp = config_dir.join(format!(".settings-{:016x}.tmp", rand::random::<u64>()));
        let result = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&temp, &config_file)
        })();
        if let Err(err) = result {
            let _ = std::fs::remove_file(&temp);
            return Err(err.into());
        }
        info!("Settings saved to {:?}", config_file);
        Ok(())
    }

    fn config_dir() -> Result<PathBuf, Box<dyn std::error::Error>> {
        if let Some(config_home) = dirs::config_dir() {
            Ok(config_home.join("linux-media-player"))
        } else {
            Err("Could not determine config directory".into())
        }
    }

    pub fn mpv_args(&self) -> Vec<String> {
        let mut args = Vec::new();

        // Hardware decoder choice remains user-controlled. Never resize the
        // decoded source or enable heavy enhancement/filter profiles.
        args.push(format!("--hwdec={}", self.video.hwdec));
        args.push(format!("--background={}", self.video.background_color));
        for (key, value) in crate::video_policy::options(self.video.film_mode) {
            args.push(format!("--{key}={value}"));
        }

        // Audio
        args.push(format!("--ao={}", if self.audio.ao == "auto" { "" } else { &self.audio.ao }));
        args.push(format!("--audio-device={}", if self.audio.audio_passthrough && self.audio.audio_passthrough_device != "auto" { &self.audio.audio_passthrough_device } else { &self.audio.audio_device }));
        if crate::cinema::language_list_valid(&self.audio.audio_language) { args.push(format!("--alang={}", self.audio.audio_language)); }
        args.push(format!("--audio-pitch-correction={}", if self.audio.pitch_correction { "yes" } else { "no" }));
        args.push(format!("--audio-exclusive={}", if self.audio.audio_exclusive { "yes" } else { "no" }));
        args.push(format!("--audio-buffer={}", self.audio.audio_buffer));
        args.push(format!("--audio-channels={}", if self.audio.audio_passthrough { "auto" } else { &self.audio.audio_channels }));
        args.push(format!("--audio-samplerate={}", if self.audio.audio_passthrough { 0 } else { self.audio.audio_samplerate }));
        if self.audio.audio_format != "auto" && !self.audio.audio_passthrough {
            args.push(format!("--audio-format={}", self.audio.audio_format));
        }

        // Passthrough codecs via mpv's --audio-spdif
        if self.audio.audio_passthrough {
            let mut spdif = Vec::new();
            if self.audio.passthrough_ac3 { spdif.push("ac3"); }
            if self.audio.passthrough_eac3 { spdif.push("eac3"); }
            if self.audio.passthrough_dts { spdif.push("dts"); }
            if self.audio.passthrough_dts_hd { spdif.push("dts-hd"); }
            if self.audio.passthrough_truehd || self.audio.passthrough_atmos { spdif.push("truehd"); }
            args.push(format!("--audio-spdif={}", spdif.join(",")));
        } else {
            args.push("--audio-spdif=".to_string());
        }

        // One independent FFmpeg equalizer filter per frequency. Combine all
        // filters in a single option so a custom chain cannot overwrite the EQ.
        let mut filters = if self.audio.audio_passthrough { Vec::new() } else { self.audio.audio_filters.clone() };
        if self.audio.equalizer_enabled && !self.audio.audio_passthrough {
            let frequencies = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
            let bands = frequencies.iter().zip(self.audio.equalizer_bands.iter())
                .map(|(f, g)| format!("equalizer=f={f}:width_type=o:width=1:g={}", g.clamp(-12.0, 12.0)))
                .collect::<Vec<_>>();
            if !bands.is_empty() {
                // Ensure all ten bands are below the Nyquist frequency, including
                // when the source is speech or an older low-rate recording.
                // This resampling is confined to the enabled EQ filter graph.
                filters.push(format!("lavfi=[aresample=48000,{}]", bands.join(",")));
            }
        }
        if self.audio.audio_normalize && !self.audio.audio_passthrough {
            filters.push("lavfi=[dynaudnorm]".to_string());
        }
        if self.audio.audio_gain != 0.0 && !self.audio.audio_passthrough {
            filters.push(format!("lavfi=[volume={}dB]", self.audio.audio_gain));
        }
        if !self.audio.audio_passthrough && !self.audio.audio_filter_chain.is_empty() {
            filters.push(self.audio.audio_filter_chain.clone());
        }
        args.push(format!("--af={}", filters.join(",")));

        // Subtitles
        args.push(format!("--sub-auto={}", self.subtitle.sub_auto));
        if crate::cinema::language_list_valid(&self.subtitle.sub_language) { args.push(format!("--slang={}", self.subtitle.sub_language)); }
        args.push(format!("--subs-fallback-forced={}", if self.subtitle.forced_fallback { "yes" } else { "no" }));
        args.push(format!("--sub-codepage={}", self.subtitle.sub_codepage));
        args.push(format!("--sub-font={}", self.subtitle.sub_font));
        args.push(format!("--sub-font-size={}", self.subtitle.sub_font_size));
        args.push(format!("--sub-color={}", self.subtitle.sub_color));
        args.push(format!("--sub-border-color={}", self.subtitle.sub_border_color));
        args.push(format!("--sub-border-size={}", self.subtitle.sub_border_size));
        args.push(format!("--sub-shadow-offset={}", self.subtitle.sub_shadow_offset));
        args.push(format!("--sub-shadow-color={}", self.subtitle.sub_shadow_color));
        args.push(format!("--sub-spacing={}", self.subtitle.sub_spacing));
        // Older libmpv releases lack this option. Leave the default untouched.
        if self.subtitle.sub_line_spacing != 1.0 {
            args.push(format!("--sub-line-spacing={}", self.subtitle.sub_line_spacing));
        }
        args.push(format!("--sub-margin-y={}", self.subtitle.sub_margin_v));
        args.push(format!("--sub-margin-x={}", self.subtitle.sub_margin_h));
        args.push(format!("--sub-align-x={}", match self.subtitle.sub_alignment { 1 | 4 | 7 => "left", 3 | 6 | 9 => "right", _ => "center" }));
        args.push(format!("--sub-align-y={}", match self.subtitle.sub_alignment { 1..=3 => "bottom", 4..=6 => "center", _ => "top" }));
        args.push(format!("--sub-blur={}", self.subtitle.sub_blur));
        args.push(format!("--sub-bold={}", if self.subtitle.sub_bold { "yes" } else { "no" }));
        args.push(format!("--sub-italic={}", if self.subtitle.sub_italic { "yes" } else { "no" }));
        args.push(format!("--sub-scale-by-window={}", if self.subtitle.sub_scale_by_window { "yes" } else { "no" }));
        args.push(format!("--sub-scale-with-window={}", if self.subtitle.sub_scale_with_window { "yes" } else { "no" }));
        args.push(format!("--sub-ass-shaper={}", self.subtitle.sub_ass_shaper));

        if !self.subtitle.sub_ass_force_style.is_empty() {
            args.push(format!("--sub-ass-force-style={}", self.subtitle.sub_ass_force_style));
        }

        // Playback
        args.push(format!("--loop-file={}", if self.playback.loop_file { "inf" } else { "no" }));
        args.push(format!("--loop-playlist={}", if self.playback.loop_playlist { "inf" } else { "no" }));
        args.push(format!("--shuffle={}", if self.playback.shuffle { "yes" } else { "no" }));
        args.push(format!("--speed={}", self.playback.speed));
        // Old profiles used "auto" and "always", which mpv rejects.
        match self.playback.hr_seek.as_str() {
            "always" | "yes" => args.push("--hr-seek=yes".into()),
            "absolute" | "no" => args.push(format!("--hr-seek={}", self.playback.hr_seek)),
            _ => {} // Follow this libmpv version's default.
        }
        args.push(format!("--stop-screensaver={}", if self.playback.stop_screensaver { "yes" } else { "no" }));

        // Advanced
        // Legacy GPU quality profiles are intentionally not executed: the
        // lightweight render policy remains authoritative.
        args.push(format!("--screenshot-format={}", self.advanced.screenshot_format));
        args.push(format!("--screenshot-template={}", self.advanced.screenshot_template));
        args.push(format!("--load-scripts={}", if self.advanced.load_scripts { "yes" } else { "no" }));

        if !self.advanced.config_dir.is_empty() {
            args.push(format!("--config-dir={}", self.advanced.config_dir));
        }
        if !self.advanced.cache_dir.is_empty() {
            args.push(format!("--cache-dir={}", self.advanced.cache_dir));
        }
        if !self.advanced.watch_later_dir.is_empty() {
            args.push(format!("--watch-later-dir={}", self.advanced.watch_later_dir));
        }
        if !self.advanced.screenshot_dir.is_empty() {
            args.push(format!("--screenshot-dir={}", self.advanced.screenshot_dir));
        }

        // Filter empty strings
        args.retain(|s| !s.is_empty());
        args
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSettings {
    /// Lightweight fixed HDR-to-SDR conversion (user can disable this mode).
    pub film_mode: bool,
    pub adaptive: bool,
    pub fsr_enabled: bool,
    pub fsr_path: String,
    pub dynamic_hdr: bool,
    // Hardware acceleration
    pub hwdec: String,           // auto, vaapi, vdpau, cuda, nvdec, none
    pub vo: String,              // gpu-next, gpu, vulkan, wayland, x11
    pub gpu_api: String,         // auto, vulkan, opengl, d3d11
    pub gpu_context: String,     // auto, wayland, x11egl, drm

    // Quality
    pub interpolation: bool,
    pub interpolation_threshold: f64,
    pub deinterlace: String,     // auto, no, yes, weave, bob, yadif, nnedi
    pub scale: String,
    pub cscale: String,
    pub dscale: String,
    pub correct_downscaling: bool,
    pub sigmoid_upscaling: bool,

    // HDR
    pub hdr_tone_mapping: String,      // clip, mobius, reinhard, hable, bt.2390
    pub hdr_tone_mapping_param: f64,
    pub hdr_compute_peak: String,      // auto, yes, no
    pub target_prim: String,           // auto, bt.709, bt.2020, etc.
    pub target_trc: String,            // auto, bt.1886, st.2084, etc.
    pub target_peak: String,           // auto, 100, 1000, 4000, 10000
    pub gamut_warning: bool,

    // Colorspace
    pub icc_profile: String,
    pub icc_profile_auto: bool,
    pub icc_cache_dir: String,

    // Other
    pub vsync: bool,
    pub swap_interval: i32,
    pub video_sync: String,    // display-resample, display-vdrop, display-adrop, audio
    pub fps: String,

    // Background
    pub background_color: String,  // #000000 = black
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            film_mode: true,
            adaptive: false,
            fsr_enabled: false,
            fsr_path: String::new(),
            dynamic_hdr: false,
            hwdec: "auto".to_string(),
            vo: "gpu-next".to_string(),
            gpu_api: "auto".to_string(),
            gpu_context: "auto".to_string(),
            interpolation: false,
            interpolation_threshold: 0.0001,
            deinterlace: "no".to_string(),
            scale: "bilinear".to_string(),
            cscale: "bilinear".to_string(),
            dscale: "bilinear".to_string(),
            correct_downscaling: false,
            sigmoid_upscaling: false,
            hdr_tone_mapping: "mobius".to_string(),
            hdr_tone_mapping_param: 1.0,
            hdr_compute_peak: "no".to_string(),
            target_prim: "auto".to_string(),
            target_trc: "auto".to_string(),
            target_peak: "auto".to_string(),
            gamut_warning: false,
            icc_profile: String::new(),
            icc_profile_auto: false,
            icc_cache_dir: String::new(),
            vsync: true,
            swap_interval: 1,
            video_sync: "audio".to_string(),
            fps: String::new(),
            background_color: "#000000".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    // Output
    pub ao: String,              // auto, pulse, pipewire, jack, alsa, null
    pub audio_device: String,    // auto, device name
    pub audio_exclusive: bool,
    pub audio_buffer: f64,       // seconds
    pub audio_latency_hint: String, // playback, record, interactive

    // Passthrough (critical for AC3/DTS/TrueHD/Atmos)
    pub audio_passthrough: bool,
    pub audio_language: String,
    pub pitch_correction: bool,
    pub audio_passthrough_device: String,
    pub passthrough_ac3: bool,
    pub passthrough_dts: bool,
    pub passthrough_dts_hd: bool,
    pub passthrough_truehd: bool,
    pub passthrough_atmos: bool,
    pub passthrough_eac3: bool,

    // Processing
    pub audio_normalize: bool,
    pub audio_gain: f64,         // dB
    pub audio_channels: String,  // auto, stereo, 5.1, 7.1
    pub audio_samplerate: u32,
    pub audio_format: String,    // auto, s16, s24, s32, float

    // Equalizer
    pub equalizer_enabled: bool,
    pub equalizer_bands: Vec<f32>,  // 10 bands
    pub equalizer_preset: String,

    // Filters
    pub audio_filters: Vec<String>,
    pub audio_filter_chain: String,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            ao: "auto".to_string(),
            audio_device: "auto".to_string(),
            audio_exclusive: false,
            audio_buffer: 0.2,
            audio_latency_hint: "playback".to_string(),
            audio_passthrough: false,
            audio_language: String::new(),
            pitch_correction: true,
            audio_passthrough_device: "auto".to_string(),
            passthrough_ac3: true,
            passthrough_dts: true,
            passthrough_dts_hd: true,
            passthrough_truehd: true,
            passthrough_atmos: true,
            passthrough_eac3: true,
            audio_normalize: false,
            audio_gain: 0.0,
            audio_channels: "auto".to_string(),
            audio_samplerate: 0,
            audio_format: "auto".to_string(),
            equalizer_enabled: false,
            equalizer_bands: vec![0.0; 10],
            equalizer_preset: "flat".to_string(),
            audio_filters: Vec::new(),
            audio_filter_chain: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleSettings {
    pub sub_auto: String,            // no, exact, fuzzy, all
    pub sub_file_paths: Vec<String>,
    pub forced_fallback: bool,
    pub sub_language: String,        // por,eng,spa
    pub sub_codepage: String,        // auto
    pub sub_force_encoding: bool,

    // Styling (libass)
    pub sub_font: String,
    pub sub_font_size: f32,
    pub sub_font_weight: f32,
    pub sub_color: String,
    pub sub_border_color: String,
    pub sub_border_size: f32,
    pub sub_shadow_offset: f32,
    pub sub_shadow_color: String,
    pub sub_spacing: f32,
    pub sub_line_spacing: f32,
    pub sub_margin_v: f32,
    pub sub_margin_h: f32,
    pub sub_alignment: i32,          // 1-9 (numpad positions)

    // Advanced
    pub sub_blur: f32,
    pub sub_bold: bool,
    pub sub_italic: bool,
    pub sub_underline: bool,
    pub sub_strikeout: bool,
    pub sub_scale_by_window: bool,
    pub sub_scale_with_window: bool,
    pub sub_ass_force_style: String,
    pub sub_ass_shaper: String,      // simple, complex
    pub sub_ass_linebreak: bool,
    pub sub_ass_justify: bool,
}

impl Default for SubtitleSettings {
    fn default() -> Self {
        Self {
            sub_auto: "fuzzy".to_string(),
            sub_file_paths: Vec::new(),
            forced_fallback: true,
            sub_language: "por,eng,spa".to_string(),
            sub_codepage: "auto".to_string(),
            sub_force_encoding: false,
            sub_font: "Noto Sans".to_string(),
            sub_font_size: 55.0,
            sub_font_weight: 400.0,
            sub_color: "#FFFFFF".to_string(),
            sub_border_color: "#000000".to_string(),
            sub_border_size: 3.0,
            sub_shadow_offset: 0.0,
            sub_shadow_color: "#000000".to_string(),
            sub_spacing: 0.0,
            sub_line_spacing: 1.0,
            sub_margin_v: 25.0,
            sub_margin_h: 15.0,
            sub_alignment: 2,  // Bottom center
            sub_blur: 0.0,
            sub_bold: false,
            sub_italic: false,
            sub_underline: false,
            sub_strikeout: false,
            sub_scale_by_window: true,
            sub_scale_with_window: true,
            sub_ass_force_style: String::new(),
            sub_ass_shaper: "complex".to_string(),
            sub_ass_linebreak: true,
            sub_ass_justify: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum EndAction { #[default] Next, Stop, Close }
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackSettings {
    pub start_fullscreen: bool,
    pub remember_position: bool,
    pub end_action: EndAction,
    pub remember_volume: bool,
    pub remember_window_size: bool,
    pub remember_window_position: bool,
    pub pause_on_focus_loss: bool,
    pub stop_screensaver: bool,
    pub loop_file: bool,
    pub loop_playlist: bool,
    pub shuffle: bool,
    pub speed: f64,
    pub speed_step: f64,
    pub seek_precision: String,    // keyframes, exact
    pub hr_seek: String,           // auto, yes, no, always
    pub seek_step: i32,            // seconds
    pub seek_step_secondary: i32,  // seconds
    pub playlist_save: bool,
    pub playlist_file: String,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            start_fullscreen: false,
            remember_position: true,
            end_action: EndAction::Next,
            remember_volume: true,
            remember_window_size: true,
            remember_window_position: true,
            pause_on_focus_loss: true,
            stop_screensaver: true,
            loop_file: false,
            loop_playlist: false,
            shuffle: false,
            speed: 1.0,
            speed_step: 0.1,
            seek_precision: "keyframes".to_string(),
            hr_seek: "auto".to_string(),
            seek_step: 10,
            seek_step_secondary: 60,
            playlist_save: true,
            playlist_file: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub theme: String,             // dark, light, system
    pub show_menubar: bool,
    pub seek_preview: bool,
    pub ab_key: String,
    pub film_key: String,
    pub hdmi_key: String,
    pub show_toolbar: bool,
    pub show_statusbar: bool,
    pub show_osc: bool,
    pub osc_visibility: String,    // always, auto, never
    pub osc_layout: String,        // modern, classic, minimal
    pub font_size: i32,
    pub language: String,
    pub show_advanced: bool,
    pub window_width: i32,
    pub window_height: i32,
    pub window_maximized: bool,
    pub window_fullscreen: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            show_menubar: true,
            seek_preview: false,
            ab_key: "B".to_string(),
            film_key: "G".to_string(),
            hdmi_key: "H".to_string(),
            show_toolbar: true,
            show_statusbar: true,
            show_osc: true,
            osc_visibility: "auto".to_string(),
            osc_layout: "modern".to_string(),
            font_size: 10,
            language: "pt_BR".to_string(),
            show_advanced: false,
            window_width: 1280,
            window_height: 720,
            window_maximized: false,
            window_fullscreen: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedSettings {
    pub log_level: String,         // DEBUG, INFO, WARNING, ERROR
    pub log_file: String,
    pub verbose_mpv: bool,
    pub dump_streams: bool,
    pub profile: String,           // gpu-hq, fast, etc.
    pub config_dir: String,
    pub cache_dir: String,
    pub watch_later_dir: String,
    pub screenshot_dir: String,
    pub screenshot_format: String,
    pub screenshot_template: String,
    pub load_scripts: bool,
    pub script_paths: Vec<String>,
    pub user_scripts: Vec<String>,
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self {
            log_level: "INFO".to_string(),
            log_file: String::new(),
            verbose_mpv: false,
            dump_streams: false,
            profile: String::new(),
            config_dir: String::new(),
            cache_dir: String::new(),
            watch_later_dir: String::new(),
            screenshot_dir: String::new(),
            screenshot_format: "png".to_string(),
            screenshot_template: "mpv-shot-%f-%p".to_string(),
            load_scripts: false,
            script_paths: Vec::new(),
            user_scripts: Vec::new(),
        }
    }
}

// Thread-safe settings wrapper
pub type SharedSettings = Arc<Mutex<Settings>>;

pub fn create_shared_settings() -> SharedSettings {
    Arc::new(Mutex::new(Settings::load().unwrap_or_default()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_settings_generate_supported_arguments() {
        let mut s = Settings::default();
        let args = s.mpv_args();
        for key in ["--sub-margin-x=", "--sub-margin-y=", "--sub-ass-shaper="] {
            assert!(args.iter().any(|a| a.starts_with(key)));
        }
        assert!(!args.iter().any(|a| a.starts_with("--hr-seek=")));
        s.playback.hr_seek = "always".into();
        assert!(s.mpv_args().contains(&"--hr-seek=yes".to_string()));
    }

    #[test]
    fn missing_settings_use_defaults() {
        let s: Settings = serde_json::from_str(r#"{"audio":{"equalizer_enabled":true}}"#).unwrap();
        assert!(s.audio.equalizer_enabled);
        assert_eq!(s.audio.equalizer_bands.len(), 10);
    }

    #[test]
    fn equalizer_emits_ten_filters_and_can_be_cleared() {
        let mut s = Settings::default();
        s.audio.equalizer_enabled = true;
        let af = s.mpv_args().into_iter().find(|v| v.starts_with("--af=")).unwrap();
        assert_eq!(af.matches("equalizer=f=").count(), 10);
        assert!(af.contains("aresample=48000,"));
        s.audio.equalizer_enabled = false;
        assert!(s.mpv_args().contains(&"--af=".to_string()));
    }
}

#[cfg(test)]
mod cinema_tests {
    use super::*;
    #[test]
    fn passthrough_disables_pcm_processing_and_uses_requested_device() {
        let mut s=Settings::default();
        s.audio.audio_passthrough=true;
        s.audio.audio_passthrough_device="alsa/hdmi:test".into();
        s.audio.audio_channels="stereo".into();
        s.audio.audio_normalize=true;
        s.audio.audio_gain=3.;
        s.audio.equalizer_enabled=true;
        s.audio.audio_filters.push("lavfi=[volume=5dB]".into());
        s.audio.audio_filter_chain="lavfi=[volume=1dB]".into();
        let args=s.mpv_args();
        assert!(args.contains(&"--af=".to_owned()));
        assert!(args.contains(&"--audio-channels=auto".to_owned()));
        assert!(args.contains(&"--audio-device=alsa/hdmi:test".to_owned()));
        assert!(args.iter().any(|v|v.starts_with("--audio-spdif=")&&v.contains("truehd")&&v.contains("dts-hd")));
        s.audio.audio_passthrough=false;
        let args=s.mpv_args();
        assert!(args.contains(&"--audio-channels=stereo".to_owned()));
        assert!(args.iter().any(|v|v.starts_with("--af=")&&v.contains("dynaudnorm")));
    }
    #[test]
    fn language_priority_passed_to_native_demuxer() {
        let mut s=Settings::default();
        s.audio.audio_language="jpn,por,eng".into();
        s.subtitle.sub_language="por,eng".into();
        let args=s.mpv_args();
        assert!(args.contains(&"--alang=jpn,por,eng".to_owned()));
        assert!(args.contains(&"--slang=por,eng".to_owned()));
        assert!(args.contains(&"--subs-fallback-forced=yes".to_owned()));
    }
}
