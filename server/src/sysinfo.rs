use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{
    GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

#[derive(Clone, Serialize)]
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
    pub ram_mb: u64,
    pub count: usize,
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

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

pub fn get_ram_stats() -> RamStats {
    unsafe {
        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut ms).is_ok() && ms.ullTotalPhys > 0 {
            let total = ms.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0);
            let avail = ms.ullAvailPhys as f64 / (1024.0 * 1024.0 * 1024.0);
            let used = (total - avail).max(0.0);
            let pct = (used / total) * 100.0;
            return RamStats {
                used_gb: round1(used),
                total_gb: round1(total),
                used_pct: round1(pct),
            };
        }
    }
    RamStats {
        used_gb: 0.0,
        total_gb: 0.0,
        used_pct: 0.0,
    }
}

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
            .map(|t| t.elapsed().as_secs() >= 30)
            .unwrap_or(true);
        if !stale {
            return self.cached.clone();
        }
        self.last_refresh = Some(Instant::now());
        self.cached = query_disk_volumes();
        self.cached.clone()
    }
}

fn query_disk_volumes() -> Vec<DiskVolume> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let letter_char = (b'A' + i as u8) as char;
        let root_str = format!("{letter_char}:\\\0");
        let wide: Vec<u16> = root_str.encode_utf16().collect();
        let dtype = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        // 3 = DRIVE_FIXED, 4 = DRIVE_REMOTE (e.g. G: mounted drive)
        if dtype != 3 && dtype != 4 {
            continue;
        }
        let mut free_avail = 0u64;
        let mut total_bytes = 0u64;
        let mut total_free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free_avail),
                Some(&mut total_bytes),
                Some(&mut total_free),
            )
            .is_ok()
        };
        if ok && total_bytes > 0 {
            let gb = 1024.0 * 1024.0 * 1024.0;
            let total_gb = total_bytes as f64 / gb;
            let free_gb = free_avail as f64 / gb;
            let used_gb = (total_gb - free_gb).max(0.0);
            let used_pct = (used_gb / total_gb) * 100.0;
            out.push(DiskVolume {
                letter: format!("{letter_char}:"),
                total_gb: round1(total_gb),
                used_gb: round1(used_gb),
                free_gb: round1(free_gb),
                used_pct: round1(used_pct),
            });
        }
    }
    out
}

pub struct ProcessMonitor {
    num_cpus: f64,
    prev_times: HashMap<u32, u64>,
    prev_instant: Instant,
}

impl ProcessMonitor {
    pub fn new() -> Self {
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si) };
        let cpus = (si.dwNumberOfProcessors.max(1)) as f64;
        Self {
            num_cpus: cpus,
            prev_times: HashMap::new(),
            prev_instant: Instant::now(),
        }
    }

    pub fn sample_top(&mut self, limit: usize) -> Vec<ProcEntry> {
        let now = Instant::now();
        let dt_100ns = now.duration_since(self.prev_instant).as_secs_f64() * 10_000_000.0;
        let valid_dt = dt_100ns >= 1_000_000.0; // >= 100ms
        self.prev_instant = now;

        let mut new_times: HashMap<u32, u64> = HashMap::with_capacity(256);
        let mut by_name: HashMap<String, (f64, u64, usize)> = HashMap::new();

        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return Vec::new();
            };

            let mut pe = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };

            if Process32FirstW(snap, &mut pe).is_ok() {
                loop {
                    let pid = pe.th32ProcessID;
                    if pid > 4 {
                        let nul_pos = pe
                            .szExeFile
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(pe.szExeFile.len());
                        let name = String::from_utf16_lossy(&pe.szExeFile[..nul_pos]);

                        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                            let mut c = FILETIME::default();
                            let mut e = FILETIME::default();
                            let mut k = FILETIME::default();
                            let mut u = FILETIME::default();
                            let mut cpu_pct = 0.0;
                            if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok() {
                                let total = ft_to_u64(k).saturating_add(ft_to_u64(u));
                                if valid_dt {
                                    if let Some(&prev) = self.prev_times.get(&pid) {
                                        let delta = total.saturating_sub(prev) as f64;
                                        cpu_pct = ((delta / (dt_100ns * self.num_cpus)) * 100.0)
                                            .clamp(0.0, 100.0);
                                    }
                                }
                                new_times.insert(pid, total);
                            }

                            let mut pmc = PROCESS_MEMORY_COUNTERS {
                                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                                ..Default::default()
                            };
                            let ram_mb = if K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb).as_bool() {
                                (pmc.WorkingSetSize as u64) / (1024 * 1024)
                            } else {
                                0
                            };

                            let _ = CloseHandle(h);

                            let entry = by_name.entry(name).or_insert((0.0, 0, 0));
                            entry.0 += cpu_pct;
                            entry.1 += ram_mb;
                            entry.2 += 1;
                        }
                    }

                    if Process32NextW(snap, &mut pe).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }

        self.prev_times = new_times;

        let mut list: Vec<ProcEntry> = by_name
            .into_iter()
            .map(|(name, (cpu, ram, count))| ProcEntry {
                name,
                cpu_pct: round1(cpu),
                ram_mb: ram,
                count,
            })
            .collect();

        list.sort_by(|a, b| {
            b.cpu_pct
                .total_cmp(&a.cpu_pct)
                .then_with(|| b.ram_mb.cmp(&a.ram_mb))
        });
        list.truncate(limit);
        list
    }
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

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn process_exe_basename(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        let base = path.rsplit(['\\', '/']).next().unwrap_or(&path).trim();
        if base.is_empty() {
            None
        } else {
            Some(base.to_string())
        }
    }
}

pub fn get_foreground_app() -> Option<String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let exe = process_exe_basename(pid)?;
    let stem = if exe.len() > 4 && exe[exe.len() - 4..].eq_ignore_ascii_case(".exe") {
        &exe[..exe.len() - 4]
    } else {
        &exe
    };
    let stem = stem.trim();
    if stem.is_empty()
        || stem.eq_ignore_ascii_case("ShellHost")
        || stem.eq_ignore_ascii_case("ShellExperienceHost")
        || stem.eq_ignore_ascii_case("ApplicationFrameHost")
    {
        return None;
    }
    Some(stem.to_string())
}
