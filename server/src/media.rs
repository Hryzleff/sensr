use serde::Serialize;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSource {
    pub id: String,
    pub name: String,
    pub title: String,
    pub playing: bool,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    pub has_session: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub app: String,
    pub thumb_ver: u64,
    pub source_id: String,
    pub sources: Vec<MediaSource>,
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
    Select {
        source_id: Option<String>,
        reply: mpsc::SyncSender<MediaState>,
    },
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
            .stack_size(256 * 1024)
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut smtc: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
                let mut selected_source_id: Option<String> = None;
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
                            let (rtx, switched) =
                                execute_media(&smtc, cmd, &mut selected_source_id);
                            if switched {
                                last_track_key.clear();
                            }
                            recheck_ticks = 4;
                            Some(rtx)
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };

                    let media = read_media(
                        &smtc,
                        &mut selected_source_id,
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

fn is_session_playing(session: &GlobalSystemMediaTransportControlsSession) -> bool {
    session
        .GetPlaybackInfo()
        .ok()
        .and_then(|p| p.PlaybackStatus().ok())
        .map(|s| s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false)
}

fn resolve_target_session(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
    selected_source_id: &Option<String>,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    if let Some(sel) = selected_source_id.as_deref() {
        if let Ok(list) = mgr.GetSessions() {
            let count = list.Size().unwrap_or(0);
            let mut fallback: Option<GlobalSystemMediaTransportControlsSession> = None;
            for i in 0..count {
                if let Ok(s) = list.GetAt(i) {
                    let id = s
                        .SourceAppUserModelId()
                        .map(|v| v.to_string())
                        .unwrap_or_default();
                    if id == sel {
                        if is_session_playing(&s) {
                            return Some(s);
                        }
                        if fallback.is_none() {
                            fallback = Some(s);
                        }
                    }
                }
            }
            if fallback.is_some() {
                return fallback;
            }
        }
    }
    mgr.GetCurrentSession().ok().or_else(|| {
        mgr.GetSessions()
            .ok()
            .and_then(|list| list.GetAt(0).ok())
    })
}

fn read_media(
    smtc: &Option<GlobalSystemMediaTransportControlsSessionManager>,
    selected_source_id: &mut Option<String>,
    last_track_key: &mut String,
    current_thumb_ver: &mut u64,
    recheck_ticks: &mut u8,
    thumb_store: &Arc<Mutex<Option<CachedThumb>>>,
) -> MediaState {
    let Some(mgr) = smtc else {
        return MediaState::default();
    };

    // Collect all active SMTC sessions & deduplicate by AUMID
    struct SessionEntry {
        id: String,
        name: String,
        title: String,
        artist: String,
        playing: bool,
        props: Option<windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties>,
    }

    let mut entries: Vec<SessionEntry> = Vec::new();
    if let Ok(list) = mgr.GetSessions() {
        let count = list.Size().unwrap_or(0);
        for i in 0..count {
            let Ok(s) = list.GetAt(i) else { continue };
            let id = s
                .SourceAppUserModelId()
                .map(|v| v.to_string())
                .unwrap_or_default();
            if id.is_empty() {
                continue;
            }
            let playing = is_session_playing(&s);
            let props = s.TryGetMediaPropertiesAsync().ok().and_then(|op| op.get().ok());
            let (title, artist) = props
                .as_ref()
                .map(|p| {
                    let t = p.Title().map(|v| v.to_string()).unwrap_or_default();
                    let a = p.Artist().map(|v| v.to_string()).unwrap_or_default();
                    (t, a)
                })
                .unwrap_or_default();
            let name = friendly_app_name(&id);

            if let Some(existing) = entries.iter_mut().find(|e| e.id == id) {
                if (playing && !existing.playing) || (existing.title.is_empty() && !title.is_empty())
                {
                    existing.title = title;
                    existing.artist = artist;
                    existing.playing = playing;
                    existing.props = props;
                }
            } else {
                entries.push(SessionEntry {
                    id,
                    name,
                    title,
                    artist,
                    playing,
                    props,
                });
            }
        }
    }

    let sources: Vec<MediaSource> = entries
        .iter()
        .map(|e| MediaSource {
            id: e.id.clone(),
            name: e.name.clone(),
            title: e.title.clone(),
            playing: e.playing,
        })
        .collect();

    // Pick selected session if still present; otherwise GetCurrentSession(), else first session
    let chosen_idx = if let Some(sel) = selected_source_id.as_deref() {
        if let Some(idx) = entries.iter().position(|e| e.id == sel) {
            Some(idx)
        } else {
            *selected_source_id = None;
            None
        }
    } else {
        None
    }
    .or_else(|| {
        let cur_id = mgr
            .GetCurrentSession()
            .ok()
            .and_then(|s| s.SourceAppUserModelId().ok())
            .map(|v| v.to_string());
        cur_id
            .as_deref()
            .and_then(|cid| entries.iter().position(|e| e.id == cid))
    })
    .or_else(|| if entries.is_empty() { None } else { Some(0) });

    let Some(idx) = chosen_idx else {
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

    let chosen = &entries[idx];
    let source_id = chosen.id.clone();
    let app = chosen.name.clone();
    let title = chosen.title.clone();
    let artist = chosen.artist.clone();
    let playing = chosen.playing;

    let key = format!("{source_id}|{app}|{title}|{artist}");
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
        let fetched = chosen.props.as_ref().and_then(|p| {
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
        source_id,
        sources,
    }
}

fn execute_media(
    smtc: &Option<GlobalSystemMediaTransportControlsSessionManager>,
    cmd: MediaCmd,
    selected_source_id: &mut Option<String>,
) -> (mpsc::SyncSender<MediaState>, bool) {
    match cmd {
        MediaCmd::Select { source_id, reply } => {
            *selected_source_id = source_id.filter(|s| !s.is_empty());
            (reply, true)
        }
        MediaCmd::Toggle(tx) => {
            if let Some(s) = smtc
                .as_ref()
                .and_then(|m| resolve_target_session(m, selected_source_id))
            {
                let _ = s.TryTogglePlayPauseAsync().and_then(|op| op.get());
            }
            (tx, false)
        }
        MediaCmd::Next(tx) => {
            if let Some(s) = smtc
                .as_ref()
                .and_then(|m| resolve_target_session(m, selected_source_id))
            {
                let _ = s.TrySkipNextAsync().and_then(|op| op.get());
            }
            (tx, false)
        }
        MediaCmd::Prev(tx) => {
            if let Some(s) = smtc
                .as_ref()
                .and_then(|m| resolve_target_session(m, selected_source_id))
            {
                let _ = s.TrySkipPreviousAsync().and_then(|op| op.get());
            }
            (tx, false)
        }
    }
}
