use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::{CStr, CString};
use std::fs::{self, File, OpenOptions};
use std::net::UdpSocket;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::*;

// ============================================================================
// Common Helpers
// ============================================================================

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn run_cmd_stdout(bin: &str, args: &[&str], force_c_locale: bool) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    if force_c_locale {
        cmd.env("LC_ALL", "C");
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_cmd_ok(bin: &str, args: &[&str], force_c_locale: bool) -> bool {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if force_c_locale {
        cmd.env("LC_ALL", "C");
    }
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn is_ignored_net_iface(iface: &str) -> bool {
    let lower = iface.to_ascii_lowercase();
    if lower == "lo" {
        return true;
    }
    [
        "docker",
        "veth",
        "br-",
        "virbr",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "zt",
    ]
    .iter()
    .any(|pfx| lower.starts_with(pfx))
}

fn read_trimmed(path: &Path) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn page_size_bytes() -> u64 {
    let ps = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if ps > 0 { ps as u64 } else { 4096 }
}

// ============================================================================
// 1. Hardware ProbeManager (procfs / sysfs / hwmon / RAPL / nvidia-smi)
// ============================================================================

struct RaplState {
    energy_path: PathBuf,
    max_range_uj: u64,
    prev_energy_uj: u64,
    prev_at: Instant,
    last_watts: Option<f64>,
}

pub struct ProbeManager {
    cpu_brand: String,
    cpu_pfx: &'static str,
    prev_cpu_stat: Option<(u64, u64)>,
    last_cpu_load: f64,
    rapl: Option<RaplState>,
    has_nvidia_smi: bool,
    prev_net: HashMap<String, (u64, u64)>,
    prev_net_at: Instant,
    min_max: HashMap<String, (f64, f64)>,
}

fn detect_cpu_brand_and_prefix() -> (String, &'static str) {
    let raw = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let brand = parse_cpu_brand(&raw);
    let lower = brand.to_ascii_lowercase();
    let pfx = if lower.contains("amd")
        || lower.contains("ryzen")
        || lower.contains("epyc")
        || lower.contains("athlon")
    {
        "/amdcpu/0"
    } else if lower.contains("intel")
        || lower.contains("core(tm)")
        || lower.contains("xeon")
        || lower.contains("pentium")
        || lower.contains("celeron")
    {
        "/intelcpu/0"
    } else {
        "/linuxcpu/0"
    };
    (brand, pfx)
}

fn parse_cpu_brand(cpuinfo: &str) -> String {
    for key in ["model name", "Model", "Hardware"] {
        for line in cpuinfo.lines() {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case(key) {
                    let val = v.trim();
                    if !val.is_empty() {
                        return val.to_string();
                    }
                }
            }
        }
    }
    "Linux CPU".to_string()
}

fn read_proc_stat_totals() -> Option<(u64, u64)> {
    let raw = fs::read_to_string("/proc/stat").ok()?;
    parse_proc_stat_cpu_line(&raw)
}

fn parse_proc_stat_cpu_line(raw: &str) -> Option<(u64, u64)> {
    let line = raw.lines().find(|l| l.starts_with("cpu "))?;
    // First 8 numeric fields: user nice system idle iowait irq softirq steal
    // (guest/guest_nice are already included in user/nice on Linux)
    let nums: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .take(8)
        .filter_map(|t| t.parse::<u64>().ok())
        .collect();
    if nums.len() < 4 {
        return None;
    }
    let total: u64 = nums.iter().copied().sum();
    let idle = nums[3].saturating_add(*nums.get(4).unwrap_or(&0));
    Some((total, idle))
}

fn probe_rapl() -> Option<RaplState> {
    let candidates = [
        "/sys/class/powercap/intel-rapl:0",
        "/sys/class/powercap/intel-rapl/intel-rapl:0",
        "/sys/class/powercap/amd-rapl:0",
        "/sys/class/powercap/amd-rapl/amd-rapl:0",
    ];
    for dir in candidates {
        let energy_path = PathBuf::from(dir).join("energy_uj");
        if let Some(cur) = read_trimmed(&energy_path).and_then(|s| s.parse::<u64>().ok()) {
            let max_range_uj = read_trimmed(&PathBuf::from(dir).join("max_energy_range_uj"))
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            return Some(RaplState {
                energy_path,
                max_range_uj,
                prev_energy_uj: cur,
                prev_at: Instant::now(),
                last_watts: None,
            });
        }
    }
    None
}

fn read_core_clocks_mhz() -> Vec<(u32, f64)> {
    let mut sysfs_cpus: Vec<(u32, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for ent in entries.flatten() {
            let name = ent.file_name();
            let name_str = name.to_string_lossy();
            if let Some(rest) = name_str.strip_prefix("cpu") {
                if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(idx) = rest.parse::<u32>() {
                        sysfs_cpus.push((idx, ent.path()));
                    }
                }
            }
        }
    }
    sysfs_cpus.sort_by_key(|(idx, _)| *idx);

    let mut clocks = Vec::new();
    for (idx, path) in sysfs_cpus {
        let cpufreq = path.join("cpufreq");
        let khz = read_trimmed(&cpufreq.join("scaling_cur_freq"))
            .or_else(|| read_trimmed(&cpufreq.join("cpuinfo_cur_freq")))
            .and_then(|s| s.parse::<f64>().ok());
        if let Some(val_khz) = khz {
            let mhz = val_khz / 1000.0;
            if mhz.is_finite() && mhz > 0.0 {
                clocks.push((idx, round1(mhz)));
            }
        }
    }

    if !clocks.is_empty() {
        return clocks;
    }

    // Fallback to /proc/cpuinfo `cpu MHz` lines
    if let Ok(raw) = fs::read_to_string("/proc/cpuinfo") {
        let mut idx = 0u32;
        for line in raw.lines() {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("cpu mhz") {
                    if let Ok(mhz) = v.trim().parse::<f64>() {
                        if mhz.is_finite() && mhz > 0.0 {
                            clocks.push((idx, round1(mhz)));
                            idx += 1;
                        }
                    }
                }
            }
        }
    }
    clocks
}

fn read_proc_net_dev() -> Vec<(String, u64, u64)> {
    let Ok(raw) = fs::read_to_string("/proc/net/dev") else {
        return Vec::new();
    };
    parse_proc_net_dev(&raw)
}

fn parse_proc_net_dev(raw: &str) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    for line in raw.lines().skip(2) {
        let Some((left, right)) = line.split_once(':') else {
            continue;
        };
        let iface = left.trim();
        if iface.is_empty() || is_ignored_net_iface(iface) {
            continue;
        }
        let cols: Vec<&str> = right.split_whitespace().collect();
        let rx = cols.first().and_then(|s| s.parse::<u64>().ok());
        let tx = cols.get(8).and_then(|s| s.parse::<u64>().ok());
        if let (Some(rx_b), Some(tx_b)) = (rx, tx) {
            out.push((iface.to_string(), rx_b, tx_b));
        }
    }
    out
}

fn is_iface_oper_up(iface: &str) -> bool {
    let p = PathBuf::from("/sys/class/net").join(iface).join("operstate");
    read_trimmed(&p)
        .map(|s| s.eq_ignore_ascii_case("up"))
        .unwrap_or(false)
}

fn hwmon_numeric_index(name: &str) -> u32 {
    name.strip_prefix("hwmon")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(u32::MAX)
}

fn collect_hwmon_channels(dir: &Path, prefix: &str, suffix: &str) -> Vec<(u32, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for ent in entries.flatten() {
        let fname = ent.file_name();
        let s = fname.to_string_lossy();
        if let Some(rest) = s.strip_prefix(prefix).and_then(|r| r.strip_suffix(suffix)) {
            if let Ok(ch) = rest.parse::<u32>() {
                out.push((ch, ent.path()));
            }
        }
    }
    out.sort_by_key(|(ch, _)| *ch);
    out
}

fn read_drm_fallback_gpu_busy() -> Option<f64> {
    let entries = fs::read_dir("/sys/class/drm").ok()?;
    let mut cards: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("card") && !name.contains('-') {
                Some((name, e.path()))
            } else {
                None
            }
        })
        .collect();
    cards.sort_by(|a, b| a.0.cmp(&b.0));

    for (_, card_path) in cards {
        if let Some(val) = read_trimmed(&card_path.join("device").join("gpu_busy_percent"))
            .and_then(|s| s.parse::<f64>().ok())
        {
            if val.is_finite() && (0.0..=100.0).contains(&val) {
                return Some(round1(val));
            }
        }
    }
    None
}

