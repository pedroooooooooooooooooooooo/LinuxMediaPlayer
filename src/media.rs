//! Media file handling, metadata extraction, playlist support

use std::path::{Path, PathBuf};
use std::process::Command;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub path: PathBuf,
    pub kind: MediaKind,
    pub duration: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_channels: String,
    pub audio_sample_rate: u32,
    pub bitrate_kbps: u32,
    pub size_bytes: u64,
    pub container: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    pub cover_art: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub entries: Vec<PathBuf>,
    pub current_index: usize,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    Off,
    One,
    All,
}

impl Default for Playlist {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            current_index: 0,
            shuffle: false,
            repeat: RepeatMode::Off,
        }
    }
}

impl Playlist {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, path: PathBuf) {
        self.entries.push(path);
    }

    pub fn add_multiple(&mut self, paths: Vec<PathBuf>) {
        self.entries.extend(paths);
    }

    pub fn next(&mut self) -> Option<PathBuf> {
        if self.entries.is_empty() { return None; }
        self.current_index = (self.current_index + 1) % self.entries.len();
        Some(self.entries[self.current_index].clone())
    }

    pub fn prev(&mut self) -> Option<PathBuf> {
        if self.entries.is_empty() { return None; }
        if self.current_index == 0 {
            self.current_index = self.entries.len() - 1;
        } else {
            self.current_index -= 1;
        }
        Some(self.entries[self.current_index].clone())
    }

    pub fn current(&self) -> Option<PathBuf> {
        self.entries.get(self.current_index).cloned()
    }

    pub fn set_index(&mut self, index: usize) {
        if index < self.entries.len() {
            self.current_index = index;
        }
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.entries.len() {
            self.entries.remove(index);
            if index < self.current_index { self.current_index -= 1; }
            self.current_index = self.current_index.min(self.entries.len().saturating_sub(1));
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.current_index = 0;
    }

    pub fn shuffle(&mut self) {
        use rand::seq::SliceRandom;
        let mut rng = rand::thread_rng();
        let current = self.current();
        self.entries.shuffle(&mut rng);
        self.current_index = current.and_then(|p| self.entries.iter().position(|e| e == &p)).unwrap_or(0);
    }
}

pub fn classify_media(path: &Path) -> MediaKind {
    let ext = path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        // Video
        "mkv" | "mp4" | "m4v" | "avi" | "mov" | "wmv" | "webm" | "mpg" | "mpeg" |
        "m2ts" | "ts" | "flv" | "f4v" | "ogv" | "3gp" | "3g2" | "vob" | "mts" |
        "m1v" | "m2v" | "divx" | "asf" | "rm" | "rmvb" | "pva" => MediaKind::Video,

        // Audio
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "opus" | "m4a" | "aac" | "wma" |
        "ape" | "mka" | "alac" | "aiff" | "aif" | "mid" | "midi" | "wv" | "mpc" |
        "tak" | "tta" | "dsf" | "dff" => MediaKind::Audio,

        // Image
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "tif" | "tiff" | "ico" |
        "pnm" | "tga" => MediaKind::Image,

        _ => MediaKind::Unknown,
    }
}

pub fn is_playlist_file(path: &Path) -> bool {
    let ext = path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    matches!(ext.as_str(), "m3u" | "m3u8" | "pls")
}

pub fn is_subtitle_file(path: &Path) -> bool {
    let ext = path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    matches!(ext.as_str(), "srt" | "vtt" | "ass" | "ssa" | "sub" | "smi")
}

pub fn load_playlist(path: &Path) -> Result<Vec<PathBuf>, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read playlist: {}", e))?;
    let base = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut entries = Vec::new();

    let ext = path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    if !matches!(ext.as_str(), "m3u" | "m3u8" | "pls") { return Err(format!("Formato de playlist não suportado: {ext}")); }
    if ext == "m3u8" && content.lines().any(|line| line.starts_with("#EXT-X-")) { return Ok(vec![path.to_path_buf()]); }
    if ext == "pls" {
        for line in content.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("File") {
                if let Some((_, val)) = rest.split_once('=') {
                    let val = val.trim();
                    if !val.is_empty() {
                        entries.push(resolve_path(base, val));
                    }
                }
            }
        }
    } else {
        for line in content.lines() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            entries.push(resolve_path(base, line));
        }
    }

    Ok(entries)
}

fn resolve_path(base: &Path, entry: &str) -> PathBuf {
    let entry = entry.trim().trim_matches('"');
    if entry.contains("://") || Path::new(entry).is_absolute() {
        PathBuf::from(entry)
    } else {
        base.join(entry)
    }
}

