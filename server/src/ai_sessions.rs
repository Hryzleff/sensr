use crate::platform::ProcEntry;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ACTIVE_FILE_THRESHOLD_SEC: u64 = 90;
const SUBAGENT_WAITING_THRESHOLD_SEC: u64 = 120;
const OPENCODE_STALE_BUSY_CAP_SEC: u64 = 7_200;
const UNREAD_DONE_MAX_AGE_SEC: u64 = 86_400;
const CACHE_TTL_SEC: u64 = 2;
const MAX_SESSIONS: usize = 8;
const MAX_SUBAGENTS: usize = 8;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSubagent {
    pub id: String,
    pub name: String,
    pub status: &'static str, // "running" | "waiting"
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSession {
    pub id: String,
    pub tool: String,
    pub title: String,
    pub project: String,
    pub status: &'static str, // "active" | "background" | "done"
    pub updated_ago_sec: u64,
    pub cpu_pct: Option<f64>,
    pub ram_mb: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<AiSubagent>,
}

pub struct AiSessionScanner {
    last_scan: Option<Instant>,
    cached: Vec<AiSession>,
}

impl AiSessionScanner {
    pub fn new() -> Self {
        Self {
            last_scan: None,
            cached: Vec::new(),
        }
    }

    pub fn get(&mut self, top_processes: &[ProcEntry]) -> Vec<AiSession> {
        let stale = self
            .last_scan
            .map(|t| t.elapsed().as_secs() >= CACHE_TTL_SEC)
            .unwrap_or(true);
        if !stale {
            return self.cached.clone();
        }
        self.last_scan = Some(Instant::now());
        self.cached = scan_all_sessions(top_processes);
        self.cached.clone()
    }
}

fn now_unix_secs(now: SystemTime) -> i64 {
    now.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn mtime_of(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn age_secs(now: SystemTime, t: SystemTime) -> u64 {
    now.duration_since(t).map(|d| d.as_secs()).unwrap_or(0)
}

fn open_sqlite_readonly(path: &Path) -> Option<Connection> {
    if !path.is_file() {
        return None;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(50));
    Some(conn)
}

fn read_prefix(path: &Path, max_bytes: usize) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn last_path_segment(path: &str) -> Option<String> {
    let cleaned = path.trim().trim_end_matches(['\\', '/']);
    let seg = cleaned.rsplit(['\\', '/']).next()?.trim();
    if seg.is_empty() {
        None
    } else {
        Some(seg.to_string())
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    let mut count = 0;
    for ch in collapsed.chars() {
        if count >= max_chars {
            return format!("{}…", out.trim_end());
        }
        out.push(ch);
        count += 1;
    }
    out.trim().to_string()
}

fn clean_subagent_role(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("Swarm Worker (") {
        if let Some(inner) = rest.strip_suffix(')') {
            let clean = inner.trim();
            if !clean.is_empty() {
                return truncate_label(clean, 28);
            }
        }
    }
    truncate_label(trimmed, 28)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_json_str_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = text.find(&needle)?;
    let rest = &text[pos + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    if !after.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = after[1..].chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            return Some(out);
        }
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('/') => out.push('/'),
                Some('n') => out.push(' '),
                Some('r') => {}
                Some('t') => out.push(' '),
                Some(other) => out.push(other),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    None
}

fn is_safe_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Parse an ISO-8601 / RFC 3339 UTC timestamp like `"2026-12-26 23:17:33.9701389+00:00"` into unix seconds.
fn parse_utc_timestamp_secs(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 || !s.is_ascii() {
        return None;
    }
    let b = s.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: i64 = s[5..7].parse().ok()?;
    let day: i64 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let min: i64 = s[14..16].parse().ok()?;
    let sec: i64 = s[17..19].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant civil-from-days inverse (UTC)
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m_adj = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m_adj + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut unix = days * 86_400 + hour * 3_600 + min * 60 + sec;

    // Handle optional timezone offset (+HH:MM / -HH:MM) after fractional seconds
    let tail = &s[19..];
    if let Some(tz_pos) = tail.rfind(['+', '-']) {
        let tz = &tail[tz_pos..];
        if tz.len() >= 6 && tz.as_bytes()[3] == b':' {
            if let (Ok(tzh), Ok(tzm)) = (tz[1..3].parse::<i64>(), tz[4..6].parse::<i64>()) {
                let offset = tzh * 3600 + tzm * 60;
                if tz.starts_with('+') {
                    unix -= offset;
                } else {
                    unix += offset;
                }
            }
        }
    }
    Some(unix)
}

fn find_process_stats(top_processes: &[ProcEntry], exe_names: &[&str]) -> Option<(f64, f64)> {
    let mut cpu = 0.0;
    let mut ram = 0.0;
    let mut found = false;
    for p in top_processes {
        if exe_names.iter().any(|n| p.name.eq_ignore_ascii_case(n)) {
            cpu += p.cpu_pct;
            ram += p.ram_mb;
            found = true;
        }
    }
    if found {
        Some(((cpu * 10.0).round() / 10.0, (ram * 10.0).round() / 10.0))
    } else {
        None
    }
}

fn parse_pbtxt_title(text: &str) -> Option<String> {
    let needle = "title:\"";
    let pos = text.find(needle)?;
    let rest = &text[pos + needle.len()..];
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            let trimmed = out.trim();
            return if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('n') => out.push(' '),
                Some('t') => out.push(' '),
                Some(other) => out.push(other),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    None
}

struct AgAnnotation {
    title: Option<String>,
    last_view_sec: Option<i64>,
    marked_unread: bool,
}

fn parse_pbtxt_annotation(text: &str) -> AgAnnotation {
    let title = parse_pbtxt_title(text);
    let last_view_sec = text.find("last_user_view_time:{").and_then(|pos| {
        let rest = &text[pos..];
        let sec_pos = rest.find("seconds:")?;
        let digits: String = rest[sec_pos + 8..]
            .chars()
            .skip_while(|c| c.is_ascii_whitespace())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse::<i64>().ok()
    });
    let marked_unread = text.contains("marked_as_unread:true");
    AgAnnotation {
        title,
        last_view_sec,
        marked_unread,
    }
}

fn read_antigravity_annotation(ag_dir: &Path, conv_id: &str) -> Option<AgAnnotation> {
    if !is_safe_session_id(conv_id) {
        return None;
    }
    let path = ag_dir.join("annotations").join(format!("{conv_id}.pbtxt"));
    let raw = read_prefix(&path, 1024)?;
    Some(parse_pbtxt_annotation(&raw))
}

fn read_antigravity_subagent_role(ag_dir: &Path, parent_id: &str, child_id: &str) -> Option<String> {
    if !is_safe_session_id(parent_id) || !is_safe_session_id(child_id) {
        return None;
    }
    let path = ag_dir
        .join("brain")
        .join(parent_id)
        .join(".system_generated")
        .join("subagents")
        .join(format!("{child_id}.json"));
    let raw = read_prefix(&path, 1024)?;
    let role = extract_json_str_field(&raw, "role")
        .or_else(|| extract_json_str_field(&raw, "typeName"))?;
    let clean = clean_subagent_role(&role);
    if clean.is_empty() { None } else { Some(clean) }
}

fn read_antigravity_swarm_title(ag_dir: &Path, parent_id: &str) -> Option<String> {
    if !is_safe_session_id(parent_id) {
        return None;
    }
    let path = ag_dir
        .join("brain")
        .join(parent_id)
        .join(".system_generated")
        .join("swarm")
        .join("members.json");
    let raw = read_prefix(&path, 512)?;
    let title = extract_json_str_field(&raw, "title")?;
    let trimmed = title.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn read_antigravity_transcript_mtime(ag_dir: &Path, conv_id: &str) -> Option<i64> {
    if !is_safe_session_id(conv_id) {
        return None;
    }
    let path = ag_dir
        .join("brain")
        .join(conv_id)
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    let mt = mtime_of(&path)?;
    Some(now_unix_secs(mt))
}

struct AgRow {
    id: String,
    title: String,
    status: String,
    agent_name: String,
    not_fully_idle: bool,
    modified_sec: Option<i64>,
    age_sec: u64,
}

fn scan_antigravity(home: &Path, now: SystemTime, out: &mut Vec<AiSession>) {
    let ag_dir = home.join(".gemini").join("antigravity");
    let db_path = ag_dir.join("conversation_summaries.db");
    let Some(conn) = open_sqlite_readonly(&db_path) else {
        return;
    };

    let now_s = now_unix_secs(now);
    // Prioritize actively running / non-idle rows FIRST because Antigravity leaves
    // last_modified_time = '0001-01-01 00:00:00+00:00' on freshly spawned invoke_subagent rows.
    let mut stmt = match conn.prepare(
        "SELECT conversation_id, COALESCE(title, ''), COALESCE(status, ''), \
         COALESCE(agent_name, ''), COALESCE(parent_conversation_id, ''), \
         COALESCE(not_fully_idle, 0), COALESCE(last_modified_time, '') \
         FROM conversation_summaries \
         WHERE COALESCE(killed, 0) = 0 \
         ORDER BY (CASE WHEN status = 'CASCADE_RUN_STATUS_RUNNING' OR COALESCE(not_fully_idle, 0) != 0 THEN 1 ELSE 0 END) DESC, \
                  last_modified_time DESC \
         LIMIT 128",
    ) {
        Ok(s) => s,
        Err(_) => return,
    };

    let rows_iter = match stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        let title: String = row.get(1)?;
        let status: String = row.get(2)?;
        let agent_name: String = row.get(3)?;
        let parent_id: String = row.get(4)?;
        let not_fully_idle: i64 = row.get(5)?;
        let modified: String = row.get(6)?;
        Ok((id, title, status, agent_name, parent_id, not_fully_idle, modified))
    }) {
        Ok(it) => it,
        Err(_) => return,
    };

    let mut parents: HashMap<String, AgRow> = HashMap::new();
    let mut children_by_parent: HashMap<String, Vec<AgRow>> = HashMap::new();
    let mut child_ids: HashSet<String> = HashSet::new();

    for item in rows_iter.flatten() {
        let (id, title, status, agent_name, parent_id, not_fully_idle, modified) = item;
        if id.trim().is_empty() {
            continue;
        }
        let parsed_sec = parse_utc_timestamp_secs(&modified).filter(|&ts| ts > 0);
        let is_live = status == "CASCADE_RUN_STATUS_RUNNING" || not_fully_idle != 0;
        let modified_sec = parsed_sec
            .or_else(|| read_antigravity_transcript_mtime(&ag_dir, &id))
            .or_else(|| is_live.then_some(now_s));
        let age_sec = modified_sec
            .map(|ts| now_s.saturating_sub(ts).max(0) as u64)
            .unwrap_or(999_999);
        let entry = AgRow {
            id: id.clone(),
            title,
            status,
            agent_name,
            not_fully_idle: not_fully_idle != 0,
            modified_sec,
            age_sec,
        };
        if !parent_id.is_empty() {
            child_ids.insert(id);
            children_by_parent.entry(parent_id).or_default().push(entry);
        } else {
            parents.insert(id, entry);
        }
    }

    // Build top-level sessions with 3 clear states: active | background | done (unread)
    for (parent_id, p) in &parents {
        if child_ids.contains(parent_id) {
            continue;
        }
        let agent_running = p.status == "CASCADE_RUN_STATUS_RUNNING";
        let bg_waiting = !agent_running && p.not_fully_idle;

        let mut nested: Vec<AiSubagent> = Vec::new();
        let mut has_running_child = false;
        let mut best_age = p.age_sec;

        if let Some(kids) = children_by_parent.get(parent_id) {
            for kid in kids {
                let kid_running = kid.status == "CASCADE_RUN_STATUS_RUNNING" || kid.not_fully_idle;
                let kid_recent_waiting = kid.age_sec < SUBAGENT_WAITING_THRESHOLD_SEC;
                if !kid_running && !((agent_running || bg_waiting) && kid_recent_waiting) {
                    continue;
                }
                if kid_running {
                    has_running_child = true;
                }
                if kid.age_sec < best_age {
                    best_age = kid.age_sec;
                }
                // Prefer rich role from subagents/<id>.json (e.g. "HTTP Security Red-Teamer") over generic "research"
                let role_name = if let Some(r) =
                    read_antigravity_subagent_role(&ag_dir, parent_id, &kid.id)
                {
                    r
                } else if !kid.agent_name.trim().is_empty() {
                    clean_subagent_role(&kid.agent_name)
                } else if !kid.title.trim().is_empty() {
                    truncate_label(&kid.title, 28)
                } else {
                    "Subagent".to_string()
                };
                nested.push(AiSubagent {
                    id: kid.id.clone(),
                    name: role_name,
                    status: if kid_running { "running" } else { "waiting" },
                });
            }
        }

        let ann = read_antigravity_annotation(&ag_dir, parent_id);

        let session_status: &'static str = if agent_running || has_running_child {
            "active"
        } else if bg_waiting {
            "background"
        } else {
            // Finished & idle: show as "done" ONLY while unread (finished after user last viewed chat)
            let is_unread_done = p.age_sec < UNREAD_DONE_MAX_AGE_SEC
                && ann.as_ref().map(|a| {
                    a.marked_unread
                        || match (p.modified_sec, a.last_view_sec) {
                            (Some(lmt), Some(view)) => lmt > view.saturating_add(2),
                            _ => false,
                        }
                })
                .unwrap_or(false);
            if !is_unread_done {
                continue;
            }
            "done"
        };

        // Sort running subagents first, then name
        nested.sort_by(|a, b| {
            let a_run = a.status == "running";
            let b_run = b.status == "running";
            b_run.cmp(&a_run).then_with(|| a.name.cmp(&b.name))
        });
        nested.truncate(MAX_SUBAGENTS);

        let raw_title = if !p.title.trim().is_empty() {
            p.title.trim().to_string()
        } else if let Some(ann_title) = ann.and_then(|a| a.title) {
            ann_title
        } else if let Some(swarm_title) = read_antigravity_swarm_title(&ag_dir, parent_id) {
            swarm_title
        } else {
            "Active Chat".to_string()
        };
        let clean_title = truncate_label(&raw_title, 48);

        out.push(AiSession {
            id: format!("antigravity:{parent_id}"),
            tool: "Antigravity".to_string(),
            title: clean_title.clone(),
            project: clean_title,
            status: session_status,
            updated_ago_sec: best_age,
            cpu_pct: None,
            ram_mb: None,
            subagents: nested,
        });
    }
}

fn unix_ms_or_sec_to_secs(ts: i64) -> i64 {
    if ts > 1_000_000_000_000 {
        ts / 1000
    } else {
        ts
    }
}

struct OpenCodeRow {
    id: String,
    title: String,
    directory: String,
    agent: String,
    busy_active: bool,
    unread_done: bool,
    time_busy_ms: i64,
    age_sec: u64,
}

fn scan_opencode(home: &Path, appdata: Option<&Path>, now: SystemTime, out: &mut Vec<AiSession>) {
    let mut db_candidates = Vec::new();
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            db_candidates.push(PathBuf::from(trimmed).join("opencode").join("opencode.db"));
        }
    }
    db_candidates.push(home.join(".local").join("share").join("opencode").join("opencode.db"));
    if let Some(ap) = appdata {
        db_candidates.push(ap.join("opencode").join("opencode.db"));
    }

    let Some(db_path) = db_candidates.into_iter().find(|p| p.is_file()) else {
        return;
    };
    let Some(conn) = open_sqlite_readonly(&db_path) else {
        return;
    };

    let has_v2: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='session_v2')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false);
    if !has_v2 {
        return;
    }

    let now_s = now_unix_secs(now);
    // Note: OpenCode sets `time_suspended` while a busy turn awaits async LLM/tool/subagent completion,
    // so we MUST NOT filter out `time_suspended IS NOT NULL`!
    let mut stmt = match conn.prepare(
        "SELECT id, COALESCE(parent_id, ''), COALESCE(title, ''), COALESCE(directory, ''), \
         COALESCE(agent, ''), time_busy, time_idle, COALESCE(time_updated, 0), \
         time_viewed, COALESCE(doorbell, 0) \
         FROM session_v2 \
         WHERE time_archived IS NULL \
         ORDER BY time_updated DESC \
         LIMIT 64",
    ) {
        Ok(s) => s,
        Err(_) => return,
    };

    let rows_iter = match stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        let parent_id: String = row.get(1)?;
        let title: String = row.get(2)?;
        let directory: String = row.get(3)?;
        let agent: String = row.get(4)?;
        let time_busy: Option<i64> = row.get(5)?;
        let time_idle: Option<i64> = row.get(6)?;
        let time_updated: i64 = row.get(7)?;
        let time_viewed: Option<i64> = row.get(8)?;
        let doorbell: i64 = row.get(9)?;
        Ok((
            id,
            parent_id,
            title,
            directory,
            agent,
            time_busy,
            time_idle,
            time_updated,
            time_viewed,
            doorbell,
        ))
    }) {
        Ok(it) => it,
        Err(_) => return,
    };

    let mut parents: HashMap<String, OpenCodeRow> = HashMap::new();
    let mut children_by_parent: HashMap<String, Vec<OpenCodeRow>> = HashMap::new();

    for item in rows_iter.flatten() {
        let (
            id,
            parent_id,
            title,
            directory,
            agent,
            time_busy,
            time_idle,
            time_updated,
            time_viewed,
            doorbell,
        ) = item;
        if id.trim().is_empty() {
            continue;
        }
        let busy_active = match (time_busy, time_idle) {
            (Some(b), Some(idle)) => {
                b > idle
                    && now_s.saturating_sub(unix_ms_or_sec_to_secs(b)).max(0) as u64
                        <= OPENCODE_STALE_BUSY_CAP_SEC
            }
            (Some(b), None) => {
                now_s.saturating_sub(unix_ms_or_sec_to_secs(b)).max(0) as u64
                    <= OPENCODE_STALE_BUSY_CAP_SEC
            }
            _ => false,
        };
        let ref_ts = if time_updated > 0 {
            time_updated
        } else {
            time_busy.unwrap_or(0)
        };
        let age_sec = now_s.saturating_sub(unix_ms_or_sec_to_secs(ref_ts)).max(0) as u64;

        // Unread completion: finished (time_idle set) within 24h and user hasn't viewed it yet
        let unread_done = !busy_active
            && age_sec < UNREAD_DONE_MAX_AGE_SEC
            && match time_idle {
                Some(idle) if idle > 0 => {
                    doorbell != 0
                        || match time_viewed {
                            Some(v) => idle > v.saturating_add(1_000),
                            None => true,
                        }
                }
                _ => false,
            };

        let row = OpenCodeRow {
            id: id.clone(),
            title,
            directory,
            agent,
            busy_active,
            unread_done,
            time_busy_ms: time_busy.unwrap_or(0),
            age_sec,
        };
        if !parent_id.is_empty() {
            children_by_parent.entry(parent_id).or_default().push(row);
        } else {
            parents.insert(id, row);
        }
    }

    for (parent_id, p) in &parents {
        let mut nested: Vec<AiSubagent> = Vec::new();
        let mut has_busy_child = false;
        let mut best_age = p.age_sec;

        if let Some(kids) = children_by_parent.get(parent_id) {
            for kid in kids {
                let same_turn_child =
                    p.busy_active && p.time_busy_ms > 0 && kid.time_busy_ms >= p.time_busy_ms;
                if !kid.busy_active && !same_turn_child {
                    continue;
                }
                if kid.busy_active {
                    has_busy_child = true;
                }
                if kid.age_sec < best_age {
                    best_age = kid.age_sec;
                }
                let t = kid.title.trim();
                let a = kid.agent.trim();
                let name = if !t.is_empty() && !a.is_empty() && !t.eq_ignore_ascii_case(a) {
                    truncate_label(&format!("{a}: {t}"), 30)
                } else if !t.is_empty() {
                    truncate_label(t, 30)
                } else if !a.is_empty() {
                    truncate_label(a, 30)
                } else {
                    "Subagent".to_string()
                };
                nested.push(AiSubagent {
                    id: kid.id.clone(),
                    name,
                    status: if kid.busy_active { "running" } else { "waiting" },
                });
            }
        }

        let session_status: &'static str = if p.busy_active || has_busy_child {
            "active"
        } else if p.unread_done {
            "done"
        } else {
            continue;
        };
        nested.sort_by(|a, b| {
            let a_run = a.status == "running";
            let b_run = b.status == "running";
            b_run.cmp(&a_run).then_with(|| a.name.cmp(&b.name))
        });
        nested.truncate(MAX_SUBAGENTS);

        let raw_title = if !p.title.trim().is_empty() {
            p.title.trim().to_string()
        } else if let Some(dir) = last_path_segment(&p.directory) {
            dir
        } else {
            "Active Session".to_string()
        };
        let clean_title = truncate_label(&raw_title, 48);

        out.push(AiSession {
            id: format!("opencode:{parent_id}"),
            tool: "OpenCode".to_string(),
            title: clean_title.clone(),
            project: clean_title,
            status: session_status,
            updated_ago_sec: best_age,
            cpu_pct: None,
            ram_mb: None,
            subagents: nested,
        });
    }
}

