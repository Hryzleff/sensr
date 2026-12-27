#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod ai_sessions;
mod platform;

#[cfg(target_os = "windows")]
mod audio;
#[cfg(target_os = "windows")]
mod media;
#[cfg(target_os = "windows")]
mod probe;
#[cfg(target_os = "windows")]
mod rtss;
#[cfg(target_os = "windows")]
mod sysinfo;
#[cfg(target_os = "windows")]
mod tray;

include!(concat!(env!("OUT_DIR"), "/embedded_dist.rs"));

use actions::{execute_system_action, ObsHub, ObsState};
use ai_sessions::{AiSession, AiSessionScanner};
use platform::{
    detect_lan_ip, get_foreground_app, get_ram_stats, local_ymd_hms_to_unix_ms, now_unix_ms,
    process_memory_mb, round1, today_ymd_string, trim_working_set, AudioHub, AudioState,
    DiskVolume, MediaHub, MediaState, ProbeManager, ProcEntry, ProcessMonitor, RamStats, RtssInfo,
    RtssReader, SpikeEvent, SpikeTracker, VolumeCache,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

const HOST: &str = "0.0.0.0";
const DEFAULT_PORT: u16 = 3845;
const MAX_LIVE_POINTS: usize = 300;
const MAX_CONCURRENT_CONNS: usize = 64;

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

// --- Data Structures ---
#[derive(Clone, Debug)]
struct FlatSensor {
    id: String,
    id_lower: String,
    name: String,
    hardware: String,
    value: Option<f64>,
    min: Option<f64>,
    max: Option<f64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct HardwareInfo {
    cpu: String,
    gpu: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CoreClock {
    id: String,
    name: String,
    mhz: i64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CpuInfo {
    tctl: Option<f64>,
    ccd: Option<f64>,
    load: Option<f64>,
    power: Option<f64>,
    fan_rpm: Option<i64>,
    tj_max: i32,
    avg_clock_mhz: Option<i64>,
    clocks: Vec<CoreClock>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GpuInfo {
    core: Option<f64>,
    hotspot: Option<f64>,
    load: Option<f64>,
    power: Option<f64>,
    fan_rpm: Option<i64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NetworkInfo {
    adapter: String,
    down_mbps: f64,
    up_mbps: f64,
    down_total_gb: Option<f64>,
    up_total_gb: Option<f64>,
}

#[derive(Clone, Serialize)]
struct TempItem {
    id: String,
    name: String,
    temp: f64,
}

#[derive(Clone, Serialize)]
struct FanItem {
    id: String,
    name: String,
    hardware: String,
    rpm: i64,
}

#[derive(Clone, Serialize)]
struct SensorRow {
    id: String,
    hardware: String,
    name: String,
    value: f64,
    min: Option<f64>,
    max: Option<f64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ThermalAlert {
    id: String,
    severity: &'static str,
    title: String,
    detail: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    ts: i64,
    hardware: HardwareInfo,
    cpu: CpuInfo,
    gpu: GpuInfo,
    ram: RamStats,
    network: NetworkInfo,
    volumes: Vec<DiskVolume>,
    memory: Vec<TempItem>,
    drives: Vec<TempItem>,
    fans: Vec<FanItem>,
    mobo: Vec<TempItem>,
    sensors: Vec<SensorRow>,
    top_processes: Vec<ProcEntry>,
    spikes: Vec<SpikeEvent>,
    media: MediaState,
    audio: AudioState,
    alerts: Vec<ThermalAlert>,
    foreground_app: Option<String>,
    rtss: RtssInfo,
    obs: ObsState,
    ai_sessions: Vec<AiSession>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChartPoint {
    ts: i64,
    cpu_tctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_tctl_peak: Option<f64>,
    cpu_ccd: Option<f64>,
    cpu_power: Option<f64>,
    cpu_load: Option<f64>,
    gpu_core: Option<f64>,
    gpu_hotspot: Option<f64>,
}

#[derive(Clone, Serialize)]
struct MetricStats {
    min: Option<f64>,
    avg: Option<f64>,
    max: Option<f64>,
    p95: Option<f64>,
    count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryStats {
    cpu_tctl: MetricStats,
    cpu_ccd: MetricStats,
    cpu_power: MetricStats,
    gpu_core: MetricStats,
    gpu_hotspot: MetricStats,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryResponse {
    range: String,
    files: usize,
    total_samples: usize,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
    stats: HistoryStats,
    points: Vec<ChartPoint>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthResponse {
    ok: bool,
    uptime_sec: u64,
    rss_mb: f64,
    heap_mb: f64,
    sse_clients: usize,
    probe_ok: bool,
    elevated: bool,
    pawnio_installed: bool,
    last_error: Option<String>,
    lan_url: String,
    port: u16,
    auth_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pair_url: Option<String>,
}

pub fn current_lan_url(port: u16) -> String {
    format!("http://{}:{port}", detect_lan_ip())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaCmdBody {
    action: String,
    source_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AudioCmdBody {
    volume: Option<u8>,
    mute: Option<bool>,
    mic_mute: Option<bool>,
    app_id: Option<String>,
    output_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActionCmdBody {
    action: String,
    scene: Option<String>,
}

// --- Sensor Helpers ---
fn bytes_per_sec_to_mbps(val: Option<f64>) -> f64 {
    let bytes = val.unwrap_or(0.0).max(0.0);
    round2((bytes * 8.0) / 1_000_000.0)
}

fn is_plain_core_clock(name: &str) -> bool {
    let t = name.trim();
    let lower = t.to_ascii_lowercase();
    for pfx in ["core #", "cpu core #", "p-core #", "e-core #"] {
        if let Some(rest) = lower.strip_prefix(pfx) {
            return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
        }
    }
    false
}

fn is_cpu_id(id_lower: &str) -> bool {
    id_lower.contains("/amdcpu/")
        || id_lower.contains("/intelcpu/")
        || id_lower.contains("/applecpu/")
        || id_lower.contains("/linuxcpu/")
}

fn find_cpu_temp(sensors: &[FlatSensor]) -> Option<&FlatSensor> {
    sensors
        .iter()
        .find(|s| {
            is_cpu_id(&s.id_lower) && s.id_lower.contains("/temperature/") && {
                let n = s.name.to_ascii_lowercase();
                n.contains("tctl") || n.contains("tdie") || n.contains("cpu package")
            }
        })
        .or_else(|| {
            sensors.iter().find(|s| {
                is_cpu_id(&s.id_lower) && s.id_lower.contains("/temperature/") && {
                    let n = s.name.to_ascii_lowercase();
                    n.contains("package") || n.contains("core max") || n.contains("core average")
                }
            })
        })
        .or_else(|| {
            sensors
                .iter()
                .find(|s| is_cpu_id(&s.id_lower) && s.id_lower.contains("/temperature/"))
        })
        .or_else(|| {
            sensors
                .iter()
                .find(|s| s.id_lower.contains("cpu") && s.id_lower.contains("/temperature/"))
        })
}

fn find_cpu_secondary_temp<'a>(
    sensors: &'a [FlatSensor],
    primary_id: Option<&str>,
) -> Option<&'a FlatSensor> {
    sensors
        .iter()
        .find(|s| {
            is_cpu_id(&s.id_lower)
                && s.id_lower.contains("/temperature/")
                && primary_id != Some(s.id_lower.as_str())
                && {
                    let n = s.name.to_ascii_lowercase();
                    n.contains("ccd") || n.contains("core average") || n.contains("core max")
                }
        })
}

fn find_cpu_load(sensors: &[FlatSensor]) -> Option<&FlatSensor> {
    sensors
        .iter()
        .find(|s| {
            is_cpu_id(&s.id_lower)
                && s.id_lower.contains("/load/")
                && s.name.to_ascii_lowercase().contains("total")
        })
        .or_else(|| {
            sensors.iter().find(|s| {
                s.id_lower.contains("cpu")
                    && s.id_lower.contains("/load/")
                    && s.name.to_ascii_lowercase().contains("total")
            })
        })
}

fn find_cpu_power(sensors: &[FlatSensor]) -> Option<&FlatSensor> {
    sensors
        .iter()
        .find(|s| {
            is_cpu_id(&s.id_lower)
                && s.id_lower.contains("/power/")
                && s.name.to_ascii_lowercase().contains("package")
        })
        .or_else(|| {
            sensors
                .iter()
                .find(|s| is_cpu_id(&s.id_lower) && s.id_lower.contains("/power/"))
        })
        .or_else(|| {
            sensors.iter().find(|s| {
                s.id_lower.contains("cpu")
                    && s.id_lower.contains("/power/")
                    && s.name.to_ascii_lowercase().contains("package")
            })
        })
}

fn extract_network(sensors: &[FlatSensor]) -> NetworkInfo {
    let nic_downs: Vec<&FlatSensor> = sensors
        .iter()
        .filter(|s| s.id_lower.starts_with("/nic/") && s.id_lower.ends_with("/throughput/8"))
        .collect();

    let chosen = nic_downs
        .iter()
        .copied()
        .find(|s| {
            let h = s.hardware.to_ascii_lowercase();
            h == "ethernet" || h == "wi-fi" || h == "wifi"
        })
        .or_else(|| {
            nic_downs.iter().copied().find(|s| {
                let h = s.hardware.to_ascii_lowercase();
                !h.contains("vpn")
                    && !h.contains("bluetooth")
                    && !h.contains("vethernet")
                    && !h.contains("loopback")
                    && !h.contains("local area connection*")
                    && !h.contains("локальной сети*")
            })
        })
        .or_else(|| nic_downs.first().copied());

    let Some(down) = chosen else {
        return NetworkInfo {
            adapter: "Network".to_string(),
            down_mbps: 0.0,
            up_mbps: 0.0,
            down_total_gb: None,
            up_total_gb: None,
        };
    };

    let prefix = down.id_lower.split("/throughput/").next().unwrap_or("");
    let up = sensors
        .iter()
        .find(|s| s.id_lower.starts_with(prefix) && s.id_lower.ends_with("/throughput/7"));
    let down_tot = sensors
        .iter()
        .find(|s| s.id_lower.starts_with(prefix) && s.id_lower.ends_with("/data/3"));
    let up_tot = sensors
        .iter()
        .find(|s| s.id_lower.starts_with(prefix) && s.id_lower.ends_with("/data/2"));

    NetworkInfo {
        adapter: down.hardware.clone(),
        down_mbps: bytes_per_sec_to_mbps(down.value),
        up_mbps: up.map(|u| bytes_per_sec_to_mbps(u.value)).unwrap_or(0.0),
        down_total_gb: down_tot.and_then(|s| s.value).map(round1),
        up_total_gb: up_tot.and_then(|s| s.value).map(round1),
    }
}

fn evaluate_alerts(cpu: &CpuInfo, gpu: &GpuInfo) -> Vec<ThermalAlert> {
    let mut alerts = Vec::new();
    if let Some(t) = cpu.tctl {
        if t >= 85.0 {
            alerts.push(ThermalAlert {
                id: "cpu-hot".to_string(),
                severity: "critical",
                title: format!("CPU {t:.1} °C"),
                detail: format!("Near TjMax ({} °C)", cpu.tj_max),
            });
        }
    }
    if let Some(rpm) = cpu.fan_rpm {
        if rpm == 0 {
            alerts.push(ThermalAlert {
                id: "cpu-fan-zero".to_string(),
                severity: "critical",
                title: "CPU Fan 0 RPM".to_string(),
                detail: "Fan stopped".to_string(),
            });
        }
    }
    if let Some(hot) = gpu.hotspot {
        if hot >= 95.0 {
            alerts.push(ThermalAlert {
                id: "gpu-hotspot".to_string(),
                severity: "critical",
                title: format!("GPU Hot Spot {hot:.1} °C"),
                detail: "Critical hot spot".to_string(),
            });
        }
    }
    if let Some(gc) = gpu.core {
        if gc >= 83.0 {
            alerts.push(ThermalAlert {
                id: "gpu-core".to_string(),
                severity: "warning",
                title: format!("GPU Core {gc:.1} °C"),
                detail: "Above 83 °C".to_string(),
            });
        }
    }
    alerts
}

fn build_snapshot(
    sensors: &[FlatSensor],
    ts: i64,
    volumes: Vec<DiskVolume>,
    top_processes: Vec<ProcEntry>,
    spikes: Vec<SpikeEvent>,
    media: MediaState,
    audio: AudioState,
    foreground_app: Option<String>,
    rtss: RtssInfo,
    obs: ObsState,
    ai_sessions: Vec<AiSession>,
) -> Snapshot {
    let rval = |s: Option<&FlatSensor>| s.and_then(|x| x.value).map(round1);

    let cpu_tctl = find_cpu_temp(sensors);
    let cpu_ccd = find_cpu_secondary_temp(sensors, cpu_tctl.map(|s| s.id_lower.as_str()));
    let cpu_load = find_cpu_load(sensors);
    let cpu_power = find_cpu_power(sensors);

    let gpu_temps: Vec<&FlatSensor> = sensors
        .iter()
        .filter(|s| {
            s.id_lower.contains("/gpu-")
                && s.id_lower.contains("/temperature/")
                && s.name.to_ascii_lowercase().contains("gpu core")
        })
        .collect();

    let gpu_core = gpu_temps
        .iter()
        .copied()
        .find(|s| {
            let h = s.hardware.to_ascii_lowercase();
            h.contains("rtx")
                || h.contains("gtx")
                || h.contains("rx ")
                || h.contains("arc ")
                || h.contains("geforce")
                || h.contains("quadro")
                || h.contains("apple")
                || h.contains("radeon")
                || h.contains("intel")
                || h.contains("iris")
        })
        .or_else(|| gpu_temps.last().copied())
        .or_else(|| {
            sensors
                .iter()
                .find(|s| s.id_lower.contains("/gpu-") && s.id_lower.contains("/temperature/"))
        });

    let gpu_prefix = gpu_core
        .and_then(|g| g.id_lower.split("/temperature/").next())
        .or_else(|| {
            sensors.iter().find_map(|s| {
                if s.id_lower.contains("/gpu-") {
                    s.id_lower
                        .split("/load/")
                        .next()
                        .filter(|p| p.len() < s.id_lower.len())
                        .or_else(|| {
                            s.id_lower
                                .split("/power/")
                                .next()
                                .filter(|p| p.len() < s.id_lower.len())
                        })
                } else {
                    None
                }
            })
        });

    let gpu_hotspot = gpu_prefix.and_then(|pfx| {
        sensors.iter().find(|s| {
            s.id_lower.starts_with(pfx) && s.id_lower.contains("/temperature/") && {
                let n = s.name.to_ascii_lowercase();
                n.contains("hot spot") || n.contains("hotspot") || n.contains("memory junction")
            }
        })
    });

    let gpu_fan = gpu_prefix.and_then(|pfx| {
        sensors
            .iter()
            .find(|s| s.id_lower.starts_with(pfx) && s.id_lower.contains("/fan/"))
    });

    let gpu_power = gpu_prefix.and_then(|pfx| {
        sensors
            .iter()
            .find(|s| s.id_lower.starts_with(pfx) && s.id_lower.contains("/power/"))
    });

    let gpu_load = gpu_prefix.and_then(|pfx| {
        sensors
            .iter()
            .find(|s| {
                s.id_lower.starts_with(pfx) && s.id_lower.contains("/load/") && {
                    let n = s.name.to_ascii_lowercase();
                    n.contains("core") || n.contains("d3d 3d")
                }
            })
            .or_else(|| {
                sensors
                    .iter()
                    .find(|s| s.id_lower.starts_with(pfx) && s.id_lower.contains("/load/"))
            })
    });

    let cpu_fan = sensors
        .iter()
        .find(|s| {
            s.id_lower.contains("/fan/")
                && !s.id_lower.contains("/gpu-")
                && s.value.unwrap_or(0.0) > 0.0
                && {
                    let n = s.name.to_ascii_lowercase();
                    n.contains("cpu") || n.contains("pump")
                }
        })
        .or_else(|| {
            sensors.iter().find(|s| {
                s.id_lower.contains("/fan/")
                    && !s.id_lower.contains("/gpu-")
                    && s.value.unwrap_or(0.0) > 0.0
            })
        })
        .or_else(|| {
            sensors
                .iter()
                .find(|s| s.id_lower.contains("/fan/") && !s.id_lower.contains("/gpu-"))
        });

    let fans: Vec<FanItem> = sensors
        .iter()
        .filter(|s| {
            s.id_lower.contains("/fan/")
                && !s.id_lower.contains("/gpu-")
                && s.value.unwrap_or(0.0) > 0.0
        })
        .map(|s| FanItem {
            id: s.id.clone(),
            name: s.name.clone(),
            hardware: s.hardware.clone(),
            rpm: s.value.unwrap_or(0.0).round() as i64,
        })
        .collect();

    let memory: Vec<TempItem> = sensors
        .iter()
        .filter(|s| {
            (s.id_lower.contains("/memory/dimm/") || s.id_lower.contains("/memory/"))
                && s.id_lower.contains("/temperature/")
                && s.value.is_some()
        })
        .map(|s| TempItem {
            id: s.id.clone(),
            name: s.name.clone(),
            temp: round1(s.value.unwrap()),
        })
        .collect();

    let mut seen_drive_prefixes: HashSet<String> = HashSet::new();
    let drives: Vec<TempItem> = sensors
        .iter()
        .filter(|s| {
            (s.id_lower.contains("/nvme/")
                || s.id_lower.contains("/ssd/")
                || s.id_lower.contains("/hdd/"))
                && s.id_lower.contains("/temperature/")
                && s.value.is_some()
        })
        .filter(|s| {
            let pfx = s
                .id_lower
                .split("/temperature/")
                .next()
                .unwrap_or(&s.id_lower);
            seen_drive_prefixes.insert(pfx.to_string())
        })
        .map(|s| TempItem {
            id: s.id.clone(),
            name: if s.hardware.is_empty() {
                s.name.clone()
            } else {
                s.hardware.clone()
            },
            temp: round1(s.value.unwrap()),
        })
        .collect();

    let mobo: Vec<TempItem> = sensors
        .iter()
        .filter(|s| {
            s.id_lower.contains("/lpc/")
                && s.id_lower.contains("/temperature/")
                && s.value.map(|v| v > 0.0 && v < 120.0).unwrap_or(false)
        })
        .map(|s| TempItem {
            id: s.id.clone(),
            name: s.name.clone(),
            temp: round1(s.value.unwrap()),
        })
        .collect();

    let clocks: Vec<CoreClock> = sensors
        .iter()
        .filter(|s| {
            is_cpu_id(&s.id_lower)
                && s.id_lower.contains("/clock/")
                && is_plain_core_clock(&s.name)
                && s.value.is_some()
        })
        .map(|s| CoreClock {
            id: s.id.clone(),
            name: s.name.clone(),
            mhz: s.value.unwrap().round() as i64,
        })
        .collect();

    let avg_clock_mhz = if clocks.is_empty() {
        None
    } else {
        let sum: i64 = clocks.iter().map(|c| c.mhz).sum();
        Some((sum as f64 / clocks.len() as f64).round() as i64)
    };

    let all_temps: Vec<SensorRow> = sensors
        .iter()
        .filter(|s| {
            let nl = s.name.to_ascii_lowercase();
            s.id_lower.contains("/temperature/")
                && !nl.contains("limit")
                && !nl.contains("resolution")
                && !nl.contains("warning")
                && !nl.contains("critical")
                && s.value.map(|v| v > 0.0 && v < 130.0).unwrap_or(false)
        })
        .map(|s| SensorRow {
            id: s.id.clone(),
            hardware: s.hardware.clone(),
            name: s.name.clone(),
            value: round1(s.value.unwrap()),
            min: s.min.map(round1),
            max: s.max.map(round1),
        })
        .collect();

    let is_amd_cpu = cpu_tctl
        .map(|s| s.id_lower.contains("/amdcpu/"))
        .unwrap_or(false);

    let cpu = CpuInfo {
        tctl: rval(cpu_tctl),
        ccd: rval(cpu_ccd),
        load: rval(cpu_load),
        power: rval(cpu_power),
        fan_rpm: cpu_fan.and_then(|s| s.value).map(|v| v.round() as i64),
        tj_max: if is_amd_cpu { 95 } else { 100 },
        avg_clock_mhz,
        clocks,
    };

    let gpu = GpuInfo {
        core: rval(gpu_core),
        hotspot: rval(gpu_hotspot),
        load: rval(gpu_load),
        power: rval(gpu_power),
        fan_rpm: gpu_fan.and_then(|s| s.value).map(|v| v.round() as i64),
    };

    let alerts = evaluate_alerts(&cpu, &gpu);
    let network = extract_network(sensors);
    let ram = get_ram_stats();

    Snapshot {
        ts,
        hardware: HardwareInfo {
            cpu: cpu_tctl
                .or(cpu_load)
                .map(|s| s.hardware.clone())
                .filter(|h| !h.is_empty())
                .unwrap_or_else(|| "CPU".to_string()),
            gpu: gpu_core
                .or_else(|| sensors.iter().find(|s| s.id_lower.contains("/gpu-")))
                .map(|s| s.hardware.clone())
                .filter(|h| !h.is_empty())
                .unwrap_or_else(|| "GPU".to_string()),
        },
        cpu,
        gpu,
        ram,
        network,
        volumes,
        memory,
        drives,
        fans,
        mobo,
        sensors: all_temps,
        top_processes,
        spikes,
        media,
        audio,
        alerts,
        foreground_app,
        rtss,
        obs,
        ai_sessions,
    }
}

// --- Bounded Compact History CSV Cache (auto-evicts after 60s idle) ---
struct CachedCsv {
    mtime_secs: u64,
    size: u64,
    rows: Vec<ChartPoint>,
}

struct CsvCache {
    entries: HashMap<PathBuf, CachedCsv>,
    last_used: Instant,
}

impl CsvCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            last_used: Instant::now(),
        }
    }

    fn evict_if_idle(&mut self) -> bool {
        if !self.entries.is_empty() && self.last_used.elapsed().as_secs() >= 60 {
            self.entries.clear();
            self.entries.shrink_to_fit();
            return true;
        }
        false
    }
}

fn fmt_opt_f64(v: Option<f64>) -> String {
    match v {
        Some(n) if n.is_finite() => format!("{n:.1}"),
        _ => String::new(),
    }
}

fn append_history_point(history_dir: &Path, pt: &ChartPoint) {
    let file_path = history_dir.join(format!("{}.csv", today_ymd_string()));
    let needs_header = fs::metadata(&file_path).map(|m| m.len() == 0).unwrap_or(true);
    let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&file_path) else {
        return;
    };
    if needs_header {
        let _ = writeln!(f, "ts,cpu_tctl,cpu_ccd,cpu_power,cpu_load,gpu_core,gpu_hotspot");
    }
    let _ = writeln!(
        f,
        "{},{},{},{},{},{},{}",
        pt.ts,
        fmt_opt_f64(pt.cpu_tctl),
        fmt_opt_f64(pt.cpu_ccd),
        fmt_opt_f64(pt.cpu_power),
        fmt_opt_f64(pt.cpu_load),
        fmt_opt_f64(pt.gpu_core),
        fmt_opt_f64(pt.gpu_hotspot),
    );
}

fn parse_csv_file(path: &Path, cache: &mut CsvCache) -> Vec<ChartPoint> {
    cache.last_used = Instant::now();
    let Ok(meta) = fs::metadata(path) else {
        return Vec::new();
    };
    let size = meta.len();
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    if let Some(c) = cache.entries.get(path) {
        if c.mtime_secs == mtime_secs && c.size == size {
            return c.rows.clone();
        }
    }

    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file);
    let mut header = String::new();
    if reader.read_line(&mut header).unwrap_or(0) == 0 {
        return Vec::new();
    }

    let parse_f = |s: Option<&&str>| -> Option<f64> {
        let t = s?.trim();
        if t.is_empty() {
            return None;
        }
        t.parse::<f64>().ok().filter(|v| v.is_finite()).map(round1)
    };

    let mut rows = Vec::new();
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if !trimmed.is_empty() {
            let parts: Vec<&str> = trimmed.split(',').collect();
            if let Some(ts) = parts.first().and_then(|s| s.trim().parse::<i64>().ok()) {
                rows.push(ChartPoint {
                    ts,
                    cpu_tctl: parse_f(parts.get(1)),
                    cpu_tctl_peak: None,
                    cpu_ccd: parse_f(parts.get(2)),
                    cpu_power: parse_f(parts.get(3)),
                    cpu_load: parse_f(parts.get(4)),
                    gpu_core: parse_f(parts.get(5)),
                    gpu_hotspot: parse_f(parts.get(6)),
                });
            }
        }
        line.clear();
    }

    if cache.entries.len() >= 2 {
        cache.entries.clear();
    }
    cache.entries.insert(
        path.to_path_buf(),
        CachedCsv {
            mtime_secs,
            size,
            rows: rows.clone(),
        },
    );
    rows
}

fn calc_stats(vals: impl Iterator<Item = Option<f64>>) -> MetricStats {
    let mut nums: Vec<f64> = vals.flatten().filter(|v| v.is_finite()).collect();
    if nums.is_empty() {
        return MetricStats {
            min: None,
            avg: None,
            max: None,
            p95: None,
            count: 0,
        };
    }
    nums.sort_by(|a, b| a.total_cmp(b));
    let sum: f64 = nums.iter().sum();
    let p95_idx = ((nums.len() as f64) * 0.95).floor() as usize;
    let p95 = nums[p95_idx.min(nums.len() - 1)];
    MetricStats {
        min: Some(round1(nums[0])),
        avg: Some(round1(sum / nums.len() as f64)),
        max: Some(round1(*nums.last().unwrap())),
        p95: Some(round1(p95)),
        count: nums.len(),
    }
}

fn downsample(rows: Vec<ChartPoint>, max_points: usize) -> Vec<ChartPoint> {
    if rows.len() <= max_points {
        return rows;
    }
    let bucket = rows.len() as f64 / max_points as f64;
    let mut out = Vec::with_capacity(max_points);

    let avg_of = |slice: &[ChartPoint], f: fn(&ChartPoint) -> Option<f64>| -> Option<f64> {
        let mut s = 0.0;
        let mut c = 0usize;
        for r in slice {
            if let Some(v) = f(r) {
                s += v;
                c += 1;
            }
        }
        (c > 0).then(|| round1(s / c as f64))
    };

    let max_of = |slice: &[ChartPoint], f: fn(&ChartPoint) -> Option<f64>| -> Option<f64> {
        slice.iter().filter_map(f).reduce(f64::max).map(round1)
    };

    for i in 0..max_points {
        let start = (i as f64 * bucket).floor() as usize;
        let end = (((i + 1) as f64 * bucket).floor() as usize).min(rows.len());
        if start >= end {
            continue;
        }
        let slice = &rows[start..end];
        out.push(ChartPoint {
            ts: slice[slice.len() / 2].ts,
            cpu_tctl: avg_of(slice, |r| r.cpu_tctl),
            cpu_tctl_peak: max_of(slice, |r| r.cpu_tctl),
            cpu_ccd: avg_of(slice, |r| r.cpu_ccd),
            cpu_power: avg_of(slice, |r| r.cpu_power),
            cpu_load: avg_of(slice, |r| r.cpu_load),
            gpu_core: avg_of(slice, |r| r.gpu_core),
            gpu_hotspot: avg_of(slice, |r| r.gpu_hotspot),
        });
    }
    out
}

fn parse_filename_date_end_ms(name: &str) -> Option<i64> {
    let stem = name.strip_suffix(".csv")?;
    if stem.len() != 10 || !stem.is_ascii() {
        return None;
    }
    let year: u16 = stem[0..4].parse().ok()?;
    let month: u16 = stem[5..7].parse().ok()?;
    let day: u16 = stem[8..10].parse().ok()?;
    local_ymd_hms_to_unix_ms(year, month, day, 23, 59, 59).map(|ms| ms + 86_400_000)
}

fn get_history(range_key: &str, history_dir: &Path, cache: &mut CsvCache) -> HistoryResponse {
    let span_ms: i64 = match range_key {
        "1h" => 3_600_000,
        "7d" => 7 * 86_400_000,
        "30d" => 30 * 86_400_000,
        _ => 86_400_000,
    };
    let cutoff = now_unix_ms() - span_ms;

    let mut files: Vec<(String, PathBuf)> = fs::read_dir(history_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name.len() == 14 && name.to_ascii_lowercase().ends_with(".csv") {
                Some((name, e.path()))
            } else {
                None
            }
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut matching = Vec::new();
    let mut used_files = 0usize;
    for (name, p) in files {
        if let Some(end_ms) = parse_filename_date_end_ms(&name) {
            if end_ms < cutoff {
                continue;
            }
        }
        used_files += 1;
        for row in parse_csv_file(&p, cache) {
            if row.ts >= cutoff {
                matching.push(row);
            }
        }
    }
    matching.sort_by_key(|r| r.ts);

    let from_ts = matching.first().map(|r| r.ts);
    let to_ts = matching.last().map(|r| r.ts);
    let total_samples = matching.len();
    let stats = HistoryStats {
        cpu_tctl: calc_stats(matching.iter().map(|r| r.cpu_tctl)),
        cpu_ccd: calc_stats(matching.iter().map(|r| r.cpu_ccd)),
        cpu_power: calc_stats(matching.iter().map(|r| r.cpu_power)),
        gpu_core: calc_stats(matching.iter().map(|r| r.gpu_core)),
        gpu_hotspot: calc_stats(matching.iter().map(|r| r.gpu_hotspot)),
    };

    HistoryResponse {
        range: range_key.to_string(),
        files: used_files,
        total_samples,
        from_ts,
        to_ts,
        stats,
        points: downsample(matching, 200),
    }
}

// --- Shared App State & Instant Event Broadcast ---
struct LiveState {
    clients: usize,
    seq: u64,
    last_snapshot: Option<Snapshot>,
    last_error: Option<String>,
    buffer: VecDeque<ChartPoint>,
    last_event_frame: Option<String>,
}

struct CachedProcs {
    at: Option<Instant>,
    list: Vec<ProcEntry>,
}

struct AppState {
    started_at: Instant,
    port: u16,
    elevated: bool,
    auth_token: Option<String>,
    dist_override: Option<PathBuf>,
    history_dir: PathBuf,
    layout_path: PathBuf,
    panel_layout: Mutex<Option<String>>,
    probe: Mutex<ProbeManager>,
    live: Mutex<LiveState>,
    cond: Condvar,
    csv_cache: Mutex<CsvCache>,
    proc_mon: Mutex<(ProcessMonitor, CachedProcs)>,
    vol_cache: Mutex<VolumeCache>,
    spikes: Mutex<SpikeTracker>,
    rtss: Mutex<RtssReader>,
    ai_sessions: Mutex<AiSessionScanner>,
    audio_hub: AudioHub,
    media_hub: MediaHub,
    obs_hub: ObsHub,
}

fn is_valid_layout_value(val: &serde_json::Value) -> bool {
    match val {
        serde_json::Value::Array(arr) => arr.len() <= 32,
        serde_json::Value::Object(map) => map
            .get("pages")
            .and_then(|p| p.as_array())
            .map(|pages| (1..=12).contains(&pages.len()))
            .unwrap_or(false),
        serde_json::Value::Null => true,
        _ => false,
    }
}

fn load_saved_layout(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    if val.is_null() || !is_valid_layout_value(&val) {
        None
    } else {
        serde_json::to_string(&val).ok()
    }
}

fn broadcast_layout(state: &AppState, layout_json: &str) {
    let frame = format!("event: layout\ndata: {layout_json}\n\n");
    let mut guard = state.live.lock().unwrap();
    guard.seq += 1;
    guard.last_event_frame = Some(frame);
    state.cond.notify_all();
}

fn broadcast_audio(state: &AppState, audio: &AudioState) {
    let frame = format!(
        "event: audio\ndata: {}\n\n",
        serde_json::to_string(audio).unwrap_or_default()
    );
    let mut guard = state.live.lock().unwrap();
    if let Some(ref mut snap) = guard.last_snapshot {
        snap.audio = audio.clone();
    }
    guard.seq += 1;
    guard.last_event_frame = Some(frame);
    state.cond.notify_all();
}

fn broadcast_media(state: &AppState, media: &MediaState) {
    let frame = format!(
        "event: media\ndata: {}\n\n",
        serde_json::to_string(media).unwrap_or_default()
    );
    let mut guard = state.live.lock().unwrap();
    if let Some(ref mut snap) = guard.last_snapshot {
        snap.media = media.clone();
    }
    guard.seq += 1;
    guard.last_event_frame = Some(frame);
    state.cond.notify_all();
}

fn broadcast_obs(state: &AppState, obs: &ObsState) {
    let frame = format!(
        "event: obs\ndata: {}\n\n",
        serde_json::to_string(obs).unwrap_or_default()
    );
    let mut guard = state.live.lock().unwrap();
    if let Some(ref mut snap) = guard.last_snapshot {
        snap.obs = obs.clone();
    }
    guard.seq += 1;
    guard.last_event_frame = Some(frame);
    state.cond.notify_all();
}

fn collect_full_snapshot(state: &AppState) -> Result<Snapshot, String> {
    let reading = state.probe.lock().unwrap().poll()?;
    let flat: Vec<FlatSensor> = reading
        .sensors
        .into_iter()
        .map(|s| {
            let id_lower = s.id.to_ascii_lowercase();
            FlatSensor {
                id: s.id,
                id_lower,
                name: s.name,
                hardware: s.hw,
                value: Some(s.val),
                min: s.min,
                max: s.max,
            }
        })
        .collect();
    let ts = now_unix_ms();

    // Sample processes every 2s to cut CPU & allocation overhead in half
    let top_procs = {
        let mut pm = state.proc_mon.lock().unwrap();
        let stale = pm.1.at.map(|t| t.elapsed().as_secs() >= 2).unwrap_or(true);
        if stale {
            let list = pm.0.sample(25);
            pm.1.at = Some(Instant::now());
            pm.1.list = list;
        }
        pm.1.list.clone()
    };

    let volumes = state.vol_cache.lock().unwrap().get();
    let audio = state.audio_hub.snapshot();
    let media = state.media_hub.snapshot();
    let foreground_app = get_foreground_app();
    let rtss = state
        .rtss
        .lock()
        .unwrap()
        .sample(foreground_app.as_deref());
    let obs = state.obs_hub.snapshot();
    let ai_sessions = state.ai_sessions.lock().unwrap().get(&top_procs);

    let cpu_tctl = find_cpu_temp(&flat).and_then(|s| s.value);
    let cpu_pwr = find_cpu_power(&flat).and_then(|s| s.value).map(round1);
    let cpu_load = find_cpu_load(&flat).and_then(|s| s.value).map(round1);

    let recent_spikes = {
        let mut st = state.spikes.lock().unwrap();
        st.update(ts, cpu_tctl, cpu_pwr, cpu_load, &top_procs);
        st.recent(15)
    };

    Ok(build_snapshot(
        &flat,
        ts,
        volumes,
        top_procs,
        recent_spikes,
        media,
        audio,
        foreground_app,
        rtss,
        obs,
        ai_sessions,
    ))
}

fn spawn_poller(state: Arc<AppState>) {
    let _ = thread::Builder::new()
        .name("poller".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut ticks_since_trim: u32 = 0;
            let mut last_history_write = Instant::now() - Duration::from_secs(10);
            loop {
                let tick_start = Instant::now();
                let res = collect_full_snapshot(&state);
                let has_clients;
                {
                    let mut guard = state.live.lock().unwrap();
                    has_clients = guard.clients > 0;
                    guard.seq += 1;
                    match res {
                        Ok(snap) => {
                            let pt = ChartPoint {
                                ts: snap.ts,
                                cpu_tctl: snap.cpu.tctl,
                                cpu_tctl_peak: None,
                                cpu_ccd: snap.cpu.ccd,
                                cpu_power: snap.cpu.power,
                                cpu_load: snap.cpu.load,
                                gpu_core: snap.gpu.core,
                                gpu_hotspot: snap.gpu.hotspot,
                            };
                            guard.buffer.push_back(pt.clone());
                            while guard.buffer.len() > MAX_LIVE_POINTS {
                                guard.buffer.pop_front();
                            }
                            if last_history_write.elapsed() >= Duration::from_secs(5) {
                                append_history_point(&state.history_dir, &pt);
                                last_history_write = Instant::now();
                            }
                            if has_clients {
                                let payload =
                                    serde_json::json!({ "snapshot": &snap, "point": &pt });
                                guard.last_event_frame =
                                    Some(format!("event: tick\ndata: {payload}\n\n"));
                            }
                            guard.last_snapshot = Some(snap);
                            guard.last_error = None;
                        }
                        Err(e) => {
                            if has_clients {
                                let payload = serde_json::json!({ "ok": false, "error": &e });
                                guard.last_event_frame =
                                    Some(format!("event: status\ndata: {payload}\n\n"));
                            }
                            guard.last_error = Some(e);
                        }
                    }
                    state.cond.notify_all();
                }

                ticks_since_trim += 1;
                if ticks_since_trim == 4 || ticks_since_trim >= 60 {
                    let evicted = state.csv_cache.lock().unwrap().evict_if_idle();
                    if ticks_since_trim == 4 || evicted || ticks_since_trim >= 120 {
                        trim_working_set();
                        if ticks_since_trim >= 120 {
                            ticks_since_trim = 5;
                        }
                    }
                }

                // 1s cadence when a viewer is connected; 5s background cadence for history logging
                let target = if has_clients {
                    Duration::from_secs(1)
                } else {
                    Duration::from_secs(5)
                };
                let elapsed = tick_start.elapsed();
                if elapsed < target {
                    let remain = target - elapsed;
                    if has_clients {
                        thread::sleep(remain);
                    } else {
                        // Wake immediately if a client connects while sleeping in 5s idle mode
                        let guard = state.live.lock().unwrap();
                        if guard.clients == 0 {
                            let _ = state.cond.wait_timeout(guard, remain);
                        }
                    }
                }
            }
        });
}

// --- HTTP Helpers ---
fn mime_for(ext: &str) -> &'static str {
    match ext {
        "html" => "text/html; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        _ => "application/octet-stream",
    }
}

const PAIRING_REQUIRED_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<title>Sensr — Pairing Required</title>
<style>
:root{color-scheme:dark}
*{box-sizing:border-box}
body{margin:0;min-height:100dvh;display:grid;place-items:center;padding:24px;background:#09090b;color:#fafafa;font:14px/1.5 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}
main{width:100%;max-width:400px;background:#111114;border:1px solid #27272a;border-radius:16px;padding:24px;box-shadow:0 16px 40px rgba(0,0,0,.45)}
h1{margin:0 0 8px;font-size:18px;font-weight:600;letter-spacing:-.01em}
p{margin:0 0 12px;color:#a1a1aa}
code{background:#18181b;border:1px solid #27272a;border-radius:6px;padding:1px 6px;font-size:12px;color:#e4e4e7}
details{margin-top:16px;border-top:1px solid #27272a;padding-top:12px}
summary{cursor:pointer;color:#a1a1aa;font-size:13px;user-select:none}
form{display:flex;gap:8px;margin-top:10px}
input{flex:1;min-width:0;background:#09090b;border:1px solid #27272a;border-radius:8px;padding:8px 10px;color:#fafafa;font:13px ui-monospace,SFMono-Regular,Consolas,monospace}
button{background:#fafafa;color:#09090b;border:0;border-radius:8px;padding:8px 14px;font-weight:600;font-size:13px;cursor:pointer}
</style>
</head>
<body>
<main>
<h1>Pairing required</h1>
<p>This device is not paired with Sensr yet. On the host PC, open the Sensr tray icon &rarr; <strong>Show LAN QR Code</strong> (or click the QR icon in the top pill) and scan it with this device.</p>
<p>Scanning sets a local browser cookie automatically &mdash; no PIN needed.</p>
<details>
<summary>Enter pairing token manually</summary>
<form method="get" action="/">
<input name="token" placeholder="32-char token from auth.token" autocomplete="off" spellcheck="false" required>
<button type="submit">Pair</button>
</form>
</details>
</main>
</body>
</html>"#;

#[cfg(target_os = "windows")]
fn fill_random_bytes(buf: &mut [u8]) -> Result<(), String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut std::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("BCryptGenRandom failed: 0x{:08x}", status as u32))
    }
}

#[cfg(unix)]
fn fill_random_bytes(buf: &mut [u8]) -> Result<(), String> {
    let mut f = fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
    f.read_exact(buf).map_err(|e| e.to_string())
}

fn load_or_create_auth_token(data_dir: &Path) -> String {
    let path = data_dir.join("auth.token");
    if let Ok(raw) = fs::read_to_string(&path) {
        let trimmed = raw.trim();
        if (32..=128).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return trimmed.to_ascii_lowercase();
        }
    }

    let mut bytes = [0u8; 16];
    fill_random_bytes(&mut bytes).expect("OS CSPRNG unavailable");
    let mut token = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut token, "{b:02x}");
    }

    let _ = fs::create_dir_all(data_dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        if let Ok(mut f) = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
        {
            let _ = f.write_all(token.as_bytes());
            let _ = f.write_all(b"\n");
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = fs::write(&path, format!("{token}\n"));
    }

    token
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_loopback_peer(stream: &TcpStream) -> bool {
    match stream.peer_addr() {
        Ok(SocketAddr::V4(v4)) => v4.ip().is_loopback(),
        Ok(SocketAddr::V6(v6)) => {
            v6.ip().is_loopback() || v6.ip().to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => false,
    }
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}

fn extract_cookie<'a>(headers: &'a HashMap<String, String>, name: &str) -> Option<&'a str> {
    let raw = headers.get("cookie")?;
    for part in raw.split(';') {
        if let Some((k, v)) = part.trim().split_once('=') {
            if k.trim() == name {
                return Some(v.trim());
            }
        }
    }
    None
}

fn extract_bearer(headers: &HashMap<String, String>) -> Option<&str> {
    let raw = headers.get("authorization")?.trim();
    if raw
        .as_bytes()
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"bearer "))
    {
        // First 7 bytes are ASCII ("bearer "), so byte index 7 is always a valid UTF-8 boundary.
        let tok = raw[7..].trim();
        if !tok.is_empty() {
            return Some(tok);
        }
    }
    None
}

fn is_token_authorized(headers: &HashMap<String, String>, expected: &str) -> bool {
    let exp = expected.as_bytes();
    if let Some(cookie) = extract_cookie(headers, "sensr_auth") {
        if ct_eq(cookie.as_bytes(), exp) {
            return true;
        }
    }
    if let Some(bearer) = extract_bearer(headers) {
        if ct_eq(bearer.as_bytes(), exp) {
            return true;
        }
    }
    false
}

fn url_authority(url: &str) -> Option<&str> {
    let bytes = url.as_bytes();
    let rest = if bytes
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
    {
        &url[7..]
    } else if bytes
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
    {
        &url[8..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        None
    } else {
        Some(authority)
    }
}

fn is_local_or_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (oct[0] == 100 && (oct[1] & 0xC0) == 64) // CGNAT / Tailscale
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            v6.is_loopback()
                || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
                || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 link local
        }
    }
}

fn is_allowed_host(host_header: &str, expected_port: u16) -> bool {
    let raw = host_header.trim();
    if raw.is_empty() || !raw.is_ascii() {
        return false;
    }

    let (host_part, port_part) = if let Some(rest) = raw.strip_prefix('[') {
        let Some((ip6, tail)) = rest.split_once(']') else {
            return false;
        };
        if tail.is_empty() {
            (ip6, None)
        } else if let Some(p) = tail.strip_prefix(':') {
            (ip6, Some(p))
        } else {
            return false;
        }
    } else if let Some((h, p)) = raw.split_once(':') {
        if p.contains(':') {
            return false;
        }
        (h, Some(p))
    } else {
        (raw, None)
    };

    match port_part {
        Some(p) => {
            let Ok(parsed_port) = p.parse::<u16>() else {
                return false;
            };
            if parsed_port != expected_port {
                return false;
            }
        }
        None => {
            if expected_port != 80 {
                return false;
            }
        }
    }

    if host_part.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host_part
        .parse::<IpAddr>()
        .map(is_local_or_lan_ip)
        .unwrap_or(false)
}

fn is_cross_site_fetch(headers: &HashMap<String, String>) -> bool {
    if let Some(sfs) = headers.get("sec-fetch-site") {
        let v = sfs.trim().to_ascii_lowercase();
        if v != "same-origin" && v != "none" {
            return true;
        }
    }
    false
}

fn is_same_origin_post(headers: &HashMap<String, String>) -> bool {
    if is_cross_site_fetch(headers) {
        return false;
    }
    if let Some(origin) = headers.get("origin") {
        let Some(host) = headers.get("host").map(|h| h.trim()).filter(|h| !h.is_empty()) else {
            return false;
        };
        let Some(origin_auth) = url_authority(origin.trim()) else {
            return false;
        };
        if !origin_auth.eq_ignore_ascii_case(host) {
            return false;
        }
    } else if let Some(referer) = headers.get("referer") {
        let Some(host) = headers.get("host").map(|h| h.trim()).filter(|h| !h.is_empty()) else {
            return false;
        };
        let Some(ref_auth) = url_authority(referer.trim()) else {
            return false;
        };
        if !ref_auth.eq_ignore_ascii_case(host) {
            return false;
        }
    }
    true
}

enum GateOutcome {
    Allow,
    PairRedirect(String),
    Reject {
        status: &'static str,
        content_type: &'static str,
        extra_headers: &'static str,
        body: &'static [u8],
    },
}

fn evaluate_request_gate(
    method: &str,
    path: &str,
    query: &str,
    headers: &HashMap<String, String>,
    is_loopback: bool,
    expected_port: u16,
    auth_token: Option<&str>,
) -> GateOutcome {
    // 1. Strict Host allowlist blocks DNS rebinding (e.g. evil.com -> 127.0.0.1) before any trust decision
    match headers.get("host") {
        None => {
            return GateOutcome::Reject {
                status: "400 Bad Request",
                content_type: "application/json; charset=utf-8",
                extra_headers: "",
                body: br#"{"ok":false,"error":"missing host header"}"#,
            };
        }
        Some(host) if !is_allowed_host(host, expected_port) => {
            return GateOutcome::Reject {
                status: "403 Forbidden",
                content_type: "application/json; charset=utf-8",
                extra_headers: "",
                body: br#"{"ok":false,"error":"disallowed host header"}"#,
            };
        }
        Some(_) => {}
    }

    // 2. Zero-friction QR pairing: GET /?token=<secret> sets HttpOnly SameSite=Lax cookie and redirects to /
    if (method == "GET" || method == "HEAD") && path == "/" {
        if let (Some(expected), Some(provided)) = (auth_token, query_param(query, "token")) {
            if ct_eq(provided.as_bytes(), expected.as_bytes()) {
                return GateOutcome::PairRedirect(expected.to_string());
            }
        }
    }

    // 3. Auth gate for non-loopback peers
    let authorized = match auth_token {
        None => true,
        Some(tok) => is_loopback || is_token_authorized(headers, tok),
    };
    if !authorized {
        return if path.starts_with("/api/") {
            GateOutcome::Reject {
                status: "401 Unauthorized",
                content_type: "application/json; charset=utf-8",
                extra_headers: "WWW-Authenticate: Bearer realm=\"Sensr\"\r\n",
                body: br#"{"ok":false,"error":"unauthorized: scan QR code on host to pair"}"#,
            }
        } else {
            GateOutcome::Reject {
                status: "401 Unauthorized",
                content_type: "text/html; charset=utf-8",
                extra_headers: "",
                body: PAIRING_REQUIRED_HTML.as_bytes(),
            }
        };
    }

    // 4. Block cross-site browser requests to all /api/* routes (including GET /api/health & SSE)
    if path.starts_with("/api/") && is_cross_site_fetch(headers) {
        return GateOutcome::Reject {
            status: "403 Forbidden",
            content_type: "application/json; charset=utf-8",
            extra_headers: "",
            body: br#"{"ok":false,"error":"cross-site request blocked"}"#,
        };
    }

    // 5. POST CSRF origin/referer verification
    if method == "POST" && !is_same_origin_post(headers) {
        return GateOutcome::Reject {
            status: "403 Forbidden",
            content_type: "application/json; charset=utf-8",
            extra_headers: "",
            body: br#"{"ok":false,"error":"cross-origin request blocked"}"#,
        };
    }

    GateOutcome::Allow
}

fn write_response_with_headers(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    cache: &str,
    extra_headers: &str,
    body: &[u8],
    keep_alive: bool,
    head_only: bool,
) -> bool {
    let conn = if keep_alive {
        "Connection: keep-alive\r\nKeep-Alive: timeout=15"
    } else {
        "Connection: close"
    };
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\n{extra_headers}{conn}\r\n\r\n",
        body.len()
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return false;
    }
    if !head_only && !body.is_empty() && stream.write_all(body).is_err() {
        return false;
    }
    true
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    cache: &str,
    body: &[u8],
    keep_alive: bool,
    head_only: bool,
) -> bool {
    write_response_with_headers(
        stream,
        status,
        content_type,
        cache,
        "",
        body,
        keep_alive,
        head_only,
    )
}

fn serve_static(
    req_path: &str,
    dist_override: Option<&Path>,
    stream: &mut TcpStream,
    keep_alive: bool,
    head_only: bool,
) -> bool {
    let clean = if req_path == "/" {
        "index.html"
    } else {
        req_path.trim_start_matches('/')
    };
    let mut rel = PathBuf::new();
    for comp in Path::new(clean).components() {
        match comp {
            Component::Normal(p) => rel.push(p),
            Component::CurDir => {}
            _ => {
                return write_response(
                    stream,
                    "403 Forbidden",
                    "text/plain",
                    "no-store",
                    b"Forbidden",
                    keep_alive,
                    head_only,
                );
            }
        }
    }

    let rel_unix = rel.to_string_lossy().replace('\\', "/");

    // 1. Explicit dev override via SENSR_DIST_DIR (or disk fallback if built without dist/)
    if let Some(dir) = dist_override {
        let mut file_path = dir.join(&rel);
        if !file_path.exists() || file_path.is_dir() {
            file_path = dir.join("index.html");
        }
        if let Ok(bytes) = fs::read(&file_path) {
            let ext = file_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let cache = if rel_unix.starts_with("assets/") {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            return write_response(
                stream,
                "200 OK",
                mime_for(&ext),
                cache,
                &bytes,
                keep_alive,
                head_only,
            );
        }
    }

    // 2. Embedded static assets compiled into sensr.exe
    let found = EMBEDDED_FILES
        .iter()
        .find(|(p, _)| *p == rel_unix)
        .or_else(|| EMBEDDED_FILES.iter().find(|(p, _)| *p == "index.html"));

    if let Some((matched_path, bytes)) = found {
        let ext = Path::new(matched_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let cache = if matched_path.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        return write_response(
            stream,
            "200 OK",
            mime_for(&ext),
            cache,
            bytes,
            keep_alive,
            head_only,
        );
    }

    write_response(
        stream,
        "404 Not Found",
        "text/plain; charset=utf-8",
        "no-store",
        b"Frontend assets not embedded - run `npm run build` before `cargo build --release`",
        keep_alive,
        head_only,
    )
}

fn handle_sse(mut stream: TcpStream, state: Arc<AppState>) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n\r\n: connected\n\n";
    if stream.write_all(hdr.as_bytes()).is_err() {
        return;
    }

    let init_layout = state
        .panel_layout
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| "null".to_string());
    // Build initial SSE frames under lock, then drop lock BEFORE blocking network write
    let (mut seen_seq, init_bytes) = {
        let mut guard = state.live.lock().unwrap();
        guard.clients += 1;
        let seq = guard.seq;
        let mut out = String::new();
        if let Some(ref snap) = guard.last_snapshot {
            let buf: Vec<&ChartPoint> = guard.buffer.iter().collect();
            let payload = serde_json::json!({ "snapshot": snap, "buffer": buf });
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("event: init\ndata: {payload}\n\n"));
        }
        let _ = std::fmt::Write::write_fmt(&mut out, format_args!("event: layout\ndata: {init_layout}\n\n"));
        state.cond.notify_all();
        (seq, out)
    };
    if stream.write_all(init_bytes.as_bytes()).is_err() {
        let mut guard = state.live.lock().unwrap();
        guard.clients = guard.clients.saturating_sub(1);
        return;
    }

    loop {
        let frame = {
            let mut guard = state.live.lock().unwrap();
            while guard.seq == seen_seq {
                let (g, timeout) = state
                    .cond
                    .wait_timeout(guard, Duration::from_secs(15))
                    .unwrap();
                guard = g;
                if timeout.timed_out() {
                    break;
                }
            }
            if guard.seq != seen_seq {
                seen_seq = guard.seq;
                guard.last_event_frame.clone()
            } else {
                Some(": keepalive\n\n".to_string())
            }
        };

        if let Some(data) = frame {
            if stream.write_all(data.as_bytes()).is_err() {
                break;
            }
        }
    }

    let mut guard = state.live.lock().unwrap();
    guard.clients = guard.clients.saturating_sub(1);
}

struct ParsedHttpReq {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream, carry: &mut Vec<u8>) -> Option<ParsedHttpReq> {
    let mut raw = std::mem::take(carry);
    let mut tmp = [0u8; 1024];
    let mut header_end = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);

    while header_end.is_none() && raw.len() < 16384 {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = Some(pos + 4);
            break;
        }
    }

    let hend = header_end?;
    let head_str = String::from_utf8_lossy(&raw[..hend]);
    let mut lines = head_str.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();

    let mut headers: HashMap<String, String> = HashMap::new();
    for ln in lines {
        if let Some((k, v)) = ln.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "cookie" {
                headers
                    .entry(key)
                    .and_modify(|existing| {
                        existing.push_str("; ");
                        existing.push_str(val);
                    })
                    .or_insert_with(|| val.to_string());
            } else {
                headers.insert(key, val.to_string());
            }
        }
    }

    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
        .min(65536);

    let mut body = raw[hend..].to_vec();
    while body.len() < content_len {
        let need = (content_len - body.len()).min(tmp.len());
        let n = stream.read(&mut tmp[..need]).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    if body.len() > content_len {
        carry.extend_from_slice(&body[content_len..]);
        body.truncate(content_len);
    }

    Some(ParsedHttpReq {
        method,
        target,
        headers,
        body,
    })
}

