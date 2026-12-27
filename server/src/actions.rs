use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
// OBS WebSocket v5 event subscriptions: General (1) | Scenes (4) | Outputs (64) = 69
const OBS_EVENT_SUBSCRIPTIONS: u32 = 1 | 4 | 64;

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsState {
    pub connected: bool,
    pub recording: bool,
    pub recording_paused: bool,
    pub streaming: bool,
    pub replay_buffer: bool,
    pub scene: String,
    pub scenes: Vec<String>,
}

#[derive(Deserialize)]
struct ObsConfig {
    #[serde(default = "default_obs_host")]
    host: String,
    #[serde(default = "default_obs_port")]
    port: u16,
    #[serde(default)]
    password: String,
}

fn default_obs_host() -> String {
    "127.0.0.1".to_string()
}

fn default_obs_port() -> u16 {
    4455
}

impl Default for ObsConfig {
    fn default() -> Self {
        Self {
            host: default_obs_host(),
            port: default_obs_port(),
            password: String::new(),
        }
    }
}

fn load_obs_config(path: &Path) -> ObsConfig {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<ObsConfig>(&raw).ok())
        .unwrap_or_default()
}

enum ObsCmd {
    Action {
        action: String,
        scene: Option<String>,
        expires_at: Instant,
        reply: mpsc::SyncSender<Result<ObsState, String>>,
    },
}

pub struct ObsHub {
    state: Arc<Mutex<ObsState>>,
    tx: mpsc::SyncSender<ObsCmd>,
}

impl ObsHub {
    pub fn spawn<F>(data_dir: PathBuf, on_change: F) -> Self
    where
        F: Fn(ObsState) + Send + 'static,
    {
        let state = Arc::new(Mutex::new(ObsState::default()));
        let (tx, rx) = mpsc::sync_channel::<ObsCmd>(8);
        let state_bg = Arc::clone(&state);
        let cfg_path = data_dir.join("obs.json");

        let _ = thread::Builder::new()
            .name("obs-ws".into())
            .spawn(move || {
                obs_worker_loop(&cfg_path, rx, &state_bg, &on_change);
            });

        Self { state, tx }
    }

    pub fn snapshot(&self) -> ObsState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn command(&self, action: &str, scene: Option<&str>) -> Result<ObsState, String> {
        let (rtx, rrx) = mpsc::sync_channel(1);
        let expires_at = Instant::now() + Duration::from_millis(2500);
        self.tx
            .try_send(ObsCmd::Action {
                action: action.to_string(),
                scene: scene.map(str::to_string),
                expires_at,
                reply: rtx,
            })
            .map_err(|_| "obs command queue busy".to_string())?;
        rrx.recv_timeout(Duration::from_millis(2500))
            .map_err(|_| "obs timeout".to_string())?
    }
}

pub fn execute_system_action(
    action: &str,
    scene: Option<&str>,
    obs: &ObsHub,
) -> Result<Option<ObsState>, String> {
    match action {
        "lock" | "monitor_off" | "sleep" => {
            crate::platform::system_power_action(action)?;
            Ok(None)
        }
        "obs_record" | "obs_stream" | "obs_replay" | "obs_save_replay" | "obs_scene" => {
            let st = obs.command(action, scene)?;
            Ok(Some(st))
        }
        _ => Err(format!("unknown action: {action}")),
    }
}

fn publish_obs_state(
    state_slot: &Arc<Mutex<ObsState>>,
    cur: &ObsState,
    on_change: &dyn Fn(ObsState),
) {
    let changed = {
        let mut g = state_slot.lock().unwrap_or_else(|e| e.into_inner());
        if *g != *cur {
            *g = cur.clone();
            true
        } else {
            false
        }
    };
    if changed {
        on_change(cur.clone());
    }
}