fn read_thermal_zone_cpu_temp() -> Option<(String, f64)> {
    let entries = fs::read_dir("/sys/class/thermal").ok()?;
    let mut candidates: Vec<(u8, String, f64)> = Vec::new();
    for ent in entries.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        if !name.starts_with("thermal_zone") {
            continue;
        }
        let dir = ent.path();
        let ztype = read_trimmed(&dir.join("type")).unwrap_or_default();
        let Some(raw_mc) = read_trimmed(&dir.join("temp")).and_then(|s| s.parse::<f64>().ok())
        else {
            continue;
        };
        let c = raw_mc / 1000.0;
        if !c.is_finite() || c <= 0.0 || c > 140.0 {
            continue;
        }
        let zl = ztype.to_ascii_lowercase();
        let prio = if zl.contains("x86_pkg_temp") || zl.contains("cpu") || zl == "tcpu" {
            3
        } else if zl.contains("soc") || zl.contains("package") {
            2
        } else if zl == "acpitz" {
            1
        } else {
            0
        };
        if prio > 0 {
            candidates.push((prio, ztype, round1(c)));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().next().map(|(_, z, c)| (z, c))
}

impl ProbeManager {
    pub fn new(_data_dir: &Path) -> Self {
        let (cpu_brand, cpu_pfx) = detect_cpu_brand_and_prefix();
        let prev_cpu_stat = read_proc_stat_totals();
        let rapl = probe_rapl();
        let has_nvidia_smi = find_in_path("nvidia-smi").is_some();

        let mut prev_net = HashMap::new();
        for (iface, rx, tx) in read_proc_net_dev() {
            prev_net.insert(iface, (rx, tx));
        }

        Self {
            cpu_brand,
            cpu_pfx,
            prev_cpu_stat,
            last_cpu_load: 0.0,
            rapl,
            has_nvidia_smi,
            prev_net,
            prev_net_at: Instant::now(),
            min_max: HashMap::new(),
        }
    }

    fn push_sensor(
        &mut self,
        sensors: &mut Vec<ProbeSensor>,
        id: String,
        name: String,
        hw: String,
        val: f64,
    ) {
        if !val.is_finite() {
            return;
        }
        let entry = self.min_max.entry(id.clone()).or_insert((val, val));
        if val < entry.0 {
            entry.0 = val;
        }
        if val > entry.1 {
            entry.1 = val;
        }
        let (min_v, max_v) = *entry;
        sensors.push(ProbeSensor {
            id,
            name,
            hw,
            val,
            min: Some(min_v),
            max: Some(max_v),
        });
    }

    pub fn poll(&mut self) -> Result<ProbeReading, String> {
        let mut sensors: Vec<ProbeSensor> = Vec::with_capacity(64);
        let cpu_hw = self.cpu_brand.clone();
        let cpu_pfx = self.cpu_pfx;

        // 1. CPU Total Load from /proc/stat delta
        if let Some((total, idle)) = read_proc_stat_totals() {
            if let Some((prev_total, prev_idle)) = self.prev_cpu_stat {
                let d_total = total.saturating_sub(prev_total);
                let d_idle = idle.saturating_sub(prev_idle);
                if d_total > 0 {
                    let busy = d_total.saturating_sub(d_idle);
                    let pct = ((busy as f64 / d_total as f64) * 100.0).clamp(0.0, 100.0);
                    self.last_cpu_load = round1(pct);
                }
            }
            self.prev_cpu_stat = Some((total, idle));
        }
        self.push_sensor(
            &mut sensors,
            format!("{cpu_pfx}/load/0"),
            "CPU Total".to_string(),
            cpu_hw.clone(),
            self.last_cpu_load,
        );

        // 2. Per-core clocks (MHz)
        for (i, mhz) in read_core_clocks_mhz() {
            self.push_sensor(
                &mut sensors,
                format!("{cpu_pfx}/clock/{i}"),
                format!("Core #{i}"),
                cpu_hw.clone(),
                mhz,
            );
        }

        // 3. Optional NVIDIA GPU via nvidia-smi (probed once at startup; emitted before
        //    hwmon so discrete NVIDIA GPUs take priority over integrated AMD/Intel GPUs)
        if self.has_nvidia_smi {
            match run_cmd_stdout(
                "nvidia-smi",
                &[
                    "--query-gpu=name,temperature.gpu,utilization.gpu,power.draw,fan.speed",
                    "--format=csv,noheader,nounits",
                ],
                true,
            ) {
                Some(out) => {
                    if let Some(parsed) = parse_nvidia_smi_line(&out) {
                        if let Some(temp) = parsed.temp_c {
                            self.push_sensor(
                                &mut sensors,
                                "/gpu-nvidia/0/temperature/0".to_string(),
                                "GPU Core".to_string(),
                                parsed.name.clone(),
                                round1(temp),
                            );
                        }
                        if let Some(util) = parsed.util_pct {
                            self.push_sensor(
                                &mut sensors,
                                "/gpu-nvidia/0/load/0".to_string(),
                                "GPU Core".to_string(),
                                parsed.name.clone(),
                                round1(util),
                            );
                        }
                        if let Some(pwr) = parsed.power_w {
                            self.push_sensor(
                                &mut sensors,
                                "/gpu-nvidia/0/power/0".to_string(),
                                "GPU Package".to_string(),
                                parsed.name,
                                round1(pwr),
                            );
                        }
                    }
                }
                None => {
                    // Driver inactive or nvidia-smi failed; stop spawning every second
                    self.has_nvidia_smi = false;
                }
            }
        }

        // 4. Hardware monitoring sensors from /sys/class/hwmon/hwmon*
        let mut hwmon_dirs: Vec<(u32, PathBuf)> = Vec::new();
        if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().into_owned();
                if name.starts_with("hwmon") {
                    hwmon_dirs.push((hwmon_numeric_index(&name), ent.path()));
                }
            }
        }
        hwmon_dirs.sort_by_key(|(idx, _)| *idx);

        let mut cpu_temp_idx = 0usize;
        let mut amd_gpu_idx = 0usize;
        let mut intel_gpu_idx = 0usize;
        let mut nouveau_gpu_idx = 0usize;
        let mut drive_idx = 0usize;
        let mut dimm_idx = 0usize;
        let mut lpc_temp_idx = 0usize;
        let mut lpc_fan_idx = 0usize;
        let mut first_hwmon_gpu: Option<(String, String, bool)> = None;

        for (_, dir) in hwmon_dirs {
            let raw_name = read_trimmed(&dir.join("name")).unwrap_or_else(|| "hwmon".to_string());
            let lower = raw_name.to_ascii_lowercase();

            let temp_inputs = collect_hwmon_channels(&dir, "temp", "_input");
            let fan_inputs = collect_hwmon_channels(&dir, "fan", "_input");

            let is_cpu_chip = matches!(
                lower.as_str(),
                "k10temp" | "zenpower" | "coretemp" | "cpu_thermal" | "x86_pkg_temp"
            );
            let is_gpu_chip = matches!(lower.as_str(), "amdgpu" | "nouveau" | "i915" | "xe");
            let is_drive_chip = matches!(lower.as_str(), "nvme" | "drivetemp");
            let is_mem_chip = matches!(lower.as_str(), "spd5118" | "jc42")
                || lower.starts_with("ddr");

            if is_cpu_chip {
                for (ch, tpath) in temp_inputs {
                    let Some(raw_mc) = read_trimmed(&tpath).and_then(|s| s.parse::<f64>().ok())
                    else {
                        continue;
                    };
                    let c = raw_mc / 1000.0;
                    if !c.is_finite() || c <= 0.0 || c > 140.0 {
                        continue;
                    }
                    let label = read_trimmed(&dir.join(format!("temp{ch}_label")))
                        .unwrap_or_else(|| {
                            if cpu_temp_idx == 0 {
                                "CPU Package".to_string()
                            } else {
                                format!("CPU Temp {}", cpu_temp_idx + 1)
                            }
                        });
                    self.push_sensor(
                        &mut sensors,
                        format!("{cpu_pfx}/temperature/{cpu_temp_idx}"),
                        label,
                        cpu_hw.clone(),
                        round1(c),
                    );
                    cpu_temp_idx += 1;
                }
            } else if is_gpu_chip {
                let (gpu_pfx, default_hw) = match lower.as_str() {
                    "amdgpu" => {
                        let pfx = format!("/gpu-amd/{amd_gpu_idx}");
                        amd_gpu_idx += 1;
                        (pfx, "AMD Radeon GPU")
                    }
                    "i915" | "xe" => {
                        let pfx = format!("/gpu-intel/{intel_gpu_idx}");
                        intel_gpu_idx += 1;
                        (pfx, "Intel Graphics")
                    }
                    _ => {
                        let pfx = format!("/gpu-nvidia/{nouveau_gpu_idx}");
                        nouveau_gpu_idx += 1;
                        (pfx, "NVIDIA GPU")
                    }
                };

                let gpu_hw = read_trimmed(&dir.join("device").join("product_name"))
                    .or_else(|| read_trimmed(&dir.join("device").join("model")))
                    .unwrap_or_else(|| default_hw.to_string());

                let mut gpu_temp_n = 0usize;
                let mut emitted_gpu_core = false;
                for (ch, tpath) in temp_inputs {
                    let Some(raw_mc) = read_trimmed(&tpath).and_then(|s| s.parse::<f64>().ok())
                    else {
                        continue;
                    };
                    let c = raw_mc / 1000.0;
                    if !c.is_finite() || c <= 0.0 || c > 140.0 {
                        continue;
                    }
                    let raw_lbl = read_trimmed(&dir.join(format!("temp{ch}_label")))
                        .unwrap_or_default();
                    let lbl_l = raw_lbl.to_ascii_lowercase();
                    let name = if lbl_l == "edge" || (raw_lbl.is_empty() && ch == 1) {
                        emitted_gpu_core = true;
                        "GPU Core".to_string()
                    } else if lbl_l.contains("junction")
                        || lbl_l.contains("hotspot")
                        || lbl_l.contains("hot spot")
                    {
                        "GPU Hot Spot".to_string()
                    } else if lbl_l == "mem" {
                        "GPU Memory Junction".to_string()
                    } else if !emitted_gpu_core && gpu_temp_n == 0 {
                        emitted_gpu_core = true;
                        "GPU Core".to_string()
                    } else if !raw_lbl.is_empty() {
                        raw_lbl
                    } else {
                        format!("GPU Temp {ch}")
                    };
                    self.push_sensor(
                        &mut sensors,
                        format!("{gpu_pfx}/temperature/{gpu_temp_n}"),
                        name,
                        gpu_hw.clone(),
                        round1(c),
                    );
                    gpu_temp_n += 1;
                }

                for (fan_n, (ch, fpath)) in fan_inputs.into_iter().enumerate() {
                    let Some(rpm) = read_trimmed(&fpath).and_then(|s| s.parse::<f64>().ok()) else {
                        continue;
                    };
                    if !rpm.is_finite() || rpm < 0.0 || rpm > 20_000.0 {
                        continue;
                    }
                    let name = read_trimmed(&dir.join(format!("fan{ch}_label")))
                        .unwrap_or_else(|| "GPU Fan".to_string());
                    self.push_sensor(
                        &mut sensors,
                        format!("{gpu_pfx}/fan/{fan_n}"),
                        name,
                        gpu_hw.clone(),
                        rpm.round(),
                    );
                }

                // GPU power from power1_average or power1_input (microwatts -> W)
                let power_uw = read_trimmed(&dir.join("power1_average"))
                    .or_else(|| read_trimmed(&dir.join("power1_input")))
                    .and_then(|s| s.parse::<f64>().ok());
                if let Some(uw) = power_uw {
                    let w = uw / 1_000_000.0;
                    if w.is_finite() && (0.0..=1500.0).contains(&w) {
                        self.push_sensor(
                            &mut sensors,
                            format!("{gpu_pfx}/power/0"),
                            "GPU Package".to_string(),
                            gpu_hw.clone(),
                            round1(w),
                        );
                    }
                }

                // GPU utilization from device/gpu_busy_percent
                let mut had_busy = false;
                if let Some(busy) = read_trimmed(&dir.join("device").join("gpu_busy_percent"))
                    .and_then(|s| s.parse::<f64>().ok())
                {
                    if busy.is_finite() && (0.0..=100.0).contains(&busy) {
                        self.push_sensor(
                            &mut sensors,
                            format!("{gpu_pfx}/load/0"),
                            "GPU Core".to_string(),
                            gpu_hw.clone(),
                            round1(busy),
                        );
                        had_busy = true;
                    }
                }
                if first_hwmon_gpu.is_none() {
                    first_hwmon_gpu = Some((gpu_pfx, gpu_hw, had_busy));
                }
            } else if is_drive_chip {
                let drive_hw = read_trimmed(&dir.join("device").join("model"))
                    .or_else(|| read_trimmed(&dir.join("device").join("name")))
                    .unwrap_or_else(|| raw_name.clone());
                let mut dtemp_n = 0usize;
                for (ch, tpath) in temp_inputs {
                    let Some(raw_mc) = read_trimmed(&tpath).and_then(|s| s.parse::<f64>().ok())
                    else {
                        continue;
                    };
                    let c = raw_mc / 1000.0;
                    if !c.is_finite() || c <= 0.0 || c > 140.0 {
                        continue;
                    }
                    let name = read_trimmed(&dir.join(format!("temp{ch}_label")))
                        .unwrap_or_else(|| {
                            if dtemp_n == 0 {
                                "Composite".to_string()
                            } else {
                                format!("Sensor {}", dtemp_n + 1)
                            }
                        });
                    self.push_sensor(
                        &mut sensors,
                        format!("/nvme/{drive_idx}/temperature/{dtemp_n}"),
                        name,
                        drive_hw.clone(),
                        round1(c),
                    );
                    dtemp_n += 1;
                }
                if dtemp_n > 0 {
                    drive_idx += 1;
                }
            } else if is_mem_chip {
                let mut mtemp_n = 0usize;
                let mem_hw = format!("DIMM #{}", dimm_idx + 1);
                for (ch, tpath) in temp_inputs {
                    let Some(raw_mc) = read_trimmed(&tpath).and_then(|s| s.parse::<f64>().ok())
                    else {
                        continue;
                    };
                    let c = raw_mc / 1000.0;
                    if !c.is_finite() || c <= 0.0 || c > 140.0 {
                        continue;
                    }
                    let name = read_trimmed(&dir.join(format!("temp{ch}_label")))
                        .unwrap_or_else(|| mem_hw.clone());
                    self.push_sensor(
                        &mut sensors,
                        format!("/memory/dimm/{dimm_idx}/temperature/{mtemp_n}"),
                        name,
                        mem_hw.clone(),
                        round1(c),
                    );
                    mtemp_n += 1;
                }
                if mtemp_n > 0 {
                    dimm_idx += 1;
                }
            } else {
                // Other board / LPC / fan controller chips
                for (ch, tpath) in temp_inputs {
                    let Some(raw_mc) = read_trimmed(&tpath).and_then(|s| s.parse::<f64>().ok())
                    else {
                        continue;
                    };
                    let c = raw_mc / 1000.0;
                    if !c.is_finite() || c <= 0.0 || c > 140.0 {
                        continue;
                    }
                    let name = read_trimmed(&dir.join(format!("temp{ch}_label")))
                        .unwrap_or_else(|| format!("{raw_name} Temp {ch}"));
                    self.push_sensor(
                        &mut sensors,
                        format!("/lpc/0/temperature/{lpc_temp_idx}"),
                        name,
                        raw_name.clone(),
                        round1(c),
                    );
                    lpc_temp_idx += 1;
                }
                for (ch, fpath) in fan_inputs {
                    let Some(rpm) = read_trimmed(&fpath).and_then(|s| s.parse::<f64>().ok()) else {
                        continue;
                    };
                    if !rpm.is_finite() || rpm < 0.0 || rpm > 20_000.0 {
                        continue;
                    }
                    let name = read_trimmed(&dir.join(format!("fan{ch}_label")))
                        .unwrap_or_else(|| format!("{raw_name} Fan {ch}"));
                    self.push_sensor(
                        &mut sensors,
                        format!("/lpc/0/fan/{lpc_fan_idx}"),
                        name,
                        raw_name.clone(),
                        rpm.round(),
                    );
                    lpc_fan_idx += 1;
                }
            }
        }

        // Fallback DRM GPU busy percent if hwmon GPU didn't have device/gpu_busy_percent
        if let Some((gpu_pfx, gpu_hw, false)) = first_hwmon_gpu {
            if let Some(busy) = read_drm_fallback_gpu_busy() {
                self.push_sensor(
                    &mut sensors,
                    format!("{gpu_pfx}/load/0"),
                    "GPU Core".to_string(),
                    gpu_hw,
                    busy,
                );
            }
        }

        // Fallback CPU temperature from /sys/class/thermal/thermal_zone* if no hwmon CPU temp
        if cpu_temp_idx == 0 {
            if let Some((_ztype, c)) = read_thermal_zone_cpu_temp() {
                self.push_sensor(
                    &mut sensors,
                    format!("{cpu_pfx}/temperature/0"),
                    "CPU Package".to_string(),
                    cpu_hw.clone(),
                    c,
                );
            }
        }

        // 5. CPU Package Power via RAPL energy_uj delta (optional, needs read permission)
        let mut rapl_watts: Option<f64> = None;
        if let Some(rapl) = self.rapl.as_mut() {
            if let Some(cur_uj) = read_trimmed(&rapl.energy_path).and_then(|s| s.parse::<u64>().ok())
            {
                let now = Instant::now();
                let dt = now.duration_since(rapl.prev_at).as_secs_f64();
                if dt >= 0.05 {
                    let delta_uj = if cur_uj >= rapl.prev_energy_uj {
                        Some(cur_uj - rapl.prev_energy_uj)
                    } else if rapl.max_range_uj > rapl.prev_energy_uj {
                        Some((rapl.max_range_uj - rapl.prev_energy_uj).saturating_add(cur_uj))
                    } else {
                        None
                    };
                    if let Some(duj) = delta_uj {
                        let w = (duj as f64 / 1_000_000.0) / dt;
                        if w.is_finite() && (0.0..=1000.0).contains(&w) {
                            rapl.last_watts = Some(round1(w));
                        }
                    }
                    rapl.prev_energy_uj = cur_uj;
                    rapl.prev_at = now;
                }
                rapl_watts = rapl.last_watts;
            }
        }
        if let Some(w) = rapl_watts {
            self.push_sensor(
                &mut sensors,
                format!("{cpu_pfx}/power/0"),
                "Package".to_string(),
                cpu_hw,
                w,
            );
        }

        // 6. Network throughput & totals from /proc/net/dev delta
        let now_net = Instant::now();
        let dt_net = now_net.duration_since(self.prev_net_at).as_secs_f64();
        self.prev_net_at = now_net;
        let current_ifaces = read_proc_net_dev();

        let mut best_iface: Option<(u8, f64, u64, String, f64, f64, u64, u64)> = None;
        let mut next_net: HashMap<String, (u64, u64)> = HashMap::with_capacity(current_ifaces.len());

        for (iface, rx, tx) in current_ifaces {
            let (down_bps, up_bps) = if dt_net >= 0.05 {
                if let Some(&(prev_rx, prev_tx)) = self.prev_net.get(&iface) {
                    let drx = rx.saturating_sub(prev_rx) as f64;
                    let dtx = tx.saturating_sub(prev_tx) as f64;
                    (drx / dt_net, dtx / dt_net)
                } else {
                    (0.0, 0.0)
                }
            } else {
                (0.0, 0.0)
            };
            next_net.insert(iface.clone(), (rx, tx));

            let is_up = if is_iface_oper_up(&iface) { 1u8 } else { 0u8 };
            let active_rate = down_bps + up_bps;
            let total_bytes = rx.saturating_add(tx);
            let better = match &best_iface {
                None => true,
                Some((b_up, b_rate, b_tot, _, _, _, _, _)) => {
                    is_up > *b_up
                        || (is_up == *b_up
                            && (active_rate > *b_rate + 1.0
                                || ((active_rate - *b_rate).abs() <= 1.0 && total_bytes > *b_tot)))
                }
            };
            if better {
                best_iface = Some((is_up, active_rate, total_bytes, iface, down_bps, up_bps, rx, tx));
            }
        }
        self.prev_net = next_net;

        if let Some((_, _, _, iface, down_bps, up_bps, rx, tx)) = best_iface {
            let gb = 1024.0 * 1024.0 * 1024.0;
            self.push_sensor(
                &mut sensors,
                "/nic/0/throughput/8".to_string(),
                "Download Speed".to_string(),
                iface.clone(),
                round2(down_bps),
            );
            self.push_sensor(
                &mut sensors,
                "/nic/0/throughput/7".to_string(),
                "Upload Speed".to_string(),
                iface.clone(),
                round2(up_bps),
            );
            self.push_sensor(
                &mut sensors,
                "/nic/0/data/3".to_string(),
                "Data Downloaded".to_string(),
                iface.clone(),
                round2(rx as f64 / gb),
            );
            self.push_sensor(
                &mut sensors,
                "/nic/0/data/2".to_string(),
                "Data Uploaded".to_string(),
                iface,
                round2(tx as f64 / gb),
            );
        }

        Ok(ProbeReading { sensors })
    }
}