fn handle_client(mut stream: TcpStream, state: Arc<AppState>) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let is_loopback = is_loopback_peer(&stream);
    let mut upgraded_timeout = false;

    let mut carry = Vec::new();
    for _ in 0..512 {
        let Some(req) = read_http_request(&mut stream, &mut carry) else {
            return;
        };

        let keep_alive = !req
            .headers
            .get("connection")
            .map(|v| v.to_ascii_lowercase().contains("close"))
            .unwrap_or(false);
        let head_only = req.method == "HEAD";
        let (path, query) = req.target.split_once('?').unwrap_or((&req.target, ""));

        match evaluate_request_gate(
            &req.method,
            path,
            query,
            &req.headers,
            is_loopback,
            state.port,
            state.auth_token.as_deref(),
        ) {
            GateOutcome::PairRedirect(expected) => {
                let extra = format!(
                    "Location: /\r\nSet-Cookie: sensr_auth={expected}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000\r\n"
                );
                let ok = write_response_with_headers(
                    &mut stream,
                    "302 Found",
                    "text/plain; charset=utf-8",
                    "no-store",
                    &extra,
                    b"",
                    keep_alive,
                    head_only,
                );
                if !ok || !keep_alive {
                    return;
                }
                continue;
            }
            GateOutcome::Reject {
                status,
                content_type,
                extra_headers,
                body,
            } => {
                let ok = write_response_with_headers(
                    &mut stream,
                    status,
                    content_type,
                    "no-store",
                    extra_headers,
                    body,
                    keep_alive,
                    head_only,
                );
                if !ok || !keep_alive {
                    return;
                }
                continue;
            }
            GateOutcome::Allow => {
                if !upgraded_timeout {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
                    upgraded_timeout = true;
                }
            }
        }

        if req.method == "POST" {
            let ok = match path {
                "/api/control/media" => {
                    let Ok(cmd) = serde_json::from_slice::<MediaCmdBody>(&req.body) else {
                        let _ = write_response(
                            &mut stream,
                            "400 Bad Request",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"bad json"}"#,
                            keep_alive,
                            false,
                        );
                        if !keep_alive {
                            return;
                        }
                        continue;
                    };
                    match state.media_hub.trigger(&cmd.action, cmd.source_id.as_deref()) {
                        Ok(media) => {
                            broadcast_media(&state, &media);
                            let body = serde_json::to_vec(
                                &serde_json::json!({ "ok": true, "media": media }),
                            )
                            .unwrap_or_default();
                            write_response(
                                &mut stream,
                                "200 OK",
                                "application/json; charset=utf-8",
                                "no-store",
                                &body,
                                keep_alive,
                                false,
                            )
                        }
                        Err(e) => {
                            let body = serde_json::to_vec(
                                &serde_json::json!({ "ok": false, "error": e }),
                            )
                            .unwrap_or_default();
                            write_response(
                                &mut stream,
                                "400 Bad Request",
                                "application/json; charset=utf-8",
                                "no-store",
                                &body,
                                keep_alive,
                                false,
                            )
                        }
                    }
                }
                "/api/control/audio" => {
                    let Ok(cmd) = serde_json::from_slice::<AudioCmdBody>(&req.body) else {
                        let _ = write_response(
                            &mut stream,
                            "400 Bad Request",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"bad json"}"#,
                            keep_alive,
                            false,
                        );
                        if !keep_alive {
                            return;
                        }
                        continue;
                    };
                    match state.audio_hub.apply(
                        cmd.volume,
                        cmd.mute,
                        cmd.mic_mute,
                        cmd.app_id,
                        cmd.output_id,
                    ) {
                        Ok(audio) => {
                            broadcast_audio(&state, &audio);
                            let body = serde_json::to_vec(
                                &serde_json::json!({ "ok": true, "audio": audio }),
                            )
                            .unwrap_or_default();
                            write_response(
                                &mut stream,
                                "200 OK",
                                "application/json; charset=utf-8",
                                "no-store",
                                &body,
                                keep_alive,
                                false,
                            )
                        }
                        Err(e) => {
                            let body = serde_json::to_vec(
                                &serde_json::json!({ "ok": false, "error": e }),
                            )
                            .unwrap_or_default();
                            write_response(
                                &mut stream,
                                "500 Internal Server Error",
                                "application/json; charset=utf-8",
                                "no-store",
                                &body,
                                keep_alive,
                                false,
                            )
                        }
                    }
                }
                "/api/layout" => {
                    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&req.body) else {
                        let _ = write_response(
                            &mut stream,
                            "400 Bad Request",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"bad json"}"#,
                            keep_alive,
                            false,
                        );
                        if !keep_alive {
                            return;
                        }
                        continue;
                    };
                    if !is_valid_layout_value(&val) {
                        let _ = write_response(
                            &mut stream,
                            "400 Bad Request",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"invalid layout"}"#,
                            keep_alive,
                            false,
                        );
                        if !keep_alive {
                            return;
                        }
                        continue;
                    }
                    let serialized = if val.is_null() {
                        *state.panel_layout.lock().unwrap() = None;
                        let _ = fs::remove_file(&state.layout_path);
                        "null".to_string()
                    } else {
                        let s = serde_json::to_string(&val).unwrap_or_else(|_| "[]".to_string());
                        let _ = fs::write(&state.layout_path, &s);
                        *state.panel_layout.lock().unwrap() = Some(s.clone());
                        s
                    };
                    broadcast_layout(&state, &serialized);
                    write_response(
                        &mut stream,
                        "200 OK",
                        "application/json; charset=utf-8",
                        "no-store",
                        br#"{"ok":true}"#,
                        keep_alive,
                        false,
                    )
                }
                "/api/action" => {
                    let Ok(cmd) = serde_json::from_slice::<ActionCmdBody>(&req.body) else {
                        let _ = write_response(
                            &mut stream,
                            "400 Bad Request",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"bad json"}"#,
                            keep_alive,
                            false,
                        );
                        if !keep_alive {
                            return;
                        }
                        continue;
                    };
                    match execute_system_action(&cmd.action, cmd.scene.as_deref(), &state.obs_hub) {
                        Ok(Some(obs)) => {
                            broadcast_obs(&state, &obs);
                            let body = serde_json::to_vec(
                                &serde_json::json!({ "ok": true, "obs": obs }),
                            )
                            .unwrap_or_default();
                            write_response(
                                &mut stream,
                                "200 OK",
                                "application/json; charset=utf-8",
                                "no-store",
                                &body,
                                keep_alive,
                                false,
                            )
                        }
                        Ok(None) => write_response(
                            &mut stream,
                            "200 OK",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":true}"#,
                            keep_alive,
                            false,
                        ),
                        Err(e) => {
                            let body = serde_json::to_vec(
                                &serde_json::json!({ "ok": false, "error": e }),
                            )
                            .unwrap_or_default();
                            write_response(
                                &mut stream,
                                "400 Bad Request",
                                "application/json; charset=utf-8",
                                "no-store",
                                &body,
                                keep_alive,
                                false,
                            )
                        }
                    }
                }
                "/api/elevate" => {
                    if !is_loopback {
                        write_response(
                            &mut stream,
                            "403 Forbidden",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"elevation allowed from localhost only"}"#,
                            keep_alive,
                            false,
                        )
                    } else {
                        if !state.elevated {
                            let _ = thread::Builder::new().name("elevate".into()).spawn(|| {
                                thread::sleep(Duration::from_millis(120));
                                platform::trigger_elevated_relaunch(false);
                            });
                        }
                        write_response(
                            &mut stream,
                            "200 OK",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":true}"#,
                            keep_alive,
                            false,
                        )
                    }
                }
                _ => write_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    "no-store",
                    b"Not Found",
                    keep_alive,
                    false,
                ),
            };
            if !ok || !keep_alive {
                return;
            }
            continue;
        }

        if req.method != "GET" && !head_only {
            let _ = write_response(
                &mut stream,
                "405 Method Not Allowed",
                "text/plain",
                "no-store",
                b"Method Not Allowed",
                false,
                false,
            );
            return;
        }

        if path == "/api/stream" {
            handle_sse(stream, state);
            return;
        }

        let ok = match path {
            "/api/health" => {
                let (ws_mb, priv_mb) = process_memory_mb();
                let guard = state.live.lock().unwrap();
                let lan_url = current_lan_url(state.port);
                let pair_url = state
                    .auth_token
                    .as_deref()
                    .map(|tok| format!("{lan_url}/?token={tok}"));
                let resp = HealthResponse {
                    ok: true,
                    uptime_sec: state.started_at.elapsed().as_secs(),
                    rss_mb: ws_mb,
                    heap_mb: priv_mb,
                    sse_clients: guard.clients,
                    probe_ok: guard.last_error.is_none() && guard.last_snapshot.is_some(),
                    elevated: state.elevated,
                    pawnio_installed: platform::is_pawnio_installed(),
                    last_error: guard.last_error.clone(),
                    lan_url,
                    port: state.port,
                    auth_enabled: state.auth_token.is_some(),
                    pair_url,
                };
                let body = serde_json::to_vec(&resp).unwrap_or_default();
                write_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    "no-store",
                    &body,
                    keep_alive,
                    head_only,
                )
            }
            "/api/current" => match collect_full_snapshot(&state) {
                Ok(snap) => {
                    {
                        let mut guard = state.live.lock().unwrap();
                        guard.last_snapshot = Some(snap.clone());
                        guard.last_error = None;
                    }
                    let body = serde_json::to_vec(&snap).unwrap_or_default();
                    write_response(
                        &mut stream,
                        "200 OK",
                        "application/json; charset=utf-8",
                        "no-store",
                        &body,
                        keep_alive,
                        head_only,
                    )
                }
                Err(e) => {
                    {
                        let mut guard = state.live.lock().unwrap();
                        guard.last_error = Some(e.clone());
                    }
                    let body =
                        serde_json::to_vec(&serde_json::json!({ "error": e })).unwrap_or_default();
                    write_response(
                        &mut stream,
                        "503 Service Unavailable",
                        "application/json; charset=utf-8",
                        "no-store",
                        &body,
                        keep_alive,
                        head_only,
                    )
                }
            },
            "/api/history" => {
                let range = query
                    .split('&')
                    .filter_map(|kv| kv.split_once('='))
                    .find(|(k, _)| *k == "range")
                    .map(|(_, v)| v)
                    .unwrap_or("24h");
                let mut cache = state.csv_cache.lock().unwrap();
                let hist = get_history(range, &state.history_dir, &mut cache);
                drop(cache);
                let body = serde_json::to_vec(&hist).unwrap_or_default();
                write_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    "no-store",
                    &body,
                    keep_alive,
                    head_only,
                )
            }
            "/api/layout" => {
                let json = state
                    .panel_layout
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or_else(|| "null".to_string());
                write_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    "no-store",
                    json.as_bytes(),
                    keep_alive,
                    head_only,
                )
            }
            "/api/media/thumb" => match state.media_hub.thumbnail() {
                Some(t) => write_response(
                    &mut stream,
                    "200 OK",
                    &t.content_type,
                    "public, max-age=86400, immutable",
                    &t.bytes,
                    keep_alive,
                    head_only,
                ),
                None => write_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    "no-store",
                    b"no thumbnail",
                    keep_alive,
                    head_only,
                ),
            },
            _ => serve_static(
                path,
                state.dist_override.as_deref(),
                &mut stream,
                keep_alive,
                head_only,
            ),
        };
        if !ok || !keep_alive {
            return;
        }
    }
}

