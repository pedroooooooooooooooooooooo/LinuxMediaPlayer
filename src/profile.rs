//! Versioned portable presets. Never imports command lines, scripts or shader paths.
use crate::config::{EndAction, Settings};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CinemaProfile {
    version: u32,
    film: bool,
    dynamic_hdr: bool,
    hwdec: String,
    audio_language: String,
    subtitle_language: String,
    forced_subtitles: bool,
    passthrough: bool,
    channels: String,
    normalize: bool,
    pitch_correction: bool,
    remember_position: bool,
    end_action: EndAction,
    theme: String,
}
impl CinemaProfile {
    pub fn from_settings(s: &Settings) -> Self {
        Self { version:1, film:s.video.film_mode, dynamic_hdr:s.video.dynamic_hdr, hwdec:s.video.hwdec.clone(),
            audio_language:s.audio.audio_language.clone(), subtitle_language:s.subtitle.sub_language.clone(),
            forced_subtitles:s.subtitle.forced_fallback,passthrough:s.audio.audio_passthrough,
            channels:s.audio.audio_channels.clone(), normalize:s.audio.audio_normalize,pitch_correction:s.audio.pitch_correction,
            remember_position:s.playback.remember_position,end_action:s.playback.end_action,theme:s.ui.theme.clone() }
    }
    pub fn read(path:&Path) -> Result<Self,String> {
        if fs::metadata(path).map_err(|e|e.to_string())?.len()>64*1024 { return Err("Perfil muito grande".to_owned()); }
        let p: Self=serde_json::from_slice(&fs::read(path).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        p.validate()?;
        Ok(p)
    }
    pub fn write(&self,path:&Path)->Result<(),String> {
        self.validate()?;
        crate::session::atomic_write(path,&serde_json::to_vec_pretty(self).map_err(|e|e.to_string())?).map_err(|e|e.to_string())
    }
    fn validate(&self)->Result<(),String>{
        if self.version!=1 || !crate::cinema::language_list_valid(&self.audio_language)
            || !crate::cinema::language_list_valid(&self.subtitle_language)
            || !matches!(self.hwdec.as_str(),"auto"|"auto-safe"|"auto-copy"|"vaapi"|"vaapi-copy"|"vdpau"|"vdpau-copy"|"nvdec"|"nvdec-copy"|"vulkan"|"vulkan-copy"|"no")
            || !matches!(self.channels.as_str(),"auto"|"auto-safe"|"stereo"|"5.1"|"7.1")
            || !matches!(self.theme.as_str(),"dark"|"light"|"system") {
            return Err("Perfil incompatível ou inválido".to_owned());
        }
        Ok(())
    }
    pub fn apply(&self,s:&mut Settings)->Result<(),String>{
        self.validate()?;
        s.video.film_mode=self.film; s.video.dynamic_hdr=self.dynamic_hdr;
        s.video.hwdec=self.hwdec.clone(); s.video.fsr_enabled=false;
        s.audio.audio_language=self.audio_language.clone(); s.subtitle.sub_language=self.subtitle_language.clone();
        s.subtitle.forced_fallback=self.forced_subtitles; s.audio.audio_passthrough=self.passthrough;
        s.audio.audio_channels=self.channels.clone(); s.audio.audio_normalize=self.normalize;
        s.audio.pitch_correction=self.pitch_correction; s.playback.remember_position=self.remember_position;
        s.playback.end_action=self.end_action; s.ui.theme=self.theme.clone(); Ok(())
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn profiles_do_not_enable_external_shaders_or_scripts(){
        let mut s=Settings::default(); s.video.fsr_enabled=true;
        let p=CinemaProfile::from_settings(&s); let json=serde_json::to_string(&p).unwrap();
        assert!(!json.contains("fsr_path") && !json.contains("scripts"));
        p.apply(&mut s).unwrap(); assert!(!s.video.fsr_enabled);
        assert!(serde_json::from_str::<CinemaProfile>(&json.replace("\"version\":1","\"version\":1,\"script\":\"bad\"")).is_err());
    }
}