struct NvidiaSmiRow {
    name: String,
    temp_c: Option<f64>,
    util_pct: Option<f64>,
    power_w: Option<f64>,
}

fn parse_nvidia_smi_line(output: &str) -> Option<NvidiaSmiRow> {
    let line = output.lines().find(|l| !l.trim().is_empty())?;
    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
    if parts.len() < 4 {
        return None;
    }
    let name = if parts[0].is_empty() {
        "NVIDIA GPU".to_string()
    } else {
        parts[0].to_string()
    };
    let temp_c = parts[1]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 140.0);
    let util_pct = parts[2]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (0.0..=100.0).contains(v));
    let power_w = parts[3]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (0.0..=1500.0).contains(v));
    Some(NvidiaSmiRow {
        name,
        temp_c,
        util_pct,
        power_w,
    })
}

// ============================================================================
// 2. AudioHub (PipeWire / PulseAudio via pactl)
// ============================================================================

enum AudioCmd {
    Set {
        volume: Option<u8>,
        mute: Option<bool>,
        mic_mute: Option<bool>,
        app_id: Option<String>,
        output_id: Option<String>,
        reply: mpsc::SyncSender<AudioState>,
    },
}

pub struct AudioHub {
    state: Arc<Mutex<AudioState>>,
    tx: mpsc::Sender<AudioCmd>,
}

