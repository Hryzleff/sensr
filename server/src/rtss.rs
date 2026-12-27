use crate::platform::{strip_exe_suffix, RtssInfo};
use std::collections::VecDeque;
use windows::core::w;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ,
    MEMORY_BASIC_INFORMATION,
};
use windows::Win32::System::SystemInformation::GetTickCount;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        lp_multi_byte_str: *const u8,
        cb_multi_byte: i32,
        lp_wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;
}

// 'RTSS' multi-character signature in RTSSSharedMemoryV2 header
const RTSS_SIGNATURE: u32 = 0x5254_5353;
const HEADER_MIN_SIZE: usize = 36;
const APP_ENTRY_MIN_SIZE: usize = 284; // up through dwFrameTime (offset 0x118..0x11C)
const MAX_APP_ENTRIES: usize = 256;
const ACTIVE_WINDOW_MS: u32 = 3000;
const ROLLING_SAMPLES: usize = 120;

pub struct RtssReader {
    last_pid: u32,
    frametimes_ms: VecDeque<f64>,
}

impl RtssReader {
    pub fn new() -> Self {
        Self {
            last_pid: 0,
            frametimes_ms: VecDeque::with_capacity(ROLLING_SAMPLES),
        }
    }

    pub fn sample(&mut self, foreground_app: Option<&str>) -> RtssInfo {
        let Some(sample) = read_active_entry(foreground_app) else {
            self.last_pid = 0;
            self.frametimes_ms.clear();
            return RtssInfo::default();
        };

        if sample.pid != self.last_pid {
            self.last_pid = sample.pid;
            self.frametimes_ms.clear();
        }

        if sample.frametime_ms.is_finite() && sample.frametime_ms > 0.0 {
            self.frametimes_ms.push_back(sample.frametime_ms);
            while self.frametimes_ms.len() > ROLLING_SAMPLES {
                self.frametimes_ms.pop_front();
            }
        }

        let min1_pct_fps = calc_min1_pct_fps(&self.frametimes_ms);

        RtssInfo {
            active: true,
            app: sample.app,
            fps: round1(sample.fps),
            frametime_ms: round1(sample.frametime_ms),
            min1_pct_fps,
            api: sample.api.to_string(),
        }
    }
}

struct RtssSample {
    pid: u32,
    app: String,
    fps: f64,
    frametime_ms: f64,
    api: &'static str,
    age_ms: u32,
    frames: u32,
    matches_fg: bool,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn calc_min1_pct_fps(samples: &VecDeque<f64>) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted: Vec<f64> = samples
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(|a, b| a.total_cmp(b));
    let p99_idx = ((sorted.len() as f64) * 0.99).floor() as usize;
    let p99_ft = sorted[p99_idx.min(sorted.len() - 1)];
    if p99_ft > 0.0 {
        Some(round1(1000.0 / p99_ft))
    } else {
        None
    }
}

fn decode_api(flags: u32) -> &'static str {
    match flags & 0xFFFF {
        1 => "OpenGL",
        2 => "DDraw",
        3 => "DX8",
        4 | 5 => "DX9",
        6 => "DX10",
        7 => "DX11",
        8 | 9 => "DX12",
        10 => "Vulkan",
        _ => "",
    }
}

fn decode_ansi_cp_acp(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = [0u16; 260];
    let n = unsafe {
        MultiByteToWideChar(
            0, // CP_ACP
            0,
            bytes.as_ptr(),
            bytes.len().min(260) as i32,
            wide.as_mut_ptr(),
            wide.len() as i32,
        )
    };
    if n > 0 {
        String::from_utf16_lossy(&wide[..(n as usize).min(wide.len())])
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn clean_app_name(raw_name: &[u8]) -> String {
    let nul = raw_name
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(raw_name.len());
    let path = decode_ansi_cp_acp(&raw_name[..nul]);
    let base = path.rsplit(['\\', '/']).next().unwrap_or(&path).trim();
    strip_exe_suffix(base).trim().to_string()
}

/// Copy bytes out of cross-process shared memory via volatile byte reads (no aliasing `&[u8]` UB).
unsafe fn volatile_copy_bytes(base: *const u8, offset: usize, dst: &mut [u8]) {
    for (i, slot) in dst.iter_mut().enumerate() {
        *slot = unsafe { std::ptr::read_volatile(base.add(offset + i)) };
    }
}

unsafe fn read_u32_volatile_at(base: *const u8, offset: usize) -> u32 {
    let mut b = [0u8; 4];
    unsafe { volatile_copy_bytes(base, offset, &mut b) };
    u32::from_le_bytes(b)
}

fn read_active_entry(foreground_app: Option<&str>) -> Option<RtssSample> {
    let handle = unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, w!("RTSSSharedMemoryV2")) }.ok()?;
    let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 0) };
    if view.Value.is_null() {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return None;
    }

    let result = parse_mapped_rtss(view.Value as *const u8, foreground_app);

    unsafe {
        let _ = UnmapViewOfFile(view);
        let _ = CloseHandle(handle);
    }
    result
}

