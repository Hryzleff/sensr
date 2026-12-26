use serde::Serialize;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use windows::core::{IUnknown, Interface, GUID, HRESULT};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, AudioSessionStateExpired,
    IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Variant::VT_LPWSTR;

// Undocumented Windows PolicyConfig COM CLSID & IID for switching default audio output
const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSession {
    pub id: String,
    pub name: String,
    pub volume: u8,
    pub muted: bool,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioOutput {
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioState {
    pub volume: u8,
    pub muted: bool,
    pub mic_muted: bool,
    pub has_mic: bool,
    pub sessions: Vec<AudioSession>,
    pub outputs: Vec<AudioOutput>,
}

pub enum AudioCmd {
    Set {
        volume: Option<u8>,
        mute: Option<bool>,
        mic_mute: Option<bool>,
        app_id: Option<String>,
        output_id: Option<String>,
        reply: mpsc::SyncSender<AudioState>,
    },
}

struct ComEndpoints {
    enumerator: Option<IMMDeviceEnumerator>,
    render_dev_id: Option<String>,
    render_ep: Option<IAudioEndpointVolume>,
    session_mgr: Option<IAudioSessionManager2>,
    capture_ep: Option<IAudioEndpointVolume>,
}

impl ComEndpoints {
    fn new() -> Self {
        Self {
            enumerator: None,
            render_dev_id: None,
            render_ep: None,
            session_mgr: None,
            capture_ep: None,
        }
    }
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
            .name("audio".into())
            .stack_size(256 * 1024)
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut com = ComEndpoints::new();

                // Initial read
                let init = read_cached(&mut com);
                *state_bg.lock().unwrap() = init;

                loop {
                    match rx.recv_timeout(Duration::from_millis(800)) {
                        Ok(cmd) => {
                            let new_state = apply_cmd(cmd, &mut com);
                            *state_bg.lock().unwrap() = new_state;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let s = read_cached(&mut com);
                            *state_bg.lock().unwrap() = s;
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

    /// Execute audio command synchronously on dedicated COM thread (<1ms latency)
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
        rrx.recv_timeout(Duration::from_millis(1000))
            .map_err(|e| format!("audio reply: {e}"))
    }
}

fn pretty_app_name(exe: &str) -> String {
    let stem = if exe.len() > 4 && exe[exe.len() - 4..].eq_ignore_ascii_case(".exe") {
        &exe[..exe.len() - 4]
    } else {
        exe
    };
    match stem.to_ascii_lowercase().as_str() {
        "spotify" => "Spotify".to_string(),
        "chrome" => "Chrome".to_string(),
        "msedge" => "Edge".to_string(),
        "firefox" => "Firefox".to_string(),
        "discord" | "discordptb" | "discordcanary" => "Discord".to_string(),
        "telegram" => "Telegram".to_string(),
        "vlc" => "VLC".to_string(),
        "obs64" | "obs32" => "OBS Studio".to_string(),
        "code" => "VS Code".to_string(),
        "steam" | "steamwebhelper" => "Steam".to_string(),
        "cs2" => "CS2".to_string(),
        "dota2" => "Dota 2".to_string(),
        "cyberpunk2077" => "Cyberpunk 2077".to_string(),
        "yandexmusic" => "Yandex Music".to_string(),
        "opera" => "Opera".to_string(),
        "brave" => "Brave".to_string(),
        "vivaldi" => "Vivaldi".to_string(),
        _ => {
            if stem.chars().any(|c| c.is_ascii_uppercase()) {
                stem.to_string()
            } else {
                stem.split(['_', '-', ' '])
                    .filter(|w| !w.is_empty())
                    .map(|w| {
                        let mut chars = w.chars();
                        match chars.next() {
                            Some(first) => {
                                format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
                            }
                            None => String::new(),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        }
    }
}

unsafe fn device_id(dev: &IMMDevice) -> Option<String> {
    let pw = unsafe { dev.GetId() }.ok()?;
    let s = unsafe { pw.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(pw.0 as *const core::ffi::c_void)) };
    s.filter(|id| !id.is_empty())
}

unsafe fn device_friendly_name(dev: &IMMDevice) -> Option<String> {
    let store = unsafe { dev.OpenPropertyStore(STGM_READ) }.ok()?;
    let mut pv = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
    let name = unsafe {
        let inner = &*pv.Anonymous.Anonymous;
        if inner.vt == VT_LPWSTR && !inner.Anonymous.pwszVal.is_null() {
            inner.Anonymous.pwszVal.to_string().ok()
        } else {
            None
        }
    };
    let _ = unsafe { PropVariantClear(&mut pv) };
    name.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

unsafe fn set_default_audio_endpoint(target_id: &str) {
    let Ok(unk) = (unsafe { CoCreateInstance::<_, IUnknown>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) })
    else {
        return;
    };
    let mut raw: *mut core::ffi::c_void = std::ptr::null_mut();
    let hr = unsafe { unk.query(&IID_POLICY_CONFIG, &mut raw) };
    if hr.is_err() || raw.is_null() {
        return;
    }
    let policy = unsafe { <IUnknown as Interface>::from_raw(raw) };
    let vtable = unsafe { *(policy.as_raw() as *const *const *const core::ffi::c_void) };
    type SetDefaultEndpointFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, *const u16, i32) -> HRESULT;
    let set_default: SetDefaultEndpointFn = unsafe { std::mem::transmute(*vtable.add(13)) };

    let wide: Vec<u16> = target_id.encode_utf16().chain(std::iter::once(0)).collect();
    for role in [eConsole, eMultimedia, eCommunications] {
        let _ = unsafe { set_default(policy.as_raw(), wide.as_ptr(), role.0) };
    }
}

unsafe fn ensure_endpoints(com: &mut ComEndpoints, force_refresh: bool) {
    if force_refresh {
        com.render_dev_id = None;
        com.render_ep = None;
        com.session_mgr = None;
        com.capture_ep = None;
    }
    if com.enumerator.is_none() {
        com.enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
    }
    let Some(en) = com.enumerator.as_ref() else {
        return;
    };

    if let Ok(dev) = unsafe { en.GetDefaultAudioEndpoint(eRender, eMultimedia) }
        .or_else(|_| unsafe { en.GetDefaultAudioEndpoint(eRender, eConsole) })
    {
        let cur_id = unsafe { device_id(&dev) };
        let changed = cur_id != com.render_dev_id;
        if changed || com.render_ep.is_none() || com.session_mgr.is_none() {
            com.render_dev_id = cur_id;
            com.render_ep = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.ok();
            com.session_mgr = unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }.ok();
        }
    } else {
        com.render_dev_id = None;
        com.render_ep = None;
        com.session_mgr = None;
    }

    if com.capture_ep.is_none() {
        if let Ok(dev) = unsafe { en.GetDefaultAudioEndpoint(eCapture, eCommunications) }
            .or_else(|_| unsafe { en.GetDefaultAudioEndpoint(eCapture, eConsole) })
        {
            com.capture_ep = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.ok();
        }
    }
}

unsafe fn enumerate_outputs(en: &IMMDeviceEnumerator, default_id: Option<&str>) -> Vec<AudioOutput> {
    let Ok(coll) = (unsafe { en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }) else {
        return Vec::new();
    };
    let count = unsafe { coll.GetCount() }.unwrap_or(0);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let Ok(dev) = (unsafe { coll.Item(i) }) else {
            continue;
        };
        let Some(id) = (unsafe { device_id(&dev) }) else {
            continue;
        };
        let name = unsafe { device_friendly_name(&dev) }.unwrap_or_else(|| id.clone());
        let active = default_id == Some(id.as_str());
        out.push(AudioOutput { id, name, active });
    }
    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

unsafe fn enumerate_sessions(mgr: &IAudioSessionManager2) -> Vec<AudioSession> {
    let Ok(sess_enum) = (unsafe { mgr.GetSessionEnumerator() }) else {
        return Vec::new();
    };
    let count = unsafe { sess_enum.GetCount() }.unwrap_or(0);

    // Group by lowercase exe name -> (pretty_name, vol_sum, count, all_muted)
    let mut groups: HashMap<String, (String, u32, u32, bool)> = HashMap::new();

    for i in 0..count {
        let Ok(ctrl) = (unsafe { sess_enum.GetSession(i) }) else {
            continue;
        };
        if unsafe { ctrl.GetState() }.ok() == Some(AudioSessionStateExpired) {
            continue;
        }
        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        if unsafe { ctrl2.IsSystemSoundsSession() } == S_OK {
            continue;
        }
        let Ok(pid) = (unsafe { ctrl2.GetProcessId() }) else {
            continue;
        };
        let Some(exe) = crate::sysinfo::process_exe_basename(pid) else {
            continue;
        };
        let Ok(vol_if) = ctrl.cast::<ISimpleAudioVolume>() else {
            continue;
        };
        let lvl = unsafe { vol_if.GetMasterVolume() }.unwrap_or(1.0);
        let vol_u8 = (lvl * 100.0).round().clamp(0.0, 100.0) as u8;
        let muted = unsafe { vol_if.GetMute() }
            .map(|b| b.as_bool())
            .unwrap_or(false);

        let id = exe.to_ascii_lowercase();
        let entry = groups
            .entry(id)
            .or_insert_with(|| (pretty_app_name(&exe), 0, 0, true));
        entry.1 += vol_u8 as u32;
        entry.2 += 1;
        entry.3 &= muted;
    }

    let mut sessions: Vec<AudioSession> = groups
        .into_iter()
        .map(|(id, (name, vol_sum, cnt, all_muted))| AudioSession {
            id,
            name,
            volume: ((vol_sum + cnt / 2) / cnt.max(1)).min(100) as u8,
            muted: all_muted,
        })
        .collect();

    sessions.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    sessions
}

unsafe fn apply_app_audio(
    mgr: &IAudioSessionManager2,
    target_app_id: &str,
    volume: Option<u8>,
    mute: Option<bool>,
) {
    let target_lower = target_app_id.to_ascii_lowercase();
    let Ok(sess_enum) = (unsafe { mgr.GetSessionEnumerator() }) else {
        return;
    };
    let count = unsafe { sess_enum.GetCount() }.unwrap_or(0);

    for i in 0..count {
        let Ok(ctrl) = (unsafe { sess_enum.GetSession(i) }) else {
            continue;
        };
        if unsafe { ctrl.GetState() }.ok() == Some(AudioSessionStateExpired) {
            continue;
        }
        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        if unsafe { ctrl2.IsSystemSoundsSession() } == S_OK {
            continue;
        }
        let Ok(pid) = (unsafe { ctrl2.GetProcessId() }) else {
            continue;
        };
        let Some(exe) = crate::sysinfo::process_exe_basename(pid) else {
            continue;
        };
        if exe.to_ascii_lowercase() != target_lower {
            continue;
        }
        let Ok(vol_if) = ctrl.cast::<ISimpleAudioVolume>() else {
            continue;
        };
        if let Some(v) = volume {
            let scalar = (v.min(100) as f32) / 100.0;
            let _ = unsafe { vol_if.SetMasterVolume(scalar, std::ptr::null()) };
            if v > 0 && mute.is_none() {
                let _ = unsafe { vol_if.SetMute(false, std::ptr::null()) };
            }
        }
        if let Some(m) = mute {
            let _ = unsafe { vol_if.SetMute(m, std::ptr::null()) };
        }
    }
}

unsafe fn read_cached(com: &mut ComEndpoints) -> AudioState {
    unsafe { ensure_endpoints(com, false) };
    let mut out = AudioState::default();

    if let Some(ep) = com.render_ep.as_ref() {
        match (
            unsafe { ep.GetMasterVolumeLevelScalar() },
            unsafe { ep.GetMute() },
        ) {
            (Ok(lvl), Ok(m)) => {
                out.volume = (lvl * 100.0).round().clamp(0.0, 100.0) as u8;
                out.muted = m.as_bool();
            }
            _ => {
                unsafe { ensure_endpoints(com, true) };
                if let Some(ep2) = com.render_ep.as_ref() {
                    if let Ok(lvl) = unsafe { ep2.GetMasterVolumeLevelScalar() } {
                        out.volume = (lvl * 100.0).round().clamp(0.0, 100.0) as u8;
                    }
                    if let Ok(m) = unsafe { ep2.GetMute() } {
                        out.muted = m.as_bool();
                    }
                }
            }
        }
    }

    if let Some(mic) = com.capture_ep.as_ref() {
        match unsafe { mic.GetMute() } {
            Ok(m) => {
                out.has_mic = true;
                out.mic_muted = m.as_bool();
            }
            Err(_) => {
                com.capture_ep = None;
            }
        }
    }

    if let Some(en) = com.enumerator.as_ref() {
        out.outputs = unsafe { enumerate_outputs(en, com.render_dev_id.as_deref()) };
    }
    if let Some(mgr) = com.session_mgr.as_ref() {
        out.sessions = unsafe { enumerate_sessions(mgr) };
    }

    out
}

unsafe fn apply_cmd(cmd: AudioCmd, com: &mut ComEndpoints) -> AudioState {
    let AudioCmd::Set {
        volume,
        mute,
        mic_mute,
        app_id,
        output_id,
        reply,
    } = cmd;

    if let Some(target_out) = output_id.as_deref().filter(|s| !s.is_empty()) {
        unsafe { set_default_audio_endpoint(target_out) };
        unsafe { ensure_endpoints(com, true) };
    } else {
        unsafe { ensure_endpoints(com, false) };
    }

    if let Some(target_app) = app_id.as_deref().filter(|s| !s.is_empty()) {
        if let Some(mgr) = com.session_mgr.as_ref() {
            unsafe { apply_app_audio(mgr, target_app, volume, mute) };
        }
    } else {
        if let Some(v) = volume {
            let scalar = (v.min(100) as f32) / 100.0;
            let ok = com
                .render_ep
                .as_ref()
                .and_then(|ep| unsafe { ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null()) }.ok())
                .is_some();
            if !ok {
                unsafe { ensure_endpoints(com, true) };
                if let Some(ep) = com.render_ep.as_ref() {
                    let _ = unsafe { ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null()) };
                }
            }
            if v > 0 && mute.is_none() {
                if let Some(ep) = com.render_ep.as_ref() {
                    let _ = unsafe { ep.SetMute(false, std::ptr::null()) };
                }
            }
        }

        if let Some(m) = mute {
            if let Some(ep) = com.render_ep.as_ref() {
                if unsafe { ep.SetMute(m, std::ptr::null()) }.is_err() {
                    unsafe { ensure_endpoints(com, true) };
                    if let Some(ep2) = com.render_ep.as_ref() {
                        let _ = unsafe { ep2.SetMute(m, std::ptr::null()) };
                    }
                }
            }
        }
    }

    if let Some(mm) = mic_mute {
        if let Some(mic) = com.capture_ep.as_ref() {
            if unsafe { mic.SetMute(mm, std::ptr::null()) }.is_err() {
                unsafe { ensure_endpoints(com, true) };
                if let Some(mic2) = com.capture_ep.as_ref() {
                    let _ = unsafe { mic2.SetMute(mm, std::ptr::null()) };
                }
            }
        }
    }

    let updated = unsafe { read_cached(com) };
    let _ = reply.send(updated.clone());
    updated
}