fn decode_claude_project_dir(encoded: &str) -> String {
    let stripped = encoded
        .split_once("--")
        .map(|(_, rest)| rest)
        .unwrap_or(encoded);
    stripped
        .rsplit('-')
        .find(|seg| !seg.is_empty())
        .unwrap_or(encoded)
        .to_string()
}

fn extract_claude_session_title(path: &Path) -> Option<String> {
    let head = read_prefix(path, 16_384)?;
    for key in ["customTitle", "summary", "title"] {
        if let Some(val) = extract_json_str_field(&head, key) {
            let clean = truncate_label(&val, 48);
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    // Fall back to first user message content line if plain string
    for line in head.lines().take(24) {
        if line.contains("\"type\":\"user\"") || line.contains("\"type\": \"user\"") {
            if let Some(content) = extract_json_str_field(line, "content") {
                let clean = truncate_label(&content, 48);
                if !clean.is_empty() && !clean.starts_with('<') {
                    return Some(clean);
                }
            }
        }
    }
    None
}

fn scan_claude(user_profile: &Path, now: SystemTime, out: &mut Vec<AiSession>) {
    let projects_dir = user_profile.join(".claude").join("projects");
    let Ok(entries) = fs::read_dir(&projects_dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().to_string();
        if dir_name.is_empty() {
            continue;
        }

        let mut active_parents: Vec<(PathBuf, u64, String)> = Vec::new();
        let mut active_subagents: HashMap<String, Vec<AiSubagent>> = HashMap::new();

        if let Ok(files) = fs::read_dir(&path) {
            for f in files.flatten() {
                let fp = f.path();
                if fp
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| !e.eq_ignore_ascii_case("jsonl"))
                    .unwrap_or(true)
                {
                    continue;
                }
                let Some(mt) = f.metadata().ok().and_then(|m| m.modified().ok()) else {
                    continue;
                };
                let age = age_secs(now, mt);
                if age >= ACTIVE_FILE_THRESHOLD_SEC {
                    continue;
                }
                let stem = fp
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let prefix = read_prefix(&fp, 2048).unwrap_or_default();
                let is_sidechain = stem.starts_with("agent-")
                    || prefix.contains("\"isSidechain\":true")
                    || prefix.contains("\"isSidechain\": true");
                if is_sidechain {
                    let parent_sid = extract_json_str_field(&prefix, "sessionId")
                        .unwrap_or_else(|| dir_name.clone());
                    let label = stem
                        .strip_prefix("agent-")
                        .map(|s| format!("agent-{}", s.chars().take(6).collect::<String>()))
                        .unwrap_or_else(|| "Subagent".to_string());
                    active_subagents
                        .entry(parent_sid)
                        .or_default()
                        .push(AiSubagent {
                            id: stem,
                            name: label,
                            status: "running",
                        });
                } else {
                    active_parents.push((fp, age, stem));
                }
            }
        }

        for (fp, age, stem) in active_parents {
            let title = extract_claude_session_title(&fp)
                .or_else(|| {
                    read_prefix(&fp, 4096)
                        .and_then(|txt| extract_json_str_field(&txt, "cwd"))
                        .and_then(|cwd| last_path_segment(&cwd))
                })
                .unwrap_or_else(|| decode_claude_project_dir(&dir_name));
            let clean_title = truncate_label(&title, 48);
            let mut subs = active_subagents.remove(&stem).unwrap_or_default();
            subs.truncate(MAX_SUBAGENTS);

            out.push(AiSession {
                id: format!("claude:{stem}"),
                tool: "Claude Code".to_string(),
                title: clean_title.clone(),
                project: clean_title,
                status: "active",
                updated_ago_sec: age,
                cpu_pct: None,
                ram_mb: None,
                subagents: subs,
            });
        }
    }
}

fn collect_active_jsonl(dir: &Path, depth: u8, now: SystemTime, found: &mut Vec<(PathBuf, u64)>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            collect_active_jsonl(&p, depth - 1, now, found);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("jsonl"))
            .unwrap_or(false)
        {
            if let Ok(mt) = meta.modified() {
                let age = age_secs(now, mt);
                if age < ACTIVE_FILE_THRESHOLD_SEC {
                    found.push((p, age));
                }
            }
        }
    }
}

