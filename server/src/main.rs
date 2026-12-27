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
    detect_lan_ip, get_foreground_app, get_ram_stats, local_hostname, local_ymd_hms_to_unix_ms,
    now_unix_ms, process_memory_mb, round1, today_ymd_string, AudioHub, AudioState, DiskVolume,
    MediaHub, MediaState, ProbeManager, ProcEntry, ProcessMonitor, RamStats, RtssInfo, RtssReader,
    SpikeEvent, SpikeTracker, VolumeCache,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

const HOST: &str = "0.0.0.0";
const DEFAULT_PORT: u16 = 3845;
const MAX_LIVE_POINTS: usize = 300;
const MAX_SSE_RING_EVENTS: usize = 32;
const MAX_LOOPBACK_CONNS: usize = 32;
const MAX_LAN_CONNS: usize = 32;
const MAX_LAN_CONNS_PER_IP: usize = 8;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 64 * 1024;
const PAIR_CODE_TTL_SECS: u64 = 300;
const MAX_PENDING_PAIR_CODES: usize = 8;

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

fn parse_csv_file_unlocked(path: &Path, cache: &Mutex<CsvCache>) -> Vec<ChartPoint> {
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

    {
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        c.last_used = Instant::now();
        if let Some(hit) = c.entries.get(path) {
            if hit.mtime_secs == mtime_secs && hit.size == size {
                return hit.rows.clone();
            }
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

    {
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        c.last_used = Instant::now();
        if c.entries.len() >= 32 {
            c.entries.clear();
        }
        c.entries.insert(
            path.to_path_buf(),
            CachedCsv {
                mtime_secs,
                size,
                rows: rows.clone(),
            },
        );
    }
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

fn get_history(range_key: &str, history_dir: &Path, cache: &Mutex<CsvCache>) -> HistoryResponse {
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
        for row in parse_csv_file_unlocked(&p, cache) {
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
    last_full_at: Option<Instant>,
    last_error: Option<String>,
    buffer: VecDeque<ChartPoint>,
    events: VecDeque<(u64, Arc<String>)>,
}

impl LiveState {
    fn push_event(&mut self, frame: String) {
        self.seq += 1;
        self.events.push_back((self.seq, Arc::new(frame)));
        while self.events.len() > MAX_SSE_RING_EVENTS {
            self.events.pop_front();
        }
    }
}

struct CachedProcs {
    at: Option<Instant>,
    list: Vec<ProcEntry>,
}

struct AppState {
    started_at: Instant,
    port: u16,
    elevated: bool,
    elevating_in_flight: AtomicBool,
    local_host: Option<String>,
    auth: Arc<AuthManager>,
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

fn widget_min_spans(id: &str) -> Option<(i64, i64)> {
    match id {
        "cpu" | "gpu" | "fps" | "clock" | "ram" | "network" | "fans" => Some((1, 1)),
        "system" | "chart" | "procs" | "deck" | "mixer" | "actions" | "ai" | "disks" | "spikes" => {
            Some((2, 1))
        }
        _ => None,
    }
}

fn json_exact_i64(val: &serde_json::Value) -> Option<i64> {
    val.as_i64()
}

fn is_valid_layout_items(items: &[serde_json::Value]) -> bool {
    if items.len() > 16 {
        return false;
    }
    let mut seen: HashSet<&str> = HashSet::with_capacity(items.len());
    let mut rects: Vec<(i64, i64, i64, i64)> = Vec::with_capacity(items.len());
    for item in items {
        let Some(obj) = item.as_object() else {
            return false;
        };
        let Some(id) = obj.get("id").and_then(|v| v.as_str()) else {
            return false;
        };
        let Some((min_col, min_row)) = widget_min_spans(id) else {
            return false;
        };
        if !seen.insert(id) {
            return false;
        }
        let Some(col) = obj.get("col").and_then(json_exact_i64) else {
            return false;
        };
        let Some(row) = obj.get("row").and_then(json_exact_i64) else {
            return false;
        };
        let Some(col_span) = obj.get("colSpan").and_then(json_exact_i64) else {
            return false;
        };
        let Some(row_span) = obj.get("rowSpan").and_then(json_exact_i64) else {
            return false;
        };
        if col < 1
            || row < 1
            || col_span < min_col
            || row_span < min_row
            || col.checked_add(col_span).map(|e| e - 1 > 12).unwrap_or(true)
            || row.checked_add(row_span).map(|e| e - 1 > 6).unwrap_or(true)
        {
            return false;
        }
        for &(oc, or_, ocs, ors) in &rects {
            if col < oc + ocs && col + col_span > oc && row < or_ + ors && row + row_span > or_ {
                return false;
            }
        }
        rects.push((col, row, col_span, row_span));
    }
    true
}

fn is_valid_layout_value(val: &serde_json::Value) -> bool {
    match val {
        serde_json::Value::Null => true,
        serde_json::Value::Array(arr) => is_valid_layout_items(arr),
        serde_json::Value::Object(map) => {
            let Some(pages) = map.get("pages").and_then(|p| p.as_array()) else {
                return false;
            };
            if pages.is_empty() || pages.len() > 12 {
                return false;
            }
            let mut seen_pages: HashSet<String> = HashSet::with_capacity(pages.len());
            for (i, page) in pages.iter().enumerate() {
                let Some(pobj) = page.as_object() else {
                    return false;
                };
                let raw_id = pobj
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .unwrap_or("");
                let resolved_id = if !raw_id.is_empty() && !seen_pages.contains(raw_id) {
                    raw_id.to_string()
                } else {
                    format!("page-{}", i + 1)
                };
                if !seen_pages.insert(resolved_id) {
                    return false;
                }
                let Some(items) = pobj.get("items").and_then(|v| v.as_array()) else {
                    return false;
                };
                if !is_valid_layout_items(items) {
                    return false;
                }
            }
            true
        }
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

pub(crate) fn write_file_atomic(path: &Path, content: &[u8]) -> std::io::Result<()> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sensr".to_string());
    let tmp = path.with_file_name(format!(".{fname}.{}.{seq}.tmp", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(content)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        use windows::core::PCWSTR;
        let src_w: Vec<u16> = tmp
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_w: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let res = unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if let Err(e) = res {
            let _ = fs::remove_file(&tmp);
            return Err(std::io::Error::other(format!("MoveFileExW failed: {e}")));
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }
}

fn broadcast_layout(state: &AppState, layout_json: &str) {
    let frame = format!("event: layout\ndata: {layout_json}\n\n");
    let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
    guard.push_event(frame);
    state.cond.notify_all();
}

fn broadcast_audio(state: &AppState, audio: &AudioState) {
    let frame = format!(
        "event: audio\ndata: {}\n\n",
        serde_json::to_string(audio).unwrap_or_default()
    );
    let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref mut snap) = guard.last_snapshot {
        snap.audio = audio.clone();
    }
    guard.push_event(frame);
    state.cond.notify_all();
}

fn broadcast_media(state: &AppState, media: &MediaState) {
    let frame = format!(
        "event: media\ndata: {}\n\n",
        serde_json::to_string(media).unwrap_or_default()
    );
    let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref mut snap) = guard.last_snapshot {
        snap.media = media.clone();
    }
    guard.push_event(frame);
    state.cond.notify_all();
}

fn broadcast_obs(state: &AppState, obs: &ObsState) {
    let frame = format!(
        "event: obs\ndata: {}\n\n",
        serde_json::to_string(obs).unwrap_or_default()
    );
    let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref mut snap) = guard.last_snapshot {
        snap.obs = obs.clone();
    }
    guard.push_event(frame);
    state.cond.notify_all();
}

fn collect_full_snapshot(state: &AppState, full_collect: bool) -> Result<Snapshot, String> {
    let reading = state.probe.lock().unwrap_or_else(|e| e.into_inner()).poll()?;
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

    let cpu_tctl = find_cpu_temp(&flat).and_then(|s| s.value);
    let cpu_pwr = find_cpu_power(&flat).and_then(|s| s.value).map(round1);
    let cpu_load = find_cpu_load(&flat).and_then(|s| s.value).map(round1);

    // When idle (no connected viewers), skip process/AI/audio/media/OBS polling unless a >=70C spike occurs
    let need_procs = full_collect || cpu_tctl.map(|t| t >= 70.0).unwrap_or(false);
    let top_procs = if need_procs {
        let mut pm = state.proc_mon.lock().unwrap_or_else(|e| e.into_inner());
        let stale = pm.1.at.map(|t| t.elapsed().as_secs() >= 2).unwrap_or(true);
        if stale {
            let list = pm.0.sample(25);
            pm.1.at = Some(Instant::now());
            pm.1.list = list;
        }
        pm.1.list.clone()
    } else {
        Vec::new()
    };

    let (volumes, audio, media, foreground_app, rtss, obs, ai_sessions) = if full_collect {
        let volumes = state.vol_cache.lock().unwrap_or_else(|e| e.into_inner()).get();
        let audio = state.audio_hub.snapshot();
        let media = state.media_hub.snapshot();
        let foreground_app = get_foreground_app();
        let rtss = state
            .rtss
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sample(foreground_app.as_deref());
        let obs = state.obs_hub.snapshot();
        let ai_sessions = state
            .ai_sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&top_procs);
        (volumes, audio, media, foreground_app, rtss, obs, ai_sessions)
    } else {
        (
            Vec::new(),
            AudioState::default(),
            MediaState::default(),
            None,
            RtssInfo::default(),
            ObsState::default(),
            Vec::new(),
        )
    };

    let recent_spikes = {
        let mut st = state.spikes.lock().unwrap_or_else(|e| e.into_inner());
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
        .spawn(move || {
            let mut last_cache_evict = Instant::now();
            let mut last_history_write = Instant::now() - Duration::from_secs(10);
            let mut first_tick = true;
            loop {
                let tick_start = Instant::now();
                let clients_before = state
                    .live
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clients;
                let full_collect = first_tick || clients_before > 0;
                let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    collect_full_snapshot(&state, full_collect)
                })) {
                    Ok(r) => r,
                    Err(_) => Err("internal sensor collector error".to_string()),
                };

                let mut history_pt_to_write: Option<ChartPoint> = None;
                let has_clients;
                {
                    let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
                    has_clients = guard.clients > 0;
                    match res {
                        Ok(snap) => {
                            first_tick = false;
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
                                history_pt_to_write = Some(pt.clone());
                                last_history_write = Instant::now();
                            }
                            if full_collect {
                                if has_clients {
                                    let payload =
                                        serde_json::json!({ "snapshot": &snap, "point": &pt });
                                    guard.push_event(format!("event: tick\ndata: {payload}\n\n"));
                                } else {
                                    guard.seq += 1;
                                }
                                guard.last_snapshot = Some(snap);
                                guard.last_full_at = Some(Instant::now());
                            } else {
                                // Idle hardware-only tick: update hardware/spike metrics without blanking cached UI state
                                if let Some(ref mut prev) = guard.last_snapshot {
                                    prev.ts = snap.ts;
                                    prev.hardware = snap.hardware;
                                    prev.cpu = snap.cpu;
                                    prev.gpu = snap.gpu;
                                    prev.ram = snap.ram;
                                    prev.network = snap.network;
                                    prev.memory = snap.memory;
                                    prev.drives = snap.drives;
                                    prev.fans = snap.fans;
                                    prev.mobo = snap.mobo;
                                    prev.sensors = snap.sensors;
                                    prev.spikes = snap.spikes;
                                    prev.alerts = snap.alerts;
                                } else {
                                    guard.last_snapshot = Some(snap);
                                }
                                guard.seq += 1;
                            }
                            guard.last_error = None;
                        }
                        Err(e) => {
                            if has_clients {
                                let payload = serde_json::json!({ "ok": false, "error": &e });
                                guard.push_event(format!("event: status\ndata: {payload}\n\n"));
                            } else {
                                guard.seq += 1;
                            }
                            guard.last_error = Some(e);
                        }
                    }
                    state.cond.notify_all();
                }

                // Perform disk history append OUTSIDE state.live lock
                if let Some(pt) = history_pt_to_write {
                    append_history_point(&state.history_dir, &pt);
                }

                // Evict idle CSV cache strictly on 60s wall clock (not poller tick count)
                if last_cache_evict.elapsed() >= Duration::from_secs(60) {
                    state
                        .csv_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .evict_if_idle();
                    last_cache_evict = Instant::now();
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
                        let guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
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
<p>Scanning redeems a one-time 5-minute code and sets a local HttpOnly cookie automatically.</p>
<details>
<summary>Enter pairing code or token manually</summary>
<form method="post" action="/api/pair">
<input name="token" placeholder="32-char pair code or auth.token" autocomplete="off" spellcheck="false" required>
<button type="submit">Pair</button>
</form>
</details>
</main>
</body>
</html>"#;

#[cfg(target_os = "windows")]
pub fn fill_random_bytes(buf: &mut [u8]) -> Result<(), String> {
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
pub fn fill_random_bytes(buf: &mut [u8]) -> Result<(), String> {
    let mut f = fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
    f.read_exact(buf).map_err(|e| e.to_string())
}

fn generate_hex_128() -> String {
    let mut bytes = [0u8; 16];
    fill_random_bytes(&mut bytes).expect("OS CSPRNG unavailable");
    let mut token = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut token, "{b:02x}");
    }
    token
}

fn persist_auth_token(data_dir: &Path, token: &str) -> std::io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let path = data_dir.join("auth.token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        static AUTH_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = AUTH_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = data_dir.join(format!(".auth.token.{}.{seq}.tmp", std::process::id()));
        let write_res = (|| -> std::io::Result<()> {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(token.as_bytes())?;
            f.write_all(b"\n")?;
            f.sync_all()?;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        write_file_atomic(&path, format!("{token}\n").as_bytes())
    }
}

fn load_or_create_auth_token(data_dir: &Path) -> String {
    let path = data_dir.join("auth.token");
    if let Ok(raw) = fs::read_to_string(&path) {
        let trimmed = raw.trim();
        if (32..=128).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return trimmed.to_ascii_lowercase();
        }
    }
    let token = generate_hex_128();
    let _ = persist_auth_token(data_dir, &token);
    token
}

struct AuthInner {
    session_token: String,
    pending_codes: Vec<(String, Instant)>,
}

pub struct AuthManager {
    data_dir: PathBuf,
    enabled: bool,
    generation: AtomicU64,
    on_rotate: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    inner: Mutex<AuthInner>,
}

impl AuthManager {
    pub fn new(data_dir: PathBuf, enabled: bool) -> Self {
        let session_token = if enabled {
            load_or_create_auth_token(&data_dir)
        } else {
            String::new()
        };
        Self {
            data_dir,
            enabled,
            generation: AtomicU64::new(1),
            on_rotate: Mutex::new(None),
            inner: Mutex::new(AuthInner {
                session_token,
                pending_codes: Vec::new(),
            }),
        }
    }

    pub fn set_on_rotate<F: Fn() + Send + Sync + 'static>(&self, cb: F) {
        *self.on_rotate.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(cb));
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn verify_session_token(&self, candidate: &str) -> Option<u64> {
        if !self.enabled {
            return Some(self.generation.load(Ordering::Acquire));
        }
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if ct_eq(candidate.as_bytes(), guard.session_token.as_bytes()) {
            Some(self.generation.load(Ordering::Relaxed))
        } else {
            None
        }
    }

    pub fn mint_pair_code(&self) -> Option<(String, u64)> {
        if !self.enabled {
            return None;
        }
        let code = generate_hex_128();
        let expires = Instant::now() + Duration::from_secs(PAIR_CODE_TTL_SECS);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        guard.pending_codes.retain(|(_, exp)| *exp > now);
        while guard.pending_codes.len() >= MAX_PENDING_PAIR_CODES {
            guard.pending_codes.remove(0);
        }
        guard.pending_codes.push((code.clone(), expires));
        Some((code, PAIR_CODE_TTL_SECS))
    }

    pub fn redeem_pair_code(&self, candidate: &str) -> Option<String> {
        if !self.enabled || candidate.is_empty() {
            return None;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        guard.pending_codes.retain(|(_, exp)| *exp > now);
        // Constant-time scan over all active codes (no early exit leak)
        let mut matched_idx: Option<usize> = None;
        for (i, (code, _)) in guard.pending_codes.iter().enumerate() {
            if ct_eq(candidate.as_bytes(), code.as_bytes()) {
                matched_idx = Some(i);
            }
        }
        if let Some(idx) = matched_idx {
            guard.pending_codes.remove(idx);
            Some(guard.session_token.clone())
        } else {
            None
        }
    }

    pub fn redeem_pair_or_master(&self, candidate: &str) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(tok) = self.redeem_pair_code(trimmed) {
            return Some(tok);
        }
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if ct_eq(trimmed.as_bytes(), guard.session_token.as_bytes()) {
            Some(guard.session_token.clone())
        } else {
            None
        }
    }

    pub fn rotate_session_token(&self) -> Result<Option<String>, String> {
        if !self.enabled {
            return Ok(None);
        }
        let new_tok = generate_hex_128();
        // Fail-closed: persist new token to disk BEFORE swapping in-memory state so a write error
        // never lies about revocation while leaving the old token active on disk after restart.
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            persist_auth_token(&self.data_dir, &new_tok)
                .map_err(|e| format!("failed to persist rotated auth token: {e}"))?;
            guard.session_token = new_tok.clone();
            guard.pending_codes.clear();
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
        if let Some(cb) = self.on_rotate.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            cb();
        }
        Ok(Some(new_tok))
    }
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
        let tok = raw[7..].trim();
        if !tok.is_empty() {
            return Some(tok);
        }
    }
    None
}

fn is_token_authorized(headers: &HashMap<String, String>, auth: &AuthManager) -> Option<u64> {
    if let Some(cookie) = extract_cookie(headers, "sensr_auth") {
        if let Some(tok_gen) = auth.verify_session_token(cookie) {
            return Some(tok_gen);
        }
    }
    if let Some(bearer) = extract_bearer(headers) {
        if let Some(tok_gen) = auth.verify_session_token(bearer) {
            return Some(tok_gen);
        }
    }
    None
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

fn is_local_or_lan_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let oct = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || (oct[0] == 100 && (oct[1] & 0xC0) == 64) // CGNAT / Tailscale
}

/// Strict Host allowlist matching our IPv4 `0.0.0.0:<port>` listener:
/// permits `localhost`, the PC's own OS hostname (`<host>` / `<host>.local`), and local/LAN IPv4 literals.
fn is_allowed_host(host_header: &str, expected_port: u16, local_host: Option<&str>) -> bool {
    let raw = host_header.trim();
    if raw.is_empty() || !raw.is_ascii() {
        return false;
    }

    let (host_part, port_part) = if let Some((h, p)) = raw.split_once(':') {
        if p.contains(':') {
            return false;
        }
        (h, Some(p))
    } else {
        (raw, None)
    };

    match port_part {
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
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
    if let Some(own) = local_host {
        if host_part.eq_ignore_ascii_case(own) {
            return true;
        }
        if let Some(prefix) = host_part.strip_suffix(".local").or_else(|| {
            if host_part.len() > 6 && host_part.as_bytes()[host_part.len() - 6..].eq_ignore_ascii_case(b".local") {
                Some(&host_part[..host_part.len() - 6])
            } else {
                None
            }
        }) {
            if prefix.eq_ignore_ascii_case(own) {
                return true;
            }
        }
    }
    host_part
        .parse::<std::net::Ipv4Addr>()
        .map(is_local_or_lan_ipv4)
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

fn is_json_content_type(headers: &HashMap<String, String>) -> bool {
    let Some(ct) = headers.get("content-type") else {
        return false;
    };
    let media_type = ct.split(';').next().unwrap_or("").trim();
    media_type.eq_ignore_ascii_case("application/json")
}

fn has_sensr_csrf_header(headers: &HashMap<String, String>) -> bool {
    headers
        .get("x-sensr-requested")
        .map(|v| v.trim() == "1")
        .unwrap_or(false)
}

fn parse_form_token(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    for kv in text.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            if k == "token" {
                let cleaned = v.trim();
                if cleaned.is_ascii() && (32..=128).contains(&cleaned.len()) {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

enum GateOutcome {
    Allow(u64),
    AllowPublicPairPost,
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
    local_host: Option<&str>,
    auth: &AuthManager,
) -> GateOutcome {
    // 1. Strict Host allowlist blocks DNS rebinding before any trust decision
    match headers.get("host") {
        None => {
            return GateOutcome::Reject {
                status: "400 Bad Request",
                content_type: "application/json; charset=utf-8",
                extra_headers: "",
                body: br#"{"ok":false,"error":"missing host header"}"#,
            };
        }
        Some(host) if !is_allowed_host(host, expected_port, local_host) => {
            return GateOutcome::Reject {
                status: "403 Forbidden",
                content_type: "application/json; charset=utf-8",
                extra_headers: "",
                body: br#"{"ok":false,"error":"disallowed host header"}"#,
            };
        }
        Some(_) => {}
    }

    // 2. One-time QR pairing link redemption: GET /?pair=<code>
    if (method == "GET" || method == "HEAD") && path == "/" && auth.is_enabled() {
        if let Some(provided) = query_param(query, "pair") {
            if let Some(session_tok) = auth.redeem_pair_code(provided) {
                return GateOutcome::PairRedirect(session_tok);
            }
        }
    }

    // 3. Manual POST /api/pair form submission from PAIRING_REQUIRED_HTML (CSRF-protected)
    if method == "POST" && path == "/api/pair" {
        if !is_same_origin_post(headers) {
            return GateOutcome::Reject {
                status: "403 Forbidden",
                content_type: "application/json; charset=utf-8",
                extra_headers: "",
                body: br#"{"ok":false,"error":"cross-origin request blocked"}"#,
            };
        }
        return GateOutcome::AllowPublicPairPost;
    }

    // 4. Auth gate for non-loopback peers (captures exact token generation atomically under inner lock)
    let auth_gen = if !auth.is_enabled() || is_loopback {
        auth.generation()
    } else if let Some(tok_gen) = is_token_authorized(headers, auth) {
        tok_gen
    } else {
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
    };

    // 5. Block cross-site browser requests to all /api/* routes (including GET /api/health & SSE)
    if path.starts_with("/api/") && is_cross_site_fetch(headers) {
        return GateOutcome::Reject {
            status: "403 Forbidden",
            content_type: "application/json; charset=utf-8",
            extra_headers: "",
            body: br#"{"ok":false,"error":"cross-site request blocked"}"#,
        };
    }

    // 6. POST CSRF checks: same-origin + strict JSON Content-Type (or custom header on /api/elevate)
    if method == "POST" {
        if !is_same_origin_post(headers) {
            return GateOutcome::Reject {
                status: "403 Forbidden",
                content_type: "application/json; charset=utf-8",
                extra_headers: "",
                body: br#"{"ok":false,"error":"cross-origin request blocked"}"#,
            };
        }
        let content_ok = if path == "/api/elevate" {
            has_sensr_csrf_header(headers) || is_json_content_type(headers)
        } else {
            is_json_content_type(headers)
        };
        if !content_ok {
            return GateOutcome::Reject {
                status: "415 Unsupported Media Type",
                content_type: "application/json; charset=utf-8",
                extra_headers: "",
                body: br#"{"ok":false,"error":"application/json content-type required"}"#,
            };
        }
    }

    GateOutcome::Allow(auth_gen)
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
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: frame-ancestors 'none'\r\n{extra_headers}{conn}\r\n\r\n",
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

fn is_windows_reserved_device(segment: &str) -> bool {
    let base = segment.split('.').next().unwrap_or(segment).trim();
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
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
            Component::Normal(p) => {
                let s = p.to_string_lossy();
                if is_windows_reserved_device(&s) {
                    return write_response(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        "no-store",
                        b"Forbidden",
                        false,
                        head_only,
                    );
                }
                rel.push(p);
            }
            Component::CurDir => {}
            _ => {
                return write_response(
                    stream,
                    "403 Forbidden",
                    "text/plain",
                    "no-store",
                    b"Forbidden",
                    false,
                    head_only,
                );
            }
        }
    }

    let rel_unix = rel.to_string_lossy().replace('\\', "/");

    // 1. Explicit dev override via SENSR_DIST_DIR (canonicalized to block symlink escapes)
    if let Some(dir) = dist_override {
        if let Ok(canon_dir) = fs::canonicalize(dir) {
            let candidate = canon_dir.join(&rel);
            let resolved = fs::canonicalize(&candidate)
                .ok()
                .filter(|p| p.starts_with(&canon_dir) && p.is_file());
            let (file_path, is_asset) = match resolved {
                Some(p) => (p, rel_unix.starts_with("assets/")),
                None => (canon_dir.join("index.html"), false),
            };
            if let Ok(canon_final) = fs::canonicalize(&file_path) {
                if canon_final.starts_with(&canon_dir) {
                    if let Ok(bytes) = fs::read(&canon_final) {
                        let ext = canon_final
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let cache = if is_asset {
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
            }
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

fn build_sse_init_frames(guard: &LiveState, layout_json: &str) -> String {
    let mut out = String::new();
    if let Some(ref snap) = guard.last_snapshot {
        let buf: Vec<&ChartPoint> = guard.buffer.iter().collect();
        let payload = serde_json::json!({ "snapshot": snap, "buffer": buf });
        let _ = std::fmt::Write::write_fmt(&mut out, format_args!("event: init\ndata: {payload}\n\n"));
    }
    let _ = std::fmt::Write::write_fmt(&mut out, format_args!("event: layout\ndata: {layout_json}\n\n"));
    out
}

fn handle_sse(mut stream: TcpStream, state: Arc<AppState>, is_loopback: bool, initial_gen: u64) {
    if !is_loopback && state.auth.generation() != initial_gen {
        return;
    }
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n\r\n: connected\n\n";
    if stream.write_all(hdr.as_bytes()).is_err() {
        return;
    }

    let init_layout = state
        .panel_layout
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(|| "null".to_string());
    // Build initial SSE frames under lock, then drop lock BEFORE blocking network write
    let (mut seen_seq, init_bytes) = {
        let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
        guard.clients += 1;
        let seq = guard.seq;
        let out = build_sse_init_frames(&guard, &init_layout);
        state.cond.notify_all();
        (seq, out)
    };
    if (!is_loopback && state.auth.generation() != initial_gen)
        || stream.write_all(init_bytes.as_bytes()).is_err()
    {
        let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
        guard.clients = guard.clients.saturating_sub(1);
        return;
    }

    loop {
        if !is_loopback && state.auth.generation() != initial_gen {
            break;
        }
        let pending_frames: Vec<Arc<String>> = {
            let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
            while guard.seq == seen_seq
                && (is_loopback || state.auth.generation() == initial_gen)
            {
                let (g, timeout) = state
                    .cond
                    .wait_timeout(guard, Duration::from_secs(15))
                    .unwrap_or_else(|e| e.into_inner());
                guard = g;
                if timeout.timed_out() {
                    break;
                }
            }
            if !is_loopback && state.auth.generation() != initial_gen {
                break;
            }
            if guard.seq != seen_seq {
                let oldest = guard.events.front().map(|(s, _)| *s).unwrap_or(guard.seq);
                if seen_seq + 1 < oldest {
                    // Client lagged past ring buffer capacity: rebuild full init + layout resync
                    let cur_layout = state
                        .panel_layout
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        .unwrap_or_else(|| "null".to_string());
                    seen_seq = guard.seq;
                    vec![Arc::new(build_sse_init_frames(&guard, &cur_layout))]
                } else {
                    let mut batch = Vec::new();
                    for (seq, frame) in &guard.events {
                        if *seq > seen_seq {
                            batch.push(Arc::clone(frame));
                        }
                    }
                    seen_seq = guard.seq;
                    batch
                }
            } else {
                vec![Arc::new(": keepalive\n\n".to_string())]
            }
        };

        if !is_loopback && state.auth.generation() != initial_gen {
            break;
        }
        let mut failed = false;
        for frame in pending_frames {
            if stream.write_all(frame.as_bytes()).is_err() {
                failed = true;
                break;
            }
        }
        if failed {
            break;
        }
    }

    let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
    guard.clients = guard.clients.saturating_sub(1);
}

struct ParsedHeaders {
    method: String,
    target: String,
    http_10: bool,
    headers: HashMap<String, String>,
    content_len: usize,
    request_deadline: Instant,
}

enum HeaderReadErr {
    Closed,
    BadRequest(&'static str),
    PayloadTooLarge,
    UnsupportedTransferEncoding,
}

fn is_valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn is_single_value_header(key: &str) -> bool {
    matches!(
        key,
        "host"
            | "content-length"
            | "origin"
            | "referer"
            | "sec-fetch-site"
            | "authorization"
            | "content-type"
            | "transfer-encoding"
    )
}

fn read_http_headers(
    stream: &mut TcpStream,
    carry: &mut Vec<u8>,
    idle_wait: Duration,
    request_budget: Duration,
) -> Result<ParsedHeaders, HeaderReadErr> {
    let mut raw = std::mem::take(carry);
    let mut tmp = [0u8; 1024];
    let mut header_end = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
    let mut req_deadline: Option<Instant> = if raw.is_empty() {
        None
    } else {
        Some(Instant::now() + request_budget)
    };

    while header_end.is_none() {
        if raw.len() >= MAX_HEADER_BYTES {
            return Err(HeaderReadErr::BadRequest("headers too large"));
        }
        let timeout = match req_deadline {
            None => idle_wait,
            Some(dl) => {
                let now = Instant::now();
                if now >= dl {
                    return Err(HeaderReadErr::Closed);
                }
                dl - now
            }
        };
        let _ = stream.set_read_timeout(Some(timeout));
        let n = match stream.read(&mut tmp) {
            Ok(0) => return Err(HeaderReadErr::Closed),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
                return Err(HeaderReadErr::Closed);
            }
            Err(_) => return Err(HeaderReadErr::Closed),
        };
        if req_deadline.is_none() {
            req_deadline = Some(Instant::now() + request_budget);
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = Some(pos + 4);
            break;
        }
    }

    let hend = header_end.ok_or(HeaderReadErr::Closed)?;
    let request_deadline = req_deadline.unwrap_or_else(|| Instant::now() + request_budget);
    if hend < raw.len() {
        carry.extend_from_slice(&raw[hend..]);
    }

    let head_str = String::from_utf8_lossy(&raw[..hend - 4]);
    let mut lines = head_str.split("\r\n");
    let first = lines.next().ok_or(HeaderReadErr::BadRequest("empty request"))?;
    let mut parts = first.split(' ');
    let method = parts
        .next()
        .filter(|m| !m.is_empty() && m.bytes().all(|b| b.is_ascii_uppercase()))
        .ok_or(HeaderReadErr::BadRequest("bad method"))?
        .to_string();
    let target = parts
        .next()
        .filter(|t| t.starts_with('/'))
        .ok_or(HeaderReadErr::BadRequest("bad target"))?
        .to_string();
    let version = parts
        .next()
        .ok_or(HeaderReadErr::BadRequest("missing version"))?;
    if parts.next().is_some() || (version != "HTTP/1.1" && version != "HTTP/1.0") {
        return Err(HeaderReadErr::BadRequest("bad http version"));
    }
    let http_10 = version == "HTTP/1.0";

    let mut headers: HashMap<String, String> = HashMap::new();
    for ln in lines {
        if ln.is_empty() {
            continue;
        }
        let Some((k_raw, v_raw)) = ln.split_once(':') else {
            return Err(HeaderReadErr::BadRequest("malformed header"));
        };
        // RFC 9112 §5.1: no whitespace allowed between field name and colon
        if !is_valid_header_name(k_raw) {
            return Err(HeaderReadErr::BadRequest("invalid header name"));
        }
        let key = k_raw.to_ascii_lowercase();
        let val = v_raw.trim();
        if key == "cookie" {
            headers
                .entry(key)
                .and_modify(|existing| {
                    existing.push_str("; ");
                    existing.push_str(val);
                })
                .or_insert_with(|| val.to_string());
        } else if is_single_value_header(&key) && headers.contains_key(&key) {
            return Err(HeaderReadErr::BadRequest("duplicate header"));
        } else {
            headers.insert(key, val.to_string());
        }
    }

    if headers.contains_key("transfer-encoding") {
        return Err(HeaderReadErr::UnsupportedTransferEncoding);
    }

    let content_len = if let Some(cl_raw) = headers.get("content-length") {
        if cl_raw.is_empty() || !cl_raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(HeaderReadErr::BadRequest("invalid content-length"));
        }
        let parsed: usize = cl_raw
            .parse()
            .map_err(|_| HeaderReadErr::PayloadTooLarge)?;
        if parsed > MAX_BODY_BYTES {
            return Err(HeaderReadErr::PayloadTooLarge);
        }
        parsed
    } else {
        0
    };

    if (method == "GET" || method == "HEAD") && content_len > 0 {
        return Err(HeaderReadErr::BadRequest("body not allowed on GET/HEAD"));
    }

    Ok(ParsedHeaders {
        method,
        target,
        http_10,
        headers,
        content_len,
        request_deadline,
    })
}

fn read_http_body(
    stream: &mut TcpStream,
    carry: &mut Vec<u8>,
    content_len: usize,
    deadline: Instant,
) -> Option<Vec<u8>> {
    if content_len == 0 {
        return Some(Vec::new());
    }
    let mut body = std::mem::take(carry);
    let mut tmp = [0u8; 2048];
    while body.len() < content_len {
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        let _ = stream.set_read_timeout(Some(deadline - now));
        let need = (content_len - body.len()).min(tmp.len());
        match stream.read(&mut tmp[..need]) {
            Ok(0) => return None, // Premature EOF: abort, never process truncated body
            Ok(n) => body.extend_from_slice(&tmp[..n]),
            Err(_) => return None,
        }
    }
    if body.len() > content_len {
        carry.extend_from_slice(&body[content_len..]);
        body.truncate(content_len);
    }
    Some(body)
}

fn handle_client(mut stream: TcpStream, state: Arc<AppState>) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let is_loopback = is_loopback_peer(&stream);
    let mut verified_keepalive = is_loopback;

    let mut carry = Vec::new();
    for _ in 0..512 {
        let idle_wait = if verified_keepalive {
            Duration::from_secs(15)
        } else {
            Duration::from_secs(2)
        };
        let req_budget = if verified_keepalive {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(2)
        };

        let req = match read_http_headers(&mut stream, &mut carry, idle_wait, req_budget) {
            Ok(r) => r,
            Err(HeaderReadErr::Closed) => return,
            Err(HeaderReadErr::BadRequest(msg)) => {
                let body = format!(r#"{{"ok":false,"error":"{msg}"}}"#);
                let _ = write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    "no-store",
                    body.as_bytes(),
                    false,
                    false,
                );
                return;
            }
            Err(HeaderReadErr::PayloadTooLarge) => {
                let _ = write_response(
                    &mut stream,
                    "413 Payload Too Large",
                    "application/json; charset=utf-8",
                    "no-store",
                    br#"{"ok":false,"error":"payload too large"}"#,
                    false,
                    false,
                );
                return;
            }
            Err(HeaderReadErr::UnsupportedTransferEncoding) => {
                let _ = write_response(
                    &mut stream,
                    "501 Not Implemented",
                    "application/json; charset=utf-8",
                    "no-store",
                    br#"{"ok":false,"error":"transfer-encoding not supported"}"#,
                    false,
                    false,
                );
                return;
            }
        };

        let conn_hdr = req
            .headers
            .get("connection")
            .map(|v| v.to_ascii_lowercase())
            .unwrap_or_default();
        let keep_alive = if req.http_10 {
            conn_hdr.contains("keep-alive")
        } else {
            !conn_hdr.contains("close")
        };
        let head_only = req.method == "HEAD";
        let (path, query) = req.target.split_once('?').unwrap_or((&req.target, ""));

        let auth_gen = match evaluate_request_gate(
            &req.method,
            path,
            query,
            &req.headers,
            is_loopback,
            state.port,
            state.local_host.as_deref(),
            &state.auth,
        ) {
            GateOutcome::PairRedirect(session_tok) => {
                let extra = format!(
                    "Location: /\r\nSet-Cookie: sensr_auth={session_tok}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000\r\n"
                );
                let _ = write_response_with_headers(
                    &mut stream,
                    "302 Found",
                    "text/plain; charset=utf-8",
                    "no-store",
                    &extra,
                    b"",
                    false,
                    head_only,
                );
                return;
            }
            GateOutcome::AllowPublicPairPost => {
                if req.content_len > 512 {
                    let _ = write_response(
                        &mut stream,
                        "413 Payload Too Large",
                        "application/json; charset=utf-8",
                        "no-store",
                        br#"{"ok":false,"error":"pairing body too large"}"#,
                        false,
                        false,
                    );
                    return;
                }
                let Some(body) =
                    read_http_body(&mut stream, &mut carry, req.content_len, req.request_deadline)
                else {
                    return;
                };
                if let Some(tok) = parse_form_token(&body) {
                    if let Some(session_tok) = state.auth.redeem_pair_or_master(&tok) {
                        let extra = format!(
                            "Location: /\r\nSet-Cookie: sensr_auth={session_tok}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000\r\n"
                        );
                        let _ = write_response_with_headers(
                            &mut stream,
                            "303 See Other",
                            "text/plain; charset=utf-8",
                            "no-store",
                            &extra,
                            b"",
                            false,
                            false,
                        );
                        return;
                    }
                }
                let _ = write_response(
                    &mut stream,
                    "401 Unauthorized",
                    "text/html; charset=utf-8",
                    "no-store",
                    PAIRING_REQUIRED_HTML.as_bytes(),
                    false,
                    false,
                );
                return;
            }
            GateOutcome::Reject {
                status,
                content_type,
                extra_headers,
                body,
            } => {
                // Always close immediately on reject: unauthenticated peers never keep slots pinned
                let _ = write_response_with_headers(
                    &mut stream,
                    status,
                    content_type,
                    "no-store",
                    extra_headers,
                    body,
                    false,
                    head_only,
                );
                return;
            }
            GateOutcome::Allow(tok_gen) => {
                verified_keepalive = true;
                tok_gen
            }
        };

        // Read body ONLY after headers + auth + CSRF passed
        let Some(req_body) =
            read_http_body(&mut stream, &mut carry, req.content_len, req.request_deadline)
        else {
            return;
        };

        if req.method == "POST" {
            let ok = match path {
                "/api/control/media" => {
                    let Ok(cmd) = serde_json::from_slice::<MediaCmdBody>(&req_body) else {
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
                    let Ok(cmd) = serde_json::from_slice::<AudioCmdBody>(&req_body) else {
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
                    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&req_body) else {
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
                    let save_res: Result<String, String> = {
                        let mut guard = state
                            .panel_layout
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if val.is_null() {
                            match fs::remove_file(&state.layout_path) {
                                Ok(()) => {
                                    *guard = None;
                                    Ok("null".to_string())
                                }
                                Err(e) if e.kind() == ErrorKind::NotFound => {
                                    *guard = None;
                                    Ok("null".to_string())
                                }
                                Err(e) => Err(format!("failed to remove layout file: {e}")),
                            }
                        } else {
                            let s = serde_json::to_string(&val).unwrap_or_else(|_| "[]".to_string());
                            match write_file_atomic(&state.layout_path, s.as_bytes()) {
                                Ok(()) => {
                                    *guard = Some(s.clone());
                                    Ok(s)
                                }
                                Err(e) => Err(format!("failed to persist layout: {e}")),
                            }
                        }
                    };
                    match save_res {
                        Ok(serialized) => {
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
                "/api/action" => {
                    let Ok(cmd) = serde_json::from_slice::<ActionCmdBody>(&req_body) else {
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
                "/api/pair-code" => {
                    if !is_loopback {
                        write_response(
                            &mut stream,
                            "403 Forbidden",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"pairing codes can only be minted from localhost"}"#,
                            false,
                            false,
                        )
                    } else {
                        let lan_url = current_lan_url(state.port);
                        let payload = match state.auth.mint_pair_code() {
                            Some((code, ttl)) => serde_json::json!({
                                "ok": true,
                                "authEnabled": true,
                                "lanUrl": lan_url,
                                "pairUrl": format!("{lan_url}/?pair={code}"),
                                "expiresInSec": ttl,
                            }),
                            None => serde_json::json!({
                                "ok": true,
                                "authEnabled": false,
                                "lanUrl": lan_url,
                            }),
                        };
                        let body = serde_json::to_vec(&payload).unwrap_or_default();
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
                }
                "/api/auth/rotate" => {
                    if !is_loopback {
                        write_response(
                            &mut stream,
                            "403 Forbidden",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"token rotation allowed from localhost only"}"#,
                            false,
                            false,
                        )
                    } else {
                        match state.auth.rotate_session_token() {
                            Ok(_) => write_response(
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
                }
                "/api/elevate" => {
                    if !is_loopback {
                        write_response(
                            &mut stream,
                            "403 Forbidden",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"elevation allowed from localhost only"}"#,
                            false,
                            false,
                        )
                    } else if state.elevated {
                        write_response(
                            &mut stream,
                            "200 OK",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":true}"#,
                            keep_alive,
                            false,
                        )
                    } else if state
                        .elevating_in_flight
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        write_response(
                            &mut stream,
                            "409 Conflict",
                            "application/json; charset=utf-8",
                            "no-store",
                            br#"{"ok":false,"error":"elevation already in progress"}"#,
                            keep_alive,
                            false,
                        )
                    } else {
                        let st = Arc::clone(&state);
                        let _ = thread::Builder::new().name("elevate".into()).spawn(move || {
                            thread::sleep(Duration::from_millis(120));
                            platform::trigger_elevated_relaunch(false);
                            // If user cancelled UAC prompt, clear single-flight guard
                            st.elevating_in_flight.store(false, Ordering::Release);
                        });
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
            if head_only {
                let _ = write_response(
                    &mut stream,
                    "405 Method Not Allowed",
                    "text/plain",
                    "no-store",
                    b"Method Not Allowed",
                    false,
                    true,
                );
                return;
            }
            handle_sse(stream, state, is_loopback, auth_gen);
            return;
        }

        let ok = match path {
            "/api/health" => {
                // Copy state under short lock and drop BEFORE network/registry/socket I/O
                let (sse_clients, probe_ok, last_error) = {
                    let guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
                    (
                        guard.clients,
                        guard.last_error.is_none() && guard.last_snapshot.is_some(),
                        guard.last_error.clone(),
                    )
                };
                let (ws_mb, priv_mb) = process_memory_mb();
                let resp = HealthResponse {
                    ok: true,
                    uptime_sec: state.started_at.elapsed().as_secs(),
                    rss_mb: ws_mb,
                    heap_mb: priv_mb,
                    sse_clients,
                    probe_ok,
                    elevated: state.elevated,
                    pawnio_installed: platform::is_pawnio_installed(),
                    last_error,
                    lan_url: current_lan_url(state.port),
                    port: state.port,
                    auth_enabled: state.auth.is_enabled(),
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
            "/api/current" => {
                // Serve fresh cached snapshot from poller (< 2s) so clients cannot flood the sensor probe
                let cached = {
                    let guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
                    if guard
                        .last_full_at
                        .map(|t| t.elapsed() < Duration::from_secs(2))
                        .unwrap_or(false)
                    {
                        guard.last_snapshot.clone()
                    } else {
                        None
                    }
                };
                let snap_res = match cached {
                    Some(snap) => Ok(snap),
                    None => match collect_full_snapshot(&state, true) {
                        Ok(snap) => {
                            let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
                            guard.last_snapshot = Some(snap.clone());
                            guard.last_full_at = Some(Instant::now());
                            guard.last_error = None;
                            guard.seq += 1;
                            Ok(snap)
                        }
                        Err(e) => {
                            let mut guard = state.live.lock().unwrap_or_else(|e| e.into_inner());
                            guard.last_error = Some(e.clone());
                            Err(e)
                        }
                    },
                };
                match snap_res {
                    Ok(snap) => {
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
                        let body = serde_json::to_vec(&serde_json::json!({ "error": e }))
                            .unwrap_or_default();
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
                }
            }
            "/api/history" => {
                let range = query_param(query, "range").unwrap_or("24h");
                let hist = get_history(range, &state.history_dir, &state.csv_cache);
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
                    .unwrap_or_else(|e| e.into_inner())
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
                    "private, max-age=86400, immutable",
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
            p if p.starts_with("/api/") => write_response(
                &mut stream,
                "404 Not Found",
                "application/json; charset=utf-8",
                "no-store",
                br#"{"ok":false,"error":"not found"}"#,
                keep_alive,
                head_only,
            ),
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
    let auth = Arc::new(AuthManager::new(data_dir.clone(), !no_auth));
    let local_host = local_hostname();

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
            elevating_in_flight: AtomicBool::new(false),
            local_host,
            auth: Arc::clone(&auth),
            dist_override,
            history_dir,
            layout_path,
            panel_layout: Mutex::new(initial_layout),
            probe: Mutex::new(ProbeManager::new(&data_dir)),
            live: Mutex::new(LiveState {
                clients: 0,
                seq: 0,
                last_snapshot: None,
                last_full_at: None,
                last_error: None,
                buffer: VecDeque::with_capacity(MAX_LIVE_POINTS),
                events: VecDeque::with_capacity(MAX_SSE_RING_EVENTS),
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

    // Wake all waiting SSE streams immediately whenever auth token rotates (via HTTP API or tray)
    {
        let st_weak = Arc::downgrade(&state);
        auth.set_on_rotate(move || {
            if let Some(st) = st_weak.upgrade() {
                // Acquire & release live lock before notify_all to avoid missed wakeups
                let _g = st.live.lock().unwrap_or_else(|e| e.into_inner());
                st.cond.notify_all();
            }
        });
    }

    spawn_poller(Arc::clone(&state));

    // Partitioned connection pools: loopback is isolated from LAN so LAN peers can never lock out the host PC
    struct ConnPools {
        loopback: AtomicUsize,
        lan: Mutex<(usize, HashMap<IpAddr, usize>)>,
    }
    enum SlotKind {
        Loopback,
        Lan(IpAddr),
    }
    struct ConnGuard {
        pools: Arc<ConnPools>,
        kind: SlotKind,
    }
    impl Drop for ConnGuard {
        fn drop(&mut self) {
            match self.kind {
                SlotKind::Loopback => {
                    self.pools.loopback.fetch_sub(1, Ordering::AcqRel);
                }
                SlotKind::Lan(ip) => {
                    let mut g = self.pools.lan.lock().unwrap_or_else(|e| e.into_inner());
                    g.0 = g.0.saturating_sub(1);
                    if let Some(cnt) = g.1.get_mut(&ip) {
                        *cnt = cnt.saturating_sub(1);
                        if *cnt == 0 {
                            g.1.remove(&ip);
                        }
                    }
                }
            }
        }
    }

    let pools = Arc::new(ConnPools {
        loopback: AtomicUsize::new(0),
        lan: Mutex::new((0, HashMap::new())),
    });
    let http_state = Arc::clone(&state);
    let _ = thread::Builder::new()
        .name("http-server".into())
        .spawn(move || {
            for incoming in listener.incoming().flatten() {
                let peer_ip = match incoming.peer_addr() {
                    Ok(addr) => addr.ip(),
                    Err(_) => {
                        drop(incoming);
                        continue;
                    }
                };
                let is_lb = match peer_ip {
                    IpAddr::V4(v4) => v4.is_loopback(),
                    IpAddr::V6(v6) => {
                        v6.is_loopback()
                            || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
                    }
                };

                let guard = if is_lb {
                    let mut acquired = false;
                    let mut cur = pools.loopback.load(Ordering::Acquire);
                    while cur < MAX_LOOPBACK_CONNS {
                        match pools.loopback.compare_exchange_weak(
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
                    ConnGuard {
                        pools: Arc::clone(&pools),
                        kind: SlotKind::Loopback,
                    }
                } else {
                    let acquired = {
                        let mut g = pools.lan.lock().unwrap_or_else(|e| e.into_inner());
                        let per_ip = g.1.get(&peer_ip).copied().unwrap_or(0);
                        if g.0 < MAX_LAN_CONNS && per_ip < MAX_LAN_CONNS_PER_IP {
                            g.0 += 1;
                            *g.1.entry(peer_ip).or_insert(0) += 1;
                            true
                        } else {
                            false
                        }
                    };
                    if !acquired {
                        drop(incoming);
                        continue;
                    }
                    ConnGuard {
                        pools: Arc::clone(&pools),
                        kind: SlotKind::Lan(peer_ip),
                    }
                };

                let st = Arc::clone(&http_state);
                let _ = thread::Builder::new().spawn(move || {
                    let _guard = guard;
                    handle_client(incoming, st);
                });
            }
        });

    platform::run_main_loop(port, current_lan_url, auth, open_on_start);
}

#[cfg(test)]
mod auth_tests {
    use super::*;

    fn temp_auth_dir(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "sensr_auth_{tag}_{}_{}",
            std::process::id(),
            now_unix_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn constant_time_eq_works() {
        assert!(ct_eq(b"abcdef0123456789", b"abcdef0123456789"));
        assert!(!ct_eq(b"abcdef0123456789", b"abcdef0123456780"));
        assert!(!ct_eq(b"short", b"longer"));
    }

    #[test]
    fn extracts_cookie_and_bearer_without_utf8_panic() {
        let dir = temp_auth_dir("bearer");
        let auth = AuthManager::new(dir.clone(), true);
        let tok = fs::read_to_string(dir.join("auth.token")).unwrap().trim().to_string();

        let mut h = HashMap::new();
        h.insert("cookie".into(), format!("foo=bar; sensr_auth={tok}; baz=1"));
        assert_eq!(extract_cookie(&h, "sensr_auth"), Some(tok.as_str()));
        assert!(is_token_authorized(&h, &auth).is_some());

        let mut hb = HashMap::new();
        hb.insert("authorization".into(), format!("Bearer {tok}"));
        assert_eq!(extract_bearer(&hb), Some(tok.as_str()));
        assert!(is_token_authorized(&hb, &auth).is_some());

        // Non-ASCII UTF-8 boundary regression: byte 7 lands mid-codepoint in "aaaaaaé"
        for hostile in ["aaaaaaé", "éééééééé", "Bearer\u{00e9}tok", "🔒🔒🔒🔒"] {
            let mut bad = HashMap::new();
            bad.insert("authorization".into(), hostile.into());
            assert_eq!(extract_bearer(&bad), None);
            assert!(is_token_authorized(&bad, &auth).is_none());
            assert_eq!(url_authority(hostile), None);
        }
        assert_eq!(url_authority("http://127.0.0.1:3845/path"), Some("127.0.0.1:3845"));
        assert_eq!(url_authority("HTTPS://localhost:3845"), Some("localhost:3845"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_allowlist_blocks_dns_rebinding_and_allows_own_hostname() {
        let own = Some("DESKTOP-PC");
        assert!(is_allowed_host("127.0.0.1:3845", 3845, own));
        assert!(is_allowed_host("localhost:3845", 3845, own));
        assert!(is_allowed_host("LOCALHOST:3845", 3845, own));
        assert!(is_allowed_host("desktop-pc:3845", 3845, own));
        assert!(is_allowed_host("desktop-pc.local:3845", 3845, own));
        assert!(is_allowed_host("192.168.1.71:3845", 3845, own));
        assert!(is_allowed_host("10.0.0.5:3845", 3845, own));
        assert!(is_allowed_host("100.64.1.2:3845", 3845, own));
        assert!(is_allowed_host("localhost", 80, own));

        assert!(!is_allowed_host("evil.com:3845", 3845, own));
        assert!(!is_allowed_host("evil.local:3845", 3845, own));
        assert!(!is_allowed_host("127.0.0.1.evil.com:3845", 3845, own));
        assert!(!is_allowed_host("1.2.3.4:3845", 3845, own));
        assert!(!is_allowed_host("127.0.0.1:9999", 3845, own));
        assert!(!is_allowed_host("127.0.0.1", 3845, own));
        assert!(!is_allowed_host("", 3845, own));
        assert!(!is_allowed_host("evilé.com:3845", 3845, own));
    }

    #[test]
    fn ephemeral_pair_code_is_single_use_and_rotation_revokes_old_token() {
        let dir = temp_auth_dir("pair");
        let auth = AuthManager::new(dir.clone(), true);
        let tok1 = fs::read_to_string(dir.join("auth.token")).unwrap().trim().to_string();

        let (code, ttl) = auth.mint_pair_code().expect("mint pair code");
        assert_eq!(code.len(), 32);
        assert_eq!(ttl, PAIR_CODE_TTL_SECS);
        assert_ne!(code, tok1);

        // First redemption succeeds; second redemption of same code MUST fail (single-use)
        assert_eq!(auth.redeem_pair_code(&code).as_deref(), Some(tok1.as_str()));
        assert_eq!(auth.redeem_pair_code(&code), None);

        // Mint another code, then rotate session token -> old token & pending codes revoked
        let (code2, _) = auth.mint_pair_code().expect("mint code2");
        let tok2 = auth
            .rotate_session_token()
            .expect("rotate ok")
            .expect("rotated token");
        assert_ne!(tok1, tok2);
        assert!(auth.verify_session_token(&tok1).is_none());
        assert!(auth.verify_session_token(&tok2).is_some());
        assert_eq!(auth.redeem_pair_code(&code2), None);
        assert_eq!(
            fs::read_to_string(dir.join("auth.token")).unwrap().trim(),
            tok2
        );

        // Fail-closed: if auth.token cannot be replaced (e.g. obstructed by a directory),
        // rotation MUST return Err and leave generation/token unchanged.
        let gen_before = auth.generation();
        fs::remove_file(dir.join("auth.token")).unwrap();
        fs::create_dir(dir.join("auth.token")).unwrap();
        assert!(auth.rotate_session_token().is_err());
        assert_eq!(auth.generation(), gen_before);
        assert!(auth.verify_session_token(&tok2).is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strict_http_parser_rejects_smuggling_and_oversized_content_length() {
        let send_parse = |raw: &str| -> Result<ParsedHeaders, HeaderReadErr> {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let payload = raw.as_bytes().to_vec();
            let client = thread::spawn(move || {
                let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
                let _ = s.write_all(&payload);
            });
            let (mut srv, _) = listener.accept().unwrap();
            let mut carry = Vec::new();
            let res = read_http_headers(
                &mut srv,
                &mut carry,
                Duration::from_secs(2),
                Duration::from_secs(2),
            );
            let _ = client.join();
            res
        };

        // Oversized Content-Length -> 413 (NOT silently truncated!)
        assert!(matches!(
            send_parse("POST /api/layout HTTP/1.1\r\nHost: 127.0.0.1:3845\r\nContent-Length: 70000\r\n\r\n"),
            Err(HeaderReadErr::PayloadTooLarge)
        ));
        // Transfer-Encoding: chunked -> 501
        assert!(matches!(
            send_parse("POST /api/layout HTTP/1.1\r\nHost: 127.0.0.1:3845\r\nTransfer-Encoding: chunked\r\n\r\n"),
            Err(HeaderReadErr::UnsupportedTransferEncoding)
        ));
        // Duplicate Content-Length -> 400
        assert!(matches!(
            send_parse("POST /api/layout HTTP/1.1\r\nHost: 127.0.0.1:3845\r\nContent-Length: 2\r\nContent-Length: 5\r\n\r\n"),
            Err(HeaderReadErr::BadRequest(_))
        ));
        // Whitespace before colon (RFC 9112 §5.1) -> 400
        assert!(matches!(
            send_parse("GET /api/health HTTP/1.1\r\nHost : 127.0.0.1:3845\r\n\r\n"),
            Err(HeaderReadErr::BadRequest(_))
        ));
        // Non-digit Content-Length ("+10") -> 400
        assert!(matches!(
            send_parse("POST /api/layout HTTP/1.1\r\nHost: 127.0.0.1:3845\r\nContent-Length: +10\r\n\r\n"),
            Err(HeaderReadErr::BadRequest(_))
        ));
        // Body on GET -> 400
        assert!(matches!(
            send_parse("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:3845\r\nContent-Length: 4\r\n\r\n"),
            Err(HeaderReadErr::BadRequest(_))
        ));
    }

    #[test]
    fn layout_validator_matches_client_widget_bounds_uniqueness_and_overlap_rules() {
        // Valid v2 config
        let valid = serde_json::json!({
            "version": 2,
            "activePageId": "page-1",
            "autoSwitch": false,
            "pages": [{
                "id": "page-1",
                "name": "Main",
                "items": [
                    {"id": "cpu", "col": 1, "row": 1, "colSpan": 4, "rowSpan": 2},
                    {"id": "gpu", "col": 5, "row": 1, "colSpan": 4, "rowSpan": 2}
                ]
            }]
        });
        assert!(is_valid_layout_value(&valid));
        assert!(is_valid_layout_value(&serde_json::Value::Null));

        // Duplicate widget ID -> rejected
        let dup = serde_json::json!({
            "pages": [{"id": "p1", "items": [
                {"id": "cpu", "col": 1, "row": 1, "colSpan": 2, "rowSpan": 2},
                {"id": "cpu", "col": 3, "row": 1, "colSpan": 2, "rowSpan": 2}
            ]}]
        });
        assert!(!is_valid_layout_value(&dup));

        // Unknown widget ID / negative col / non-int rowSpan -> rejected
        let bogus = serde_json::json!({
            "pages": [{"id": "p1", "items": [
                {"id": "totally-made-up", "col": -5, "row": 1, "colSpan": 2, "rowSpan": "x"}
            ]}]
        });
        assert!(!is_valid_layout_value(&bogus));

        // Overlapping tiles -> rejected
        let overlap = serde_json::json!({
            "pages": [{"id": "p1", "items": [
                {"id": "cpu", "col": 1, "row": 1, "colSpan": 4, "rowSpan": 2},
                {"id": "gpu", "col": 4, "row": 2, "colSpan": 4, "rowSpan": 2}
            ]}]
        });
        assert!(!is_valid_layout_value(&overlap));

        // Out-of-bounds col+colSpan > 13 or below minColSpan (chart requires >= 2) -> rejected
        let oob = serde_json::json!({
            "pages": [{"id": "p1", "items": [
                {"id": "cpu", "col": 11, "row": 1, "colSpan": 3, "rowSpan": 1}
            ]}]
        });
        assert!(!is_valid_layout_value(&oob));

        let too_small = serde_json::json!({
            "pages": [{"id": "p1", "items": [
                {"id": "chart", "col": 1, "row": 1, "colSpan": 1, "rowSpan": 1}
            ]}]
        });
        assert!(!is_valid_layout_value(&too_small));
    }
}
