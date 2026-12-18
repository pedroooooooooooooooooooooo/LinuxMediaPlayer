//! Optional local previews. One low-priority, time-limited FFmpeg worker at a time.
//! AppImage uses an installed ffmpeg CLI; the main playback does not depend on it.
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::mpsc::{self, Receiver}, time::{Duration, Instant}};
pub const WIDTH:usize=160;
pub const HEIGHT:usize=90;

pub fn generate(path:&Path, seconds:u64)->Result<Vec<u8>,String>{
    let path=path.canonicalize().map_err(|e|e.to_string())?;
    if !path.metadata().map(|m|m.is_file()).unwrap_or(false){return Err("Prévia disponível apenas para arquivo local".into());}
    let dir=std::env::temp_dir().join(format!("lmp-preview-{:016x}",rand::random::<u64>()));
    fs::create_dir(&dir).map_err(|e|e.to_string())?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    let _cleanup=Cleanup(dir.clone());
    let out=dir.join("preview.rgba");
    let mut cmd=Command::new("ffmpeg");
    if std::env::var_os("APPIMAGE").is_some(){cmd.env_remove("LD_LIBRARY_PATH");}
    cmd.args(["-nostdin","-hide_banner","-loglevel","error","-threads","1","-ss",&seconds.to_string(),"-i"])
        .arg(&path).args(["-map","0:v:0","-an","-sn","-dn","-frames:v","1","-filter_threads","1",
        "-vf","scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2",
        "-pix_fmt","rgba","-f","rawvideo","-y"]).arg(&out)
        .stdout(Stdio::null()).stderr(Stdio::null());
    let mut child=cmd.spawn().map_err(|_|"FFmpeg CLI não encontrado. Instale ffmpeg para prévias.".to_owned())?;
    let start=Instant::now();
    loop {
        match child.try_wait(){
            Ok(Some(status)) if status.success()=>break,
            Ok(Some(_))=>return Err("Não foi possível gerar a prévia".into()),
            Ok(None) if start.elapsed()<Duration::from_secs(4)=>std::thread::sleep(Duration::from_millis(40)),
            _=>{let _=child.kill();let _=child.wait();return Err("Prévia excedeu o tempo limite".into());}
        }
    }
    if out.metadata().map(|m|m.len()).unwrap_or(0)!=(WIDTH*HEIGHT*4) as u64 { return Err("Prévia indisponível".into()); }
    fs::read(out).map_err(|e|e.to_string())
}
pub type Key=(PathBuf,u64);
pub type ResultFrame=(Key,Result<Vec<u8>,String>);
pub fn start(key:Key, ctx:egui::Context)->Receiver<ResultFrame>{
    let (tx,rx)=mpsc::channel();
    std::thread::spawn(move||{
        let bytes=generate(&key.0,key.1);
        let _=tx.send((key,bytes)); ctx.request_repaint();
    });rx
}