fn scan_codex(user_profile: &Path, now: SystemTime, out: &mut Vec<AiSession>) {
    let sessions_dir = user_profile.join(".codex").join("sessions");
    if !sessions_dir.is_dir() {
        return;
    }
    let mut files = Vec::new();
    collect_active_jsonl(&sessions_dir, 4, now, &mut files);
    files.sort_by_key(|(_, age)| *age);

    for (path, age) in files {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .to_string();
        let prefix = read_prefix(&path, 8192).unwrap_or_default();
        let title = extract_json_str_field(&prefix, "title")
            .or_else(|| extract_json_str_field(&prefix, "summary"))
            .or_else(|| {
                extract_json_str_field(&prefix, "cwd").and_then(|cwd| last_path_segment(&cwd))
            })
            .unwrap_or_else(|| "Active Session".to_string());
        let clean_title = truncate_label(&title, 48);

        out.push(AiSession {
            id: format!("codex:{stem}"),
            tool: "Codex".to_string(),
            title: clean_title.clone(),
            project: clean_title,
            status: "active",
            updated_ago_sec: age,
            cpu_pct: None,
            ram_mb: None,
            subagents: Vec::new(),
        });
    }
}

fn parse_cursor_workspace_project(ws_dir: &Path) -> Option<String> {
    let raw = read_prefix(&ws_dir.join("workspace.json"), 2048)?;
    let uri = extract_json_str_field(&raw, "folder")
        .or_else(|| extract_json_str_field(&raw, "workspace"))?;
    let decoded = percent_decode(&uri);
    if decoded.starts_with("vscode-remote://background-composer") {
        return Some("Background Agent".to_string());
    }
    let clean = decoded
        .strip_prefix("file:///")
        .or_else(|| decoded.strip_prefix("file://"))
        .unwrap_or(&decoded);
    let seg = last_path_segment(clean)?;
    let stem = seg.strip_suffix(".code-workspace").unwrap_or(&seg).trim();
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

fn cursor_storage_dirs(home: Option<&Path>, appdata: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push_unique = |p: PathBuf| {
        let key = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if seen.insert(key) {
            dirs.push(p);
        }
    };
    if let Some(ap) = appdata {
        push_unique(ap.join("Cursor").join("User").join("workspaceStorage"));
    }
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            push_unique(
                PathBuf::from(trimmed)
                    .join("Cursor")
                    .join("User")
                    .join("workspaceStorage"),
            );
        }
    }
    if let Some(h) = home {
        push_unique(h.join(".config").join("Cursor").join("User").join("workspaceStorage"));
        push_unique(
            h.join("Library")
                .join("Application Support")
                .join("Cursor")
                .join("User")
                .join("workspaceStorage"),
        );
    }
    dirs
}

