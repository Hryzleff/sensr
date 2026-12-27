use std::env;
use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, ERROR_BUFFER_OVERFLOW, HANDLE, LPARAM, WPARAM};
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
    GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, HWND_BROADCAST, SC_MONITORPOWER, WM_SYSCOMMAND,
};

pub use crate::audio::AudioHub;
pub use crate::media::MediaHub;
pub use crate::probe::ProbeManager;
pub use crate::rtss::RtssReader;
pub use crate::sysinfo::{get_foreground_app, get_ram_stats, ProcessMonitor, VolumeCache};
pub use crate::tray::{is_elevated, is_pawnio_installed, open_url};

use super::round1;

#[repr(C)]
struct ProcessMemoryCountersEx {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_usage: usize,
}

#[repr(C)]
struct SystemTimeWin {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[repr(C)]
struct FileTimeWin {
    low: u32,
    high: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> isize;
    fn K32GetProcessMemoryInfo(
        process: isize,
        ppsmem_counters: *mut ProcessMemoryCountersEx,
        cb: u32,
    ) -> i32;
    fn SystemTimeToFileTime(st: *const SystemTimeWin, ft: *mut FileTimeWin) -> i32;
    fn TzSpecificLocalTimeToSystemTime(
        lp_time_zone_information: *const core::ffi::c_void,
        lp_local_time: *const SystemTimeWin,
        lp_universal_time: *mut SystemTimeWin,
    ) -> i32;
    fn GetLocalTime(st: *mut SystemTimeWin);
}

#[link(name = "powrprof")]
unsafe extern "system" {
    fn SetSuspendState(hibernate: u8, force: u8, wakeup_events_disabled: u8) -> u8;
}

pub struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn ensure_single_instance(port: u16, elevating: bool) -> Option<InstanceGuard> {
    crate::tray::ensure_single_instance(port, elevating).map(InstanceGuard)
}

pub fn trigger_elevated_relaunch(open_on_start: bool) {
    let _ = crate::tray::trigger_elevated_relaunch(open_on_start);
}

pub fn run_main_loop(
    port: u16,
    lan_url_fn: fn(u16) -> String,
    auth: Arc<crate::AuthManager>,
    open_on_start: bool,
) {
    crate::tray::run_tray_loop(port, lan_url_fn, auth, open_on_start);
}

pub fn manage_autostart(enable: bool) -> Result<(), String> {
    crate::tray::set_autostart(enable)
}

pub fn local_hostname() -> Option<String> {
    env::var("COMPUTERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.is_ascii())
}

pub fn system_power_action(action: &str) -> Result<(), String> {
    match action {
        "lock" => {
            unsafe { LockWorkStation() }.map_err(|e| format!("lock failed: {e}"))?;
            Ok(())
        }
        "monitor_off" => {
            thread::Builder::new()
                .name("mon-off".into())
                .spawn(|| {
                    thread::sleep(Duration::from_millis(150));
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND_BROADCAST),
                            WM_SYSCOMMAND,
                            WPARAM(SC_MONITORPOWER as usize),
                            LPARAM(2),
                        );
                    }
                })
                .map_err(|e| format!("monitor_off spawn failed: {e}"))?;
            Ok(())
        }
        "sleep" => {
            thread::Builder::new()
                .name("sys-sleep".into())
                .spawn(|| {
                    thread::sleep(Duration::from_millis(150));
                    unsafe {
                        let _ = SetSuspendState(0, 0, 0);
                    }
                })
                .map_err(|e| format!("sleep spawn failed: {e}"))?;
            Ok(())
        }
        _ => Err(format!("unknown action: {action}")),
    }
}

pub fn default_data_dir(exe_dir: &Path) -> PathBuf {
    let dir = env::var("APPDATA")
        .map(|a| PathBuf::from(a).join("Sensr"))
        .unwrap_or_else(|_| exe_dir.to_path_buf());
    let _ = fs::create_dir_all(&dir);

    // One-time seamless migration if layout/spikes exist next to the executable
    for file in ["panel-layout.json", "spikes.json"] {
        let dst = dir.join(file);
        let src = exe_dir.join(file);
        if !dst.exists() && src.exists() {
            let _ = fs::copy(&src, &dst);
        }
    }
    dir
}

pub fn today_ymd_string() -> String {
    let mut st = unsafe { std::mem::zeroed::<SystemTimeWin>() };
    unsafe { GetLocalTime(&mut st) };
    format!("{:04}-{:02}-{:02}", st.year, st.month, st.day)
}