pub fn find_sidecar_subtitles(video_path: &Path) -> Vec<PathBuf> {
    let mut subtitles = Vec::new();
    let parent = video_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let Some(stem) = video_path.file_stem().and_then(|s| s.to_str()) else { return subtitles; };
    let stem_lower = stem.to_lowercase();

    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_subtitle_file(&path) {
                if let Some(sub_stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let sub_stem_lower = sub_stem.to_lowercase();
                    if sub_stem_lower == stem_lower ||
                       sub_stem_lower.starts_with(&format!("{}.", stem_lower)) ||
                       sub_stem_lower.starts_with(&format!("{}_", stem_lower)) {
                        subtitles.push(path);
                    }
                }
            }
        }
    }

    subtitles.sort();
    subtitles
}

pub fn probe_media(path: &Path) -> Result<MediaItem, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Failed to read file: {}", e))?;

    let kind = classify_media(path);
    let mut item = MediaItem {
        path: path.to_path_buf(),
        kind,
        duration: None,
        width: 0,
        height: 0,
        fps: 0.0,
        video_codec: String::new(),
        audio_codec: String::new(),
        audio_channels: String::new(),
        audio_sample_rate: 0,
        bitrate_kbps: 0,
        size_bytes: meta.len(),
        container: path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_uppercase(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        year: String::new(),
        cover_art: None,
    };

    // Try ffprobe for detailed metadata
    if let Ok(probed) = probe_with_ffprobe(path) {
        item.duration = (probed.duration.is_finite() && probed.duration > 0.0).then_some(probed.duration);
        item.width = probed.width;
        item.height = probed.height;
        item.fps = probed.fps;
        item.video_codec = probed.video_codec;
        item.audio_codec = probed.audio_codec;
        item.audio_channels = probed.audio_channels;
        item.audio_sample_rate = probed.audio_sample_rate;
        item.bitrate_kbps = probed.bitrate_kbps;
        item.container = probed.container;
        item.title = probed.title;
        item.artist = probed.artist;
        item.album = probed.album;
        item.year = probed.year;
        item.cover_art = probed.cover_art;
    }

    // Fallback for unknown types
    if item.kind == MediaKind::Unknown {
        if item.width > 0 || !item.video_codec.is_empty() {
            item.kind = MediaKind::Video;
        } else if !item.audio_codec.is_empty() {
            item.kind = MediaKind::Audio;
        }
    }

    Ok(item)
}

#[derive(Debug)]
struct ProbedInfo {
    duration: f64,
    width: u32,
    height: u32,
    fps: f32,
    video_codec: String,
    audio_codec: String,
    audio_channels: String,
    audio_sample_rate: u32,
    bitrate_kbps: u32,
    container: String,
    title: String,
    artist: String,
    album: String,
    year: String,
    cover_art: Option<Vec<u8>>,
}

fn probe_with_ffprobe(path: &Path) -> Result<ProbedInfo, String> {
    let output = Command::new("ffprobe")
        .args([
            "-v", "quiet",
            "-print_format", "json",
            "-show_format",
            "-show_streams",
        ])
        .arg("-i")
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe not found: {}", e))?;

    if !output.status.success() {
        return Err("ffprobe failed".to_string());
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("Failed to parse ffprobe output: {}", e))?;

    let format = &json["format"];
    let streams = json["streams"].as_array().cloned().unwrap_or_default();

    let mut probed = ProbedInfo {
        duration: format["duration"].as_str()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0.0),
        width: 0,
        height: 0,
        fps: 0.0,
        video_codec: String::new(),
        audio_codec: String::new(),
        audio_channels: String::new(),
        audio_sample_rate: 0,
        bitrate_kbps: (format["bit_rate"].as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0) / 1000.0) as u32,
        container: format["format_long_name"].as_str()
            .unwrap_or("Unknown")
            .to_string(),
        title: format["tags"]["title"].as_str().unwrap_or("").to_string(),
        artist: format["tags"]["artist"].as_str().unwrap_or("").to_string(),
        album: format["tags"]["album"].as_str().unwrap_or("").to_string(),
        year: format["tags"]["date"].as_str().unwrap_or("").to_string(),
        cover_art: None,
    };

    for stream in &streams {
        let codec_type = stream["codec_type"].as_str().unwrap_or("");
        let codec_name = stream["codec_name"].as_str().unwrap_or("");

        if codec_type == "video" && probed.width == 0 {
            // Skip attached pictures in audio files
            let attached_pic = stream["disposition"]["attached_pic"].as_i64().unwrap_or(0) == 1;
            if attached_pic && streams.iter().any(|s| s["codec_type"].as_str() == Some("audio")) {
                continue;
            }

            probed.video_codec = format_codec(codec_name);
            probed.width = stream["width"].as_u64().unwrap_or(0) as u32;
            probed.height = stream["height"].as_u64().unwrap_or(0) as u32;

            let rate = stream["avg_frame_rate"].as_str().unwrap_or("0/0");
            probed.fps = parse_frame_rate(rate);
        } else if codec_type == "audio" && probed.audio_codec.is_empty() {
            probed.audio_codec = format_codec(codec_name);
            let ch = stream["channels"].as_u64().unwrap_or(0);
            probed.audio_channels = channel_layout(ch);
            probed.audio_sample_rate = stream["sample_rate"].as_u64().or_else(|| stream["sample_rate"].as_str()?.parse().ok()).unwrap_or(0) as u32;
        }
    }

    Ok(probed)
}