fn scan_cursor(
    home: Option<&Path>,
    appdata: Option<&Path>,
    top_processes: &[ProcEntry],
    now: SystemTime,
    out: &mut Vec<AiSession>,
) {
    // Only report Cursor when Cursor is actually running
    if find_process_stats(top_processes, &["Cursor.exe", "cursor", "Cursor"]).is_none() {
        return;
    }

    for storage in cursor_storage_dirs(home, appdata) {
        if let Ok(entries) = fs::read_dir(&storage) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let dir_name = entry.file_name().to_string_lossy().to_string();
                if dir_name.is_empty() || dir_name == "empty-window" {
                    continue;
                }
                let mut newest = None;
                for f in ["state.vscdb-wal", "state.vscdb"] {
                    if let Some(mt) = mtime_of(&path.join(f)) {
                        if newest.map(|n| mt > n).unwrap_or(true) {
                            newest = Some(mt);
                        }
                    }
                }
                let Some(latest) = newest else { continue };
                let age = age_secs(now, latest);
                if age >= ACTIVE_FILE_THRESHOLD_SEC {
                    continue;
                }
                let Some(project) = parse_cursor_workspace_project(&path) else {
                    continue;
                };
                let clean = truncate_label(&project, 48);
                out.push(AiSession {
                    id: format!("cursor:{dir_name}"),
                    tool: "Cursor".to_string(),
                    title: clean.clone(),
                    project: clean,
                    status: "active",
                    updated_ago_sec: age,
                    cpu_pct: None,
                    ram_mb: None,
                    subagents: Vec::new(),
                });
            }
        }
    }
}

