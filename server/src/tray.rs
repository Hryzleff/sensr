use std::env;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetMenuDefaultItem,
    TrackPopupMenuEx, TranslateMessage, HICON, LR_DEFAULTCOLOR, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, MSG, SW_SHOWNORMAL, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP,
    WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WM_TRAY: u32 = WM_APP + 1;
const ID_OPEN: u32 = 1001;
const ID_ELEVATE: u32 = 1002;
const ID_QR: u32 = 1003;
const ID_COPY: u32 = 1004;
const ID_AUTOSTART: u32 = 1005;
const ID_QUIT: u32 = 1006;

const ICO_BYTES: &[u8] = include_bytes!("../assets/sensr.ico");
const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Sensr");
const PAWNIO_SUBKEY: PCWSTR = w!("SYSTEM\\CurrentControlSet\\Services\\PawnIO");

struct TrayContext {
    port: u16,
    lan_url_fn: fn(u16) -> String,
    auth_token: Option<String>,
    hicon_raw: isize,
    taskbar_created_msg: u32,
}

impl TrayContext {
    fn hicon(&self) -> HICON {
        HICON(self.hicon_raw as *mut _)
    }
    fn lan_url(&self) -> String {
        (self.lan_url_fn)(self.port)
    }
    fn pair_url(&self) -> String {
        let lan = self.lan_url();
        match self.auth_token.as_deref() {
            Some(tok) => format!("{lan}/?token={tok}"),
            None => lan,
        }
    }
}

static TRAY_CTX: OnceLock<TrayContext> = OnceLock::new();
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

pub fn is_pawnio_installed() -> bool {
    unsafe {
        let mut hkey = Default::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PAWNIO_SUBKEY,
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegCloseKey(hkey);
            true
        } else {
            false
        }
    }
}

pub fn ensure_single_instance(port: u16, wait_for_handoff: bool) -> Option<HANDLE> {
    let mutex_name = if port == 3845 {
        "Local\\SensrAppSingletonMutex".to_string()
    } else {
        format!("Local\\SensrAppSingletonMutex_{port}")
    };
    let mutex_w = to_wide(&mutex_name);
    let attempts = if wait_for_handoff { 40 } else { 1 };
    for i in 0..attempts {
        unsafe {
            let Ok(handle) = CreateMutexW(None, false, PCWSTR(mutex_w.as_ptr())) else {
                return None;
            };
            if GetLastError() != ERROR_ALREADY_EXISTS {
                return Some(handle);
            }
            let _ = CloseHandle(handle);
        }
        if i + 1 < attempts {
            thread::sleep(Duration::from_millis(100));
        }
    }
    if !wait_for_handoff {
        open_url(&format!("http://127.0.0.1:{port}"));
    }
    None
}

pub fn open_url(url: &str) {
    let wide = to_wide(url);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Prompt UAC to launch an elevated Sensr instance; if accepted, cleanly terminate this instance.
pub fn trigger_elevated_relaunch(open_browser: bool) -> bool {
    let Ok(exe) = env::current_exe() else {
        return false;
    };
    let exe_w = to_wide(&exe.to_string_lossy());
    let params = if open_browser {
        "--elevating"
    } else {
        "--elevating --silent"
    };
    let params_w = to_wide(params);

    let rc = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(exe_w.as_ptr()),
            PCWSTR(params_w.as_ptr()),
            None,
            SW_SHOWNORMAL,
        )
    };

    // ShellExecuteW returns > 32 on success (user accepted UAC)
    if (rc.0 as isize) > 32 {
        cleanup_tray_icon();
        std::process::exit(0);
    }
    false
}

fn cleanup_tray_icon() {
    let raw = TRAY_HWND.load(Ordering::Relaxed);
    if raw != 0 {
        if let Some(ctx) = TRAY_CTX.get() {
            let hwnd = HWND(raw as *mut _);
            let nid = make_nid(hwnd, ctx.hicon(), "");
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyIcon(ctx.hicon());
            }
        }
    }
}

