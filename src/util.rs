//! Utility functions

use std::path::Path;
use std::time::Duration;

pub fn format_time(seconds: f64) -> String {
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

pub fn format_time_ms(millis: u64) -> String {
    let total_secs = millis / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    let ms = millis % 1000;
    if hours > 0 {
        format!("{}:{:02}:{:02}.{:03}", hours, mins, secs, ms)
    } else {
        format!("{:02}:{:02}.{:03}", mins, secs, ms)
    }
}

pub fn format_duration(duration: Duration) -> String {
    format_time(duration.as_secs_f64())
}

pub fn format_file_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit_idx = 0;
    while size >= 1024.0 && unit_idx < UNITS.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }
    if unit_idx == 0 {
        format!("{} {}", size as u64, UNITS[unit_idx])
    } else {
        format!("{:.1} {}", size, UNITS[unit_idx])
    }
}

pub fn format_bitrate(kbps: u32) -> String {
    if kbps >= 1000 {
        format!("{:.1} Mbps", kbps as f32 / 1000.0)
    } else {
        format!("{} kbps", kbps)
    }
}

pub fn format_speed(speed: f64) -> String {
    if (speed - 1.0).abs() < 0.01 {
        "1.00×".to_string()
    } else {
        format!("{:.2}×", speed)
    }
}

pub fn format_percentage(value: f64) -> String {
    format!("{:.0}%", value * 100.0)
}

pub fn parse_time_string(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() { return None; }

    let parts: Vec<_> = s.split(':').collect();
    if parts.len() > 3 { return None; }
    let mut total = 0.0;
    for (i, part) in parts.iter().enumerate() {
        let val: f64 = part.parse().ok()?;
        if !val.is_finite() || val < 0.0 || (i > 0 && val >= 60.0)
            || (i + 1 < parts.len() && val.fract() != 0.0) {
            return None;
        }
        total = total * 60.0 + val;
    }
    total.is_finite().then_some(total)
}

pub fn human_readable_speed(bytes_per_sec: u64) -> String {
    format_file_size(bytes_per_sec) + "/s"
}

pub fn clamp<T: PartialOrd>(value: T, min: T, max: T) -> T {
    if value < min { min } else if value > max { max } else { value }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge0 == edge1 { return if x < edge0 { 0.0 } else { 1.0 }; }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn get_media_files_in_dir(dir: &Path, recursive: bool) -> Vec<std::path::PathBuf> {
    use crate::media::{classify_media, MediaKind};

    let mut files = Vec::new();

    // Iterative traversal: never follow directory symlinks or recurse on the stack.
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else { continue; };
                let path = entry.path();
                if kind.is_dir() && recursive {
                    pending.push(path);
                } else if kind.is_file() && matches!(classify_media(&path), MediaKind::Video | MediaKind::Audio | MediaKind::Image) {
                    files.push(path);
                }
            }
        }
    }
    files.sort();
    files
}

pub fn find_executable(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths).find_map(|dir| {
            let full = dir.join(name);
            if full.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(metadata) = std::fs::metadata(&full) {
                        if metadata.permissions().mode() & 0o111 != 0 {
                            return Some(full);
                        }
                    }
                }
                #[cfg(windows)]
                {
                    return Some(full);
                }
            }
            None
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_time() {
        assert_eq!(format_time(0.0), "00:00");
        assert_eq!(format_time(65.0), "01:05");
        assert_eq!(format_time(3661.0), "1:01:01");
        assert_eq!(format_time(-1.0), "--:--");
    }

    #[test]
    fn test_parse_time_string() {
        assert_eq!(parse_time_string("00:00"), Some(0.0));
        assert_eq!(parse_time_string("01:05"), Some(65.0));
        assert_eq!(parse_time_string("1:01:01"), Some(3661.0));
        assert_eq!(parse_time_string("90"), Some(90.0));
        for invalid in ["NaN", "inf", "-1", "1:60", "1.5:00"] { assert_eq!(parse_time_string(invalid), None); }
    }

    #[test]
    fn test_format_file_size() {
        assert_eq!(format_file_size(500), "500 B");
        assert_eq!(format_file_size(1500), "1.5 KB");
        assert_eq!(format_file_size(1_500_000), "1.4 MB");
        assert_eq!(format_file_size(1_500_000_000), "1.4 GB");
    }
}