use serde::Serialize;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, IMMDeviceEnumerator,
    MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioState {
    pub volume: u8,
    pub muted: bool,
    pub mic_muted: bool,
    pub has_mic: bool,
}

pub enum AudioCmd {
    Set {
        volume: Option<u8>,
        mute: Option<bool>,
        mic_mute: Option<bool>,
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
            .name("audio".into())
            .stack_size(128 * 1024)
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut enumerator: Option<IMMDeviceEnumerator> = None;
                let mut render_ep: Option<IAudioEndpointVolume> = None;
                let mut capture_ep: Option<IAudioEndpointVolume> = None;

                // Initial read
                let init = read_cached(&mut enumerator, &mut render_ep, &mut capture_ep);
                *state_bg.lock().unwrap() = init;

                loop {
                    match rx.recv_timeout(Duration::from_millis(800)) {
                        Ok(cmd) => {
                            let new_state = apply_cmd(
                                cmd,
                                &mut enumerator,
                                &mut render_ep,
                                &mut capture_ep,
                            );
                            *state_bg.lock().unwrap() = new_state;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let s = read_cached(&mut enumerator, &mut render_ep, &mut capture_ep);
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
    ) -> Result<AudioState, String> {
        let (rtx, rrx) = mpsc::sync_channel(1);
        self.tx
            .send(AudioCmd::Set {
                volume,
                mute,
                mic_mute,
                reply: rtx,
            })
            .map_err(|e| format!("audio send: {e}"))?;
        rrx.recv_timeout(Duration::from_millis(500))
            .map_err(|e| format!("audio reply: {e}"))
    }
}

unsafe fn ensure_endpoints(
    enumerator: &mut Option<IMMDeviceEnumerator>,
    render_ep: &mut Option<IAudioEndpointVolume>,
    capture_ep: &mut Option<IAudioEndpointVolume>,
    force_refresh: bool,
) {
    if force_refresh {
        *render_ep = None;
        *capture_ep = None;
    }
    if enumerator.is_none() {
        *enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
    }
    let Some(en) = enumerator.as_ref() else {
        return;
    };
    if render_ep.is_none() {
        if let Ok(dev) = unsafe { en.GetDefaultAudioEndpoint(eRender, eMultimedia) }
            .or_else(|_| unsafe { en.GetDefaultAudioEndpoint(eRender, eConsole) })
        {
            *render_ep = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.ok();
        }
    }
    if capture_ep.is_none() {
        if let Ok(dev) = unsafe { en.GetDefaultAudioEndpoint(eCapture, eCommunications) }
            .or_else(|_| unsafe { en.GetDefaultAudioEndpoint(eCapture, eConsole) })
        {
            *capture_ep = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.ok();
        }
    }
}

unsafe fn read_cached(
    enumerator: &mut Option<IMMDeviceEnumerator>,
    render_ep: &mut Option<IAudioEndpointVolume>,
    capture_ep: &mut Option<IAudioEndpointVolume>,
) -> AudioState {
    unsafe { ensure_endpoints(enumerator, render_ep, capture_ep, false) };
    let mut out = AudioState::default();

    if let Some(ep) = render_ep.as_ref() {
        match (unsafe { ep.GetMasterVolumeLevelScalar() }, unsafe { ep.GetMute() }) {
            (Ok(lvl), Ok(m)) => {
                out.volume = (lvl * 100.0).round().clamp(0.0, 100.0) as u8;
                out.muted = m.as_bool();
            }
            _ => {
                // Default device probably switched; refresh once
                unsafe { ensure_endpoints(enumerator, render_ep, capture_ep, true) };
                if let Some(ep2) = render_ep.as_ref() {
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

    if let Some(mic) = capture_ep.as_ref() {
        match unsafe { mic.GetMute() } {
            Ok(m) => {
                out.has_mic = true;
                out.mic_muted = m.as_bool();
            }
            Err(_) => {
                *capture_ep = None;
            }
        }
    }

    out
}

unsafe fn apply_cmd(
    cmd: AudioCmd,
    enumerator: &mut Option<IMMDeviceEnumerator>,
    render_ep: &mut Option<IAudioEndpointVolume>,
    capture_ep: &mut Option<IAudioEndpointVolume>,
) -> AudioState {
    let AudioCmd::Set {
        volume,
        mute,
        mic_mute,
        reply,
    } = cmd;

    unsafe { ensure_endpoints(enumerator, render_ep, capture_ep, false) };

    if let Some(v) = volume {
        let scalar = (v.min(100) as f32) / 100.0;
        let ok = render_ep
            .as_ref()
            .and_then(|ep| unsafe { ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null()) }.ok())
            .is_some();
        if !ok {
            unsafe { ensure_endpoints(enumerator, render_ep, capture_ep, true) };
            if let Some(ep) = render_ep.as_ref() {
                let _ = unsafe { ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null()) };
            }
        }
        if v > 0 {
            if let Some(ep) = render_ep.as_ref() {
                let _ = unsafe { ep.SetMute(false, std::ptr::null()) };
            }
        }
    }

    if let Some(m) = mute {
        if let Some(ep) = render_ep.as_ref() {
            if unsafe { ep.SetMute(m, std::ptr::null()) }.is_err() {
                unsafe { ensure_endpoints(enumerator, render_ep, capture_ep, true) };
                if let Some(ep2) = render_ep.as_ref() {
                    let _ = unsafe { ep2.SetMute(m, std::ptr::null()) };
                }
            }
        }
    }

    if let Some(mm) = mic_mute {
        if let Some(mic) = capture_ep.as_ref() {
            if unsafe { mic.SetMute(mm, std::ptr::null()) }.is_err() {
                unsafe { ensure_endpoints(enumerator, render_ep, capture_ep, true) };
                if let Some(mic2) = capture_ep.as_ref() {
                    let _ = unsafe { mic2.SetMute(mm, std::ptr::null()) };
                }
            }
        }
    }

    let updated = unsafe { read_cached(enumerator, render_ep, capture_ep) };
    let _ = reply.send(updated.clone());
    updated
}