impl AudioHub {
    pub fn spawn() -> Self {
        let state = Arc::new(Mutex::new(AudioState::default()));
        let (tx, rx) = mpsc::channel::<AudioCmd>();
        let state_bg = Arc::clone(&state);

        let _ = thread::Builder::new()
            .name("audio-linux".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let has_pactl = find_in_path("pactl").is_some();
                let mut app_indices: HashMap<String, Vec<u32>> = HashMap::new();

                if has_pactl {
                    let (init, map) = poll_pactl_state();
                    app_indices = map;
                    if let Ok(mut g) = state_bg.lock() {
                        *g = init;
                    }
                }

                loop {
                    let timeout = if has_pactl {
                        Duration::from_millis(1000)
                    } else {
                        Duration::from_secs(60)
                    };
                    match rx.recv_timeout(timeout) {
                        Ok(AudioCmd::Set {
                            volume,
                            mute,
                            mic_mute,
                            app_id,
                            output_id,
                            reply,
                        }) => {
                            if !has_pactl {
                                let _ = reply.send(AudioState::default());
                                continue;
                            }
                            apply_pactl_cmd(
                                volume,
                                mute,
                                mic_mute,
                                app_id.as_deref(),
                                output_id.as_deref(),
                                &mut app_indices,
                            );
                            let (fresh, map) = poll_pactl_state();
                            app_indices = map;
                            if let Ok(mut g) = state_bg.lock() {
                                *g = fresh.clone();
                            }
                            let _ = reply.send(fresh);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if has_pactl {
                                let (fresh, map) = poll_pactl_state();
                                app_indices = map;
                                if let Ok(mut g) = state_bg.lock() {
                                    *g = fresh;
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });

        Self { state, tx }
    }

    pub fn snapshot(&self) -> AudioState {
        self.state.lock().unwrap().clone()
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
            .send(AudioCmd::Set {
                volume,
                mute,
                mic_mute,
                app_id,
                output_id,
                reply: rtx,
            })
            .map_err(|e| format!("audio send: {e}"))?;
        rrx.recv_timeout(Duration::from_millis(2000))
            .map_err(|e| format!("audio reply: {e}"))
    }
}

fn parse_first_percent(text: &str) -> Option<u8> {
    for tok in text.split_whitespace() {
        if let Some(num_str) = tok.strip_suffix('%') {
            if let Ok(v) = num_str.trim().parse::<u16>() {
                return Some(v.min(100) as u8);
            }
        }
    }
    None
}

fn parse_quoted_prop_value(line: &str) -> Option<String> {
    let (_, rhs) = line.split_once('=')?;
    let trimmed = rhs.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed);
    if unquoted.is_empty() {
        None
    } else {
        Some(unquoted.to_string())
    }
}

fn parse_pactl_sinks(raw: &str, default_sink: &str) -> Vec<AudioOutput> {
    let mut outputs = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_desc: Option<String> = None;

    let flush = |outputs: &mut Vec<AudioOutput>,
                 name: &mut Option<String>,
                 desc: &mut Option<String>| {
        if let Some(id) = name.take() {
            let label = desc.take().filter(|d| !d.is_empty()).unwrap_or_else(|| id.clone());
            let active = !default_sink.is_empty() && id == default_sink;
            outputs.push(AudioOutput {
                id,
                name: label,
                active,
            });
        } else {
            *desc = None;
        }
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Sink #") {
            flush(&mut outputs, &mut cur_name, &mut cur_desc);
        } else if let Some(val) = trimmed.strip_prefix("Name:") {
            if cur_name.is_none() {
                let v = val.trim();
                if !v.is_empty() {
                    cur_name = Some(v.to_string());
                }
            }
        } else if let Some(val) = trimmed.strip_prefix("Description:") {
            if cur_desc.is_none() {
                let v = val.trim();
                if !v.is_empty() {
                    cur_desc = Some(v.to_string());
                }
            }
        }
    }
    flush(&mut outputs, &mut cur_name, &mut cur_desc);
    outputs
}

fn parse_pactl_sink_inputs(raw: &str) -> (Vec<AudioSession>, HashMap<String, Vec<u32>>) {
    struct RawInput {
        idx: u32,
        volume: u8,
        muted: bool,
        app_name: Option<String>,
        binary: Option<String>,
        media_name: Option<String>,
    }

    let mut items: Vec<RawInput> = Vec::new();
    let mut cur: Option<RawInput> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Sink Input #") {
            if let Some(prev) = cur.take() {
                items.push(prev);
            }
            if let Ok(idx) = rest.trim().parse::<u32>() {
                cur = Some(RawInput {
                    idx,
                    volume: 100,
                    muted: false,
                    app_name: None,
                    binary: None,
                    media_name: None,
                });
            }
        } else if let Some(entry) = cur.as_mut() {
            if let Some(rest) = trimmed.strip_prefix("Mute:") {
                entry.muted = rest.trim().eq_ignore_ascii_case("yes");
            } else if trimmed.starts_with("Volume:") {
                if let Some(v) = parse_first_percent(trimmed) {
                    entry.volume = v;
                }
            } else if trimmed.starts_with("application.name") {
                entry.app_name = parse_quoted_prop_value(trimmed);
            } else if trimmed.starts_with("application.process.binary") {
                entry.binary = parse_quoted_prop_value(trimmed);
            } else if trimmed.starts_with("media.name") {
                entry.media_name = parse_quoted_prop_value(trimmed);
            }
        }
    }
    if let Some(prev) = cur.take() {
        items.push(prev);
    }

    // Group by app name (lowercased key)
    let mut grouped: HashMap<String, (String, u8, bool, Vec<u32>)> = HashMap::new();
    for it in items {
        let display = it
            .app_name
            .or(it.binary)
            .or(it.media_name)
            .unwrap_or_else(|| format!("App #{}", it.idx));
        let key = display.to_ascii_lowercase();
        let entry = grouped
            .entry(key)
            .or_insert_with(|| (display, it.volume, it.muted, Vec::new()));
        if it.volume > entry.1 {
            entry.1 = it.volume;
        }
        entry.2 = entry.2 && it.muted;
        entry.3.push(it.idx);
    }

    let mut sessions = Vec::with_capacity(grouped.len());
    let mut index_map = HashMap::with_capacity(grouped.len());
    for (id, (name, volume, muted, indices)) in grouped {
        index_map.insert(id.clone(), indices);
        sessions.push(AudioSession {
            id,
            name,
            volume,
            muted,
        });
    }
    sessions.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    (sessions, index_map)
}

fn poll_pactl_state() -> (AudioState, HashMap<String, Vec<u32>>) {
    let volume = run_cmd_stdout("pactl", &["get-sink-volume", "@DEFAULT_SINK@"], true)
        .and_then(|s| parse_first_percent(&s))
        .unwrap_or(0);

    let muted = run_cmd_stdout("pactl", &["get-sink-mute", "@DEFAULT_SINK@"], true)
        .map(|s| s.to_ascii_lowercase().contains("yes"))
        .unwrap_or(false);

    let (has_mic, mic_muted) = match run_cmd_stdout(
        "pactl",
        &["get-source-mute", "@DEFAULT_SOURCE@"],
        true,
    ) {
        Some(s) if s.to_ascii_lowercase().contains("mute:") => {
            (true, s.to_ascii_lowercase().contains("yes"))
        }
        _ => (false, false),
    };

    let default_sink = run_cmd_stdout("pactl", &["get-default-sink"], true)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let outputs = run_cmd_stdout("pactl", &["list", "sinks"], true)
        .map(|s| parse_pactl_sinks(&s, &default_sink))
        .unwrap_or_default();

    let (sessions, index_map) = run_cmd_stdout("pactl", &["list", "sink-inputs"], true)
        .map(|s| parse_pactl_sink_inputs(&s))
        .unwrap_or_default();

    (
        AudioState {
            volume,
            muted,
            mic_muted,
            has_mic,
            sessions,
            outputs,
        },
        index_map,
    )
}

fn apply_pactl_cmd(
    volume: Option<u8>,
    mute: Option<bool>,
    mic_mute: Option<bool>,
    app_id: Option<&str>,
    output_id: Option<&str>,
    app_indices: &mut HashMap<String, Vec<u32>>,
) {
    if let Some(oid) = output_id.filter(|s| !s.is_empty() && !s.starts_with('-')) {
        let valid_sink = run_cmd_stdout("pactl", &["list", "sinks"], true)
            .map(|s| parse_pactl_sinks(&s, "").iter().any(|o| o.id == oid))
            .unwrap_or(false);
        if valid_sink {
            let _ = run_cmd_ok("pactl", &["set-default-sink", "--", oid], true);
        }
    }

    if let Some(aid) = app_id.filter(|s| !s.is_empty()) {
        let key = aid.to_ascii_lowercase();
        // Refresh sink-inputs before applying per-app commands so reused sink-input IDs never hit the wrong app
        if let Some(raw) = run_cmd_stdout("pactl", &["list", "sink-inputs"], true) {
            let (_, fresh_map) = parse_pactl_sink_inputs(&raw);
            *app_indices = fresh_map;
        }
        if let Some(indices) = app_indices.get(&key) {
            for &idx in indices {
                let idx_s = idx.to_string();
                if let Some(v) = volume {
                    let vol_s = format!("{}%", v.min(100));
                    let _ = run_cmd_ok("pactl", &["set-sink-input-volume", &idx_s, &vol_s], true);
                }
                if let Some(m) = mute {
                    let m_s = if m { "1" } else { "0" };
                    let _ = run_cmd_ok("pactl", &["set-sink-input-mute", &idx_s, m_s], true);
                }
            }
        }
    } else {
        if let Some(v) = volume {
            let vol_s = format!("{}%", v.min(100));
            let _ = run_cmd_ok(
                "pactl",
                &["set-sink-volume", "@DEFAULT_SINK@", &vol_s],
                true,
            );
        }
        if let Some(m) = mute {
            let m_s = if m { "1" } else { "0" };
            let _ = run_cmd_ok("pactl", &["set-sink-mute", "@DEFAULT_SINK@", m_s], true);
        }
    }

    if let Some(mm) = mic_mute {
        let m_s = if mm { "1" } else { "0" };
        let _ = run_cmd_ok("pactl", &["set-source-mute", "@DEFAULT_SOURCE@", m_s], true);
    }
}