fn copy_to_clipboard(text: &str) {
    let wide = to_wide(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let dst = GlobalLock(hmem) as *mut u16;
            if !dst.is_null() {
                ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(13, Some(HANDLE(hmem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

fn has_reg_autostart() -> bool {
    unsafe {
        let mut hkey = Default::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let res = RegQueryValueExW(hkey, RUN_VALUE, None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        res
    }
}

fn has_task_autostart() -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", "Sensr"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn is_autostart_enabled() -> bool {
    has_reg_autostart() || has_task_autostart()
}

fn delete_reg_autostart() {
    unsafe {
        let mut hkey = Default::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegDeleteValueW(hkey, RUN_VALUE);
            let _ = RegCloseKey(hkey);
        }
    }
}

pub fn set_autostart(enable: bool) {
    if !enable {
        delete_reg_autostart();
        let _ = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", "Sensr", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        return;
    }

    let Ok(exe) = env::current_exe() else {
        return;
    };
    let cmd = format!("\"{}\" --silent", exe.display());

    // When elevated, use Task Scheduler with /RL HIGHEST so boot starts elevated without UAC prompts
    if is_elevated() {
        let ok = Command::new("schtasks.exe")
            .args([
                "/Create",
                "/TN",
                "Sensr",
                "/SC",
                "ONLOGON",
                "/RL",
                "HIGHEST",
                "/TR",
                &cmd,
                "/F",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok {
            delete_reg_autostart();
            return;
        }
    }

    // Non-elevated fallback: HKCU\Run
    unsafe {
        let mut hkey = Default::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_ok()
        {
            let wide = to_wide(&cmd);
            let bytes = std::slice::from_raw_parts(
                wide.as_ptr() as *const u8,
                wide.len() * std::mem::size_of::<u16>(),
            );
            let _ = RegSetValueExW(hkey, RUN_VALUE, Some(0), REG_SZ, Some(bytes));
            let _ = RegCloseKey(hkey);
        }
    }
}

fn create_tray_icon() -> HICON {
    if ICO_BYTES.len() >= 22 {
        let count = u16::from_le_bytes([ICO_BYTES[4], ICO_BYTES[5]]) as usize;
        let mut best: Option<(usize, usize)> = None;
        for i in 0..count {
            let base = 6 + i * 16;
            if base + 16 > ICO_BYTES.len() {
                break;
            }
            let w = ICO_BYTES[base];
            let size = u32::from_le_bytes([
                ICO_BYTES[base + 8],
                ICO_BYTES[base + 9],
                ICO_BYTES[base + 10],
                ICO_BYTES[base + 11],
            ]) as usize;
            let offset = u32::from_le_bytes([
                ICO_BYTES[base + 12],
                ICO_BYTES[base + 13],
                ICO_BYTES[base + 14],
                ICO_BYTES[base + 15],
            ]) as usize;
            if offset + size <= ICO_BYTES.len() && (w == 32 || best.is_none()) {
                best = Some((offset, size));
                if w == 32 {
                    break;
                }
            }
        }
        if let Some((offset, size)) = best {
            let slice = &ICO_BYTES[offset..offset + size];
            if let Ok(h) = unsafe {
                CreateIconFromResourceEx(slice, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR)
            } {
                return h;
            }
        }
    }
    HICON::default()
}

fn make_nid(hwnd: HWND, hicon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: hicon,
        ..Default::default()
    };
    let wide = to_wide(tip);
    let n = wide.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&wide[..n]);
    nid
}

fn show_context_menu(hwnd: HWND, ctx: &TrayContext) {
    unsafe {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };

        let lan = ctx.lan_url();
        let elevated = is_elevated();
        let open_lbl = to_wide(&format!("Open Sensr (localhost:{})", ctx.port));
        let elev_lbl = to_wide("Run as Administrator (CPU & Fans)");
        let qr_lbl = to_wide("Show LAN QR Code");
        let copy_lbl = if ctx.auth_token.is_some() {
            to_wide(&format!("Copy LAN Pair Link ({lan})"))
        } else {
            to_wide(&format!("Copy LAN URL ({lan})"))
        };
        let auto_lbl = to_wide("Start with Windows");
        let quit_lbl = to_wide("Quit Sensr");

        let _ = AppendMenuW(hmenu, MF_STRING, ID_OPEN as usize, PCWSTR(open_lbl.as_ptr()));
        if !elevated {
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                ID_ELEVATE as usize,
                PCWSTR(elev_lbl.as_ptr()),
            );
        }
        let _ = AppendMenuW(hmenu, MF_STRING, ID_QR as usize, PCWSTR(qr_lbl.as_ptr()));
        let _ = AppendMenuW(hmenu, MF_STRING, ID_COPY as usize, PCWSTR(copy_lbl.as_ptr()));
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        let auto_flags = MF_STRING
            | if is_autostart_enabled() {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let _ = AppendMenuW(
            hmenu,
            auto_flags,
            ID_AUTOSTART as usize,
            PCWSTR(auto_lbl.as_ptr()),
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(hmenu, MF_STRING, ID_QUIT as usize, PCWSTR(quit_lbl.as_ptr()));
        let _ = SetMenuDefaultItem(hmenu, ID_OPEN, 0);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(
            hmenu,
            (TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        )
        .0 as u32;
        let _ = DestroyMenu(hmenu);

        match cmd {
            ID_OPEN => open_url(&format!("http://127.0.0.1:{}", ctx.port)),
            ID_ELEVATE => {
                trigger_elevated_relaunch(false);
            }
            ID_QR => open_url(&format!("http://127.0.0.1:{}/?qr=1", ctx.port)),
            ID_COPY => copy_to_clipboard(&ctx.pair_url()),
            ID_AUTOSTART => set_autostart(!is_autostart_enabled()),
            ID_QUIT => {
                cleanup_tray_icon();
                PostQuitMessage(0);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(ctx) = TRAY_CTX.get() {
        if msg == WM_TRAY {
            let ev = (lparam.0 & 0xFFFF) as u32;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    open_url(&format!("http://127.0.0.1:{}", ctx.port));
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    show_context_menu(hwnd, ctx);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        if ctx.taskbar_created_msg != 0 && msg == ctx.taskbar_created_msg {
            let nid = make_nid(hwnd, ctx.hicon(), &format!("Sensr - {}", ctx.lan_url()));
            let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
            return LRESULT(0);
        }
    }
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

pub fn run_tray_loop(
    port: u16,
    lan_url_fn: fn(u16) -> String,
    auth_token: Option<String>,
    open_on_start: bool,
) {
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("SensrTrayHiddenWindow");

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            Default::default(),
            class_name,
            w!("Sensr"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) else {
            return;
        };

        TRAY_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
        let hicon = create_tray_icon();
        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        let tip = format!("Sensr - {}", lan_url_fn(port));
        let _ = TRAY_CTX.set(TrayContext {
            port,
            lan_url_fn,
            auth_token,
            hicon_raw: hicon.0 as isize,
            taskbar_created_msg,
        });

        let nid = make_nid(hwnd, hicon, &tip);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        if open_on_start {
            open_url(&format!("http://127.0.0.1:{port}"));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