fn resolve_data_dir(exe_dir: &Path) -> PathBuf {
    if let Ok(custom) = env::var("SENSR_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed);
            let _ = fs::create_dir_all(&dir);
            return dir;
        }
    }
    platform::default_data_dir(exe_dir)
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("sensr {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--install-autostart") {
        match platform::manage_autostart(true) {
            Ok(()) => {
                println!("Sensr autostart installed.");
                return;
            }
            Err(e) => {
                eprintln!("Failed to install autostart: {e}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--uninstall-autostart") {
        match platform::manage_autostart(false) {
            Ok(()) => {
                println!("Sensr autostart removed.");
                return;
            }
            Err(e) => {
                eprintln!("Failed to remove autostart: {e}");
                std::process::exit(1);
            }
        }
    }

    let elevating = args.iter().any(|a| a == "--elevating");
    let open_on_start = !args.iter().any(|a| a == "--silent" || a == "--no-open");
    let no_auth = args.iter().any(|a| a == "--no-auth");

    let port: u16 = env::var("PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_PORT);

    let Some(_instance_guard) = platform::ensure_single_instance(port, elevating) else {
        return;
    };

    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let dist_override = env::var("SENSR_DIST_DIR")
        .ok()
        .map(PathBuf::from)
        .or_else(|| {
            if EMBEDDED_FILES.is_empty() {
                let d = exe_dir.join("dist");
                if d.exists() {
                    Some(d)
                } else {
                    Some(PathBuf::from("dist"))
                }
            } else {
                None
            }
        });

    let data_dir = resolve_data_dir(&exe_dir);
    let history_dir = data_dir.join("history");
    let _ = fs::create_dir_all(&history_dir);
    let spikes_path = data_dir.join("spikes.json");
    let layout_path = data_dir.join("panel-layout.json");
    let initial_layout = load_saved_layout(&layout_path);
    let auth_token = if no_auth {
        None
    } else {
        Some(load_or_create_auth_token(&data_dir))
    };

    let bind_attempts = if elevating { 30 } else { 1 };
    let mut listener = None;
    for i in 0..bind_attempts {
        match TcpListener::bind((HOST, port)) {
            Ok(l) => {
                listener = Some(l);
                break;
            }
            Err(_) if i + 1 < bind_attempts => thread::sleep(Duration::from_millis(100)),
            Err(_) => break,
        }
    }
    let Some(listener) = listener else {
        platform::open_url(&format!("http://127.0.0.1:{port}"));
        return;
    };

    let elevated = platform::is_elevated();
    let state = Arc::new_cyclic(|weak| {
        let obs_weak = weak.clone();
        AppState {
            started_at: Instant::now(),
            port,
            elevated,
            auth_token: auth_token.clone(),
            dist_override,
            history_dir,
            layout_path,
            panel_layout: Mutex::new(initial_layout),
            probe: Mutex::new(ProbeManager::new(&data_dir)),
            live: Mutex::new(LiveState {
                clients: 0,
                seq: 0,
                last_snapshot: None,
                last_error: None,
                buffer: VecDeque::with_capacity(MAX_LIVE_POINTS),
                last_event_frame: None,
            }),
            cond: Condvar::new(),
            csv_cache: Mutex::new(CsvCache::new()),
            proc_mon: Mutex::new((
                ProcessMonitor::new(),
                CachedProcs {
                    at: None,
                    list: Vec::new(),
                },
            )),
            vol_cache: Mutex::new(VolumeCache::new()),
            spikes: Mutex::new(SpikeTracker::load(spikes_path)),
            rtss: Mutex::new(RtssReader::new()),
            ai_sessions: Mutex::new(AiSessionScanner::new()),
            audio_hub: AudioHub::spawn(),
            media_hub: MediaHub::spawn(),
            obs_hub: ObsHub::spawn(data_dir.clone(), move |obs| {
                if let Some(st) = obs_weak.upgrade() {
                    broadcast_obs(&st, &obs);
                }
            }),
        }
    });

    spawn_poller(Arc::clone(&state));

    // Trim cold WinRT/COM startup pages once after boot
    let _ = thread::Builder::new()
        .name("trimmer".into())
        .stack_size(64 * 1024)
        .spawn(|| {
            thread::sleep(Duration::from_secs(4));
            trim_working_set();
        });

    // HTTP accept loop in background thread with bounded concurrent client threads
    struct ConnGuard(Arc<AtomicUsize>);
    impl Drop for ConnGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::AcqRel);
        }
    }
    let active_conns = Arc::new(AtomicUsize::new(0));
    let http_state = Arc::clone(&state);
    let _ = thread::Builder::new()
        .name("http-server".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            for incoming in listener.incoming().flatten() {
                let mut acquired = false;
                let mut cur = active_conns.load(Ordering::Acquire);
                while cur < MAX_CONCURRENT_CONNS {
                    match active_conns.compare_exchange_weak(
                        cur,
                        cur + 1,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    ) {
                        Ok(_) => {
                            acquired = true;
                            break;
                        }
                        Err(actual) => cur = actual,
                    }
                }
                if !acquired {
                    drop(incoming);
                    continue;
                }
                let guard = ConnGuard(Arc::clone(&active_conns));
                let st = Arc::clone(&http_state);
                let _ = thread::Builder::new()
                    .stack_size(128 * 1024)
                    .spawn(move || {
                        let _guard = guard;
                        handle_client(incoming, st);
                    });
            }
        });

    platform::run_main_loop(port, current_lan_url, auth_token, open_on_start);
}

