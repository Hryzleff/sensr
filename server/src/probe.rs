use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::platform::ProbeReading;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

include!(concat!(env!("OUT_DIR"), "/embedded_probe.rs"));

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PROBE_POLL_TIMEOUT: Duration = Duration::from_secs(5);

struct RunningProbe {
    child: Child,
    stdin: ChildStdin,
    lines_rx: mpsc::Receiver<Result<String, String>>,
    last_stderr: Arc<Mutex<Option<String>>>,
}

pub struct ProbeManager {
    data_dir: PathBuf,
    job_raw: isize,
    running: Option<RunningProbe>,
    last_spawn_attempt: Option<Instant>,
}

fn create_kill_on_close_job() -> isize {
    unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else {
            return 0;
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        job.0 as isize
    }
}

fn resolve_probe_bin_dir(data_dir: &Path) -> Result<PathBuf, String> {
    if crate::tray::is_elevated() {
        // Elevated processes MUST NEVER extract or execute the probe (or .NET single-file DLLs)
        // from user-writable %APPDATA% or %TEMP% — even when sensr.exe itself was elevated
        // from %LOCALAPPDATA% or Downloads. Always use an admin-ACL directory under %ProgramFiles%.
        let candidate = std::env::current_exe()
            .ok()
            .and_then(|exe| crate::tray::protected_program_files_exe(&exe))
            .and_then(|canon_exe| canon_exe.parent().map(|d| d.join("bin")))
            .or_else(|| {
                crate::tray::protected_program_files_root().map(|pf| pf.join("Sensr").join("bin"))
            })
            .ok_or_else(|| {
                "Unable to resolve admin-ACL Program Files directory for elevated probe".to_string()
            })?;
        let extract_dir = candidate.join("dotnet");
        fs::create_dir_all(&extract_dir)
            .map_err(|e| format!("Failed to create protected probe dir: {e}"))?;
        // Verify canonical paths AFTER creation to defeat any NTFS junction / reparse point
        let verified_bin = crate::tray::protected_program_files_path(&candidate).ok_or_else(|| {
            "Elevated probe directory resolved outside admin-ACL Program Files".to_string()
        })?;
        if crate::tray::protected_program_files_path(&extract_dir).is_none() {
            return Err(
                "Elevated .NET extraction directory resolved outside admin-ACL Program Files"
                    .to_string(),
            );
        }
        return Ok(verified_bin);
    }

    let bin_dir = data_dir.join("bin");
    fs::create_dir_all(bin_dir.join("dotnet"))
        .map_err(|e| format!("Failed to create probe dir: {e}"))?;
    Ok(bin_dir)
}

fn ensure_probe_extracted(data_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    if EMBEDDED_PROBE.is_empty() {
        if crate::tray::is_elevated() {
            return Err("Embedded sensor probe required when running elevated".to_string());
        }
        let dev = PathBuf::from("probe").join("publish").join("sensr-probe.exe");
        if dev.is_file() {
            let ext = data_dir.join("bin").join("dotnet");
            let _ = fs::create_dir_all(&ext);
            return Ok((dev, ext));
        }
        return Err("Sensor probe binary not embedded".to_string());
    }

    let bin_dir = resolve_probe_bin_dir(data_dir)?;
    let extract_dir = bin_dir.join("dotnet");
    let target_name = format!("sensr-probe-{EMBEDDED_PROBE_TAG}.exe");
    let target = bin_dir.join(&target_name);

    // Full byte-for-byte verification (never length-only); fail closed if write/rename fails
    let already_exact = fs::read(&target)
        .map(|existing| existing.as_slice() == EMBEDDED_PROBE)
        .unwrap_or(false);

    if !already_exact {
        if let Ok(entries) = fs::read_dir(&bin_dir) {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if name.starts_with("sensr-probe-") && name != target_name {
                    let _ = fs::remove_file(ent.path());
                }
            }
        }
        if let Err(e) = crate::write_file_atomic(&target, EMBEDDED_PROBE) {
            // If another instance concurrently placed the exact same probe, verify bytes before accepting
            let raced_exact = fs::read(&target)
                .map(|existing| existing.as_slice() == EMBEDDED_PROBE)
                .unwrap_or(false);
            if !raced_exact {
                return Err(format!("Failed to write probe binary: {e}"));
            }
        }
    }

    if crate::tray::is_elevated() && crate::tray::protected_program_files_path(&target).is_none() {
        return Err("Elevated probe binary resolved outside admin-ACL Program Files".to_string());
    }

    if target.is_file() {
        Ok((target, extract_dir))
    } else {
        Err("Probe binary missing after extraction".to_string())
    }
}

/// Hold a FILE_SHARE_READ-only handle across byte-for-byte verification and `CreateProcessW`
/// so no other process can modify, replace, or delete the probe binary in the TOCTOU window.
fn open_verified_probe_lock(exe: &Path) -> Result<fs::File, String> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ_ONLY: u32 = 0x0000_0001;
    let mut file = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_ONLY)
        .open(exe)
        .map_err(|e| format!("Failed to lock probe binary for verification: {e}"))?;
    let mut bytes = Vec::with_capacity(EMBEDDED_PROBE.len());
    file.read_to_end(&mut bytes)
        .map_err(|e| format!("Failed to read probe binary for verification: {e}"))?;
    if bytes.as_slice() != EMBEDDED_PROBE {
        return Err("Probe binary integrity mismatch".to_string());
    }
    Ok(file)
}

