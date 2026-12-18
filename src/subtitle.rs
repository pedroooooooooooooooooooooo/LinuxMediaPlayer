//! Subtitle parsing and rendering (SRT, VTT, ASS/SSA)

use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct SubtitleCue {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
    pub style: Option<SubtitleStyle>,
}

#[derive(Debug, Clone)]
pub struct SubtitleStyle {
    pub font: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub color: [u8; 4],      // RGBA
    pub outline_color: [u8; 4],
    pub outline_width: f32,
    pub shadow_offset: f32,
    pub shadow_color: [u8; 4],
    pub alignment: i32,      // 1-9 (numpad)
    pub margin_v: f32,
    pub margin_h: f32,
    pub wrap_width: f32,
}

#[derive(Debug, Clone)]
pub struct SubtitleTrack {
    pub cues: Vec<SubtitleCue>,
    pub language: String,
    pub title: String,
    pub external: bool,
    pub path: Option<PathBuf>,
    pub style: SubtitleStyle,
}

impl Default for SubtitleTrack {
    fn default() -> Self {
        Self {
            cues: Vec::new(),
            language: "und".to_string(),
            title: String::new(),
            external: false,
            path: None,
            style: SubtitleStyle::default(),
        }
    }
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            font: "Noto Sans".to_string(),
            font_size: 55.0,
            bold: false,
            italic: false,
            underline: false,
            color: [255, 255, 255, 255],
            outline_color: [0, 0, 0, 255],
            outline_width: 3.0,
            shadow_offset: 0.0,
            shadow_color: [0, 0, 0, 255],
            alignment: 2,  // Bottom center
            margin_v: 25.0,
            margin_h: 15.0,
            wrap_width: 0.85,  // 85% of video width
        }
    }
}

pub fn parse_subtitle_file(path: &Path) -> Result<SubtitleTrack, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Failed to read subtitle file: {}", e))?;
    let text = String::from_utf8_lossy(&bytes)
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let ext = path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    let cues = match ext.as_str() {
        "srt" => parse_srt(&text)?,
        "vtt" => parse_vtt(&text)?,
        "ass" | "ssa" => parse_ass(&text)?,
        _ => return Err(format!("Unsupported subtitle format: {}", ext)),
    };

    let mut track = SubtitleTrack {
        cues,
        language: "und".to_string(),
        title: path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Subtitle")
            .to_string(),
        external: true,
        path: Some(path.to_path_buf()),
        style: SubtitleStyle::default(),
    };

    // Try to detect language from filename
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
        let stem_lower = stem.to_lowercase();
        for lang in &["eng", "por", "spa", "fra", "deu", "ita", "jpn", "kor", "chi", "rus"] {
            if stem_lower.contains(&format!(".{}", lang)) || stem_lower.ends_with(&format!("-{}", lang)) {
                track.language = lang.to_string();
                break;
            }
        }
    }

    Ok(track)
}

fn parse_srt(text: &str) -> Result<Vec<SubtitleCue>, String> {
    let mut cues = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i].trim();
        if line.is_empty() {
            i += 1;
            continue;
        }

        // Try to parse index (optional)
        if line.parse::<usize>().is_ok() {
            i += 1;
        }

        if i >= lines.len() { break; }

        // Parse timing line
        let timing_line = lines[i].trim();
        if let Some((start, end)) = parse_srt_timing(timing_line) {
            i += 1;
            let mut text_lines = Vec::new();

            while i < lines.len() && !lines[i].trim().is_empty() {
                text_lines.push(lines[i].trim());
                i += 1;
            }

            if !text_lines.is_empty() {
                cues.push(SubtitleCue {
                    start,
                    end,
                    text: text_lines.join("\n"),
                    style: None,
                });
            }
        } else {
            i += 1;
        }
    }

    Ok(cues)
}

fn parse_srt_timing(line: &str) -> Option<(Duration, Duration)> {
    let parts: Vec<&str> = line.split("-->").collect();
    if parts.len() != 2 { return None; }

    let start = parse_srt_timestamp(parts[0].trim())?;
    let end = parse_srt_timestamp(parts[1].trim().split_whitespace().next()?)?;
    (end > start).then_some((start, end))
}

fn parse_srt_timestamp(s: &str) -> Option<Duration> {
    let s = s.replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        3 => {
            let h = parts[0].parse::<u64>().ok()?;
            let m = parts[1].parse::<u64>().ok()?;
            let sec = parts[2].parse::<f64>().ok()?;
            checked_timestamp(h, m, sec)
        }
        _ => None,
    }
}

fn parse_vtt(text: &str) -> Result<Vec<SubtitleCue>, String> {
    let mut cues = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;

    // Skip WEBVTT header
    while i < lines.len() && !lines[i].trim().is_empty() {
        i += 1;
    }
    i += 1;

    while i < lines.len() {
        let line = lines[i].trim();
        if line.is_empty() {
            i += 1;
            continue;
        }

        // Check for cue identifier (optional)
        let timing_line = if line.contains("-->") {
            line
        } else {
            i += 1;
            if i >= lines.len() { break; }
            lines[i].trim()
        };

        if let Some((start, end)) = parse_vtt_timing(timing_line) {
            i += 1;
            let mut text_lines = Vec::new();

            while i < lines.len() && !lines[i].trim().is_empty() {
                text_lines.push(strip_vtt_tags(lines[i].trim()));
                i += 1;
            }

            if !text_lines.is_empty() {
                cues.push(SubtitleCue {
                    start,
                    end,
                    text: text_lines.join("\n"),
                    style: None,
                });
            }
        } else {
            i += 1;
        }
    }

    Ok(cues)
}