#[cfg(test)]
mod auth_tests {
    use super::*;

    #[test]
    fn constant_time_eq_works() {
        assert!(ct_eq(b"abcdef0123456789", b"abcdef0123456789"));
        assert!(!ct_eq(b"abcdef0123456789", b"abcdef0123456780"));
        assert!(!ct_eq(b"short", b"longer"));
    }

    #[test]
    fn extracts_cookie_and_bearer_without_utf8_panic() {
        let mut h = HashMap::new();
        h.insert("cookie".into(), "foo=bar; sensr_auth=deadbeef1234; baz=1".into());
        assert_eq!(extract_cookie(&h, "sensr_auth"), Some("deadbeef1234"));
        assert!(is_token_authorized(&h, "deadbeef1234"));
        assert!(!is_token_authorized(&h, "wrongtoken00"));

        let mut hb = HashMap::new();
        hb.insert("authorization".into(), "Bearer cafebabe99".into());
        assert_eq!(extract_bearer(&hb), Some("cafebabe99"));
        assert!(is_token_authorized(&hb, "cafebabe99"));
        assert!(!is_token_authorized(&hb, "other"));

        // Non-ASCII UTF-8 boundary regression: byte 7 lands mid-codepoint in "aaaaaaé"
        for hostile in ["aaaaaaé", "éééééééé", "Bearer\u{00e9}tok", "🔒🔒🔒🔒"] {
            let mut bad = HashMap::new();
            bad.insert("authorization".into(), hostile.into());
            assert_eq!(extract_bearer(&bad), None);
            assert!(!is_token_authorized(&bad, "deadbeef1234"));
            assert_eq!(url_authority(hostile), None);
        }
        assert_eq!(url_authority("http://127.0.0.1:3845/path"), Some("127.0.0.1:3845"));
        assert_eq!(url_authority("HTTPS://localhost:3845"), Some("localhost:3845"));
    }