fn parse_mapped_rtss(base: *const u8, foreground_app: Option<&str>) -> Option<RtssSample> {
    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    let queried = unsafe {
        VirtualQuery(
            Some(base as *const core::ffi::c_void),
            &mut mbi,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    if queried == 0 || mbi.RegionSize < HEADER_MIN_SIZE {
        return None;
    }
    let region_size = mbi.RegionSize;

    let signature = unsafe { read_u32_volatile_at(base, 0) };
    let version = unsafe { read_u32_volatile_at(base, 4) };
    let app_entry_size = unsafe { read_u32_volatile_at(base, 8) } as usize;
    let app_arr_offset = unsafe { read_u32_volatile_at(base, 12) } as usize;
    let app_arr_size = (unsafe { read_u32_volatile_at(base, 16) } as usize).min(MAX_APP_ENTRIES);

    if signature != RTSS_SIGNATURE || (version >> 16) < 2 || app_entry_size < APP_ENTRY_MIN_SIZE {
        return None;
    }

    let mut best: Option<RtssSample> = None;

    for i in 0..app_arr_size {
        let Some(off) = i
            .checked_mul(app_entry_size)
            .and_then(|d| app_arr_offset.checked_add(d))
        else {
            break;
        };
        let Some(end) = off.checked_add(APP_ENTRY_MIN_SIZE) else {
            break;
        };
        if end > region_size {
            break;
        }

        let pid = unsafe { read_u32_volatile_at(base, off) };
        if pid == 0 {
            continue;
        }

        let flags = unsafe { read_u32_volatile_at(base, off + 0x108) };
        let time0 = unsafe { read_u32_volatile_at(base, off + 0x10C) };
        let time1 = unsafe { read_u32_volatile_at(base, off + 0x110) };
        let frames = unsafe { read_u32_volatile_at(base, off + 0x114) };
        let frame_time_us = unsafe { read_u32_volatile_at(base, off + 0x118) };

        if time1 == 0 {
            continue;
        }
        // Sample tick AFTER reading time1 and clamp slight clock-ahead races (<1s) to 0ms
        let now_tick = unsafe { GetTickCount() };
        let age_ms = if time1.wrapping_sub(now_tick) < 1000 {
            0
        } else {
            now_tick.wrapping_sub(time1)
        };
        if age_ms > ACTIVE_WINDOW_MS {
            continue;
        }

        let dt_ms = time1.wrapping_sub(time0);
        let fps_period = if dt_ms > 0 && frames > 0 {
            (frames as f64) * 1000.0 / (dt_ms as f64)
        } else {
            0.0
        };
        let frametime_ms = if frame_time_us > 0 {
            frame_time_us as f64 / 1000.0
        } else if fps_period > 0.0 {
            1000.0 / fps_period
        } else {
            0.0
        };
        let fps = if fps_period > 0.0 {
            fps_period
        } else if frametime_ms > 0.0 {
            1000.0 / frametime_ms
        } else {
            0.0
        };

        if !(fps > 0.0 && fps < 10_000.0 && frametime_ms > 0.0 && frametime_ms < 10_000.0) {
            continue;
        }

        let mut name_buf = [0u8; 260];
        unsafe { volatile_copy_bytes(base, off + 4, &mut name_buf) };
        // Verify PID stayed stable during copy (basic torn-read guard)
        if unsafe { read_u32_volatile_at(base, off) } != pid {
            continue;
        }
        let app = clean_app_name(&name_buf);
        if app.is_empty() {
            continue;
        }

        let matches_fg = foreground_app
            .map(|fg| fg.eq_ignore_ascii_case(&app))
            .unwrap_or(false);

        let candidate = RtssSample {
            pid,
            app,
            fps,
            frametime_ms,
            api: decode_api(flags),
            age_ms,
            frames,
            matches_fg,
        };

        let better = match &best {
            None => true,
            Some(cur) => {
                (candidate.matches_fg && !cur.matches_fg)
                    || (candidate.matches_fg == cur.matches_fg
                        && (candidate.age_ms < cur.age_ms
                            || (candidate.age_ms == cur.age_ms && candidate.frames > cur.frames)))
            }
        };
        if better {
            best = Some(candidate);
        }
    }

    best
}
