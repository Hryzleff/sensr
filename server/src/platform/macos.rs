use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::net::UdpSocket;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::*;

// --- Process & PATH helpers ---

fn run_stdout<S: AsRef<OsStr>>(cmd: S, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .env("LC_NUMERIC", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
        .unwrap_or(false)
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let candidate = dir.join(bin);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    // LaunchAgents often inherit minimal PATH without Homebrew directories
    for extra in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let candidate = Path::new(extra).join(bin);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn logical_cpus() -> f64 {
    static CPUS: OnceLock<f64> = OnceLock::new();
    *CPUS.get_or_init(|| {
        let from_sysctl = run_stdout("sysctl", &["-n", "hw.logicalcpu"])
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&n| n > 0);
        let n = from_sysctl
            .or_else(|| thread::available_parallelism().ok().map(|p| p.get()))
            .unwrap_or(1)
            .max(1);
        n as f64
    })
}

fn parse_first_float(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let is_neg_digit = b == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
        if b.is_ascii_digit() || is_neg_digit {
            let start = i;
            i += 1;
            let mut seen_dot = false;
            while i < bytes.len() {
                if bytes[i].is_ascii_digit() {
                    i += 1;
                } else if bytes[i] == b'.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            if let Ok(v) = text[start..i].parse::<f64>() {
                if v.is_finite() {
                    return Some(v);
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn record_minmax(
    map: &mut HashMap<String, (f64, f64)>,
    id: &str,
    val: f64,
) -> (Option<f64>, Option<f64>) {
    let entry = map
        .entry(id.to_string())
        .and_modify(|(mn, mx)| {
            if val < *mn {
                *mn = val;
            }
            if val > *mx {
                *mx = val;
            }
        })
        .or_insert((val, val));
    (Some(entry.0), Some(entry.1))
}

fn is_excluded_net_iface(name: &str) -> bool {
    const EXCLUDED_PREFIXES: &[&str] = &[
        "lo",
        "utun",
        "awdl",
        "llw",
        "bridge",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "zt",
        "anpi",
        "ap",
        "gif",
        "stf",
        "xhc",
        "pktap",
        "feth",
        "vmenet",
        "ipsec",
    ];
    let lower = name.to_ascii_lowercase();
    EXCLUDED_PREFIXES.iter().any(|p| lower.starts_with(p))
}

// --- 1. Hardware ProbeManager ---

pub struct ProbeManager {
    cpu_brand: String,
    cpu_pfx: &'static str,
    gpu_name: String,
    gpu_pfx: &'static str,
    smctemp: Option<PathBuf>,
    osx_cpu_temp: Option<PathBuf>,
    minmax: HashMap<String, (f64, f64)>,
    prev_net: HashMap<String, (u64, u64)>,
    prev_net_at: Option<Instant>,
    active_iface: Option<String>,
}

fn detect_cpu_brand() -> String {
    if let Some(out) = run_stdout("sysctl", &["-n", "machdep.cpu.brand_string"]) {
        let trimmed = out.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(out) = run_stdout("sysctl", &["-n", "hw.model"]) {
        let trimmed = out.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "Mac CPU".to_string()
}

fn detect_gpu_name(is_apple: bool) -> String {
    if let Some(out) = run_stdout("system_profiler", &["SPDisplaysDataType"]) {
        let mut candidates = Vec::new();
        for line in out.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("Chipset Model:") {
                let name = rest.trim();
                if !name.is_empty() {
                    candidates.push(name.to_string());
                }
            }
        }
        if let Some(discrete) = candidates.iter().find(|n| {
            let l = n.to_ascii_lowercase();
            l.contains("radeon")
                || l.contains("amd")
                || l.contains("nvidia")
                || l.contains("geforce")
        }) {
            return discrete.clone();
        }
        if let Some(first) = candidates.into_iter().next() {
            return first;
        }
    }
    if is_apple {
        "Apple GPU".to_string()
    } else {
        "Mac GPU".to_string()
    }
}

fn parse_battery_temp_c(ioreg_out: &str) -> Option<f64> {
    for line in ioreg_out.lines() {
        let cleaned = line.trim().trim_start_matches('|').trim();
        for (key, is_virtual_c) in [("\"VirtualTemperature\"", true), ("\"Temperature\"", false)] {
            if let Some(rest) = cleaned.strip_prefix(key) {
                let Some(after) = rest.trim_start().strip_prefix('=') else {
                    continue;
                };
                if let Ok(raw) = after.trim().parse::<f64>() {
                    let celsius = if is_virtual_c {
                        raw / 100.0
                    } else if raw > 20_000.0 {
                        // Centi-Kelvin (~29500-32500 -> ~21.85-51.85 °C)
                        raw / 100.0 - 273.15
                    } else if raw > 2_000.0 {
                        // Deci-Kelvin (~2950-3250 -> ~21.85-51.85 °C)
                        raw / 10.0 - 273.15
                    } else {
                        raw / 100.0
                    };
                    if (10.0..=95.0).contains(&celsius) {
                        return Some(celsius);
                    }
                }
            }
        }
    }
    None
}

fn read_battery_temp_c() -> Option<f64> {
    let out = run_stdout("ioreg", &["-rn", "AppleSmartBattery"])?;
    parse_battery_temp_c(&out)
}

fn read_ioaccelerator_gpu_load() -> Option<f64> {
    let out = run_stdout("ioreg", &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"])?;
    for key in ["\"Device Utilization %\"", "\"GPU Activity(%)\""] {
        if let Some(pos) = out.find(key) {
            let rest = &out[pos + key.len()..];
            if let Some(eq) = rest.find('=') {
                let after = rest[eq + 1..].trim_start();
                if let Some(v) = parse_first_float(after) {
                    if (0.0..=100.0).contains(&v) {
                        return Some(v);
                    }
                }
            }
        }
    }
    None
}

fn parse_netstat_ibn() -> HashMap<String, (u64, u64)> {
    let mut map = HashMap::new();
    let Some(out) = run_stdout("netstat", &["-ibn"]) else {
        return map;
    };
    let mut lines = out.lines();
    let Some(header) = lines.next() else {
        return map;
    };
    let hdr_cols: Vec<&str> = header.split_whitespace().collect();
    let Some(ib_idx) = hdr_cols.iter().position(|&c| c == "Ibytes") else {
        return map;
    };
    let Some(ob_idx) = hdr_cols.iter().position(|&c| c == "Obytes") else {
        return map;
    };
    // Measure column offsets from the right so blank Address fields don't shift indices
    let ib_from_end = hdr_cols.len() - 1 - ib_idx;
    let ob_from_end = hdr_cols.len() - 1 - ob_idx;
    let min_cols = ib_from_end.max(ob_from_end) + 4;

    for line in lines {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < min_cols {
            continue;
        }
        // Only link-layer aggregate rows avoid double-counting IPv4/IPv6 addresses
        if !cols[2].starts_with("<Link#") {
            continue;
        }
        let raw_name = cols[0];
        if raw_name.ends_with('*') || is_excluded_net_iface(raw_name) {
            continue;
        }
        let ib_col = cols[cols.len() - 1 - ib_from_end];
        let ob_col = cols[cols.len() - 1 - ob_from_end];
        let Ok(ibytes) = ib_col.parse::<u64>() else {
            continue;
        };
        let Ok(obytes) = ob_col.parse::<u64>() else {
            continue;
        };
        map.entry(raw_name.to_string())
            .and_modify(|(rx, tx)| {
                *rx = (*rx).max(ibytes);
                *tx = (*tx).max(obytes);
            })
            .or_insert((ibytes, obytes));
    }
    map
}

impl ProbeManager {
    pub fn new(_data_dir: &Path) -> Self {
        let cpu_brand = detect_cpu_brand();
        let cpu_lower = cpu_brand.to_ascii_lowercase();
        let is_apple = cpu_lower.contains("apple");
        let cpu_pfx = if is_apple {
            "/applecpu/0"
        } else if cpu_lower.contains("amd") {
            "/amdcpu/0"
        } else {
            "/intelcpu/0"
        };

        let gpu_name = detect_gpu_name(is_apple);
        let gpu_lower = gpu_name.to_ascii_lowercase();
        let gpu_pfx = if gpu_lower.contains("amd") || gpu_lower.contains("radeon") {
            "/gpu-amd/0"
        } else if gpu_lower.contains("nvidia") || gpu_lower.contains("geforce") {
            "/gpu-nvidia/0"
        } else if gpu_lower.contains("intel") {
            "/gpu-intel/0"
        } else {
            "/gpu-apple/0"
        };

        Self {
            cpu_brand,
            cpu_pfx,
            gpu_name,
            gpu_pfx,
            smctemp: find_in_path("smctemp"),
            osx_cpu_temp: find_in_path("osx-cpu-temp"),
            minmax: HashMap::new(),
            prev_net: HashMap::new(),
            prev_net_at: None,
            active_iface: None,
        }
    }

    pub fn poll(&mut self) -> Result<ProbeReading, String> {
        let mut sensors = Vec::with_capacity(12);

        // CPU total load via `ps -A -o %cpu` normalized by logical CPU count
        let cpu_load = run_stdout("ps", &["-A", "-o", "%cpu"])
            .map(|out| {
                let sum: f64 = out
                    .lines()
                    .filter_map(|l| l.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .sum();
                (sum / logical_cpus()).clamp(0.0, 100.0)
            })
            .unwrap_or(0.0);
        {
            let val = round1(cpu_load);
            let id = format!("{}/load/0", self.cpu_pfx);
            let (min, max) = record_minmax(&mut self.minmax, &id, val);
            sensors.push(ProbeSensor {
                id,
                name: "CPU Total".to_string(),
                hw: self.cpu_brand.clone(),
                val,
                min,
                max,
            });
        }

        // Optional CPU package temperature via smctemp or osx-cpu-temp (never faked)
        let cpu_temp = if let Some(ref bin) = self.smctemp {
            run_stdout(bin, &["-c"]).and_then(|s| parse_first_float(&s))
        } else if let Some(ref bin) = self.osx_cpu_temp {
            run_stdout(bin, &[]).and_then(|s| parse_first_float(&s))
        } else {
            None
        };
        if let Some(t) = cpu_temp {
            if (5.0..=125.0).contains(&t) {
                let val = round1(t);
                let id = format!("{}/temperature/0", self.cpu_pfx);
                let (min, max) = record_minmax(&mut self.minmax, &id, val);
                sensors.push(ProbeSensor {
                    id,
                    name: "CPU Package".to_string(),
                    hw: self.cpu_brand.clone(),
                    val,
                    min,
                    max,
                });
            }
        }

        // Optional GPU temperature via smctemp -g
        if let Some(ref bin) = self.smctemp {
            if let Some(t) = run_stdout(bin, &["-g"]).and_then(|s| parse_first_float(&s)) {
                if (5.0..=125.0).contains(&t) {
                    let val = round1(t);
                    let id = format!("{}/temperature/0", self.gpu_pfx);
                    let (min, max) = record_minmax(&mut self.minmax, &id, val);
                    sensors.push(ProbeSensor {
                        id,
                        name: "GPU Core".to_string(),
                        hw: self.gpu_name.clone(),
                        val,
                        min,
                        max,
                    });
                }
            }
        }

        // Optional GPU utilization via IOAccelerator (zero root)
        if let Some(load) = read_ioaccelerator_gpu_load() {
            let val = round1(load.clamp(0.0, 100.0));
            let id = format!("{}/load/0", self.gpu_pfx);
            let (min, max) = record_minmax(&mut self.minmax, &id, val);
            sensors.push(ProbeSensor {
                id,
                name: "GPU Core".to_string(),
                hw: self.gpu_name.clone(),
                val,
                min,
                max,
            });
        }

        // Battery temperature via AppleSmartBattery (MacBooks; absent on desktop Macs)
        if let Some(batt_c) = read_battery_temp_c() {
            let val = round1(batt_c);
            let id = "/lpc/0/temperature/0".to_string();
            let (min, max) = record_minmax(&mut self.minmax, &id, val);
            sensors.push(ProbeSensor {
                id,
                name: "Battery".to_string(),
                hw: "AppleSmartBattery".to_string(),
                val,
                min,
                max,
            });
        }

        // Network throughput & totals via `netstat -ibn` delta
        let now = Instant::now();
        let cur_net = parse_netstat_ibn();
        let dt_secs = self
            .prev_net_at
            .map(|t| now.duration_since(t).as_secs_f64())
            .filter(|&d| d >= 0.05);

        let mut rates: HashMap<String, (f64, f64)> = HashMap::new();
        if let Some(dt) = dt_secs {
            for (iface, &(rx, tx)) in &cur_net {
                if let Some(&(prx, ptx)) = self.prev_net.get(iface) {
                    let rx_bps = rx.saturating_sub(prx) as f64 / dt;
                    let tx_bps = tx.saturating_sub(ptx) as f64 / dt;
                    rates.insert(iface.clone(), (rx_bps, tx_bps));
                }
            }
        }

        let chosen_iface = choose_primary_iface(&cur_net, &rates, self.active_iface.as_deref());
        self.prev_net = cur_net.clone();
        self.prev_net_at = Some(now);

        if let Some(iface) = chosen_iface {
            self.active_iface = Some(iface.clone());
            let (rx_total, tx_total) = cur_net.get(&iface).copied().unwrap_or((0, 0));
            let (rx_bps, tx_bps) = rates.get(&iface).copied().unwrap_or((0.0, 0.0));
            let gb = 1024.0 * 1024.0 * 1024.0;
            let down_gb = round1(rx_total as f64 / gb);
            let up_gb = round1(tx_total as f64 / gb);

            for (id, name, val) in [
                ("/nic/0/throughput/8", "Download Speed", rx_bps),
                ("/nic/0/throughput/7", "Upload Speed", tx_bps),
                ("/nic/0/data/3", "Data Downloaded", down_gb),
                ("/nic/0/data/2", "Data Uploaded", up_gb),
            ] {
                let (min, max) = record_minmax(&mut self.minmax, id, val);
                sensors.push(ProbeSensor {
                    id: id.to_string(),
                    name: name.to_string(),
                    hw: iface.clone(),
                    val,
                    min,
                    max,
                });
            }
        }

        Ok(ProbeReading { sensors })
    }
}

fn iface_rank(name: &str) -> u8 {
    if name == "en0" {
        3
    } else if name == "en1" {
        2
    } else if name.starts_with("en") {
        1
    } else {
        0
    }
}

fn choose_primary_iface(
    cur: &HashMap<String, (u64, u64)>,
    rates: &HashMap<String, (f64, f64)>,
    last: Option<&str>,
) -> Option<String> {
    if cur.is_empty() {
        return None;
    }
    // Prefer physical en* interface with active throughput > 100 B/s
    let active_traffic = rates
        .iter()
        .filter(|(_, (rx, tx))| rx + tx > 100.0)
        .max_by(|(na, (rxa, txa)), (nb, (rxb, txb))| {
            (iface_rank(na) > 0)
                .cmp(&(iface_rank(nb) > 0))
                .then_with(|| (rxa + txa).total_cmp(&(rxb + txb)))
                .then_with(|| iface_rank(na).cmp(&iface_rank(nb)))
        })
        .map(|(n, _)| n.clone());
    if active_traffic.is_some() {
        return active_traffic;
    }
    // Stay sticky on previously chosen active interface while idle
    if let Some(prev) = last {
        if let Some(&(rx, tx)) = cur.get(prev) {
            if rx + tx > 0 {
                return Some(prev.to_string());
            }
        }
    }
    // Fallback: prefer en0/en1/en* with highest cumulative traffic
    cur.iter()
        .max_by(|(na, (rxa, txa)), (nb, (rxb, txb))| {
            let a_active = rxa + txa > 0;
            let b_active = rxb + txb > 0;
            a_active
                .cmp(&b_active)
                .then_with(|| iface_rank(na).cmp(&iface_rank(nb)))
                .then_with(|| (rxa + txa).cmp(&(rxb + txb)))
        })
        .map(|(n, _)| n.clone())
}

// --- 2. AudioHub ---

enum AudioCmd {
    Apply {
        volume: Option<u8>,
        mute: Option<bool>,
        mic_mute: Option<bool>,
        app_id: Option<String>,
        output_id: Option<String>,
        reply: mpsc::SyncSender<Result<AudioState, String>>,
    },
}

pub struct AudioHub {
    state: Arc<Mutex<AudioState>>,
    tx: mpsc::Sender<AudioCmd>,
}

fn read_audio_state(
    switch_audio: Option<&Path>,
    last_input_vol: &mut u8,
) -> AudioState {
    let mut volume: u8 = 0;
    let mut muted = false;
    let mut has_mic = false;
    let mut mic_muted = false;

    if let Some(out) = run_stdout("osascript", &["-e", "get volume settings"]) {
        for part in out.trim().split(',') {
            if let Some((k, v)) = part.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "output volume" => {
                        if let Ok(n) = val.parse::<u8>() {
                            volume = n.min(100);
                        }
                    }
                    "output muted" => {
                        muted = val.eq_ignore_ascii_case("true");
                    }
                    "input volume" => {
                        if !val.eq_ignore_ascii_case("missing value") {
                            if let Ok(n) = val.parse::<u8>() {
                                let clamped = n.min(100);
                                has_mic = true;
                                mic_muted = clamped == 0;
                                if clamped > 0 {
                                    *last_input_vol = clamped;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let mut outputs = Vec::new();
    if let Some(bin) = switch_audio {
        let current = run_stdout(bin, &["-c", "-t", "output"])
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if let Some(list) = run_stdout(bin, &["-a", "-t", "output"]) {
            for line in list.lines() {
                let name = line.trim();
                if name.is_empty() {
                    continue;
                }
                outputs.push(AudioOutput {
                    id: name.to_string(),
                    name: name.to_string(),
                    active: !current.is_empty() && name == current,
                });
            }
        }
    }
    if outputs.is_empty() {
        outputs.push(AudioOutput {
            id: "default".to_string(),
            name: "Mac Audio".to_string(),
            active: true,
        });
    }

    AudioState {
        volume,
        muted,
        mic_muted,
        has_mic,
        sessions: Vec::new(),
        outputs,
    }
}

fn execute_audio_cmd(
    cmd: AudioCmd,
    switch_audio: Option<&Path>,
    last_input_vol: &mut u8,
) -> (AudioState, Result<AudioState, String>, mpsc::SyncSender<Result<AudioState, String>>) {
    let AudioCmd::Apply {
        volume,
        mute,
        mic_mute,
        app_id,
        output_id,
        reply,
    } = cmd;

    let mut err: Option<String> = None;

    if let Some(out_id) = output_id.filter(|s| !s.is_empty() && !s.starts_with('-')) {
        if let Some(bin) = switch_audio {
            let valid_out = run_stdout(bin, &["-a", "-t", "output"])
                .map(|raw| raw.lines().any(|l| l.trim() == out_id))
                .unwrap_or(false);
            if !valid_out {
                err = Some(format!("unknown audio output '{out_id}'"));
            } else {
                match Command::new(bin)
                    .args(["-t", "output", "-s", &out_id])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
                {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => {
                        let msg = String::from_utf8_lossy(&o.stderr).trim().to_string();
                        err = Some(if msg.is_empty() {
                            format!("SwitchAudioSource failed for '{out_id}'")
                        } else {
                            msg
                        });
                    }
                    Err(e) => err = Some(format!("SwitchAudioSource failed: {e}")),
                }
            }
        } else if out_id != "default" {
            err = Some("SwitchAudioSource not installed".to_string());
        }
    }

    // Per-app sessions are unsupported natively on macOS; only adjust master when app_id is None
    if err.is_none() && app_id.is_none() {
        if let Some(v) = volume {
            let clamped = v.min(100);
            let script = format!("set volume output volume {clamped}");
            if run_stdout("osascript", &["-e", &script]).is_none() {
                err = Some("failed to set output volume".to_string());
            }
        }
        if err.is_none() {
            if let Some(m) = mute {
                let flag = if m { "true" } else { "false" };
                let script = format!("set volume output muted {flag}");
                if run_stdout("osascript", &["-e", &script]).is_none() {
                    err = Some("failed to set output mute".to_string());
                }
            }
        }
    }

    if err.is_none() {
        if let Some(mm) = mic_mute {
            let target = if mm { 0 } else { (*last_input_vol).clamp(1, 100) };
            let script = format!("set volume input volume {target}");
            if run_stdout("osascript", &["-e", &script]).is_none() {
                err = Some("failed to set input volume".to_string());
            }
        }
    }

    let fresh = read_audio_state(switch_audio, last_input_vol);
    let result = match err {
        Some(e) => Err(e),
        None => Ok(fresh.clone()),
    };
    (fresh, result, reply)
}

impl AudioHub {
    pub fn spawn() -> Self {
        let state = Arc::new(Mutex::new(AudioState::default()));
        let (tx, rx) = mpsc::channel::<AudioCmd>();
        let state_bg = Arc::clone(&state);

        let _ = thread::Builder::new()
            .name("audio".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let switch_audio = find_in_path("SwitchAudioSource");
                let mut last_input_vol: u8 = 75;

                let init = read_audio_state(switch_audio.as_deref(), &mut last_input_vol);
                if let Ok(mut g) = state_bg.lock() {
                    *g = init;
                }

                loop {
                    match rx.recv_timeout(Duration::from_millis(1500)) {
                        Ok(cmd) => {
                            let (fresh, result, reply) =
                                execute_audio_cmd(cmd, switch_audio.as_deref(), &mut last_input_vol);
                            if let Ok(mut g) = state_bg.lock() {
                                *g = fresh;
                            }
                            let _ = reply.send(result);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let fresh =
                                read_audio_state(switch_audio.as_deref(), &mut last_input_vol);
                            if let Ok(mut g) = state_bg.lock() {
                                *g = fresh;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });

        Self { state, tx }
    }

    pub fn snapshot(&self) -> AudioState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn apply(
        &self,
        volume: Option<u8>,
        mute: Option<bool>,
        mic_mute: Option<bool>,
        app_id: Option<String>,
        output_id: Option<String>,
    ) -> Result<AudioState, String> {
        let (rtx, rrx) = mpsc::sync_channel(1);
        self.tx
            .send(AudioCmd::Apply {
                volume,
                mute,
                mic_mute,
                app_id,
                output_id,
                reply: rtx,
            })
            .map_err(|e| format!("audio send: {e}"))?;
        rrx.recv_timeout(Duration::from_secs(4))
            .map_err(|e| format!("audio reply: {e}"))?
    }
}

// --- 3. MediaHub ---

struct QueriedPlayer {
    id: &'static str,
    app: &'static str,
    playing: bool,
    title: String,
    artist: String,
}

enum MediaCmd {
    Trigger {
        action: String,
        source_id: Option<String>,
        reply: mpsc::SyncSender<Result<MediaState, String>>,
    },
}

pub struct MediaHub {
    state: Arc<Mutex<MediaState>>,
    tx: mpsc::Sender<MediaCmd>,
}

fn is_app_running(proc_name: &str) -> bool {
    Command::new("pgrep")
        .args(["-x", proc_name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn query_apple_player(id: &'static str, app: &'static str) -> Option<QueriedPlayer> {
    // Check process existence first so osascript never auto-launches or prompts for missing apps
    if !is_app_running(app) {
        return None;
    }
    let script = format!(
        "if application \"{app}\" is running then\n\
           tell application \"{app}\"\n\
             set st to player state as string\n\
             if st is \"stopped\" then return \"stopped\"\n\
             try\n\
               set tName to name of current track\n\
             on error\n\
               set tName to \"\"\n\
             end try\n\
             try\n\
               set tArtist to artist of current track\n\
             on error\n\
               set tArtist to \"\"\n\
             end try\n\
             set sep to character id 31\n\
             return st & sep & tName & sep & tArtist\n\
           end tell\n\
         end if"
    );
    let out = run_stdout("osascript", &["-e", &script])?;
    let trimmed = out.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() || trimmed == "stopped" {
        return None;
    }
    let mut parts = trimmed.split('\u{1f}');
    let status = parts.next().unwrap_or("").trim();
    let title = parts.next().unwrap_or("").trim().to_string();
    let artist = parts.next().unwrap_or("").trim().to_string();
    if title.is_empty() && artist.is_empty() {
        return None;
    }
    Some(QueriedPlayer {
        id,
        app,
        playing: status.eq_ignore_ascii_case("playing"),
        title,
        artist,
    })
}

fn poll_media_state(selected_source_id: &mut Option<String>) -> MediaState {
    let mut players = Vec::new();
    if let Some(p) = query_apple_player("spotify", "Spotify") {
        players.push(p);
    }
    if let Some(p) = query_apple_player("music", "Music") {
        players.push(p);
    }
    if players.is_empty() {
        return MediaState::default();
    }

    let sources: Vec<MediaSource> = players
        .iter()
        .map(|p| MediaSource {
            id: p.id.to_string(),
            name: p.app.to_string(),
            title: p.title.clone(),
            playing: p.playing,
        })
        .collect();

    let active_idx = selected_source_id
        .as_deref()
        .and_then(|sel| players.iter().position(|p| p.id == sel))
        .or_else(|| players.iter().position(|p| p.playing))
        .unwrap_or(0);

    let active = &players[active_idx];
    MediaState {
        has_session: true,
        playing: active.playing,
        title: active.title.clone(),
        artist: active.artist.clone(),
        app: active.app.to_string(),
        thumb_ver: 0,
        source_id: active.id.to_string(),
        sources,
    }
}

fn app_name_for_source(source_id: &str) -> Option<&'static str> {
    match source_id {
        "spotify" => Some("Spotify"),
        "music" => Some("Music"),
        _ => None,
    }
}

fn execute_media_trigger(
    action: &str,
    source_id: Option<String>,
    selected_source_id: &mut Option<String>,
    current: &MediaState,
) -> Result<MediaState, String> {
    match action {
        "select" => {
            *selected_source_id = source_id.filter(|s| !s.is_empty());
            Ok(poll_media_state(selected_source_id))
        }
        "toggle" | "next" | "prev" => {
            let as_cmd = match action {
                "toggle" => "playpause",
                "next" => "next track",
                "prev" => "previous track",
                _ => unreachable!(),
            };
            let target_id = source_id
                .filter(|s| !s.is_empty())
                .or_else(|| selected_source_id.clone())
                .or_else(|| {
                    if !current.source_id.is_empty() {
                        Some(current.source_id.clone())
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    if is_app_running("Spotify") {
                        Some("spotify".to_string())
                    } else if is_app_running("Music") {
                        Some("music".to_string())
                    } else {
                        None
                    }
                });

            if let Some(app) = target_id.as_deref().and_then(app_name_for_source) {
                if is_app_running(app) {
                    let script = format!(
                        "if application \"{app}\" is running then tell application \"{app}\" to {as_cmd}"
                    );
                    let _ = run_stdout("osascript", &["-e", &script]);
                    thread::sleep(Duration::from_millis(120));
                }
            }
            Ok(poll_media_state(selected_source_id))
        }
        _ => Err(format!("unknown action: {action}")),
    }
}

impl MediaHub {
    pub fn spawn() -> Self {
        let state = Arc::new(Mutex::new(MediaState::default()));
        let (tx, rx) = mpsc::channel::<MediaCmd>();
        let state_bg = Arc::clone(&state);

        let _ = thread::Builder::new()
            .name("media".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut selected_source_id: Option<String> = None;
                let mut last = poll_media_state(&mut selected_source_id);
                if let Ok(mut g) = state_bg.lock() {
                    *g = last.clone();
                }

                loop {
                    match rx.recv_timeout(Duration::from_millis(1500)) {
                        Ok(MediaCmd::Trigger {
                            action,
                            source_id,
                            reply,
                        }) => {
                            let res = execute_media_trigger(
                                &action,
                                source_id,
                                &mut selected_source_id,
                                &last,
                            );
                            if let Ok(ref fresh) = res {
                                last = fresh.clone();
                                if let Ok(mut g) = state_bg.lock() {
                                    *g = last.clone();
                                }
                            }
                            let _ = reply.send(res);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            last = poll_media_state(&mut selected_source_id);
                            if let Ok(mut g) = state_bg.lock() {
                                *g = last.clone();
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });

        Self { state, tx }
    }

    pub fn snapshot(&self) -> MediaState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn thumbnail(&self) -> Option<MediaThumb> {
        None
    }

    pub fn trigger(&self, action: &str, source_id: Option<&str>) -> Result<MediaState, String> {
        let (rtx, rrx) = mpsc::sync_channel(1);
        self.tx
            .send(MediaCmd::Trigger {
                action: action.to_string(),
                source_id: source_id.filter(|s| !s.is_empty()).map(str::to_string),
                reply: rtx,
            })
            .map_err(|e| format!("media send: {e}"))?;
        rrx.recv_timeout(Duration::from_secs(4))
            .map_err(|e| format!("media reply: {e}"))?
    }
}

// --- 4. ProcessMonitor ---

pub struct ProcessMonitor {
    num_cpus: f64,
}

impl ProcessMonitor {
    pub fn new() -> Self {
        Self {
            num_cpus: logical_cpus(),
        }
    }

    pub fn sample(&mut self, limit: usize) -> Vec<ProcEntry> {
        let Some(out) = run_stdout("ps", &["-axo", "pcpu=,rss=,comm="]) else {
            return Vec::new();
        };

        let mut by_name: HashMap<String, (f64, f64, u32)> = HashMap::new();
        for line in out.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((pcpu_str, rest)) = split_first_ws(trimmed) else {
                continue;
            };
            let Some((rss_str, comm_raw)) = split_first_ws(rest) else {
                continue;
            };
            let Ok(pcpu) = pcpu_str.parse::<f64>() else {
                continue;
            };
            let Ok(rss_kib) = rss_str.parse::<f64>() else {
                continue;
            };
            let comm = comm_raw.trim();
            if comm.is_empty() {
                continue;
            }
            let name = Path::new(comm)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(comm)
                .to_string();
            if name.is_empty() {
                continue;
            }
            let cpu_pct = if pcpu.is_finite() && pcpu > 0.0 {
                (pcpu / self.num_cpus).clamp(0.0, 100.0)
            } else {
                0.0
            };
            let ram_mb = if rss_kib.is_finite() && rss_kib > 0.0 {
                rss_kib / 1024.0
            } else {
                0.0
            };

            let entry = by_name.entry(name).or_insert((0.0, 0.0, 0));
            entry.0 += cpu_pct;
            entry.1 += ram_mb;
            entry.2 = entry.2.saturating_add(1);
        }

        let mut list: Vec<ProcEntry> = by_name
            .into_iter()
            .map(|(name, (cpu, ram, count))| ProcEntry {
                name,
                cpu_pct: round1(cpu.clamp(0.0, 100.0)),
                ram_mb: round1(ram),
                count,
            })
            .collect();

        list.sort_by(|a, b| {
            b.cpu_pct
                .total_cmp(&a.cpu_pct)
                .then_with(|| b.ram_mb.total_cmp(&a.ram_mb))
                .then_with(|| a.name.cmp(&b.name))
        });
        list.truncate(limit);
        list
    }
}

fn split_first_ws(s: &str) -> Option<(&str, &str)> {
    let trimmed = s.trim_start();
    let idx = trimmed.find(char::is_whitespace)?;
    Some((&trimmed[..idx], trimmed[idx..].trim_start()))
}

// --- 5. VolumeCache ---

pub struct VolumeCache {
    last_refresh: Option<Instant>,
    cached: Vec<DiskVolume>,
}

impl VolumeCache {
    pub fn new() -> Self {
        Self {
            last_refresh: None,
            cached: Vec::new(),
        }
    }

    pub fn get(&mut self) -> Vec<DiskVolume> {
        let stale = self
            .last_refresh
            .map(|t| t.elapsed().as_secs() >= 10)
            .unwrap_or(true);
        if !stale {
            return self.cached.clone();
        }
        self.last_refresh = Some(Instant::now());
        self.cached = query_disk_volumes();
        self.cached.clone()
    }
}

fn statvfs_volume(
    path: &Path,
    label: String,
    seen: &mut HashSet<(u64, u64)>,
) -> Option<DiskVolume> {
    let cpath = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(cpath.as_ptr(), &mut st) };
    if rc != 0 {
        return None;
    }
    let frsize = st.f_frsize as u64;
    let bsize = if frsize > 0 { frsize } else { st.f_bsize as u64 };
    let total_bytes = (st.f_blocks as u64).saturating_mul(bsize);
    if total_bytes == 0 {
        return None;
    }
    let fsid = st.f_fsid as u64;
    if !seen.insert((fsid, total_bytes)) {
        return None;
    }
    let free_bytes = (st.f_bavail as u64).saturating_mul(bsize);
    let used_bytes = total_bytes.saturating_sub(free_bytes);
    let gb = 1024.0 * 1024.0 * 1024.0;
    let total_gb = total_bytes as f64 / gb;
    let free_gb = free_bytes as f64 / gb;
    let used_gb = used_bytes as f64 / gb;
    let used_pct = (used_gb / total_gb) * 100.0;
    Some(DiskVolume {
        letter: label,
        total_gb: round1(total_gb),
        used_gb: round1(used_gb),
        free_gb: round1(free_gb),
        used_pct: round1(used_pct),
    })
}

fn query_disk_volumes() -> Vec<DiskVolume> {
    let mut out = Vec::new();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();

    if let Some(root) = statvfs_volume(Path::new("/"), "/".to_string(), &mut seen) {
        out.push(root);
    }

    if let Ok(entries) = fs::read_dir("/Volumes") {
        let mut mounts: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|ent| {
                let name = ent.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    return None;
                }
                let path = ent.path();
                // Skip symlinks pointing to "/" (e.g. /Volumes/Macintosh HD)
                if fs::read_link(&path).map(|t| t == Path::new("/")).unwrap_or(false) {
                    return None;
                }
                if path.is_dir() {
                    Some((name, path))
                } else {
                    None
                }
            })
            .collect();
        mounts.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, path) in mounts {
            if let Some(vol) = statvfs_volume(&path, name, &mut seen) {
                out.push(vol);
            }
        }
    }

    out
}

// --- 6. RAM Stats ---

fn total_ram_bytes() -> u64 {
    static TOTAL_RAM: OnceLock<u64> = OnceLock::new();
    *TOTAL_RAM.get_or_init(|| {
        run_stdout("sysctl", &["-n", "hw.memsize"])
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0)
    })
}

pub fn get_ram_stats() -> RamStats {
    let total_bytes = total_ram_bytes();
    if total_bytes == 0 {
        return RamStats::default();
    }

    let mut page_size: u64 = unsafe {
        let ps = libc::sysconf(libc::_SC_PAGESIZE);
        if ps > 0 { ps as u64 } else { 4096 }
    };
    let mut active_pages: u64 = 0;
    let mut wired_pages: u64 = 0;
    let mut compressor_pages: u64 = 0;

    if let Some(out) = run_stdout("vm_stat", &[]) {
        for (idx, line) in out.lines().enumerate() {
            if idx == 0 {
                if let Some(pos) = line.find("page size of ") {
                    let after = &line[pos + "page size of ".len()..];
                    if let Some(ps) = after
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .filter(|&n| n > 0)
                    {
                        page_size = ps;
                    }
                }
                continue;
            }
            if let Some((key, val)) = line.split_once(':') {
                let count = val.trim().trim_end_matches('.').parse::<u64>().unwrap_or(0);
                match key.trim() {
                    "Pages active" => active_pages = count,
                    "Pages wired down" => wired_pages = count,
                    "Pages occupied by compressor" => compressor_pages = count,
                    _ => {}
                }
            }
        }
    }

    let used_bytes = active_pages
        .saturating_add(wired_pages)
        .saturating_add(compressor_pages)
        .saturating_mul(page_size)
        .min(total_bytes);

    let gb = 1024.0 * 1024.0 * 1024.0;
    let total_gb = total_bytes as f64 / gb;
    let used_gb = used_bytes as f64 / gb;
    let used_pct = (used_gb / total_gb) * 100.0;

    RamStats {
        used_gb: round1(used_gb),
        total_gb: round1(total_gb),
        used_pct: round1(used_pct),
    }
}

// --- 7. Foreground App ---

pub fn get_foreground_app() -> Option<String> {
    static FG_CACHE: OnceLock<Mutex<Option<(Instant, Option<String>)>>> = OnceLock::new();
    let cache = FG_CACHE.get_or_init(|| Mutex::new(None));

    if let Ok(guard) = cache.lock() {
        if let Some((at, ref val)) = *guard {
            if at.elapsed() < Duration::from_millis(1500) {
                return val.clone();
            }
        }
    }

    let fresh = run_stdout(
        "osascript",
        &[
            "-e",
            "tell application \"System Events\" to get name of first application process whose frontmost is true",
        ],
    )
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty());

    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

// --- 8. RTSS Reader (Windows-only; inactive on macOS) ---

pub struct RtssReader;

impl RtssReader {
    pub fn new() -> Self {
        Self
    }

    pub fn sample(&mut self, _foreground_app: Option<&str>) -> RtssInfo {
        RtssInfo::default()
    }
}

// --- 9. Single Instance Guard ---

pub struct InstanceGuard {
    _file: File,
}

fn private_lock_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if let Ok(custom) = env::var("SENSR_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed);
            fs::create_dir_all(&dir).ok()?;
            return Some(dir);
        }
    }
    if let Ok(home) = env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed)
                .join("Library")
                .join("Application Support")
                .join("Sensr");
            fs::create_dir_all(&dir).ok()?;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            return Some(dir);
        }
    }
    // Minimal env fallback (no HOME): create/verify a private 0700 per-UID subdir (never chmod CWD)
    let uid = unsafe { libc::getuid() };
    let fallback = env::temp_dir().join(format!("sensr-lock-{uid}"));
    let _ = fs::DirBuilder::new().mode(0o700).create(&fallback);
    let md = fs::symlink_metadata(&fallback).ok()?;
    if md.is_dir() && !md.file_type().is_symlink() && md.uid() == uid && (md.permissions().mode() & 0o077) == 0 {
        Some(fallback)
    } else {
        None
    }
}

pub fn ensure_single_instance(port: u16, _elevating: bool) -> Option<InstanceGuard> {
    use std::os::unix::fs::OpenOptionsExt;
    let lock_path = private_lock_dir()?.join(format!("sensr-{port}.lock"));
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&lock_path)
        .ok()?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        eprintln!("Sensr is already running on port {port} (http://127.0.0.1:{port})");
        return None;
    }
    let _ = file.set_len(0);
    let _ = writeln!(file, "{}", std::process::id());
    Some(InstanceGuard { _file: file })
}

// --- 10. Elevation / Driver Stubs ---

pub fn is_elevated() -> bool {
    true
}

pub fn is_pawnio_installed() -> bool {
    true
}

pub fn trigger_elevated_relaunch(_open_on_start: bool) {}

// --- 11. Open URL ---

pub fn open_url(url: &str) {
    let _ = Command::new("open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

// --- 12. Main Loop & Signal Handling ---

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_signal(_sig: libc::c_int) {
    SHUTDOWN.store(true, Ordering::SeqCst);
}

pub fn local_hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if rc != 0 {
        return None;
    }
    let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let s = std::str::from_utf8(&buf[..nul]).ok()?.trim();
    let base = s.strip_suffix(".local").unwrap_or(s);
    if base.is_empty() || !base.is_ascii() {
        None
    } else {
        Some(base.to_string())
    }
}

pub fn run_main_loop(
    port: u16,
    lan_url_fn: fn(u16) -> String,
    auth: Arc<crate::AuthManager>,
    open_on_start: bool,
) {
    SHUTDOWN.store(false, Ordering::SeqCst);
    unsafe {
        libc::signal(
            libc::SIGINT,
            handle_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            handle_signal as *const () as libc::sighandler_t,
        );
    }

    let local_url = format!("http://127.0.0.1:{port}");
    let lan_url = lan_url_fn(port);
    println!("Sensr running:");
    println!("  Local: {local_url}");
    println!("  LAN:   {lan_url}");
    if let Some((code, ttl)) = auth.mint_pair_code() {
        println!("  Pair:  {lan_url}/?pair={code} (single-use, {}m)", ttl / 60);
    } else {
        println!("  Auth:  disabled (--no-auth)");
    }
    println!("Press Ctrl+C to stop.");

    if open_on_start {
        open_url(&local_url);
    }

    while !SHUTDOWN.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
    }
}

// --- 13. System Power Actions ---

pub fn system_power_action(action: &str) -> Result<(), String> {
    match action {
        "lock" => {
            // Actually lock the macOS session (unlike `pmset displaysleepnow` which only sleeps display)
            let cg = "/System/Library/CoreServices/Menu Extras/User.menu/Contents/Resources/CGSession";
            if Path::new(cg).is_file()
                && Command::new(cg)
                    .arg("-suspend")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            {
                return Ok(());
            }
            let status = Command::new("osascript")
                .args([
                    "-e",
                    "tell application \"System Events\" to keystroke \"q\" using {control down, command down}",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| format!("lock failed: {e}"))?;
            if status.success() {
                Ok(())
            } else {
                Err("macOS screen lock failed (check Accessibility permission)".to_string())
            }
        }
        "monitor_off" => {
            thread::Builder::new()
                .name("mon-off".into())
                .spawn(|| {
                    thread::sleep(Duration::from_millis(150));
                    let _ = Command::new("pmset")
                        .arg("displaysleepnow")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                })
                .map_err(|e| format!("monitor_off spawn failed: {e}"))?;
            Ok(())
        }
        "sleep" => {
            thread::Builder::new()
                .name("sys-sleep".into())
                .spawn(|| {
                    thread::sleep(Duration::from_millis(150));
                    let _ = Command::new("pmset")
                        .arg("sleepnow")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                })
                .map_err(|e| format!("sleep spawn failed: {e}"))?;
            Ok(())
        }
        _ => Err(format!("unknown action: {action}")),
    }
}

// --- 14. LAN IP Detection ---

pub fn detect_lan_ip() -> String {
    let mut best: Option<((bool, u8, u8), String)> = None;
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();

    if unsafe { libc::getifaddrs(&mut ifap) } == 0 && !ifap.is_null() {
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = unsafe { &*cur };
            cur = ifa.ifa_next;

            if ifa.ifa_name.is_null() || ifa.ifa_addr.is_null() {
                continue;
            }
            let flags = ifa.ifa_flags;
            if (flags & (libc::IFF_UP as u32)) == 0
                || (flags & (libc::IFF_RUNNING as u32)) == 0
                || (flags & (libc::IFF_LOOPBACK as u32)) != 0
            {
                continue;
            }

            let family = unsafe { (*ifa.ifa_addr).sa_family };
            if i32::from(family) != libc::AF_INET {
                continue;
            }

            let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
                .to_string_lossy()
                .into_owned();
            if is_excluded_net_iface(&name) {
                continue;
            }

            let sa = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
            let [a, b, c, d] = u32::from_be(sa.sin_addr.s_addr).to_be_bytes();
            if a == 0 || a == 127 || (a == 169 && b == 254) {
                continue;
            }

            let range_tier: u8 = if a == 192 && b == 168 {
                3
            } else if a == 172 && (16..=31).contains(&b) {
                2
            } else if a == 10 {
                1
            } else {
                0
            };
            let iface_tier = iface_rank(&name);
            let score = (iface_tier > 0, range_tier, iface_tier);
            let ip = format!("{a}.{b}.{c}.{d}");

            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, ip));
            }
        }
        unsafe { libc::freeifaddrs(ifap) };
    }

    if let Some((_, ip)) = best {
        return ip;
    }

    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("1.1.1.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() && !ip.is_unspecified() {
                    return ip.to_string();
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

// --- 15. Data Directory ---

pub fn default_data_dir(exe_dir: &Path) -> PathBuf {
    if let Ok(home) = env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed)
                .join("Library")
                .join("Application Support")
                .join("Sensr");
            let _ = fs::create_dir_all(&dir);
            return dir;
        }
    }
    exe_dir.to_path_buf()
}

// --- 16 & 17. Process Memory & Working Set ---

pub fn process_memory_mb() -> (f64, f64) {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    if rc == 0 && usage.ru_maxrss > 0 {
        // On macOS, ru_maxrss is reported in bytes
        let mb = round1(usage.ru_maxrss as f64 / (1024.0 * 1024.0));
        return (mb, mb);
    }
    (0.0, 0.0)
}

// --- 18. Local Time Helpers ---

pub fn today_ymd_string() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ptr = unsafe { libc::localtime_r(&secs, &mut tm) };
    if ptr.is_null() {
        return "1970-01-01".to_string();
    }
    format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

pub fn local_ymd_hms_to_unix_ms(
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    min: u16,
    sec: u16,
) -> Option<i64> {
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = i32::from(year) - 1900;
    tm.tm_mon = i32::from(month) - 1;
    tm.tm_mday = i32::from(day);
    tm.tm_hour = i32::from(hour);
    tm.tm_min = i32::from(min);
    tm.tm_sec = i32::from(sec);
    tm.tm_isdst = -1;
    let t = unsafe { libc::mktime(&mut tm) };
    if t == -1 {
        return None;
    }
    Some((t as i64) * 1000)
}

// --- 19. Autostart LaunchAgent ---

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn manage_autostart(enable: bool) -> Result<(), String> {
    let home = env::var("HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "HOME environment variable is not set".to_string())?;
    let agents_dir = PathBuf::from(home).join("Library").join("LaunchAgents");
    let plist_path = agents_dir.join("dev.sensr.agent.plist");

    if enable {
        fs::create_dir_all(&agents_dir)
            .map_err(|e| format!("failed to create LaunchAgents directory: {e}"))?;
        let exe = env::current_exe()
            .map_err(|e| format!("failed to locate current executable: {e}"))?;
        let exe_escaped = xml_escape(&exe.to_string_lossy());
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>Label</key>\n\
             \t<string>dev.sensr.agent</string>\n\
             \t<key>ProgramArguments</key>\n\
             \t<array>\n\
             \t\t<string>{exe_escaped}</string>\n\
             \t\t<string>--silent</string>\n\
             \t</array>\n\
             \t<key>RunAtLoad</key>\n\
             \t<true/>\n\
             \t<key>KeepAlive</key>\n\
             \t<false/>\n\
             \t<key>EnvironmentVariables</key>\n\
             \t<dict>\n\
             \t\t<key>PATH</key>\n\
             \t\t<string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>\n\
             \t</dict>\n\
             </dict>\n\
             </plist>\n"
        );

        if plist_path.exists() {
            let _ = Command::new("launchctl")
                .args(["unload", "-w"])
                .arg(&plist_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        fs::write(&plist_path, plist)
            .map_err(|e| format!("failed to write LaunchAgent plist: {e}"))?;

        let out = Command::new("launchctl")
            .args(["load", "-w"])
            .arg(&plist_path)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run launchctl load: {e}"))?;
        if !out.status.success() {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if msg.is_empty() {
                "launchctl load failed".to_string()
            } else {
                format!("launchctl load failed: {msg}")
            });
        }
        Ok(())
    } else {
        if plist_path.exists() {
            let _ = Command::new("launchctl")
                .args(["unload", "-w"])
                .arg(&plist_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            fs::remove_file(&plist_path)
                .map_err(|e| format!("failed to remove LaunchAgent plist: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_battery_temp_deci_and_centi_kelvin_and_tree_prefix() {
        let deci = "|   \"Temperature\" = 3052\n";
        let c = parse_battery_temp_c(deci).expect("deci-Kelvin");
        assert!((c - 32.05).abs() < 0.1, "got {c}");

        let centi = "    \"Temperature\" = 30520\n";
        let c2 = parse_battery_temp_c(centi).expect("centi-Kelvin");
        assert!((c2 - 32.05).abs() < 0.1, "got {c2}");

        let virt = "  | \"VirtualTemperature\" = 3450\n";
        let c3 = parse_battery_temp_c(virt).expect("VirtualTemperature");
        assert!((c3 - 34.5).abs() < 0.01, "got {c3}");
    }

    #[test]
    fn parses_floats_and_runtime_macos_smoke() {
        assert_eq!(parse_first_float("CPU die temperature: 52.4 C"), Some(52.4));
        assert_eq!(parse_first_float("no numbers here"), None);
        assert_eq!(today_ymd_string().len(), 10);
        assert!(local_ymd_hms_to_unix_ms(2025, 6, 15, 12, 0, 0).is_some());
        assert!(get_ram_stats().total_gb > 0.0);
        assert!(!detect_lan_ip().is_empty());
    }
}