impl ProbeManager {
    pub fn new(data_dir: &Path) -> Self {
        let _ = ensure_probe_extracted(data_dir);
        let job_raw = create_kill_on_close_job();
        Self {
            data_dir: data_dir.to_path_buf(),
            job_raw,
            running: None,
            last_spawn_attempt: None,
        }
    }

    fn spawn(&mut self) -> Result<(), String> {
        if let Some(t) = self.last_spawn_attempt {
            if t.elapsed() < Duration::from_secs(3) {
                return Err("Sensor probe restarting...".to_string());
            }
        }
        self.last_spawn_attempt = Some(Instant::now());

        let (mut exe, mut ext_dir) = ensure_probe_extracted(&self.data_dir)?;
        // Verify exact embedded bytes on a locked handle held open right through spawn()
        let _verify_lock = if !EMBEDDED_PROBE.is_empty() {
            let lock = match open_verified_probe_lock(&exe) {
                Ok(f) => f,
                Err(_) => {
                    let (re_exe, re_ext) = ensure_probe_extracted(&self.data_dir)?;
                    exe = re_exe;
                    ext_dir = re_ext;
                    open_verified_probe_lock(&exe)?
                }
            };
            Some(lock)
        } else {
            None
        };

        let mut cmd = Command::new(&exe);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        // Keep .NET single-file native DLL extraction inside the same protected directory (never %TEMP%)
        let _ = fs::create_dir_all(&ext_dir);
        cmd.env("DOTNET_BUNDLE_EXTRACT_BASE_DIR", &ext_dir);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start sensor probe: {e}"))?;
        drop(_verify_lock);

        if self.job_raw != 0 {
            unsafe {
                let job = HANDLE(self.job_raw as *mut _);
                let proc_h = HANDLE(child.as_raw_handle() as *mut _);
                let _ = AssignProcessToJobObject(job, proc_h);
            }
        }

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "probe stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "probe stdout unavailable".to_string())?;
        let stderr = child.stderr.take();

        // Dedicated reader thread enables bounded recv_timeout so a hung LHM driver cannot wedge poller
        let (lines_tx, lines_rx) = mpsc::sync_channel::<Result<String, String>>(2);
        let _ = thread::Builder::new()
            .name("probe-stdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut line = String::with_capacity(16 * 1024);
                    match reader.read_line(&mut line) {
                        Ok(0) => {
                            let _ = lines_tx.send(Err("probe closed stdout".to_string()));
                            break;
                        }
                        Ok(_) => {
                            if lines_tx.send(Ok(line)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = lines_tx.send(Err(format!("probe read: {e}")));
                            break;
                        }
                    }
                }
            });

        let last_stderr: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        if let Some(err_pipe) = stderr {
            let err_store = Arc::clone(&last_stderr);
            let _ = thread::Builder::new()
                .name("probe-stderr".into())
                .spawn(move || {
                    let mut reader = BufReader::new(err_pipe);
                    let mut buf = String::new();
                    while let Ok(n) = reader.read_line(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        let trimmed = buf.trim();
                        if !trimmed.is_empty() {
                            let capped: String = trimmed.chars().take(240).collect();
                            *err_store.lock().unwrap_or_else(|e| e.into_inner()) = Some(capped);
                        }
                        buf.clear();
                    }
                });
        }

        self.running = Some(RunningProbe {
            child,
            stdin,
            lines_rx,
            last_stderr,
        });
        Ok(())
    }

    fn kill_running(&mut self) {
        if let Some(mut r) = self.running.take() {
            let _ = r.stdin.write_all(b"quit\n");
            let _ = r.stdin.flush();
            drop(r.stdin);
            // Allow up to 300ms for probe computer.Close() to release PawnIO/NVAPI handles cleanly
            let mut exited = false;
            for _ in 0..6 {
                if matches!(r.child.try_wait(), Ok(Some(_))) {
                    exited = true;
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            if !exited {
                let _ = r.child.kill();
                let _ = r.child.wait();
            }
        }
    }

    pub fn poll(&mut self) -> Result<ProbeReading, String> {
        if self.running.is_none() {
            self.spawn()?;
        }

        let res = (|| -> Result<ProbeReading, String> {
            let r = self
                .running
                .as_mut()
                .ok_or_else(|| "probe not running".to_string())?;
            r.stdin
                .write_all(b"poll\n")
                .map_err(|e| format!("probe write: {e}"))?;
            r.stdin.flush().map_err(|e| format!("probe flush: {e}"))?;

            let line = match r.lines_rx.recv_timeout(PROBE_POLL_TIMEOUT) {
                Ok(Ok(l)) => l,
                Ok(Err(e)) => {
                    let stderr_note = r
                        .last_stderr
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    return Err(match stderr_note {
                        Some(msg) => format!("{e} ({msg})"),
                        None => e,
                    });
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err("probe poll timed out after 5s".to_string());
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("probe stdout reader disconnected".to_string());
                }
            };

            serde_json::from_str::<ProbeReading>(line.trim())
                .map_err(|e| format!("probe json: {e}"))
        })();

        if res.is_err() {
            self.kill_running();
        }
        res
    }
}

impl Drop for ProbeManager {
    fn drop(&mut self) {
        self.kill_running();
        if self.job_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.job_raw as *mut _));
            }
            self.job_raw = 0;
        }
    }
}
