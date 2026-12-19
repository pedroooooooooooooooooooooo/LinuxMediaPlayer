//! Local, explainable adaptive playback controller. No telemetry or polling subprocesses.
use crate::core::MediaInfo;

#[derive(Clone,Debug)]
pub struct Hardware { pub threads: usize, pub ram: u64, pub gpu: String }
impl Hardware {
    pub fn scan() -> Self {
        let threads = std::thread::available_parallelism().map_or(0,usize::from);
        let ram = std::fs::read_to_string("/proc/meminfo").unwrap_or_default().lines()
            .find_map(|s|s.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)/1024;
        let mut cards=Vec::new();
        for file in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
            if !file.file_name().to_string_lossy().starts_with("renderD") { continue; }
            let vendor=std::fs::read_to_string(file.path().join("device/vendor")).unwrap_or_default();
            let name=match vendor.trim() {"0x1002"=>"AMD","0x8086"=>"Intel","0x10de"=>"NVIDIA",_=>"Outro adaptador"};
            if !cards.contains(&name) {cards.push(name);}
        }
        Self {threads,ram,gpu:if cards.is_empty() {"Não identificada".into()} else {cards.join(", ")}}
    }
    pub fn limited(&self)->bool { (1..=4).contains(&self.threads) || (1..=4096).contains(&self.ram) }
}

#[derive(Default)]
pub struct Monitor {
    baseline: Option<(f64,i64,i64)>,
    strikes:u8,
    pub reduced:bool,
    pub samples:u32,
    pub losses:i64,
}
impl Monitor {
    pub fn interrupt(&mut self){ self.baseline=None; self.strikes=0; }
    pub fn observe(&mut self, m:&MediaInfo, playing:bool, limited:bool) {
        if self.reduced {return;}
        if !playing || m.waiting_for_cache || m.width<=0 || m.height<=0 || !m.position.is_finite() {
            self.baseline=None; self.strikes=0; return;
        }
        let now=(m.position,m.dropped_frames,m.decoder_drops);
        let Some((pos,render,decode))=self.baseline else {self.baseline=Some(now);return};
        let elapsed=m.position-pos;
        if !(0.0..=6.0).contains(&elapsed) || now.1<render || now.2<decode {
            self.baseline=Some(now);self.strikes=0;return;
        }
        if elapsed<4.0 {return;}
        self.baseline=Some(now);
        self.samples=self.samples.saturating_add(1);
        self.losses=(now.1-render).max(now.2-decode);
        let fps=if (1.0..=240.0).contains(&m.fps){m.fps}else{24.0};
        let threshold=(fps*elapsed*if limited {0.02}else{0.03}).ceil().max(3.0);
        self.strikes=if self.losses as f64>=threshold {self.strikes+1}else{0};
        self.reduced=self.strikes>=2;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn movie()->MediaInfo {MediaInfo{width:3840,height:2160,fps:24.,..Default::default()}}
    #[test] fn repeated_loss_required(){
        let mut a=Monitor::default();let mut m=movie();
        for i in 0..=2 {m.position=i as f64*4.;m.dropped_frames=i*4;a.observe(&m,true,false);assert_eq!(a.reduced,i==2);}
    }
    #[test] fn cache_pause_seek_and_reset_are_ignored(){
        let mut a=Monitor::default();let mut m=movie();
        for (p,d,c,play) in [(0.,0,false,true),(4.,9,false,true),(8.,30,true,true),(12.,40,false,true),(16.,60,false,false),(20.,90,false,true),(50.,120,false,true),(54.,0,false,true),(58.,0,false,true)]{
            m.position=p;m.decoder_drops=d;m.waiting_for_cache=c;a.observe(&m,play,false);assert!(!a.reduced);
        }
    }
    #[test] fn missing_hardware_is_not_low_end(){
        assert!(!Hardware{threads:0,ram:0,gpu:String::new()}.limited());
    }
}