// ============================================================================
// 3. MediaHub (MPRIS2 via playerctl)
// ============================================================================

enum MediaCmd {
    Toggle(mpsc::SyncSender<MediaState>),
    Next(mpsc::SyncSender<MediaState>),
    Prev(mpsc::SyncSender<MediaState>),
    Select {
        source_id: Option<String>,
        reply: mpsc::SyncSender<MediaState>,
    },
}

pub struct MediaHub {
    state: Arc<Mutex<MediaState>>,
    thumb: Arc<Mutex<Option<MediaThumb>>>,
    tx: mpsc::Sender<MediaCmd>,
}

impl MediaHub {
    pub fn spawn() -> Self {
        let state = Arc::new(Mutex::new(MediaState::default()));
        let thumb = Arc::new(Mutex::new(None::<MediaThumb>));
        let (tx, rx) = mpsc::channel::<MediaCmd>();
        let state_bg = Arc::clone(&state);
        let thumb_bg = Arc::clone(&thumb);

        let _ = thread::Builder::new()
            .name("media-linux".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let has_playerctl = find_in_path("playerctl").is_some();
                let mut selected_source_id: Option<String> = None;
                let mut last_art_url = String::new();
                let mut current_thumb_ver: u64 = 0;

                if has_playerctl {
                    let init = poll_mpris_state(
                        &mut selected_source_id,
                        &mut last_art_url,
                        &mut current_thumb_ver,
                        &thumb_bg,
                    );
                    if let Ok(mut g) = state_bg.lock() {
                        *g = init;
                    }
                }

                loop {
                    let timeout = if has_playerctl {
                        Duration::from_millis(1200)
                    } else {
                        Duration::from_secs(60)
                    };
                    let reply_tx = match rx.recv_timeout(timeout) {
                        Ok(cmd) => {
                            if !has_playerctl {
                                let rtx = match cmd {
                                    MediaCmd::Toggle(r)
                                    | MediaCmd::Next(r)
                                    | MediaCmd::Prev(r)
                                    | MediaCmd::Select { reply: r, .. } => r,
                                };
                                let _ = rtx.send(MediaState::default());
                                continue;
                            }
                            let (rtx, switched) =
                                exec_playerctl_cmd(cmd, &mut selected_source_id);
                            if switched {
                                last_art_url.clear();
                            } else {
                                thread::sleep(Duration::from_millis(40));
                            }
                            Some(rtx)
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };

                    if !has_playerctl {
                        continue;
                    }

                    let media = poll_mpris_state(
                        &mut selected_source_id,
                        &mut last_art_url,
                        &mut current_thumb_ver,
                        &thumb_bg,
                    );
                    if let Ok(mut g) = state_bg.lock() {
                        *g = media.clone();
                    }
                    if let Some(rtx) = reply_tx {
                        let _ = rtx.send(media);
                    }
                }
            });

        Self { state, thumb, tx }
    }

    pub fn snapshot(&self) -> MediaState {
        self.state.lock().unwrap().clone()
    }

    pub fn thumbnail(&self) -> Option<MediaThumb> {
        self.thumb.lock().unwrap().clone()
    }

    pub fn trigger(&self, action: &str, source_id: Option<&str>) -> Result<MediaState, String> {
        let (rtx, rrx) = mpsc::sync_channel(1);
        let cmd = match action {
            "toggle" => MediaCmd::Toggle(rtx),
            "next" => MediaCmd::Next(rtx),
            "prev" => MediaCmd::Prev(rtx),
            "select" => MediaCmd::Select {
                source_id: source_id.filter(|s| !s.is_empty()).map(str::to_string),
                reply: rtx,
            },
            _ => return Err("unknown action".to_string()),
        };
        self.tx.send(cmd).map_err(|e| format!("media send: {e}"))?;
        rrx.recv_timeout(Duration::from_millis(1500))
            .map_err(|_| "timeout".to_string())
    }
}

fn friendly_player_name(player_id: &str) -> String {
    let base = player_id.split('.').next().unwrap_or(player_id);
    match base.to_ascii_lowercase().as_str() {
        "spotify" => "Spotify".to_string(),
        "firefox" => "Firefox".to_string(),
        "chromium" | "chrome" | "google-chrome" => "Chrome".to_string(),
        "brave" => "Brave".to_string(),
        "edge" | "msedge" => "Edge".to_string(),
        "vlc" => "VLC".to_string(),
        "mpv" => "mpv".to_string(),
        "rhythmbox" => "Rhythmbox".to_string(),
        "strawberry" => "Strawberry".to_string(),
        "clementine" => "Clementine".to_string(),
        "elisa" => "Elisa".to_string(),
        "audacious" => "Audacious".to_string(),
        "plasma-browser-integration" => "Browser".to_string(),
        _ => {
            let mut chars = base.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => player_id.to_string(),
            }
        }
    }
}

fn exec_playerctl_cmd(
    cmd: MediaCmd,
    selected_source_id: &mut Option<String>,
) -> (mpsc::SyncSender<MediaState>, bool) {
    let run_target = |subcmd: &str, sel: &Option<String>| {
        if let Some(p) = sel.as_deref().filter(|p| !p.is_empty() && !p.starts_with('-')) {
            let valid = run_cmd_stdout("playerctl", &["-l"], false)
                .map(|raw| raw.lines().any(|l| l.trim() == p))
                .unwrap_or(false);
            if valid {
                let _ = run_cmd_ok("playerctl", &["-p", p, subcmd], false);
            }
        } else {
            let _ = run_cmd_ok("playerctl", &[subcmd], false);
        }
    };

    match cmd {
        MediaCmd::Toggle(rtx) => {
            run_target("play-pause", selected_source_id);
            (rtx, false)
        }
        MediaCmd::Next(rtx) => {
            run_target("next", selected_source_id);
            (rtx, false)
        }
        MediaCmd::Prev(rtx) => {
            run_target("previous", selected_source_id);
            (rtx, false)
        }
        MediaCmd::Select { source_id, reply } => {
            *selected_source_id = source_id;
            (reply, true)
        }
    }
}

struct PlayerSnap {
    id: String,
    app: String,
    playing: bool,
    title: String,
    artist: String,
    art_url: String,
}

fn parse_playerctl_meta(player_id: &str, raw: &str) -> PlayerSnap {
    let line = raw.lines().next().unwrap_or("");
    let mut parts = line.split('\x1f');
    let status = parts.next().unwrap_or("").trim();
    let title = parts.next().unwrap_or("").trim().to_string();
    let artist = parts.next().unwrap_or("").trim().to_string();
    let art_url = parts.next().unwrap_or("").trim().to_string();
    PlayerSnap {
        id: player_id.to_string(),
        app: friendly_player_name(player_id),
        playing: status.eq_ignore_ascii_case("playing"),
        title,
        artist,
        art_url,
    }
}

fn percent_decode_file_url(url: &str) -> Option<PathBuf> {
    let stripped = url.strip_prefix("file://")?;
    // Handle file://localhost/path or file:///path
    let raw_path = if let Some(rest) = stripped.strip_prefix("localhost/") {
        format!("/{rest}")
    } else if stripped.starts_with('/') {
        stripped.to_string()
    } else {
        return None;
    };

    let bytes = raw_path.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    decoded.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(decoded).ok().map(PathBuf::from)
}

fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn hash_bytes_js_safe(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    (h & 0x001F_FFFF_FFFF_FFFF).max(1)
}