    #[test]
    fn host_allowlist_blocks_dns_rebinding() {
        // Allowed local & LAN hosts
        assert!(is_allowed_host("127.0.0.1:3845", 3845));
        assert!(is_allowed_host("localhost:3845", 3845));
        assert!(is_allowed_host("LOCALHOST:3845", 3845));
        assert!(is_allowed_host("[::1]:3845", 3845));
        assert!(is_allowed_host("192.168.1.71:3845", 3845));
        assert!(is_allowed_host("10.0.0.5:3845", 3845));
        assert!(is_allowed_host("100.64.1.2:3845", 3845));
        assert!(is_allowed_host("localhost", 80));

        // Blocked DNS rebinding domains, public IPs, wrong ports, malformed
        assert!(!is_allowed_host("evil.com:3845", 3845));
        assert!(!is_allowed_host("127.0.0.1.evil.com:3845", 3845));
        assert!(!is_allowed_host("1.2.3.4:3845", 3845));
        assert!(!is_allowed_host("127.0.0.1:9999", 3845));
        assert!(!is_allowed_host("127.0.0.1", 3845));
        assert!(!is_allowed_host("", 3845));
        assert!(!is_allowed_host("evilé.com:3845", 3845));
    }

    #[test]
    fn csrf_guard_blocks_cross_origin_and_allows_same_origin() {
        let mut same = HashMap::new();
        same.insert("host".into(), "192.168.1.42:3845".into());
        same.insert("origin".into(), "http://192.168.1.42:3845".into());
        same.insert("sec-fetch-site".into(), "same-origin".into());
        assert!(is_same_origin_post(&same));

        let mut evil = HashMap::new();
        evil.insert("host".into(), "127.0.0.1:3845".into());
        evil.insert("origin".into(), "https://evil.example".into());
        evil.insert("sec-fetch-site".into(), "cross-site".into());
        assert!(!is_same_origin_post(&evil));

        let mut null_orig = HashMap::new();
        null_orig.insert("host".into(), "127.0.0.1:3845".into());
        null_orig.insert("origin".into(), "null".into());
        assert!(!is_same_origin_post(&null_orig));

        let mut sfs_cross = HashMap::new();
        sfs_cross.insert("host".into(), "127.0.0.1:3845".into());
        sfs_cross.insert("sec-fetch-site".into(), "cross-site".into());
        assert!(!is_same_origin_post(&sfs_cross));

        let mut cli = HashMap::new();
        cli.insert("host".into(), "127.0.0.1:3845".into());
        assert!(is_same_origin_post(&cli));
    }

