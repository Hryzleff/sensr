use std::env;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::CreateMutexW;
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

const WM_TRAY: u32 = WM_APP + 1;
const ID_OPEN: u32 = 1001;
const ID_QR: u32 = 1002;
const ID_COPY: u32 = 1003;
const ID_AUTOSTART: u32 = 1004;
const ID_QUIT: u32 = 1005;

const ICO_BYTES: &[u8] = include_bytes!("../assets/sensr.ico");
const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Sensr");

struct TrayContext {
    port: u16,
    lan_url_fn: fn(u16) -> String,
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
}

static TRAY_CTX: OnceLock<TrayContext> = OnceLock::new();

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn ensure_single_instance(port: u16) -> Option<HANDLE> {
    unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\SensrAppSingletonMutex")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            open_url(&format!("http://127.0.0.1:{port}"));
            return None;
        }
        Some(handle)
    }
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
                // CF_UNICODETEXT = 13
                let _ = SetClipboardData(13, Some(HANDLE(hmem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

fn is_autostart_enabled() -> bool {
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

fn set_autostart(enable: bool) {
    unsafe {
        let mut hkey = Default::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return;
        }
        if enable {
            if let Ok(exe) = env::current_exe() {
                let cmd = format!("\"{}\" --silent", exe.display());
                let wide = to_wide(&cmd);
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                );
                let _ = RegSetValueExW(hkey, RUN_VALUE, Some(0), REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(hkey, RUN_VALUE);
        }
        let _ = RegCloseKey(hkey);
    }
}

/// Extract the 32x32 PNG payload from our embedded ICO and create a crisp Win32 HICON.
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
            if offset + size <= ICO_BYTES.len() {
                if w == 32 || best.is_none() {
                    best = Some((offset, size));
                    if w == 32 {
                        break;
                    }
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
        let open_lbl = to_wide(&format!("Open Sensr (localhost:{})", ctx.port));
        let qr_lbl = to_wide("Show LAN QR Code");
        let copy_lbl = to_wide(&format!("Copy LAN URL ({lan})"));
        let auto_lbl = to_wide("Start with Windows");
        let quit_lbl = to_wide("Quit Sensr");

        let _ = AppendMenuW(hmenu, MF_STRING, ID_OPEN as usize, PCWSTR(open_lbl.as_ptr()));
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
            ID_QR => open_url(&format!("http://127.0.0.1:{}/?qr=1", ctx.port)),
            ID_COPY => copy_to_clipboard(&lan),
            ID_AUTOSTART => set_autostart(!is_autostart_enabled()),
            ID_QUIT => {
                let nid = make_nid(hwnd, ctx.hicon(), "");
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyIcon(ctx.hicon());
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

pub fn run_tray_loop(port: u16, lan_url_fn: fn(u16) -> String, open_on_start: bool) {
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

        let hicon = create_tray_icon();
        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        let tip = format!("Sensr - {}", lan_url_fn(port));
        let _ = TRAY_CTX.set(TrayContext {
            port,
            lan_url_fn,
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