fn poll_mpris_state(
    selected_source_id: &mut Option<String>,
    last_art_url: &mut String,
    current_thumb_ver: &mut u64,
    thumb_lock: &Arc<Mutex<Option<MediaThumb>>>,
) -> MediaState {
    let Some(list_raw) = run_cmd_stdout("playerctl", &["-l"], false) else {
        if !last_art_url.is_empty() || *current_thumb_ver != 0 {
            last_art_url.clear();
            *current_thumb_ver = 0;
            if let Ok(mut g) = thumb_lock.lock() {
                *g = None;
            }
        }
        return MediaState::default();
    };

    let player_ids: Vec<String> = list_raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(12)
        .map(str::to_string)
        .collect();

    if player_ids.is_empty() {
        if !last_art_url.is_empty() || *current_thumb_ver != 0 {
            last_art_url.clear();
            *current_thumb_ver = 0;
            if let Ok(mut g) = thumb_lock.lock() {
                *g = None;
            }
        }
        return MediaState::default();
    }

    let mut snaps: Vec<PlayerSnap> = Vec::with_capacity(player_ids.len());
    for pid in &player_ids {
        let fmt = "{{status}}\x1f{{title}}\x1f{{artist}}\x1f{{mpris:artUrl}}";
        if let Some(meta) = run_cmd_stdout("playerctl", &["-p", pid, "metadata", "--format", fmt], false)
        {
            snaps.push(parse_playerctl_meta(pid, &meta));
        } else {
            let playing = run_cmd_stdout("playerctl", &["-p", pid, "status"], false)
                .map(|s| s.trim().eq_ignore_ascii_case("playing"))
                .unwrap_or(false);
            snaps.push(PlayerSnap {
                id: pid.clone(),
                app: friendly_player_name(pid),
                playing,
                title: String::new(),
                artist: String::new(),
                art_url: String::new(),
            });
        }
    }

    let chosen_idx = if let Some(sel) = selected_source_id.as_deref() {
        if let Some(pos) = snaps.iter().position(|s| s.id == sel) {
            pos
        } else {
            *selected_source_id = None;
            snaps
                .iter()
                .position(|s| s.playing)
                .or_else(|| snaps.iter().position(|s| !s.title.is_empty()))
                .unwrap_or(0)
        }
    } else {
        snaps
            .iter()
            .position(|s| s.playing)
            .or_else(|| snaps.iter().position(|s| !s.title.is_empty()))
            .unwrap_or(0)
    };

    let active = &snaps[chosen_idx];

    // Load local file:// thumbnail when artUrl changes
    if active.art_url != *last_art_url {
        *last_art_url = active.art_url.clone();
        if let Some(path) = percent_decode_file_url(&active.art_url) {
            let loaded = fs::metadata(&path)
                .ok()
                .filter(|m| m.is_file() && m.len() > 0 && m.len() <= 8 * 1024 * 1024)
                .and_then(|_| fs::read(&path).ok());
            if let Some(bytes) = loaded {
                if let Some(mime) = detect_image_mime(&bytes) {
                    *current_thumb_ver = hash_bytes_js_safe(&bytes);
                    if let Ok(mut g) = thumb_lock.lock() {
                        *g = Some(MediaThumb {
                            content_type: mime.to_string(),
                            bytes,
                        });
                    }
                } else {
                    *current_thumb_ver = 0;
                    if let Ok(mut g) = thumb_lock.lock() {
                        *g = None;
                    }
                }
            } else {
                *current_thumb_ver = 0;
                if let Ok(mut g) = thumb_lock.lock() {
                    *g = None;
                }
            }
        } else {
            *current_thumb_ver = 0;
            if let Ok(mut g) = thumb_lock.lock() {
                *g = None;
            }
        }
    }

    let sources: Vec<MediaSource> = snaps
        .iter()
        .map(|s| MediaSource {
            id: s.id.clone(),
            name: s.app.clone(),
            title: s.title.clone(),
            playing: s.playing,
        })
        .collect();

    MediaState {
        has_session: true,
        playing: active.playing,
        title: active.title.clone(),
        artist: active.artist.clone(),
        app: active.app.clone(),
        thumb_ver: *current_thumb_ver,
        source_id: active.id.clone(),
        sources,
    }
}

// ============================================================================
// 4. ProcessMonitor (/proc/[pid]/stat + comm + statm)
// ============================================================================

pub struct ProcessMonitor {
    clk_tck: f64,
    page_size: u64,
    num_cpus: f64,
    prev_times: HashMap<u32, u64>,
    prev_instant: Instant,
}

fn parse_proc_pid_stat(raw: &str) -> Option<(String, u64)> {
    let lparen = raw.find('(')?;
    let rparen = raw.rfind(')')?;
    if rparen <= lparen {
        return None;
    }
    let comm = raw[lparen + 1..rparen].trim().to_string();
    let rest = raw.get(rparen + 1..)?.trim();
    // Fields after ')': [0]=state(3), ..., [11]=utime(14), [12]=stime(15)
    let mut iter = rest.split_whitespace();
    let utime = iter.nth(11)?.parse::<u64>().ok()?;
    let stime = iter.next()?.parse::<u64>().ok()?;
    Some((comm, utime.saturating_add(stime)))
}

fn parse_proc_pid_statm_rss_pages(raw: &str) -> u64 {
    raw.split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

impl ProcessMonitor {
    pub fn new() -> Self {
        let tck = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        let clk_tck = if tck > 0 { tck as f64 } else { 100.0 };
        let page_size = page_size_bytes();
        let num_cpus = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1) as f64;
        Self {
            clk_tck,
            page_size,
            num_cpus,
            prev_times: HashMap::new(),
            prev_instant: Instant::now(),
        }
    }

    pub fn sample(&mut self, limit: usize) -> Vec<ProcEntry> {
        let now = Instant::now();
        let dt_secs = now.duration_since(self.prev_instant).as_secs_f64();
        let valid_dt = dt_secs >= 0.1;
        self.prev_instant = now;

        let mut new_times: HashMap<u32, u64> = HashMap::with_capacity(256);
        let mut by_name: HashMap<String, (f64, f64, u32)> = HashMap::new();

        let Ok(entries) = fs::read_dir("/proc") else {
            return Vec::new();
        };

        for ent in entries.flatten() {
            let fname = ent.file_name();
            let Some(pid) = fname.to_string_lossy().parse::<u32>().ok().filter(|&p| p > 0) else {
                continue;
            };
            let pdir = ent.path();
            let Ok(stat_raw) = fs::read_to_string(pdir.join("stat")) else {
                continue;
            };
            let Some((stat_comm, total_ticks)) = parse_proc_pid_stat(&stat_raw) else {
                continue;
            };
            let name = read_trimmed(&pdir.join("comm")).unwrap_or(stat_comm);
            if name.is_empty() {
                continue;
            }

            let mut cpu_pct = 0.0;
            if valid_dt {
                if let Some(&prev) = self.prev_times.get(&pid) {
                    let delta_ticks = total_ticks.saturating_sub(prev) as f64;
                    let cpu_secs = delta_ticks / self.clk_tck;
                    cpu_pct = ((cpu_secs / (dt_secs * self.num_cpus)) * 100.0).clamp(0.0, 100.0);
                }
            }
            new_times.insert(pid, total_ticks);

            let rss_pages = fs::read_to_string(pdir.join("statm"))
                .ok()
                .map(|s| parse_proc_pid_statm_rss_pages(&s))
                .unwrap_or(0);
            let ram_mb = (rss_pages.saturating_mul(self.page_size)) as f64 / (1024.0 * 1024.0);

            let entry = by_name.entry(name).or_insert((0.0, 0.0, 0));
            entry.0 += cpu_pct;
            entry.1 += ram_mb;
            entry.2 = entry.2.saturating_add(1);
        }

        self.prev_times = new_times;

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
        });
        list.truncate(limit);
        list
    }
}

// ============================================================================
// 5. VolumeCache (/proc/mounts + libc::statvfs, 10s cache)
// ============================================================================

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

fn unescape_mount_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            let oct = &bytes[i + 1..i + 4];
            if oct.iter().all(|b| (b'0'..=b'7').contains(b)) {
                let val = ((oct[0] - b'0') << 6) | ((oct[1] - b'0') << 3) | (oct[2] - b'0');
                out.push(val);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_real_local_fstype(fstype: &str) -> bool {
    matches!(
        fstype,
        "ext4"
            | "ext3"
            | "ext2"
            | "btrfs"
            | "xfs"
            | "zfs"
            | "f2fs"
            | "ntfs"
            | "ntfs3"
            | "fuseblk"
            | "vfat"
            | "exfat"
            | "reiserfs"
            | "jfs"
            | "bcachefs"
    )
}

fn query_disk_volumes() -> Vec<DiskVolume> {
    let Ok(raw) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };

    // Deduplicate by device: keep shortest mountpoint (preferring "/")
    let mut by_dev: HashMap<String, String> = HashMap::new();
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(dev) = parts.next() else { continue };
        let Some(mp_raw) = parts.next() else { continue };
        let Some(fstype) = parts.next() else { continue };

        if !is_real_local_fstype(fstype) {
            continue;
        }
        if dev.starts_with("/dev/loop") {
            continue;
        }
        let mp = unescape_mount_path(mp_raw);
        if mp.starts_with("/boot/efi")
            || mp.starts_with("/snap/")
            || mp.starts_with("/run/")
            || mp.starts_with("/var/lib/docker/")
            || mp.starts_with("/sys/")
            || mp.starts_with("/proc/")
            || mp.starts_with("/dev/")
        {
            continue;
        }

        let replace = match by_dev.get(dev) {
            None => true,
            Some(existing) => {
                mp == "/" || (existing != "/" && mp.len() < existing.len())
            }
        };
        if replace {
            by_dev.insert(dev.to_string(), mp);
        }
    }

    let mut seen_mounts: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let gb = 1024.0 * 1024.0 * 1024.0;

    for mp in by_dev.into_values() {
        if !seen_mounts.insert(mp.clone()) {
            continue;
        }
        let Ok(cpath) = CString::new(mp.as_str()) else {
            continue;
        };
        let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(cpath.as_ptr(), &mut vfs) };
        if rc != 0 {
            continue;
        }
        let block_size = if vfs.f_frsize > 0 {
            vfs.f_frsize as u64
        } else {
            vfs.f_bsize as u64
        };
        let total_bytes = (vfs.f_blocks as u64).saturating_mul(block_size);
        if total_bytes == 0 {
            continue;
        }
        let avail_bytes = (vfs.f_bavail as u64).saturating_mul(block_size);
        let total_gb = total_bytes as f64 / gb;
        let free_gb = avail_bytes as f64 / gb;
        let used_gb = (total_gb - free_gb).max(0.0);
        let used_pct = if total_gb > 0.0 {
            (used_gb / total_gb) * 100.0
        } else {
            0.0
        };
        out.push(DiskVolume {
            letter: mp,
            total_gb: round1(total_gb),
            used_gb: round1(used_gb),
            free_gb: round1(free_gb),
            used_pct: round1(used_pct),
        });
    }

    out.sort_by(|a, b| match (a.letter == "/", b.letter == "/") {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.letter.cmp(&b.letter),
    });
    out
}

// ============================================================================
// 6. get_ram_stats (/proc/meminfo)
// ============================================================================