fn parse_vtt_timing(line: &str) -> Option<(Duration, Duration)> {
    let parts: Vec<&str> = line.split("-->").collect();
    if parts.len() != 2 { return None; }

    let start = parse_vtt_timestamp(parts[0].trim())?;
    let end = parse_vtt_timestamp(parts[1].trim().split_whitespace().next()?)?;
    (end > start).then_some((start, end))
}

fn parse_vtt_timestamp(s: &str) -> Option<Duration> {
    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        3 => {
            let h = parts[0].parse::<u64>().ok()?;
            let m = parts[1].parse::<u64>().ok()?;
            let sec = parts[2].parse::<f64>().ok()?;
            checked_timestamp(h, m, sec)
        }
        2 => {
            let m = parts[0].parse::<u64>().ok()?;
            let sec = parts[1].parse::<f64>().ok()?;
            checked_timestamp(0, m, sec)
        }
        _ => None,
    }
}

fn strip_vtt_tags(text: &str) -> String {
    let mut result = String::new();
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => result.push(ch),
            _ => {}
        }
    }
    result
}

fn parse_ass(text: &str) -> Result<Vec<SubtitleCue>, String> {
    let mut cues = Vec::new();
    let mut format_fields: Vec<String> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() { continue; }

        if line.starts_with("[Script Info]") || line.starts_with("[V4+ Styles]") {
            continue;
        }

        if let Some(fields) = line.strip_prefix("Format:") {
            format_fields = fields.split(',').map(|s| s.trim().to_string()).collect();
            continue;
        }

        if line.starts_with("Dialogue:") {
            let data = &line["Dialogue:".len()..];
            let parts: Vec<&str> = data.splitn(format_fields.len(), ',').collect();
            if parts.len() < 10 { continue; }

            let (Some(start), Some(end)) = (
                parse_ass_timestamp(parts[1].trim()),
                parse_ass_timestamp(parts[2].trim()),
            ) else {
                continue;
            };
            if end <= start { continue; }
            let text = parts[9..].join(","); // Text field may contain commas

            // Strip ASS override tags
            let clean_text = strip_ass_tags(&text);

            if !clean_text.is_empty() {
                cues.push(SubtitleCue {
                    start,
                    end,
                    text: clean_text,
                    style: None, // Could parse inline {\tag} here
                });
            }
        }
    }

    Ok(cues)
}

fn parse_ass_timestamp(s: &str) -> Option<Duration> {
    parse_srt_timestamp(s)
}

fn checked_timestamp(hours: u64, mins: u64, seconds: f64) -> Option<Duration> {
    if mins >= 60 || !seconds.is_finite() || !(0.0..60.0).contains(&seconds) {
        return None;
    }
    let base = hours.checked_mul(3600)?.checked_add(mins * 60)?;
    Duration::from_secs(base).checked_add(Duration::try_from_secs_f64(seconds).ok()?)
}

fn strip_ass_tags(text: &str) -> String {
    let mut result = String::new();
    let mut in_override = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '{' {
            in_override = true;
            // Check if it's a style override {\...} or just a literal {
            if chars.peek() == Some(&'\\') {
                // Skip until }
                for c in chars.by_ref() {
                    if c == '}' { break; }
                }
                in_override = false;
                continue;
            }
        }
        if ch == '}' {
            in_override = false;
            continue;
        }
        if !in_override {
            result.push(ch);
        }
    }

    // Also strip simple <b>, <i>, <u> tags
    let mut final_result = String::new();
    let mut in_tag = false;
    for ch in result.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => final_result.push(ch),
            _ => {}
        }
    }

    final_result.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ")
}

pub fn find_active_cue<'a>(track: &'a SubtitleTrack, position: Duration) -> Option<&'a SubtitleCue> {
    track.cues.iter().find(|cue| cue.start <= position && position < cue.end)
}

pub fn merge_subtitle_tracks(primary: &SubtitleTrack, secondary: &SubtitleTrack, position: Duration) -> Option<String> {
    let primary_text = find_active_cue(primary, position).map(|c| c.text.as_str());
    let secondary_text = find_active_cue(secondary, position).map(|c| c.text.as_str());

    match (primary_text, secondary_text) {
        (Some(p), Some(s)) => Some(format!("{}\n{}", p, s)),
        (Some(p), None) => Some(p.to_string()),
        (None, Some(s)) => Some(s.to_string()),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn malformed_timestamps_are_rejected() {
        for invalid in ["00:00:NaN", "00:00:-1", "00:00:inf", "18446744073709551615:00:00", "00:60:00"] {
            assert_eq!(parse_srt_timestamp(invalid), None);
        }
        assert!(parse_srt_timing("00:00:05 --> 00:00:01").is_none());
    }

    #[test]
    fn test_parse_srt() {
        let srt = r#"1
00:00:01,000 --> 00:00:04,000
Hello world

2
00:00:05,000 --> 00:00:08,000
Second line
"#;
        let cues = parse_srt(srt).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start, Duration::from_secs(1));
        assert_eq!(cues[0].end, Duration::from_secs(4));
        assert_eq!(cues[0].text, "Hello world");
    }

    #[test]
    fn test_parse_vtt() {
        let vtt = r#"WEBVTT

00:00:01.000 --> 00:00:04.000
Hello world

00:00:05.000 --> 00:00:08.000
Second line
"#;
        let cues = parse_vtt(vtt).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start, Duration::from_secs(1));
        assert_eq!(cues[0].end, Duration::from_secs(4));
    }
}