pub fn process_memory_mb() -> (f64, f64) {
    unsafe {
        let mut pmc = std::mem::zeroed::<ProcessMemoryCountersEx>();
        pmc.cb = std::mem::size_of::<ProcessMemoryCountersEx>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            let ws = round1(pmc.working_set_size as f64 / (1024.0 * 1024.0));
            let priv_mb = round1(pmc.private_usage as f64 / (1024.0 * 1024.0));
            return (ws, priv_mb);
        }
    }
    (0.0, 0.0)
}

pub fn local_ymd_hms_to_unix_ms(
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    min: u16,
    sec: u16,
) -> Option<i64> {
    let st = SystemTimeWin {
        year,
        month,
        day_of_week: 0,
        day,
        hour,
        minute: min,
        second: sec,
        milliseconds: 0,
    };
    let mut utc_st = unsafe { std::mem::zeroed::<SystemTimeWin>() };
    let mut utc_ft = FileTimeWin { low: 0, high: 0 };
    unsafe {
        if TzSpecificLocalTimeToSystemTime(std::ptr::null(), &st, &mut utc_st) == 0 {
            return None;
        }
        if SystemTimeToFileTime(&utc_st, &mut utc_ft) == 0 {
            return None;
        }
    }
    let ticks = ((utc_ft.high as u64) << 32) | (utc_ft.low as u64);
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    if ticks < EPOCH_DIFF_100NS {
        return None;
    }
    Some(((ticks - EPOCH_DIFF_100NS) / 10_000) as i64)
}

pub fn detect_lan_ip() -> String {
    // Physical LAN types: Ethernet (6) and Wi-Fi (71); excludes VPN tunnels (53 / 131)
    const IF_TYPE_ETHERNET: u32 = 6;
    const IF_TYPE_WIFI: u32 = 71;

    let mut best: Option<(u8, String)> = None;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buf_len: u32 = 16 * 1024;
    // Use Vec<u64> so buffer is guaranteed 8-byte aligned for IP_ADAPTER_ADDRESSES_LH
    let mut buf = vec![0u64; (buf_len as usize).div_ceil(8)];

    let mut rc = unsafe {
        GetAdaptersAddresses(
            AF_INET.0 as u32,
            flags,
            None,
            Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut buf_len,
        )
    };
    if rc == ERROR_BUFFER_OVERFLOW.0 {
        buf.resize((buf_len as usize).div_ceil(8), 0);
        rc = unsafe {
            GetAdaptersAddresses(
                AF_INET.0 as u32,
                flags,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut buf_len,
            )
        };
    }

    if rc == 0 {
        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let ad = unsafe { &*cur };
            cur = ad.Next;

            if ad.OperStatus != IfOperStatusUp {
                continue;
            }
            if ad.IfType != IF_TYPE_ETHERNET && ad.IfType != IF_TYPE_WIFI {
                continue;
            }

            let name = unsafe {
                let f = ad.FriendlyName.to_string().unwrap_or_default();
                let d = ad.Description.to_string().unwrap_or_default();
                format!("{f} {d}").to_ascii_lowercase()
            };
            let is_virtual = [
                "vpn",
                "amnezia",
                "wireguard",
                "wintun",
                "tailscale",
                "zerotier",
                "hyper-v",
                "vethernet",
                "vmware",
                "virtualbox",
                "vbox",
                "bluetooth",
                "wsl",
                "docker",
                "tap-",
                "tun",
                "loopback",
                "radmin",
                "hamachi",
                "nordlynx",
                "proton",
            ]
            .iter()
            .any(|k| name.contains(k));
            if is_virtual {
                continue;
            }

            let mut ua = ad.FirstUnicastAddress;
            while !ua.is_null() {
                let u = unsafe { &*ua };
                ua = u.Next;
                if u.Address.lpSockaddr.is_null()
                    || (u.Address.iSockaddrLength as usize) < std::mem::size_of::<SOCKADDR_IN>()
                {
                    continue;
                }
                let sa = unsafe { &*(u.Address.lpSockaddr as *const SOCKADDR_IN) };
                if sa.sin_family != AF_INET {
                    continue;
                }
                let octets = unsafe { sa.sin_addr.S_un.S_un_b };
                let (a, b, c, d) = (octets.s_b1, octets.s_b2, octets.s_b3, octets.s_b4);
                // Skip loopback (127.x) and link-local APIPA (169.254.x)
                if a == 127 || (a == 169 && b == 254) {
                    continue;
                }
                let ip = format!("{a}.{b}.{c}.{d}");
                // Prefer standard home LAN ranges (192.168.x > 172.16-31.x > 10.x > other)
                let score = if a == 192 && b == 168 {
                    3
                } else if a == 172 && (16..=31).contains(&b) {
                    2
                } else if a == 10 {
                    1
                } else {
                    0
                };
                if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                    best = Some((score, ip));
                }
            }
        }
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