    #[test]
    fn tcp_integration_hostile_requests_do_not_panic_or_bypass() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let token = "0123456789abcdef0123456789abcdef";

        let server = thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut carry = Vec::new();
                let req = read_http_request(&mut stream, &mut carry).expect("parse req");
                let (path, query) = req.target.split_once('?').unwrap_or((&req.target, ""));
                // Simulate non-loopback on test 1 (hostile UTF-8 bearer), loopback on tests 2-4
                let is_loopback = !req.headers.contains_key("x-sim-lan");
                match evaluate_request_gate(
                    &req.method,
                    path,
                    query,
                    &req.headers,
                    is_loopback,
                    port,
                    Some(token),
                ) {
                    GateOutcome::Reject {
                        status,
                        content_type,
                        extra_headers,
                        body,
                    } => {
                        let _ = write_response_with_headers(
                            &mut stream,
                            status,
                            content_type,
                            "no-store",
                            extra_headers,
                            body,
                            false,
                            false,
                        );
                    }
                    GateOutcome::Allow => {
                        let _ = write_response(
                            &mut stream,
                            "200 OK",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":true}"#,
                            false,
                            false,
                        );
                    }
                    GateOutcome::PairRedirect(_) => {
                        let _ = write_response(
                            &mut stream,
                            "302 Found",
                            "text/plain",
                            "no-store",
                            b"",
                            false,
                            false,
                        );
                    }
                }
            }
        });

        let send_raw = |raw: &str| -> String {
            let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
            s.write_all(raw.as_bytes()).expect("write");
            let mut resp = String::new();
            s.read_to_string(&mut resp).expect("read");
            resp
        };

        // 1. Unauthenticated LAN UTF-8 mid-char Authorization header -> must NOT panic, returns 401
        let r1 = send_raw(&format!(
            "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Sim-Lan: 1\r\nAuthorization: aaaaaaé\r\nConnection: close\r\n\r\n"
        ));
        assert!(r1.starts_with("HTTP/1.1 401 Unauthorized"), "r1={r1}");

        // 2. DNS rebinding attack from loopback with evil.com Host & matching Origin -> 403
        let r2 = send_raw(&format!(
            "POST /api/action HTTP/1.1\r\nHost: evil.com:{port}\r\nOrigin: http://evil.com:{port}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        ));
        assert!(r2.starts_with("HTTP/1.1 403 Forbidden"), "r2={r2}");

        // 3. Hostile non-ASCII UTF-8 Origin on loopback POST -> must NOT panic, returns 403
        let r3 = send_raw(&format!(
            "POST /api/action HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: éééééééé\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        ));
        assert!(r3.starts_with("HTTP/1.1 403 Forbidden"), "r3={r3}");

        // 4. Cross-site GET /api/health from loopback browser -> 403
        let r4 = send_raw(&format!(
            "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\nConnection: close\r\n\r\n"
        ));
        assert!(r4.starts_with("HTTP/1.1 403 Forbidden"), "r4={r4}");

        server.join().expect("server thread finished cleanly without panic");
    }

    #[test]
    fn auth_token_generates_and_persists() {
        let dir = env::temp_dir().join(format!(
            "sensr_auth_test_{}_{}",
            std::process::id(),
            now_unix_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        let t1 = load_or_create_auth_token(&dir);
        assert_eq!(t1.len(), 32);
        assert!(t1.bytes().all(|b| b.is_ascii_hexdigit()));
        let t2 = load_or_create_auth_token(&dir);
        assert_eq!(t1, t2);
        let _ = fs::remove_dir_all(&dir);
    }
}
