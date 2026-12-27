use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Deserialize)]
pub struct ProbeSensor {
    pub id: String,
    pub name: String,
    pub hw: String,
    pub val: f64,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

#[derive(Clone, Deserialize)]
pub struct ProbeReading {
    pub sensors: Vec<ProbeSensor>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSession {
    pub id: String,
    pub name: String,
    pub volume: u8,
    pub muted: bool,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioOutput {
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioState {
    pub volume: u8,
    pub muted: bool,
    pub mic_muted: bool,
    pub has_mic: bool,
    pub sessions: Vec<AudioSession>,
    pub outputs: Vec<AudioOutput>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSource {
    pub id: String,
    pub name: String,
    pub title: String,
    pub playing: bool,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    pub has_session: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub app: String,
    pub thumb_ver: u64,
    pub source_id: String,
    pub sources: Vec<MediaSource>,
}

#[derive(Clone)]
pub struct MediaThumb {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RamStats {
    pub used_gb: f64,
    pub total_gb: f64,
    pub used_pct: f64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskVolume {
    pub letter: String,
    pub total_gb: f64,
    pub used_gb: f64,
    pub free_gb: f64,
    pub used_pct: f64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcEntry {
    pub name: String,
    pub cpu_pct: f64,
    pub ram_mb: f64,
    pub count: u32,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RtssInfo {
    pub active: bool,
    pub app: String,
    pub fps: f64,
    pub frametime_ms: f64,
    pub min1_pct_fps: Option<f64>,
    pub api: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpikeEvent {
    pub ts: i64,
    pub peak_temp: f64,
    pub power_w: Option<f64>,
    pub cpu_load: Option<f64>,
    pub top_process: String,
    pub top_process_cpu: f64,
    pub duration_sec: u32,
}

pub fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn strip_exe_suffix(s: &str) -> &str {
    if s.len() > 4 && s.as_bytes()[s.len() - 4..].eq_ignore_ascii_case(b".exe") {
        &s[..s.len() - 4]
    } else {
        s
    }
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub struct SpikeTracker {
    path: PathBuf,
    history: VecDeque<SpikeEvent>,
    active: Option<(SpikeEvent, Instant)>,
}

impl SpikeTracker {
    pub fn load(path: PathBuf) -> Self {
        let mut history = VecDeque::new();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(items) = serde_json::from_str::<Vec<SpikeEvent>>(&raw) {
                for it in items.into_iter().take(30) {
                    history.push_back(it);
                }
            }
        }
        Self {
            path,
            history,
            active: None,
        }
    }

    pub fn update(
        &mut self,
        ts: i64,
        cpu_temp: Option<f64>,
        power_w: Option<f64>,
        cpu_load: Option<f64>,
        top_procs: &[ProcEntry],
    ) {
        let Some(temp) = cpu_temp else { return };
        let top = top_procs.first();
        let proc_name = top
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "System".to_string());
        let proc_cpu = top.map(|p| p.cpu_pct).unwrap_or(0.0);

        if temp >= 70.0 {
            match &mut self.active {
                Some((ep, started)) => {
                    ep.duration_sec = started.elapsed().as_secs().max(1) as u32;
                    if temp > ep.peak_temp {
                        ep.ts = ts;
                        ep.peak_temp = round1(temp);
                        ep.power_w = power_w;
                        ep.cpu_load = cpu_load;
                        if proc_cpu > 0.5 {
                            ep.top_process = proc_name;
                            ep.top_process_cpu = proc_cpu;
                        }
                    }
                }
                None => {
                    self.active = Some((
                        SpikeEvent {
                            ts,
                            peak_temp: round1(temp),
                            power_w,
                            cpu_load,
                            top_process: proc_name,
                            top_process_cpu: proc_cpu,
                            duration_sec: 1,
                        },
                        Instant::now(),
                    ));
                }
            }
        } else if temp < 65.0 {
            if let Some((mut ep, started)) = self.active.take() {
                ep.duration_sec = started.elapsed().as_secs().max(1) as u32;
                self.history.push_front(ep);
                while self.history.len() > 30 {
                    self.history.pop_back();
                }
                let _ = self.persist();
            }
        }
    }

    pub fn recent(&self, limit: usize) -> Vec<SpikeEvent> {
        let mut out = Vec::with_capacity(limit);
        if let Some((ep, _)) = &self.active {
            out.push(ep.clone());
        }
        for h in self.history.iter() {
            if out.len() >= limit {
                break;
            }
            out.push(h.clone());
        }
        out
    }

    fn persist(&self) -> std::io::Result<()> {
        let vec: Vec<&SpikeEvent> = self.history.iter().collect();
        let json = serde_json::to_string_pretty(&vec).unwrap_or_else(|_| "[]".to_string());
        fs::write(&self.path, json)
    }
}

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use self::windows::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use self::macos::*;
