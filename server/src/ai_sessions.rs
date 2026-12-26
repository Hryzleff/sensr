use crate::platform::ProcEntry;
use serde::Serialize;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

const ACTIVE_THRESHOLD_SEC: u64 = 120;
const RECENT_THRESHOLD_SEC: u64 = 86_400;
const CACHE_TTL_SEC: u64 = 3;
const MAX_SESSIONS: usize = 8;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSession {
    pub id: String,
    pub tool: String,
    pub project: String,
    pub status: &'static str,
    pub updated_ago_sec: u64,
    pub cpu_pct: Option<f64>,
    pub ram_mb: Option<f64>,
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

fn mtime_of(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn age_secs(now: SystemTime, t: SystemTime) -> u64 {
    now.duration_since(t).map(|d| d.as_secs()).unwrap_or(0)
}

fn status_for_age(age_sec: u64) -> Option<&'static str> {
    if age_sec < ACTIVE_THRESHOLD_SEC {
        Some("active")
    } else if age_sec < RECENT_THRESHOLD_SEC {
        Some("recent")
    } else {
        None
    }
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

/// Extract a JSON string value for a given key (e.g. `"cwd"`) from a short prefix without full JSON parsing.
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
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    None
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

fn scan_antigravity(user_profile: &Path, now: SystemTime, out: &mut Vec<AiSession>) {
    let brain_dir = user_profile
        .join(".gemini")
        .join("antigravity")
        .join("brain");
    let Ok(entries) = fs::read_dir(&brain_dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().to_string();
        if dir_name.is_empty() || dir_name.starts_with('.') {
            continue;
        }

        let mut newest = mtime_of(&path);
        let transcript_path = path
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        for candidate in [
            transcript_path,
            path.join("task.md"),
            path.join("implementation_plan.md"),
            path.join("walkthrough.md"),
        ] {
            if let Some(mt) = mtime_of(&candidate) {
                if newest.map(|n| mt > n).unwrap_or(true) {
                    newest = Some(mt);
                }
            }
        }
        if let Ok(children) = fs::read_dir(&path) {
            for child in children.flatten().take(16) {
                if let Some(mt) = child.metadata().ok().and_then(|m| m.modified().ok()) {
                    if newest.map(|n| mt > n).unwrap_or(true) {
                        newest = Some(mt);
                    }
                }
            }
        }

        let Some(latest) = newest else { continue };
        let age = age_secs(now, latest);
        let Some(status) = status_for_age(age) else {
            continue;
        };

        let project = extract_antigravity_project(&path, &dir_name);
        out.push(AiSession {
            id: format!("antigravity:{dir_name}"),
            tool: "Antigravity".to_string(),
            project,
            status,
            updated_ago_sec: age,
            cpu_pct: None,
            ram_mb: None,
        });
    }
}

fn extract_antigravity_project(dir: &Path, dir_name: &str) -> String {
    if let Some(head) = read_prefix(&dir.join("task.md"), 512) {
        for line in head.lines() {
            let trimmed = line.trim();
            if let Some(title) = trimmed.strip_prefix("# ") {
                let clean = title.trim();
                if !clean.is_empty() {
                    return truncate_label(clean, 28);
                }
            }
        }
    }
    let transcript_path = dir
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    if let Some(prefix) = read_prefix(&transcript_path, 4096) {
        if let Some(pos) = prefix.find("Repo: ") {
            let tail = &prefix[pos + 6..];
            let end = tail
                .find(|c: char| {
                    c == '"' || c == '\'' || c == '\n' || c == '\r' || c == ' ' || c == ')'
                })
                .unwrap_or(tail.len());
            let raw = tail[..end].replace("\\\\", "\\");
            if let Some(seg) = last_path_segment(&raw) {
                if !seg.is_empty() {
                    return truncate_label(&seg, 28);
                }
            }
        }
        for marker in ["antigravity\\\\scratch\\\\", "antigravity\\scratch\\"] {
            if let Some(pos) = prefix.find(marker) {
                let tail = &prefix[pos + marker.len()..];
                let end = tail
                    .find(|c: char| {
                        c == '\\'
                            || c == '/'
                            || c == '"'
                            || c == '\''
                            || c == '\n'
                            || c == '\r'
                            || c == ' '
                            || c == ')'
                    })
                    .unwrap_or(tail.len());
                let seg = tail[..end].trim();
                if !seg.is_empty() {
                    return truncate_label(seg, 28);
                }
            }
        }
    }
    let short: String = dir_name.chars().take(8).collect();
    format!("Session {short}")
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            break;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

fn decode_claude_project_dir(encoded: &str) -> String {
    // e.g. "C--Users-mgnrk-Desktop-Antigravity-Fantasy" -> "Fantasy"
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

        let mut newest = mtime_of(&path);
        let mut newest_jsonl: Option<PathBuf> = None;
        let mut newest_jsonl_mt: Option<SystemTime> = None;

        if let Ok(files) = fs::read_dir(&path) {
            for f in files.flatten() {
                let fp = f.path();
                let Some(mt) = f.metadata().ok().and_then(|m| m.modified().ok()) else {
                    continue;
                };
                if newest.map(|n| mt > n).unwrap_or(true) {
                    newest = Some(mt);
                }
                if fp
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("jsonl"))
                    .unwrap_or(false)
                    && newest_jsonl_mt.map(|n| mt > n).unwrap_or(true)
                {
                    newest_jsonl_mt = Some(mt);
                    newest_jsonl = Some(fp);
                }
            }
        }

        let Some(latest) = newest else { continue };
        let age = age_secs(now, latest);
        let Some(status) = status_for_age(age) else {
            continue;
        };

        let project = newest_jsonl
            .as_deref()
            .and_then(|p| read_prefix(p, 4096))
            .and_then(|txt| extract_json_str_field(&txt, "cwd"))
            .and_then(|cwd| last_path_segment(&cwd))
            .unwrap_or_else(|| decode_claude_project_dir(&dir_name));

        out.push(AiSession {
            id: format!("claude:{dir_name}"),
            tool: "Claude Code".to_string(),
            project: truncate_label(&project, 28),
            status,
            updated_ago_sec: age,
            cpu_pct: None,
            ram_mb: None,
        });
    }
}

fn collect_recent_jsonl(dir: &Path, depth: u8, now: SystemTime, found: &mut Vec<(PathBuf, u64)>) {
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
            collect_recent_jsonl(&p, depth - 1, now, found);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("jsonl"))
            .unwrap_or(false)
        {
            if let Ok(mt) = meta.modified() {
                let age = age_secs(now, mt);
                if age < RECENT_THRESHOLD_SEC {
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
    collect_recent_jsonl(&sessions_dir, 4, now, &mut files);
    files.sort_by_key(|(_, age)| *age);

    let mut seen_projects: HashMap<String, ()> = HashMap::new();
    for (path, age) in files {
        let Some(status) = status_for_age(age) else {
            continue;
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .to_string();
        let project = read_prefix(&path, 4096)
            .and_then(|txt| extract_json_str_field(&txt, "cwd"))
            .and_then(|cwd| last_path_segment(&cwd))
            .unwrap_or_else(|| truncate_label(&stem, 20));
        let key = project.to_ascii_lowercase();
        if seen_projects.contains_key(&key) {
            continue;
        }
        seen_projects.insert(key, ());

        out.push(AiSession {
            id: format!("codex:{stem}"),
            tool: "Codex".to_string(),
            project: truncate_label(&project, 28),
            status,
            updated_ago_sec: age,
            cpu_pct: None,
            ram_mb: None,
        });
    }
}

fn scan_opencode(
    home: &Path,
    appdata: Option<&Path>,
    now: SystemTime,
    out: &mut Vec<AiSession>,
) {
    let mut dirs = Vec::new();
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join("opencode"));
        }
    }
    dirs.push(home.join(".local").join("share").join("opencode"));
    if let Some(ap) = appdata {
        dirs.push(ap.join("opencode"));
    }

    let mut newest: Option<SystemTime> = None;
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for file in ["opencode.db-wal", "opencode.db"] {
            if let Some(mt) = mtime_of(&dir.join(file)) {
                if newest.map(|n| mt > n).unwrap_or(true) {
                    newest = Some(mt);
                }
            }
        }
        for sub in ["log", "storage", "project"] {
            let sub_dir = dir.join(sub);
            if let Ok(entries) = fs::read_dir(&sub_dir) {
                for e in entries.flatten().take(32) {
                    if let Some(mt) = e.metadata().ok().and_then(|m| m.modified().ok()) {
                        if newest.map(|n| mt > n).unwrap_or(true) {
                            newest = Some(mt);
                        }
                    }
                }
            }
        }
    }

    let Some(latest) = newest else { return };
    let age = age_secs(now, latest);
    let Some(status) = status_for_age(age) else {
        return;
    };

    out.push(AiSession {
        id: "opencode:local".to_string(),
        tool: "OpenCode".to_string(),
        project: "Workspace".to_string(),
        status,
        updated_ago_sec: age,
        cpu_pct: None,
        ram_mb: None,
    });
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
    let stem = seg
        .strip_suffix(".code-workspace")
        .unwrap_or(&seg)
        .trim();
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

fn cursor_storage_dirs(home: Option<&Path>, appdata: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(ap) = appdata {
        dirs.push(ap.join("Cursor").join("User").join("workspaceStorage"));
    }
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            dirs.push(
                PathBuf::from(trimmed)
                    .join("Cursor")
                    .join("User")
                    .join("workspaceStorage"),
            );
        }
    }
    if let Some(h) = home {
        dirs.push(
            h.join(".config")
                .join("Cursor")
                .join("User")
                .join("workspaceStorage"),
        );
        dirs.push(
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
    let cursor_proc = find_process_stats(top_processes, &["Cursor.exe", "cursor", "Cursor"]);
    let mut best_ws: Option<(String, String, u64)> = None; // (dir_name, project, age)
    let mut added_any = false;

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
                let mut newest = mtime_of(&path);
                for f in ["state.vscdb-wal", "state.vscdb", "workspace.json"] {
                    if let Some(mt) = mtime_of(&path.join(f)) {
                        if newest.map(|n| mt > n).unwrap_or(true) {
                            newest = Some(mt);
                        }
                    }
                }
                let Some(latest) = newest else { continue };
                let age = age_secs(now, latest);
                let Some(project) = parse_cursor_workspace_project(&path) else {
                    continue;
                };

                if best_ws.as_ref().map(|(_, _, a)| age < *a).unwrap_or(true) {
                    best_ws = Some((dir_name.clone(), project.clone(), age));
                }

                if let Some(status) = status_for_age(age) {
                    added_any = true;
                    out.push(AiSession {
                        id: format!("cursor:{dir_name}"),
                        tool: "Cursor".to_string(),
                        project: truncate_label(&project, 28),
                        status,
                        updated_ago_sec: age,
                        cpu_pct: None,
                        ram_mb: None,
                    });
                }
            }
        }
    }

    if !added_any && cursor_proc.is_some() {
        let (id, project) = match best_ws {
            Some((dir_name, proj, _)) => (format!("cursor:{dir_name}"), proj),
            None => ("cursor:active".to_string(), "Workspace".to_string()),
        };
        out.push(AiSession {
            id,
            tool: "Cursor".to_string(),
            project: truncate_label(&project, 28),
            status: "active",
            updated_ago_sec: 0,
            cpu_pct: None,
            ram_mb: None,
        });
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
        scan_claude(h, now, &mut sessions);
        scan_codex(h, now, &mut sessions);
        scan_opencode(h, appdata.as_deref(), now, &mut sessions);
    }
    scan_cursor(home.as_deref(), appdata.as_deref(), top_processes, now, &mut sessions);

    // Sort active first, then newest, then deterministic id
    sessions.sort_by(|a, b| {
        let a_active = a.status == "active";
        let b_active = b.status == "active";
        b_active
            .cmp(&a_active)
            .then_with(|| a.updated_ago_sec.cmp(&b.updated_ago_sec))
            .then_with(|| a.id.cmp(&b.id))
    });

    // Attach live process CPU/RAM to the primary (most recent) session of each running tool
    let tool_procs: [(&str, &[&str]); 5] = [
        ("Antigravity", &["Antigravity.exe", "antigravity", "Antigravity"]),
        ("Claude Code", &["claude.exe", "claude"]),
        ("Codex", &["codex.exe", "codex"]),
        ("OpenCode", &["opencode.exe", "opencode"]),
        ("Cursor", &["Cursor.exe", "cursor", "Cursor"]),
    ];
    for (tool_name, exes) in tool_procs {
        if let Some((cpu, ram)) = find_process_stats(top_processes, exes) {
            if let Some(s) = sessions.iter_mut().find(|s| s.tool == tool_name) {
                s.cpu_pct = Some(cpu);
                s.ram_mb = Some(ram);
            }
        }
    }

    sessions.truncate(MAX_SESSIONS);
    sessions
}