fn parse_meminfo(raw: &str) -> RamStats {
    let mut mem_total: Option<u64> = None;
    let mut mem_avail: Option<u64> = None;
    let mut mem_free: u64 = 0;
    let mut buffers: u64 = 0;
    let mut cached: u64 = 0;

    for line in raw.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let val = rest
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<u64>().ok());
        let Some(kb) = val else { continue };
        match key.trim() {
            "MemTotal" => mem_total = Some(kb),
            "MemAvailable" => mem_avail = Some(kb),
            "MemFree" => mem_free = kb,
            "Buffers" => buffers = kb,
            "Cached" => cached = kb,
            _ => {}
        }
    }

    let Some(total_kb) = mem_total.filter(|&v| v > 0) else {
        return RamStats::default();
    };
    let avail_kb = mem_avail.unwrap_or_else(|| mem_free.saturating_add(buffers).saturating_add(cached));
    let used_kb = total_kb.saturating_sub(avail_kb);
    let total_gb = total_kb as f64 / (1024.0 * 1024.0);
    let used_gb = used_kb as f64 / (1024.0 * 1024.0);
    let used_pct = (used_kb as f64 / total_kb as f64) * 100.0;
    RamStats {
        used_gb: round1(used_gb),
        total_gb: round1(total_gb),
        used_pct: round1(used_pct),
    }
}

pub fn get_ram_stats() -> RamStats {
    fs::read_to_string("/proc/meminfo")
        .map(|s| parse_meminfo(&s))
        .unwrap_or_default()
}

// ============================================================================
// 7. get_foreground_app (cached 1.5s via hyprctl / xdotool / xprop)
// ============================================================================

enum FgBackend {
    Hyprctl,
    Xdotool,
    Xprop,
    None,
}

struct FgCache {
    backend: FgBackend,
    last_check: Option<Instant>,
    value: Option<String>,
}

static FG_CACHE: OnceLock<Mutex<FgCache>> = OnceLock::new();

fn detect_fg_backend() -> FgBackend {
    if env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() && find_in_path("hyprctl").is_some() {
        return FgBackend::Hyprctl;
    }
    if env::var_os("DISPLAY").is_some() {
        if find_in_path("xdotool").is_some() {
            return FgBackend::Xdotool;
        }
        if find_in_path("xprop").is_some() {
            return FgBackend::Xprop;
        }
    }
    FgBackend::None
}

fn query_fg_app(backend: &FgBackend) -> Option<String> {
    match backend {
        FgBackend::Hyprctl => {
            let raw = run_cmd_stdout("hyprctl", &["activewindow", "-j"], false)?;
            let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
            for key in ["class", "initialClass", "title"] {
                if let Some(s) = val.get(key).and_then(|v| v.as_str()) {
                    let t = s.trim();
                    if !t.is_empty() {
                        return Some(t.to_string());
                    }
                }
            }
            None
        }
        FgBackend::Xdotool => {
            let raw = run_cmd_stdout("xdotool", &["getactivewindow", "getwindowclassname"], false)?;
            let t = raw.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
        FgBackend::Xprop => {
            let root = run_cmd_stdout("xprop", &["-root", "_NET_ACTIVE_WINDOW"], false)?;
            let wid = root
                .split_whitespace()
                .rev()
                .find(|tok| tok.starts_with("0x"))?;
            if wid == "0x0" {
                return None;
            }
            let cls = run_cmd_stdout("xprop", &["-id", wid, "WM_CLASS"], false)?;
            // Format: WM_CLASS(STRING) = "instance", "Class"
            let mut last_quoted: Option<&str> = None;
            let mut rest = cls.as_str();
            while let Some(start) = rest.find('"') {
                let after = &rest[start + 1..];
                let Some(end) = after.find('"') else { break };
                let s = after[..end].trim();
                if !s.is_empty() {
                    last_quoted = Some(s);
                }
                rest = &after[end + 1..];
            }
            last_quoted.map(str::to_string)
        }
        FgBackend::None => None,
    }
}

pub fn get_foreground_app() -> Option<String> {
    let lock = FG_CACHE.get_or_init(|| {
        Mutex::new(FgCache {
            backend: detect_fg_backend(),
            last_check: None,
            value: None,
        })
    });
    let Ok(mut cache) = lock.lock() else {
        return None;
    };
    if matches!(cache.backend, FgBackend::None) {
        return None;
    }
    let stale = cache
        .last_check
        .map(|t| t.elapsed() >= Duration::from_millis(1500))
        .unwrap_or(true);
    if stale {
        cache.value = query_fg_app(&cache.backend);
        cache.last_check = Some(Instant::now());
    }
    cache.value.clone()
}

// ============================================================================
// 8. RtssReader (inactive stub on Linux)
// ============================================================================

pub struct RtssReader;

impl RtssReader {
    pub fn new() -> Self {
        Self
    }

    pub fn sample(&mut self, _foreground_app: Option<&str>) -> RtssInfo {
        RtssInfo::default()
    }
}

// ============================================================================
// 9. Single Instance Lock (non-blocking libc::flock)
// ============================================================================

pub struct InstanceGuard {
    _file: File,
}

fn private_lock_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    if let Ok(custom) = env::var("SENSR_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed);
            fs::create_dir_all(&dir).ok()?;
            return Some(dir);
        }
    }
    let uid = unsafe { libc::getuid() };
    if let Ok(rt) = env::var("XDG_RUNTIME_DIR") {
        let trimmed = rt.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed);
            if let Ok(md) = fs::symlink_metadata(&dir) {
                if md.is_dir() && md.uid() == uid && (md.permissions().mode() & 0o077) == 0 {
                    return Some(dir);
                }
            }
        }
    }
    if let Some(cfg) = xdg_config_home() {
        let dir = cfg.join("sensr");
        fs::create_dir_all(&dir).ok()?;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        return Some(dir);
    }
    // Minimal env fallback (no HOME/XDG): create/verify a private 0700 per-UID subdir (never chmod CWD)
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

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&lock_path)
        .ok()?;

    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        Some(InstanceGuard { _file: file })
    } else {
        if !_elevating {
            open_url(&format!("http://127.0.0.1:{port}"));
        }
        None
    }
}

// ============================================================================
// 10. Elevation / Driver Stubs (no UAC or PawnIO needed on Linux)
// ============================================================================

pub fn is_elevated() -> bool {
    true
}

pub fn is_pawnio_installed() -> bool {
    true
}

pub fn trigger_elevated_relaunch(_open_on_start: bool) {}

// ============================================================================
// 11. open_url (xdg-open detached)
// ============================================================================

pub fn open_url(url: &str) {
    if env::var_os("DISPLAY").is_none() && env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    let _ = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

// ============================================================================
// 12. run_main_loop (SIGINT / SIGTERM graceful shutdown)
// ============================================================================

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_shutdown_signal(_sig: libc::c_int) {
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
    if s.is_empty() || !s.is_ascii() {
        None
    } else {
        Some(s.to_string())
    }
}

pub fn run_main_loop(
    port: u16,
    lan_url_fn: fn(u16) -> String,
    auth: Arc<crate::AuthManager>,
    open_on_start: bool,
) {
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

    SHUTDOWN.store(false, Ordering::SeqCst);
    unsafe {
        libc::signal(
            libc::SIGINT,
            handle_shutdown_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            handle_shutdown_signal as *const () as libc::sighandler_t,
        );
    }

    while !SHUTDOWN.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
    }
}

// ============================================================================
// 13. system_power_action (lock / monitor_off / sleep)
// ============================================================================

pub fn system_power_action(action: &str) -> Result<(), String> {
    match action {
        "lock" => {
            if run_cmd_ok("loginctl", &["lock-session"], false)
                || run_cmd_ok("xdg-screensaver", &["lock"], false)
            {
                Ok(())
            } else {
                Err("lock failed: loginctl / xdg-screensaver unavailable".to_string())
            }
        }
        "monitor_off" => {
            // Only use genuine wakeable DPMS/power-standby tools (never `wlr-randr --off` which unplugs displays)
            let has_dpms = find_in_path("hyprctl").is_some()
                || find_in_path("swaymsg").is_some()
                || find_in_path("wlopm").is_some()
                || find_in_path("xset").is_some();
            if !has_dpms {
                return Err("monitor_off failed: no hyprctl/swaymsg/wlopm/xset found".to_string());
            }
            thread::Builder::new()
                .name("mon-off".into())
                .spawn(|| {
                    thread::sleep(Duration::from_millis(150));
                    if run_cmd_ok("hyprctl", &["dispatch", "dpms", "off"], false) {
                        return;
                    }
                    if run_cmd_ok("swaymsg", &["output * power off"], false) {
                        return;
                    }
                    if run_cmd_ok("wlopm", &["--off", "*"], false) {
                        return;
                    }
                    let _ = run_cmd_ok("xset", &["dpms", "force", "off"], false);
                })
                .map_err(|e| format!("monitor_off spawn failed: {e}"))?;
            Ok(())
        }
        "sleep" => {
            thread::Builder::new()
                .name("sys-sleep".into())
                .spawn(|| {
                    thread::sleep(Duration::from_millis(150));
                    let _ = run_cmd_ok("systemctl", &["suspend"], false);
                })
                .map_err(|e| format!("sleep spawn failed: {e}"))?;
            Ok(())
        }
        _ => Err(format!("unknown action: {action}")),
    }
}

// ============================================================================
// 14. detect_lan_ip (libc::getifaddrs)
// ============================================================================

pub fn detect_lan_ip() -> String {
    let mut best: Option<(u8, String)> = None;
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();

    let rc = unsafe { libc::getifaddrs(&mut ifap) };
    if rc == 0 && !ifap.is_null() {
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = unsafe { &*cur };
            cur = ifa.ifa_next;

            let flags = ifa.ifa_flags;
            if (flags & (libc::IFF_UP as libc::c_uint)) == 0
                || (flags & (libc::IFF_RUNNING as libc::c_uint)) == 0
                || (flags & (libc::IFF_LOOPBACK as libc::c_uint)) != 0
            {
                continue;
            }
            if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
                continue;
            }
            let family = unsafe { (*ifa.ifa_addr).sa_family as libc::c_int };
            if family != libc::AF_INET {
                continue;
            }

            let iface = unsafe { CStr::from_ptr(ifa.ifa_name.cast_const()) }
                .to_string_lossy()
                .into_owned();
            if is_ignored_net_iface(&iface) {
                continue;
            }

            let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
            let [a, b, c, d] = sin.sin_addr.s_addr.to_ne_bytes();
            if a == 127 || (a == 169 && b == 254) {
                continue;
            }

            let score = if a == 192 && b == 168 {
                3
            } else if a == 172 && (16..=31).contains(&b) {
                2
            } else if a == 10 {
                1
            } else {
                0
            };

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

// ============================================================================
// 15. default_data_dir ($XDG_CONFIG_HOME/sensr or $HOME/.config/sensr)
// ============================================================================

fn xdg_config_home() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let t = xdg.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    if let Ok(home) = env::var("HOME") {
        let t = home.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join(".config"));
        }
    }
    None
}

