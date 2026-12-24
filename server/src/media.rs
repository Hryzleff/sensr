use serde::Serialize;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    pub has_session: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub app: String,
    pub thumb_ver: u64,
}

#[derive(Clone)]
pub struct CachedThumb {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

pub enum MediaCmd {
    Toggle(mpsc::SyncSender<MediaState>),
    Next(mpsc::SyncSender<MediaState>),
    Prev(mpsc::SyncSender<MediaState>),
}

pub struct MediaHub {
    state: Arc<Mutex<MediaState>>,
    thumb: Arc<Mutex<Option<CachedThumb>>>,
    tx: mpsc::Sender<MediaCmd>,
}

impl MediaHub {
    pub fn spawn() -> Self {
        let state = Arc::new(Mutex::new(MediaState::default()));
        let thumb = Arc::new(Mutex::new(None::<CachedThumb>));
        let (tx, rx) = mpsc::channel::<MediaCmd>();
        let state_bg = Arc::clone(&state);
        let thumb_bg = Arc::clone(&thumb);

        let _ = thread::Builder::new()
            .name("media".into())
            .stack_size(128 * 1024)
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut smtc: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
                let mut last_track_key = String::new();
                let mut current_thumb_ver: u64 = 0;
                let mut recheck_ticks: u8 = 0;

                loop {
                    if smtc.is_none() {
                        smtc = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                            .ok()
                            .and_then(|op| op.get().ok());
                    }

                    let reply_tx = match rx.recv_timeout(Duration::from_millis(1200)) {
                        Ok(cmd) => {
                            let rtx = execute_media(&smtc, cmd);
                            recheck_ticks = 4;
                            Some(rtx)
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };

                    let media = read_media(
                        &smtc,
                        &mut last_track_key,
                        &mut current_thumb_ver,
                        &mut recheck_ticks,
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

    pub fn thumbnail(&self) -> Option<CachedThumb> {
        self.thumb.lock().unwrap().clone()
    }

    pub fn trigger(&self, action: &str) -> Result<MediaState, String> {
        let (rtx, rrx) = mpsc::sync_channel(1);
        let cmd = match action {
            "toggle" => MediaCmd::Toggle(rtx),
            "next" => MediaCmd::Next(rtx),
            "prev" => MediaCmd::Prev(rtx),
            _ => return Err("unknown action".to_string()),
        };
        self.tx.send(cmd).map_err(|e| format!("media send: {e}"))?;
        rrx.recv_timeout(Duration::from_millis(800))
            .map_err(|_| "timeout".to_string())
    }
}

fn friendly_app_name(aumid: &str) -> String {
    let lower = aumid.to_ascii_lowercase();
    if lower.contains("spotify") {
        return "Spotify".to_string();
    }
    if lower.contains("chrome") {
        return "Chrome".to_string();
    }
    if lower.contains("msedge") || lower.contains("edge") {
        return "Edge".to_string();
    }
    if lower.contains("firefox") {
        return "Firefox".to_string();
    }
    if lower.contains("telegram") {
        return "Telegram".to_string();
    }
    if lower.contains("vlc") {
        return "VLC".to_string();
    }
    let clean = aumid
        .rsplit('\\')
        .next()
        .unwrap_or(aumid)
        .split('!')
        .next()
        .unwrap_or(aumid);
    clean
        .strip_suffix(".exe")
        .or_else(|| clean.strip_suffix(".EXE"))
        .unwrap_or(clean)
        .to_string()
}

fn detect_image_mime(bytes: &[u8], hinted: &str) -> String {
    if !hinted.is_empty() && hinted.starts_with("image/") {
        return hinted.to_string();
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png".to_string()
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg".to_string()
    } else if bytes.starts_with(b"RIFF") && bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        "image/webp".to_string()
    } else {
        "image/jpeg".to_string()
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

fn read_media(
    smtc: &Option<GlobalSystemMediaTransportControlsSessionManager>,
    last_track_key: &mut String,
    current_thumb_ver: &mut u64,
    recheck_ticks: &mut u8,
    thumb_store: &Arc<Mutex<Option<CachedThumb>>>,
) -> MediaState {
    let Some(mgr) = smtc else {
        return MediaState::default();
    };
    let Ok(session) = mgr.GetCurrentSession() else {
        if !last_track_key.is_empty() {
            last_track_key.clear();
            *current_thumb_ver = 0;
            *recheck_ticks = 0;
            if let Ok(mut t) = thumb_store.lock() {
                *t = None;
            }
        }
        return MediaState::default();
    };

    let playing = session
        .GetPlaybackInfo()
        .ok()
        .and_then(|p| p.PlaybackStatus().ok())
        .map(|s| s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);

    let app = session
        .SourceAppUserModelId()
        .map(|s| friendly_app_name(&s.to_string()))
        .unwrap_or_default();

    let props = session
        .TryGetMediaPropertiesAsync()
        .ok()
        .and_then(|op| op.get().ok());

    let (title, artist) = props
        .as_ref()
        .map(|p| {
            let t = p.Title().map(|s| s.to_string()).unwrap_or_default();
            let a = p.Artist().map(|s| s.to_string()).unwrap_or_default();
            (t, a)
        })
        .unwrap_or_default();

    let key = format!("{app}|{title}|{artist}");
    let track_changed = key != *last_track_key;
    if track_changed {
        *last_track_key = key;
        *recheck_ticks = 4;
    }

    let should_fetch =
        track_changed || *recheck_ticks > 0 || (*current_thumb_ver == 0 && !title.is_empty());
    if should_fetch {
        if *recheck_ticks > 0 {
            *recheck_ticks -= 1;
        }
        let fetched = props.as_ref().and_then(|p| {
            let thumb_ref = p.Thumbnail().ok()?;
            let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
            let size = stream.Size().ok()?;
            if size == 0 || size > 2 * 1024 * 1024 {
                return None;
            }
            let hinted = stream
                .ContentType()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let reader = DataReader::CreateDataReader(&stream).ok()?;
            let loaded = reader.LoadAsync(size as u32).ok()?.get().ok()?;
            if loaded == 0 {
                return None;
            }
            let mut bytes = vec![0u8; loaded as usize];
            reader.ReadBytes(&mut bytes).ok()?;
            let content_type = detect_image_mime(&bytes, &hinted);
            let hash = hash_bytes_js_safe(&bytes);
            Some((CachedThumb { bytes, content_type }, hash))
        });

        if let Ok(mut slot) = thumb_store.lock() {
            match fetched {
                Some((img, hash)) => {
                    if hash != *current_thumb_ver {
                        *slot = Some(img);
                        *current_thumb_ver = hash;
                    }
                }
                None if track_changed => {
                    *slot = None;
                    *current_thumb_ver = 0;
                }
                None => {}
            }
        }
    }

    MediaState {
        has_session: true,
        playing,
        title,
        artist,
        app,
        thumb_ver: *current_thumb_ver,
    }
}

fn execute_media(
    smtc: &Option<GlobalSystemMediaTransportControlsSessionManager>,
    cmd: MediaCmd,
) -> mpsc::SyncSender<MediaState> {
    let session = smtc.as_ref().and_then(|m| m.GetCurrentSession().ok());
    match cmd {
        MediaCmd::Toggle(tx) => {
            if let Some(s) = session {
                let _ = s.TryTogglePlayPauseAsync().and_then(|op| op.get());
            }
            tx
        }
        MediaCmd::Next(tx) => {
            if let Some(s) = session {
                let _ = s.TrySkipNextAsync().and_then(|op| op.get());
            }
            tx
        }
        MediaCmd::Prev(tx) => {
            if let Some(s) = session {
                let _ = s.TrySkipPreviousAsync().and_then(|op| op.get());
            }
            tx
        }
    }
}