fn format_codec(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    match n.as_str() {
        "hevc" | "h265" => "HEVC".to_string(),
        "h264" => "H.264".to_string(),
        "vp9" => "VP9".to_string(),
        "vp8" => "VP8".to_string(),
        "av1" => "AV1".to_string(),
        "mpeg4" => "MPEG-4".to_string(),
        "mpeg2video" => "MPEG-2".to_string(),
        "vc1" => "VC-1".to_string(),
        "prores" => "ProRes".to_string(),
        "dnxhd" => "DNxHD".to_string(),
        "ac3" => "AC3".to_string(),
        "eac3" => "E-AC3".to_string(),
        "aac" => "AAC".to_string(),
        "mp3" => "MP3".to_string(),
        "flac" => "FLAC".to_string(),
        "opus" => "Opus".to_string(),
        "vorbis" => "Vorbis".to_string(),
        "dts" => "DTS".to_string(),
        "truehd" => "TrueHD".to_string(),
        "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" => "PCM".to_string(),
        "" => String::new(),
        _ => n.to_ascii_uppercase(),
    }
}

fn channel_layout(channels: u64) -> String {
    match channels {
        1 => "1.0".to_string(),
        2 => "2.0".to_string(),
        3 => "2.1".to_string(),
        4 => "4.0".to_string(),
        5 => "5.0".to_string(),
        6 => "5.1".to_string(),
        7 => "6.1".to_string(),
        8 => "7.1".to_string(),
        0 => String::new(),
        n => n.to_string(),
    }
}

fn parse_frame_rate(rate: &str) -> f32 {
    if let Some((num, den)) = rate.split_once('/') {
        let n = num.parse::<f32>().unwrap_or(0.0);
        let d = den.parse::<f32>().unwrap_or(0.0);
        if n.is_finite() && d.is_finite() && n >= 0.0 && d > 0.0 { n / d } else { 0.0 }
    } else {
        rate.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0)
    }
}

pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "--:--".to_string();
    }
    let total_secs = seconds as u64;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, mins, secs)
    } else {
        format!("{:02}:{:02}", mins, secs)
    }
}

pub fn format_bitrate(kbps: u32) -> String {
    if kbps >= 1000 {
        format!("{:.1} Mbps", kbps as f32 / 1000.0)
    } else {
        format!("{} kbps", kbps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_earlier_entry_preserves_current_file() {
        let mut playlist = Playlist::new();
        playlist.add_multiple(vec!["a".into(), "b".into(), "c".into()]);
        playlist.set_index(1);
        playlist.remove(0);
        assert_eq!(playlist.current(), Some(PathBuf::from("b")));
        playlist.clear();
        assert_eq!(playlist.current_index, 0);
    }

    #[test]
    fn test_classify_media() {
        assert_eq!(classify_media(Path::new("test.mkv")), MediaKind::Video);
        assert_eq!(classify_media(Path::new("test.mp3")), MediaKind::Audio);
        assert_eq!(classify_media(Path::new("test.png")), MediaKind::Image);
        assert_eq!(classify_media(Path::new("test.xyz")), MediaKind::Unknown);
    }

    #[test]
    fn test_format_duration() {
        assert_eq!(format_duration(0.0), "00:00");
        assert_eq!(format_duration(65.0), "01:05");
        assert_eq!(format_duration(3661.0), "1:01:01");
    }
}