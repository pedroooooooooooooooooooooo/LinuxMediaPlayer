//! Optional cinema functions. Film mode overrides all expensive GPU effects.
use crate::config::Settings;
use std::path::Path;

pub fn language_list_valid(value: &str) -> bool {
    value.len() <= 120 && (value.is_empty() || value.split(',').all(|s| {
        (2..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase())
    }))
}
pub fn allow_shader(film: bool, enabled: bool, w: i32, h: i32, target_w: f32, target_h: f32) -> bool {
    !film && enabled && w > 0 && h > 0 && w < 1920 && h < 1080
        && target_w.is_finite() && target_h.is_finite()
        && target_w > w as f32 && target_h > h as f32
}
pub fn local_shader(path: &str) -> Option<String> {
    let p=Path::new(path).canonicalize().ok()?;
    let m=p.metadata().ok()?;
    if !m.is_file() || m.len() > 1024*1024 || p.extension()?.to_str()? != "glsl" { return None; }
    p.to_str().filter(|s| !s.contains([':', '\n', '\r'])).map(str::to_owned)
}
pub fn shader_for(settings: &Settings, w: i32, h: i32, target_w: f32, target_h: f32) -> Option<String> {
    if allow_shader(settings.video.film_mode,settings.video.fsr_enabled,w,h,target_w,target_h) {
        local_shader(&settings.video.fsr_path)
    } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_are_opt_in_and_never_run_in_film_or_fhd_or_4k() {
        assert!(allow_shader(false,true,1280,720,1920.,1080.));
        for (film,on,w,h,tw,th) in [
            (true,true,1280,720,1920.,1080.), (false,false,1280,720,1920.,1080.),
            (false,true,1920,800,3840.,2160.), (false,true,3840,2160,7680.,4320.),
            (false,true,7680,4320,8000.,5000.), (false,true,0,0,1920.,1080.),
            (false,true,1280,720,1200.,700.),
        ] { assert!(!allow_shader(film,on,w,h,tw,th)); }
    }
    #[test]
    fn language_priority_is_validated() {
        assert!(language_list_valid("por,eng,jpn"));
        assert!(language_list_valid(""));
        assert!(!language_list_valid("por, eng"));
        assert!(!language_list_valid("por\nprofile=gpu-hq"));
    }
}
