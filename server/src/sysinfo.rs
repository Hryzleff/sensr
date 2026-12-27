use crate::platform::{round1, strip_exe_suffix, DiskVolume, ProcEntry, RamStats};
use std::collections::HashMap;
use std::time::Instant;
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
        // 3 = DRIVE_FIXED only (skip DRIVE_REMOTE so asleep SMB/VPN drives cannot stall 1 Hz poller)
        if dtype != 3 {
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
    prev_times: HashMap<(u32, u64), u64>,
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

    pub fn sample(&mut self, limit: usize) -> Vec<ProcEntry> {
        let now = Instant::now();
        let dt_100ns = now.duration_since(self.prev_instant).as_secs_f64() * 10_000_000.0;
        let valid_dt = dt_100ns >= 1_000_000.0; // >= 100ms
        self.prev_instant = now;

        let mut new_times: HashMap<(u32, u64), u64> = HashMap::with_capacity(256);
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
                                let key = (pid, ft_to_u64(c));
                                let total = ft_to_u64(k).saturating_add(ft_to_u64(u));
                                if valid_dt {
                                    if let Some(&prev) = self.prev_times.get(&key) {
                                        let delta = total.saturating_sub(prev) as f64;
                                        cpu_pct = ((delta / (dt_100ns * self.num_cpus)) * 100.0)
                                            .clamp(0.0, 100.0);
                                    }
                                }
                                new_times.insert(key, total);
                            }

                            let mut pmc = PROCESS_MEMORY_COUNTERS {
                                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                                ..Default::default()
                            };
                            let ram_bytes = if K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb).as_bool()
                            {
                                pmc.WorkingSetSize as u64
                            } else {
                                0
                            };

                            let _ = CloseHandle(h);

                            let entry = by_name.entry(name).or_insert((0.0, 0, 0));
                            entry.0 += cpu_pct;
                            entry.1 = entry.1.saturating_add(ram_bytes);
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
            .map(|(name, (cpu, ram_bytes, count))| ProcEntry {
                name,
                cpu_pct: round1(cpu.clamp(0.0, 100.0)),
                ram_mb: round1(ram_bytes as f64 / (1024.0 * 1024.0)),
                count: count as u32,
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
    let stem = strip_exe_suffix(&exe).trim();
    if stem.is_empty()
        || stem.eq_ignore_ascii_case("ShellHost")
        || stem.eq_ignore_ascii_case("ShellExperienceHost")
        || stem.eq_ignore_ascii_case("ApplicationFrameHost")
    {
        return None;
    }
    Some(stem.to_string())
}