fn scan_all_sessions(top_processes: &[ProcEntry]) -> Vec<AiSession> {
    let now = SystemTime::now();
    let home = env::var("USERPROFILE")
        .or_else(|_| env::var("HOME"))
        .ok()
        .map(PathBuf::from);
    let appdata = env::var("APPDATA").ok().map(PathBuf::from);

    let mut sessions = Vec::new();
    if let Some(ref h) = home {
        scan_antigravity(h, now, &mut sessions);
        scan_opencode(h, appdata.as_deref(), now, &mut sessions);
        scan_claude(h, now, &mut sessions);
        scan_codex(h, now, &mut sessions);
    }
    scan_cursor(home.as_deref(), appdata.as_deref(), top_processes, now, &mut sessions);

    // Sort: active -> background -> done, then newest activity first, then deterministic id
    let rank = |s: &str| match s {
        "active" => 0u8,
        "background" => 1u8,
        "done" => 2u8,
        _ => 3u8,
    };
    sessions.sort_by(|a, b| {
        rank(a.status)
            .cmp(&rank(b.status))
            .then_with(|| a.updated_ago_sec.cmp(&b.updated_ago_sec))
            .then_with(|| a.id.cmp(&b.id))
    });

    // Attach live process CPU/RAM to the primary active session of each running tool
    let tool_procs: [(&str, &[&str]); 5] = [
        ("Antigravity", &["Antigravity.exe", "antigravity", "Antigravity"]),
        ("Claude Code", &["claude.exe", "claude"]),
        ("Codex", &["codex.exe", "codex"]),
        ("OpenCode", &["opencode-cli.exe", "opencode.exe", "opencode"]),
        ("Cursor", &["Cursor.exe", "cursor", "Cursor"]),
    ];
    for (tool_name, exes) in tool_procs {
        if let Some((cpu, ram)) = find_process_stats(top_processes, exes) {
            if let Some(s) = sessions
                .iter_mut()
                .find(|s| s.tool == tool_name && s.status != "done")
            {
                s.cpu_pct = Some(cpu);
                s.ram_mb = Some(ram);
            }
        }
    }

    sessions.truncate(MAX_SESSIONS);
    sessions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pbtxt_and_subagent_roles() {
        let pb = r#"title:"CPU Temperature And History Check"  last_user_view_time:{seconds:1798326948}"#;
        assert_eq!(
            parse_pbtxt_title(pb).as_deref(),
            Some("CPU Temperature And History Check")
        );
        assert_eq!(clean_subagent_role("Swarm Worker (backend-v12)"), "backend-v12");
        assert_eq!(clean_subagent_role("Codebase Researcher"), "Codebase Researcher");
    }

    #[test]
    fn parses_rfc3339_utc_timestamp() {
        let ts = parse_utc_timestamp_secs("2026-12-26 23:17:33.9701389+00:00").unwrap();
        assert!(ts > 1_790_000_000);
        let ts_off = parse_utc_timestamp_secs("2026-12-27 02:17:33+03:00").unwrap();
        assert_eq!(ts, ts_off);
    }

    #[test]
    fn opencode_detects_busy_with_time_suspended_and_nested_subagents() {
        let tmp = env::temp_dir().join(format!(
            "sensr_oc_unit_{}",
            now_unix_secs(SystemTime::now())
        ));
        let oc_dir = tmp.join(".local").join("share").join("opencode");
        fs::create_dir_all(&oc_dir).unwrap();
        let db_path = oc_dir.join("opencode.db");
        let conn = Connection::open(&db_path).unwrap();
        let now_ms = now_unix_secs(SystemTime::now()) * 1000;
        conn.execute_batch(
            "CREATE TABLE session_v2 (
                id TEXT PRIMARY KEY, parent_id TEXT, title TEXT, directory TEXT, agent TEXT,
                time_busy INTEGER, time_idle INTEGER, time_updated INTEGER,
                time_viewed INTEGER, doorbell INTEGER,
                time_archived INTEGER, time_suspended INTEGER
            );",
        )
        .unwrap();
        // Active session with time_suspended set
        conn.execute(
            "INSERT INTO session_v2 VALUES (?1, NULL, ?2, ?3, 'build', ?4, NULL, ?5, NULL, 0, NULL, ?6)",
            rusqlite::params![
                "ses_active",
                "Как ИИ стать лучше",
                "C:/Users/mgnrk",
                now_ms - 15_000,
                now_ms - 2_000,
                now_ms - 14_999
            ],
        )
        .unwrap();
        // Same-turn child subagent
        conn.execute(
            "INSERT INTO session_v2 VALUES (?1, 'ses_active', ?2, ?3, 'general', ?4, ?5, ?5, ?5, 0, NULL, NULL)",
            rusqlite::params![
                "ses_child_done",
                "Загадать число 1-100",
                "C:/Users/mgnrk",
                now_ms - 12_000,
                now_ms - 10_000
            ],
        )
        .unwrap();
        // Finished & unread (time_idle > time_viewed) -> should appear as "done"
        conn.execute(
            "INSERT INTO session_v2 VALUES (?1, NULL, 'Unread Finished', ?2, 'build', ?3, ?4, ?4, ?5, 0, NULL, NULL)",
            rusqlite::params![
                "ses_unread_done",
                "C:/Users/mgnrk",
                now_ms - 40_000,
                now_ms - 10_000,
                now_ms - 35_000
            ],
        )
        .unwrap();
        // Finished & already viewed (time_viewed == time_idle, doorbell == 0) -> should NOT appear
        conn.execute(
            "INSERT INTO session_v2 VALUES (?1, NULL, 'Old Viewed', ?2, 'build', ?3, ?4, ?4, ?4, 0, NULL, NULL)",
            rusqlite::params![
                "ses_old",
                "C:/Users/mgnrk",
                now_ms - 90_000,
                now_ms - 60_000
            ],
        )
        .unwrap();
        drop(conn);

        let mut out = Vec::new();
        scan_opencode(&tmp, None, SystemTime::now(), &mut out);
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(out.len(), 2);
        let active = out.iter().find(|s| s.id == "opencode:ses_active").unwrap();
        assert_eq!(active.status, "active");
        assert_eq!(active.title, "Как ИИ стать лучше");
        assert_eq!(active.subagents.len(), 1);
        assert_eq!(active.subagents[0].name, "general: Загадать число 1-100");
        assert_eq!(active.subagents[0].status, "waiting");

        let done = out.iter().find(|s| s.id == "opencode:ses_unread_done").unwrap();
        assert_eq!(done.status, "done");
        assert_eq!(done.title, "Unread Finished");
    }

    #[test]
    fn parses_antigravity_pbtxt_view_time_and_unread() {
        let pb = r#"title:"CPU Temp"  last_user_view_time:{seconds:1798326948  nanos:994000000}  marked_as_unread:true"#;
        let ann = parse_pbtxt_annotation(pb);
        assert_eq!(ann.title.as_deref(), Some("CPU Temp"));
        assert_eq!(ann.last_view_sec, Some(1_798_326_948));
        assert!(ann.marked_unread);
    }
}