pub fn default_data_dir(_exe_dir: &Path) -> PathBuf {
    let dir = xdg_config_home()
        .map(|cfg| cfg.join("sensr"))
        .unwrap_or_else(|| _exe_dir.to_path_buf());
    let _ = fs::create_dir_all(&dir);
    dir
}

// ============================================================================
// 16. process_memory_mb (/proc/self/statm)
// ============================================================================

pub fn process_memory_mb() -> (f64, f64) {
    let Ok(raw) = fs::read_to_string("/proc/self/statm") else {
        return (0.0, 0.0);
    };
    let mut parts = raw.split_whitespace();
    let _size = parts.next();
    let rss_pages = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let shared_pages = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let ps = page_size_bytes();
    let mb = 1024.0 * 1024.0;
    let rss_mb = round1((rss_pages.saturating_mul(ps)) as f64 / mb);
    let priv_pages = rss_pages.saturating_sub(shared_pages);
    let priv_mb = round1((priv_pages.saturating_mul(ps)) as f64 / mb);
    (rss_mb, priv_mb)
}

// ============================================================================
// 17. Local Date/Time Helpers (libc::localtime_r & libc::mktime)
// ============================================================================

pub fn today_ymd_string() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let res = unsafe { libc::localtime_r(&secs, &mut tm) };
    if res.is_null() {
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
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || min > 59
        || sec > 60
    {
        return None;
    }
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = (year as libc::c_int) - 1900;
    tm.tm_mon = (month as libc::c_int) - 1;
    tm.tm_mday = day as libc::c_int;
    tm.tm_hour = hour as libc::c_int;
    tm.tm_min = min as libc::c_int;
    tm.tm_sec = sec as libc::c_int;
    tm.tm_isdst = -1;

    let secs = unsafe { libc::mktime(&mut tm) };
    if secs == (-1 as libc::time_t) {
        return None;
    }
    Some((secs as i64).saturating_mul(1000))
}

// ============================================================================
// 19. manage_autostart (systemd --user service with XDG .desktop fallback)
// ============================================================================

pub fn manage_autostart(enable: bool) -> Result<(), String> {
    let cfg_dir = xdg_config_home()
        .ok_or_else(|| "neither XDG_CONFIG_HOME nor HOME is set".to_string())?;
    let service_dir = cfg_dir.join("systemd").join("user");
    let service_path = service_dir.join("sensr.service");
    let desktop_dir = cfg_dir.join("autostart");
    let desktop_path = desktop_dir.join("sensr.desktop");

    if enable {
        let exe = env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
        let exe_str = exe.to_string_lossy();
        let escaped_exe = exe_str
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%");

        let has_systemd_user = find_in_path("systemctl").is_some()
            && run_cmd_ok("systemctl", &["--user", "daemon-reload"], false);

        if has_systemd_user {
            fs::create_dir_all(&service_dir)
                .map_err(|e| format!("create systemd user dir failed: {e}"))?;
            let unit = format!(
                "[Unit]\n\
                 Description=Sensr Hardware Monitor & Desk Companion\n\
                 After=graphical-session.target network-online.target\n\
                 \n\
                 [Service]\n\
                 Type=simple\n\
                 ExecStart=\"{escaped_exe}\" --silent\n\
                 Restart=on-failure\n\
                 RestartSec=5\n\
                 \n\
                 [Install]\n\
                 WantedBy=default.target\n"
            );
            fs::write(&service_path, unit)
                .map_err(|e| format!("write sensr.service failed: {e}"))?;
            if !run_cmd_ok("systemctl", &["--user", "daemon-reload"], false) {
                return Err("systemctl --user daemon-reload failed".to_string());
            }
            if !run_cmd_ok("systemctl", &["--user", "enable", "sensr.service"], false) {
                return Err("systemctl --user enable sensr.service failed".to_string());
            }
            // Remove any stale XDG autostart fallback entry to avoid duplicates
            let _ = fs::remove_file(&desktop_path);
            Ok(())
        } else {
            fs::create_dir_all(&desktop_dir)
                .map_err(|e| format!("create autostart dir failed: {e}"))?;
            let desktop = format!(
                "[Desktop Entry]\n\
                 Type=Application\n\
                 Name=Sensr\n\
                 Comment=Hardware Monitor & Desk Companion\n\
                 Exec=\"{escaped_exe}\" --silent\n\
                 Terminal=false\n\
                 X-GNOME-Autostart-enabled=true\n"
            );
            fs::write(&desktop_path, desktop)
                .map_err(|e| format!("write sensr.desktop failed: {e}"))?;
            Ok(())
        }
    } else {
        if service_path.exists() {
            let _ = run_cmd_ok("systemctl", &["--user", "disable", "sensr.service"], false);
            fs::remove_file(&service_path)
                .map_err(|e| format!("remove sensr.service failed: {e}"))?;
            let _ = run_cmd_ok("systemctl", &["--user", "daemon-reload"], false);
        }
        if desktop_path.exists() {
            fs::remove_file(&desktop_path)
                .map_err(|e| format!("remove sensr.desktop failed: {e}"))?;
        }
        Ok(())
    }
}

// ============================================================================
// Unit Tests (executed on ubuntu-latest CI via `cargo test`)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat_and_meminfo() {
        let stat = "cpu  100 20 30 400 50 10 5 5 10 0\ncpu0 50 10 15 200 25 5 2 3 5 0\n";
        let (total, idle) = parse_proc_stat_cpu_line(stat).expect("cpu line");
        assert_eq!(total, 620);
        assert_eq!(idle, 450);

        let mem = "MemTotal:       16777216 kB\nMemFree:         2097152 kB\nMemAvailable:    8388608 kB\n";
        let ram = parse_meminfo(mem);
        assert_eq!(ram.total_gb, 16.0);
        assert_eq!(ram.used_gb, 8.0);
        assert_eq!(ram.used_pct, 50.0);
    }

    #[test]
    fn parses_proc_pid_stat_with_parens_and_spaces() {
        let line = "4210 (Web (Content) Pool) S 1 4210 4210 0 -1 4194304 100 0 0 0 250 75 0 0 20 0 12 0 12345 1000 50";
        let (comm, ticks) = parse_proc_pid_stat(line).expect("proc stat");
        assert_eq!(comm, "Web (Content) Pool");
        assert_eq!(ticks, 325);
    }

    #[test]
    fn parses_pactl_outputs_and_inputs() {
        let sinks = "Sink #0\n\tName: alsa_output.usb\n\tDescription: USB DAC\nSink #1\n\tName: alsa_output.hdmi\n\tDescription: HDMI Out\n";
        let outs = parse_pactl_sinks(sinks, "alsa_output.usb");
        assert_eq!(outs.len(), 2);
        assert!(outs[0].active);
        assert_eq!(outs[0].name, "USB DAC");
        assert!(!outs[1].active);

        let inputs = "\
Sink Input #12
\tMute: no
\tVolume: front-left: 32768 /  50% / -18.06 dB
\tProperties:
\t\tapplication.name = \"Firefox\"
Sink Input #13
\tMute: yes
\tVolume: front-left: 52428 /  80% / -5.82 dB
\tProperties:
\t\tapplication.name = \"Firefox\"
";
        let (sessions, idx_map) = parse_pactl_sink_inputs(inputs);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].name, "Firefox");
        assert_eq!(sessions[0].volume, 80);
        assert!(!sessions[0].muted);
        assert_eq!(idx_map.get("firefox").unwrap(), &vec![12, 13]);
    }

    #[test]
    fn parses_playerctl_and_file_url() {
        let meta = "Playing\x1fBohemian Rhapsody\x1fQueen\x1ffile:///tmp/my%20art.png\n";
        let snap = parse_playerctl_meta("spotify.instance1", meta);
        assert!(snap.playing);
        assert_eq!(snap.app, "Spotify");
        assert_eq!(snap.title, "Bohemian Rhapsody");
        assert_eq!(snap.artist, "Queen");
        assert_eq!(
            percent_decode_file_url(&snap.art_url).unwrap(),
            PathBuf::from("/tmp/my art.png")
        );
    }

    #[test]
    fn parses_nvidia_smi_and_mounts_unescape() {
        let row = parse_nvidia_smi_line("NVIDIA GeForce RTX 4080, 48, 22, 65.4, 30\n").unwrap();
        assert_eq!(row.name, "NVIDIA GeForce RTX 4080");
        assert_eq!(row.temp_c, Some(48.0));
        assert_eq!(row.util_pct, Some(22.0));
        assert_eq!(row.power_w, Some(65.4));
        assert_eq!(unescape_mount_path("/mnt/My\\040Drive"), "/mnt/My Drive");
    }

    #[test]
    fn runtime_linux_smoke() {
        let ymd = today_ymd_string();
        assert_eq!(ymd.len(), 10);
        assert!(local_ymd_hms_to_unix_ms(2025, 6, 15, 12, 0, 0).is_some());
        assert!(local_ymd_hms_to_unix_ms(2025, 13, 1, 0, 0, 0).is_none());

        let ram = get_ram_stats();
        assert!(ram.total_gb > 0.0);

        let (rss, _) = process_memory_mb();
        assert!(rss > 0.0);

        let mut probe = ProbeManager::new(Path::new("/tmp"));
        let reading = probe.poll().expect("probe poll");
        assert!(!reading.sensors.is_empty());

        let mut pm = ProcessMonitor::new();
        let procs = pm.sample(5);
        assert!(!procs.is_empty());

        let mut vc = VolumeCache::new();
        let vols = vc.get();
        assert!(!vols.is_empty());

        let ip = detect_lan_ip();
        assert!(!ip.is_empty());
    }
}
