//! Local resume history. No URLs, media content or credentials are stored.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::{self, Write}, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

const LIMIT: usize = 256;
const MAX_FILE: u64 = 512 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Entry { size: u64, modified: u64, position: f64, touched: u64 }
#[derive(Default, Debug, Serialize, Deserialize)]
pub struct History { entries: BTreeMap<String, Entry> }

fn stamp(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
fn fingerprint(path: &Path) -> Option<(String, u64, u64)> {
    let path = path.canonicalize().ok()?;
    let meta = path.metadata().ok()?;
    if !meta.is_file() { return None; }
    Some((path.to_str()?.to_owned(), meta.len(), stamp(meta.modified().ok()?)))
}
pub fn resume_eligible(position: f64, duration: f64) -> bool {
    position.is_finite() && duration.is_finite() && position >= 10.0 && duration - position >= 20.0
}
pub fn data_path(name: &str) -> Option<PathBuf> {
    dirs::config_dir().map(|p| p.join("linux-media-player").join(name))
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".lmp-{:016x}.tmp", rand::random::<u64>()));
    let result = (|| {
        let mut f = fs::OpenOptions::new().create_new(true).write(true).open(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&temp, path)
    })();
    if result.is_err() { let _ = fs::remove_file(&temp); }
    result
}
impl History {
    pub fn load() -> Self {
        let Some(p) = data_path("resume.json") else { return Self::default(); };
        if p.metadata().map(|m| m.len() > MAX_FILE).unwrap_or(true) { return Self::default(); }
        let mut value: Self = fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        value.trim();
        value
    }
    pub fn position(&self, path: &Path, duration: f64) -> Option<f64> {
        let (key, size, modified) = fingerprint(path)?;
        let e = self.entries.get(&key)?;
        (e.size == size && e.modified == modified && resume_eligible(e.position, duration)).then_some(e.position)
    }
    pub fn remember(&mut self, path: &Path, position: f64, duration: f64) {
        let Some((key, size, modified)) = fingerprint(path) else { return; };
        if resume_eligible(position, duration) {
            self.entries.insert(key, Entry { size, modified, position, touched: stamp(SystemTime::now()) });
            self.trim();
        } else if duration.is_finite() && duration > 0.0 && position.is_finite() {
            self.entries.remove(&key);
        }
    }
    pub fn forget(&mut self, path: &Path) {
        if let Some((key, _, _)) = fingerprint(path) { self.entries.remove(&key); }
    }
    fn trim(&mut self) {
        while self.entries.len() > LIMIT {
            if let Some(key) = self.entries.iter().min_by_key(|(_, e)| e.touched).map(|(k,_)|k.clone()) { self.entries.remove(&key); }
        }
    }
    pub fn clear(&mut self) { self.entries.clear(); }
    pub fn save(&self) -> io::Result<()> {
        let path = data_path("resume.json").ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "config directory"))?;
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        atomic_write(&path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resume_has_safe_edges() {
        assert!(resume_eligible(30.0, 100.0));
        for (p,d) in [(0.,100.), (89.,100.), (f64::NAN,100.),(20.,f64::INFINITY)] { assert!(!resume_eligible(p,d)); }
    }
    #[test]
    fn changed_file_is_not_resumed_and_eof_can_clear() {
        let p=std::env::temp_dir().join(format!("lmp-resume-{}",rand::random::<u64>()));
        fs::write(&p,b"one").unwrap();
        let mut h=History::default();
        h.remember(&p,25.,100.);
        assert_eq!(h.position(&p,100.),Some(25.));
        fs::write(&p,b"another length").unwrap();
        assert_eq!(h.position(&p,100.),None);
        h.remember(&p,25.,100.);
        h.forget(&p);
        assert_eq!(h.position(&p,100.),None);
        fs::remove_file(p).unwrap();
    }
}