fn obs_worker_loop(
    cfg_path: &Path,
    rx: mpsc::Receiver<ObsCmd>,
    state_slot: &Arc<Mutex<ObsState>>,
    on_change: &dyn Fn(ObsState),
) {
    loop {
        let cfg = load_obs_config(cfg_path);
        match connect_and_identify(&cfg) {
            Ok(mut conn) => {
                // Drain stale commands queued while offline/connecting so expired triggers never fire unexpectedly
                while let Ok(ObsCmd::Action {
                    expires_at, reply, ..
                }) = rx.try_recv()
                {
                    let msg = if Instant::now() >= expires_at {
                        "OBS command expired before connect"
                    } else {
                        "OBS reconnecting"
                    };
                    let _ = reply.send(Err(msg.to_string()));
                }

                let mut cur = ObsState {
                    connected: true,
                    ..Default::default()
                };
                publish_obs_state(state_slot, &cur, on_change);

                let disconnected = run_connected_session(&mut conn, &rx, &mut cur, state_slot, on_change);
                let _ = conn.send_close();

                let offline = ObsState::default();
                publish_obs_state(state_slot, &offline, on_change);

                if !disconnected {
                    return;
                }
            }
            Err(_) => {
                let offline = ObsState::default();
                publish_obs_state(state_slot, &offline, on_change);
            }
        }

        // Disconnected idle wait (5s), still rejecting any incoming commands immediately
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match rx.recv_timeout(deadline - now) {
                Ok(ObsCmd::Action { reply, .. }) => {
                    let _ = reply.send(Err("OBS not connected".to_string()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// Returns `true` if the WebSocket disconnected (should retry), `false` if command channel closed.
fn run_connected_session(
    ws: &mut WsConn,
    rx: &mpsc::Receiver<ObsCmd>,
    cur: &mut ObsState,
    state_slot: &Arc<Mutex<ObsState>>,
    on_change: &dyn Fn(ObsState),
) -> bool {
    let mut req_seq: u64 = 1;

    // Fetch initial OBS status
    for (req_type, req_id) in [
        ("GetRecordStatus", "init-rec"),
        ("GetStreamStatus", "init-str"),
        ("GetReplayBufferStatus", "init-rep"),
        ("GetSceneList", "init-scn"),
    ] {
        let msg = json!({
            "op": 6,
            "d": { "requestType": req_type, "requestId": req_id }
        });
        if ws.send_text(&msg.to_string()).is_err() {
            return true;
        }
    }

    let mut pending: Option<(String, String, Option<String>, mpsc::SyncSender<Result<ObsState, String>>, Instant)> =
        None;

    loop {
        if let Some((_, _, _, _, sent_at)) = &pending {
            if sent_at.elapsed() >= Duration::from_secs(2) {
                if let Some((_, _, _, reply, _)) = pending.take() {
                    let _ = reply.send(Err("OBS request timeout".to_string()));
                }
            }
        }

        if pending.is_none() {
            match rx.try_recv() {
                Ok(ObsCmd::Action {
                    action,
                    scene,
                    expires_at,
                    reply,
                }) => {
                    if Instant::now() >= expires_at {
                        let _ = reply.send(Err("OBS command expired".to_string()));
                        continue;
                    }
                    let req_id = format!("cmd-{req_seq}");
                    req_seq += 1;
                    let req_payload = match action.as_str() {
                        "obs_record" => Some(json!({
                            "op": 6,
                            "d": { "requestType": "ToggleRecord", "requestId": req_id }
                        })),
                        "obs_stream" => Some(json!({
                            "op": 6,
                            "d": { "requestType": "ToggleStream", "requestId": req_id }
                        })),
                        "obs_replay" => Some(json!({
                            "op": 6,
                            "d": { "requestType": "ToggleReplayBuffer", "requestId": req_id }
                        })),
                        "obs_save_replay" => Some(json!({
                            "op": 6,
                            "d": { "requestType": "SaveReplayBuffer", "requestId": req_id }
                        })),
                        "obs_scene" => {
                            if let Some(ref sc) = scene {
                                Some(json!({
                                    "op": 6,
                                    "d": {
                                        "requestType": "SetCurrentProgramScene",
                                        "requestId": req_id,
                                        "requestData": { "sceneName": sc }
                                    }
                                }))
                            } else {
                                let _ = reply.send(Err("missing scene name".to_string()));
                                None
                            }
                        }
                        _ => {
                            let _ = reply.send(Err(format!("unknown obs action: {action}")));
                            None
                        }
                    };

                    if let Some(payload) = req_payload {
                        if ws.send_text(&payload.to_string()).is_err() {
                            let _ = reply.send(Err("OBS connection lost".to_string()));
                            return true;
                        }
                        pending = Some((req_id, action, scene, reply, Instant::now()));
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }

        // Poll incoming WebSocket frame (50ms timeout)
        match ws.read_text_frame() {
            Ok(WsRead::Text(txt)) => {
                if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                    let op = val.get("op").and_then(Value::as_u64).unwrap_or(99);
                    let d = val.get("d");
                    match op {
                        5 => {
                            if let Some(d) = d {
                                let need_scenes = handle_obs_event(d, cur);
                                publish_obs_state(state_slot, cur, on_change);
                                if need_scenes {
                                    let refresh = json!({
                                        "op": 6,
                                        "d": { "requestType": "GetSceneList", "requestId": "ev-scn" }
                                    });
                                    let _ = ws.send_text(&refresh.to_string());
                                }
                            }
                        }
                        7 => {
                            if let Some(d) = d {
                                let resp_id = d
                                    .get("requestId")
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let ok = d
                                    .get("requestStatus")
                                    .and_then(|s| s.get("result"))
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                handle_obs_response(d, cur);
                                publish_obs_state(state_slot, cur, on_change);

                                if pending
                                    .as_ref()
                                    .map(|(id, _, _, _, _)| id == resp_id)
                                    .unwrap_or(false)
                                {
                                    if let Some((_, action, scene, reply, _)) = pending.take() {
                                        if ok {
                                            if action == "obs_scene" {
                                                if let Some(sc) = scene {
                                                    cur.scene = sc;
                                                    publish_obs_state(state_slot, cur, on_change);
                                                }
                                            }
                                            let _ = reply.send(Ok(cur.clone()));
                                        } else {
                                            let comment = d
                                                .get("requestStatus")
                                                .and_then(|s| s.get("comment"))
                                                .and_then(Value::as_str)
                                                .unwrap_or("OBS request failed");
                                            let _ = reply.send(Err(comment.to_string()));
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(WsRead::Timeout) => {}
            Ok(WsRead::Closed) | Err(_) => {
                if let Some((_, _, _, reply, _)) = pending.take() {
                    let _ = reply.send(Err("OBS disconnected".to_string()));
                }
                return true;
            }
        }
    }
}

fn extract_scenes(arr: Option<&Vec<Value>>) -> Vec<String> {
    let Some(items) = arr else {
        return Vec::new();
    };
    let mut names: Vec<String> = items
        .iter()
        .filter_map(|v| v.get("sceneName").and_then(Value::as_str).map(str::to_string))
        .collect();
    // OBS returns scenes bottom-to-top; reverse to match OBS UI order
    names.reverse();
    names
}

fn handle_obs_response(d: &Value, cur: &mut ObsState) {
    let ok = d
        .get("requestStatus")
        .and_then(|s| s.get("result"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !ok {
        return;
    }
    let req_type = d.get("requestType").and_then(Value::as_str).unwrap_or("");
    let Some(data) = d.get("responseData") else {
        return;
    };

    match req_type {
        "GetRecordStatus" => {
            if let Some(active) = data.get("outputActive").and_then(Value::as_bool) {
                cur.recording = active;
            }
            if let Some(paused) = data.get("outputPaused").and_then(Value::as_bool) {
                cur.recording_paused = paused;
            }
        }
        "ToggleRecord" => {
            if let Some(active) = data.get("outputActive").and_then(Value::as_bool) {
                cur.recording = active;
                if !active {
                    cur.recording_paused = false;
                }
            }
        }
        "GetStreamStatus" | "ToggleStream" => {
            if let Some(active) = data.get("outputActive").and_then(Value::as_bool) {
                cur.streaming = active;
            }
        }
        "GetReplayBufferStatus" | "ToggleReplayBuffer" => {
            if let Some(active) = data.get("outputActive").and_then(Value::as_bool) {
                cur.replay_buffer = active;
            }
        }
        "GetSceneList" => {
            if let Some(name) = data.get("currentProgramSceneName").and_then(Value::as_str) {
                cur.scene = name.to_string();
            }
            cur.scenes = extract_scenes(data.get("scenes").and_then(Value::as_array));
        }
        _ => {}
    }
}

/// Returns `true` when scene list should be re-queried.
fn handle_obs_event(d: &Value, cur: &mut ObsState) -> bool {
    let ev = d.get("eventType").and_then(Value::as_str).unwrap_or("");
    let data = d.get("eventData");
    match ev {
        "RecordStateChanged" => {
            if let Some(data) = data {
                if let Some(active) = data.get("outputActive").and_then(Value::as_bool) {
                    cur.recording = active;
                }
                if let Some(state_str) = data.get("outputState").and_then(Value::as_str) {
                    if state_str == "OBS_WEBSOCKET_OUTPUT_PAUSED" {
                        cur.recording_paused = true;
                    } else if matches!(
                        state_str,
                        "OBS_WEBSOCKET_OUTPUT_RESUMED"
                            | "OBS_WEBSOCKET_OUTPUT_STARTED"
                            | "OBS_WEBSOCKET_OUTPUT_STOPPED"
                    ) {
                        cur.recording_paused = false;
                    }
                }
            }
            false
        }
        "StreamStateChanged" => {
            if let Some(active) = data
                .and_then(|x| x.get("outputActive"))
                .and_then(Value::as_bool)
            {
                cur.streaming = active;
            }
            false
        }
        "ReplayBufferStateChanged" => {
            if let Some(active) = data
                .and_then(|x| x.get("outputActive"))
                .and_then(Value::as_bool)
            {
                cur.replay_buffer = active;
            }
            false
        }
        "CurrentProgramSceneChanged" => {
            if let Some(name) = data.and_then(|x| x.get("sceneName")).and_then(Value::as_str) {
                cur.scene = name.to_string();
            }
            false
        }
        "SceneListChanged" => {
            if let Some(arr) = data.and_then(|x| x.get("scenes")).and_then(Value::as_array) {
                cur.scenes = extract_scenes(Some(arr));
            }
            false
        }
        "SceneCreated" | "SceneRemoved" | "SceneNameChanged" => true,
        _ => false,
    }
}

// --- Minimal RFC 6455 WebSocket Client (std::net only) ---

struct WsConn {
    stream: TcpStream,
    buf: Vec<u8>,
}

enum WsRead {
    Text(String),
    Timeout,
    Closed,
}

const MAX_WS_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_WS_CONTROL_FRAMES_PER_READ: usize = 16;

fn connect_and_identify(cfg: &ObsConfig) -> Result<WsConn, String> {
    let addr = format!("{}:{}", cfg.host, cfg.port)
        .to_socket_addrs()
        .map_err(|e| format!("resolve: {e}"))?
        .next()
        .ok_or_else(|| "no socket addr".to_string())?;

    let mut stream =
        TcpStream::connect_timeout(&addr, Duration::from_millis(300)).map_err(|e| e.to_string())?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    // RFC 6455 opening handshake using OS CSPRNG nonce
    let mut nonce = [0u8; 16];
    crate::fill_random_bytes(&mut nonce).map_err(|e| format!("ws csprng: {e}"))?;
    let client_key = base64_encode(&nonce);
    let expected_accept = ws_accept_key(&client_key);

    let req = format!(
        "GET / HTTP/1.1\r\nHost: {}:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {client_key}\r\nSec-WebSocket-Version: 13\r\n\r\n",
        cfg.host, cfg.port
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("ws handshake write: {e}"))?;

    // Hard 3s overall deadline for HTTP upgrade handshake
    let hs_deadline = Instant::now() + Duration::from_secs(3);
    let mut raw = Vec::with_capacity(512);
    let mut tmp = [0u8; 512];
    let hend = loop {
        let now = Instant::now();
        if now >= hs_deadline {
            return Err("ws handshake timeout".to_string());
        }
        let _ = stream.set_read_timeout(Some(hs_deadline - now));
        let n = stream
            .read(&mut tmp)
            .map_err(|e| format!("ws handshake read: {e}"))?;
        if n == 0 {
            return Err("ws eof during handshake".to_string());
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if raw.len() > 8192 {
            return Err("ws handshake too large".to_string());
        }
    };

    let head = String::from_utf8_lossy(&raw[..hend]);
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or("");
    if !status.contains(" 101 ") {
        return Err(format!("ws unexpected status: {status}"));
    }
    let mut accept_ok = false;
    for ln in lines {
        if let Some((k, v)) = ln.split_once(':') {
            if k.trim().eq_ignore_ascii_case("sec-websocket-accept")
                && v.trim() == expected_accept
            {
                accept_ok = true;
                break;
            }
        }
    }
    if !accept_ok {
        return Err("ws accept mismatch".to_string());
    }

    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut ws = WsConn {
        stream,
        buf: raw[hend..].to_vec(),
    };

    // Wait for OBS v5 Op 0 (Hello)
    let hello_txt = match ws.read_text_frame()? {
        WsRead::Text(t) => t,
        _ => return Err("obs expected hello".to_string()),
    };
    let hello: Value = serde_json::from_str(&hello_txt).map_err(|e| e.to_string())?;
    if hello.get("op").and_then(Value::as_u64) != Some(0) {
        return Err("obs expected op 0 hello".to_string());
    }

    let mut ident_d = json!({
        "rpcVersion": 1,
        "eventSubscriptions": OBS_EVENT_SUBSCRIPTIONS,
    });
    if let Some(auth) = hello.get("d").and_then(|d| d.get("authentication")) {
        if let (Some(challenge), Some(salt)) = (
            auth.get("challenge").and_then(Value::as_str),
            auth.get("salt").and_then(Value::as_str),
        ) {
            let auth_str = obs_v5_auth(&cfg.password, salt, challenge);
            ident_d["authentication"] = Value::String(auth_str);
        }
    }

    let identify = json!({ "op": 1, "d": ident_d });
    ws.send_text(&identify.to_string())?;

    // Wait for OBS v5 Op 2 (Identified)
    let ident_txt = match ws.read_text_frame()? {
        WsRead::Text(t) => t,
        _ => return Err("obs identify failed".to_string()),
    };
    let ident_val: Value = serde_json::from_str(&ident_txt).map_err(|e| e.to_string())?;
    if ident_val.get("op").and_then(Value::as_u64) != Some(2) {
        return Err("obs expected op 2 identified".to_string());
    }

    // Switch to 50ms read timeout for responsive main session loop
    let _ = ws
        .stream
        .set_read_timeout(Some(Duration::from_millis(50)));
    Ok(ws)
}

impl WsConn {
    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let len = payload.len();
        let mut frame = Vec::with_capacity(14 + len);
        frame.push(0x80 | (opcode & 0x0F));
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mut mask = [0u8; 4];
        crate::fill_random_bytes(&mut mask).map_err(|e| format!("ws mask csprng: {e}"))?;
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }
        self.stream
            .write_all(&frame)
            .map_err(|e| format!("ws write: {e}"))
    }

    fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(0x01, text.as_bytes())
    }

    fn send_close(&mut self) -> Result<(), String> {
        self.send_frame(0x08, &[])
    }

    fn fill_at_least(
        &mut self,
        need: usize,
        allow_idle_timeout: bool,
        deadline: Instant,
    ) -> Result<bool, String> {
        let mut tmp = [0u8; 4096];
        while self.buf.len() < need {
            if Instant::now() >= deadline {
                return Err("ws read timeout".to_string());
            }
            match self.stream.read(&mut tmp) {
                Ok(0) => return Err("eof".to_string()),
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
                    if allow_idle_timeout && self.buf.is_empty() {
                        return Ok(false);
                    }
                    if Instant::now() >= deadline {
                        return Err("ws read timeout".to_string());
                    }
                }
                Err(e) => return Err(format!("ws read: {e}")),
            }
        }
        Ok(true)
    }

    fn take_bytes(&mut self, n: usize) -> Vec<u8> {
        self.buf.drain(..n).collect()
    }

    fn read_text_frame(&mut self) -> Result<WsRead, String> {
        let mut assembled = Vec::new();
        let mut in_fragment = false;
        let mut control_frames = 0usize;
        let msg_deadline = Instant::now() + Duration::from_secs(2);

        loop {
            if !self.fill_at_least(2, !in_fragment, msg_deadline)? {
                return Ok(WsRead::Timeout);
            }
            let b0 = self.buf[0];
            let b1 = self.buf[1];
            let fin = (b0 & 0x80) != 0;
            let opcode = b0 & 0x0F;
            let masked = (b1 & 0x80) != 0;
            // RFC 6455 §5.1: server-to-client frames MUST NOT be masked
            if masked {
                return Err("ws server frame masked".to_string());
            }
            let len_code = (b1 & 0x7F) as usize;

            // RFC 6455 §5.5: control frames MUST NOT be fragmented and payload <= 125 bytes
            if opcode >= 0x08 && (!fin || len_code > 125) {
                return Err("ws invalid control frame".to_string());
            }

            let mut header_len = 2usize;
            let payload_len = if len_code < 126 {
                len_code
            } else if len_code == 126 {
                header_len += 2;
                if !self.fill_at_least(header_len, false, msg_deadline)? {
                    return Err("truncated len16".to_string());
                }
                u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize
            } else {
                header_len += 8;
                if !self.fill_at_least(header_len, false, msg_deadline)? {
                    return Err("truncated len64".to_string());
                }
                let raw_len = u64::from_be_bytes([
                    self.buf[2],
                    self.buf[3],
                    self.buf[4],
                    self.buf[5],
                    self.buf[6],
                    self.buf[7],
                    self.buf[8],
                    self.buf[9],
                ]);
                if raw_len > MAX_WS_MESSAGE_BYTES as u64 {
                    return Err("ws frame too large".to_string());
                }
                raw_len as usize
            };

            if payload_len > MAX_WS_MESSAGE_BYTES {
                return Err("ws frame too large".to_string());
            }
            let total = header_len + payload_len;
            if !self.fill_at_least(total, false, msg_deadline)? {
                return Err("truncated payload".to_string());
            }

            let _ = self.take_bytes(header_len);
            let payload = self.take_bytes(payload_len);

            match opcode {
                0x08 => return Ok(WsRead::Closed),
                0x09 => {
                    control_frames += 1;
                    if control_frames > MAX_WS_CONTROL_FRAMES_PER_READ {
                        return Err("ws excessive control frames".to_string());
                    }
                    let _ = self.send_frame(0x0A, &payload);
                }
                0x0A => {
                    control_frames += 1;
                    if control_frames > MAX_WS_CONTROL_FRAMES_PER_READ {
                        return Err("ws excessive control frames".to_string());
                    }
                }
                0x01 | 0x02 => {
                    if in_fragment {
                        return Err("ws interleaved data frame".to_string());
                    }
                    if fin {
                        return Ok(WsRead::Text(String::from_utf8_lossy(&payload).to_string()));
                    }
                    assembled.clear();
                    assembled.extend_from_slice(&payload);
                    in_fragment = true;
                }
                0x00 => {
                    if !in_fragment {
                        return Err("ws unexpected continuation frame".to_string());
                    }
                    if assembled.len().saturating_add(payload.len()) > MAX_WS_MESSAGE_BYTES {
                        return Err("ws assembled message too large".to_string());
                    }
                    assembled.extend_from_slice(&payload);
                    if fin {
                        return Ok(WsRead::Text(String::from_utf8_lossy(&assembled).to_string()));
                    }
                }
                _ => return Err(format!("ws unknown opcode: {opcode}")),
            }
        }
    }
}

// --- Inline Crypto Primitives (Base64, SHA-1, SHA-256) ---

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for block in msg.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, &v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for block in msg.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, &v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn ws_accept_key(client_key: &str) -> String {
    let mut combined = String::with_capacity(client_key.len() + WS_GUID.len());
    combined.push_str(client_key);
    combined.push_str(WS_GUID);
    base64_encode(&sha1(combined.as_bytes()))
}

fn obs_v5_auth(password: &str, salt: &str, challenge: &str) -> String {
    let mut step1 = String::with_capacity(password.len() + salt.len());
    step1.push_str(password);
    step1.push_str(salt);
    let secret = base64_encode(&sha256(step1.as_bytes()));

    let mut step2 = String::with_capacity(secret.len() + challenge.len());
    step2.push_str(&secret);
    step2.push_str(challenge);
    base64_encode(&sha256(step2.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_accept_vector() {
        assert_eq!(
            ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn sha256_abc_vector() {
        let digest = sha256(b"abc");
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn obs_v5_auth_vector() {
        // Official OBS WebSocket v5 protocol.md test vector
        let auth = obs_v5_auth(
            "supersecretpassword",
            "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=",
            "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=",
        );
        assert_eq!(auth, "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }
}
